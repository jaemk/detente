//! Rename, code actions, and formatting from the work tree's language servers (NAVIGA-11):
//! their edits are made in the shown text (undone as one edit), in the unsaved edits of a file navigated away
//! from, else in the work tree's file, written.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use detente_core::files;
use detente_core::lsp::{Client, FileEdit};
use detente_core::navigate::Location;
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui::{
    AppContext, Context, Entity, EntityInputHandler, InteractiveElement, IntoElement,
    ParentElement, Styled, Window, div, px,
};
use lsp_types::TextEdit;

use super::CodeView;

/// What the code actions listed were offered for: they are made only while it is as it was.
pub(super) struct Offered {
    client: Arc<Client>,
    /// The shown file and its text.
    path: PathBuf,
    text: String,
    /// The other files they change, with the size and modification time of each.
    others: Vec<(PathBuf, Option<(u64, SystemTime)>)>,
}

/// A file's text before and after the edits made to it.
#[derive(Clone)]
pub(super) struct Made {
    path: PathBuf,
    before: String,
    after: String,
}

/// The last edit made in several files at once.
pub(super) struct Together {
    /// Every file it was made in.
    made: Vec<Made>,
    /// The one that was shown.
    here: PathBuf,
    /// Whether it was undone there, and so taken back in the others.
    undone: bool,
}

/// Gives `client` the texts `edited`, of files that a view left with unsaved edits. Blocks.
fn give_all(client: &Client, edited: &[(PathBuf, String)]) -> Result<(), String> {
    (edited.iter()).try_for_each(|(path, text)| client.sync(path, text))
}

impl CodeView {
    /// Opens the box to type a new name for the cursor's symbol in (`Rename`), holding its
    /// name.
    pub fn rename_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.can_ask_server("rename", cx) else {
            return;
        };
        self.renaming = true;
        self.close_hover(cx);
        self.rename_box.update(cx, |input, cx| {
            input.set_value(name, window, cx);
            input.select_all(window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// Lays out the shown work tree file as its language server's formatter does
    /// (`FormatDocument`), as one edit, not saved.
    pub fn format_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (client, path, text, _) = self.at_cursor(cx);
        let client = match client {
            _ if self.read_only().is_some() => {
                self.status = "formatting is for the work tree".into();
                cx.notify();
                return;
            }
            Ok(client) => client,
            Err(_) => {
                self.status = "formatting needs the file's language server running".into();
                cx.notify();
                return;
            }
        };
        if !client.formats() {
            let program = self.server_state().map(|(program, _)| program.to_owned());
            let program = program.unwrap_or_else(|| "the language server".into());
            self.status = format!("{program} does not format");
            cx.notify();
            return;
        }
        let asked = (client.clone(), path.clone(), text.clone());
        let found = cx.background_spawn(async move {
            let (client, path, text) = asked;
            client.format(&path, &text, crate::lsp::WAIT)
        });
        self.status = "formatting...".into();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.status = match found {
                    Ok(_) if !this.still_shows(&path, &text, cx) => {
                        "the file changed while formatting; format again".into()
                    }
                    Ok(edits) => match this.apply_format(&client, path, edits, window, cx) {
                        Ok(true) => "formatted".into(),
                        Ok(false) => "already formatted".into(),
                        Err(error) => error,
                    },
                    Err(error) => error,
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Makes a formatter's `edits` of the shown file `path`, the cursor keeping its line.
    /// False when they change nothing.
    fn apply_format(
        &mut self,
        client: &Arc<Client>,
        path: PathBuf,
        edits: Vec<TextEdit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let before = self.editor.read(cx).text().to_string();
        if client.apply(&before, &edits)? == before {
            return Ok(false);
        }
        let cursor = self.editor.read(cx).cursor();
        let at = self.editor.read(cx).cursor_position();
        // A formatter may replace much more than it changes, with the cursor in it.
        let inside = (client.byte_edits(&before, &edits)?.iter())
            .any(|(range, _)| range.start < cursor && cursor < range.end);
        self.apply_file_edits(client, &[FileEdit { path, edits }], window, cx)?;
        if inside {
            super::place_cursor(&self.editor, at, cx);
        }
        Ok(true)
    }

    /// The identifier at the cursor, when the shown file is of the work tree and its server
    /// runs; else says why not in the status bar, for `what`.
    fn can_ask_server(&mut self, what: &str, cx: &mut Context<Self>) -> Option<String> {
        if self.read_only().is_some() {
            self.status = format!("{what} is for the work tree");
        } else if self.at_cursor(cx).0.is_err() {
            self.status = format!("{what} needs the file's language server running");
        } else {
            return self.word_at_cursor(cx).or_else(|| {
                self.status = "no identifier at the cursor".into();
                None
            });
        }
        cx.notify();
        None
    }

    /// Closes the rename box, returning to the text. True when it was open.
    pub fn rename_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !std::mem::take(&mut self.renaming) {
            return false;
        }
        self.editor.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
        true
    }

    /// Asks the server to rename the cursor's symbol to the name typed, off the UI thread, and
    /// makes its edits once the text is still what it was asked about. Its own name renames nothing.
    fn rename_entered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.rename_close(window, cx) {
            return;
        }
        let name = self.rename_box.read(cx).value().trim().to_owned();
        let (Ok(client), path, text, offset) = self.at_cursor(cx) else {
            return;
        };
        if name.is_empty() || self.word_at_cursor(cx).as_ref() == Some(&name) {
            return;
        }
        let asked = (client.clone(), path.clone(), text.clone());
        let left = self.left_edited(&client, cx);
        let asking = Some((cx.entity_id(), self.all_unsaved(cx)));
        let tell = crate::lsp::tell_changes(self.repo.root(), asking, cx);
        let root = self.repo.root().to_owned();
        let found = cx.background_spawn(async move {
            let (client, path, text) = asked;
            let before = tell();
            give_all(&client, &left)?;
            let edits = client.rename(&path, &text, offset, &name, crate::lsp::WAIT)?;
            crate::lsp::unchanged_since(&root, before.as_ref(), &client, &edits)?;
            Ok::<_, String>(edits)
        });
        self.status = "renaming...".into();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.status = match found {
                    Ok(_) if !this.still_shows(&path, &text, cx) => {
                        "the file changed while renaming; rename again".into()
                    }
                    Ok(edits) => match this.apply_file_edits(&client, &edits, window, cx) {
                        Ok((0, _)) => "nothing to rename".into(),
                        Ok((n, 1)) => format!("renamed {}", crate::activity::counted(n, "place")),
                        Ok((n, files)) => {
                            let saved = match this.others_written() {
                                0 => String::new(),
                                saved => format!(", {saved} of them saved"),
                            };
                            format!("renamed {n} places in {files} files{saved}")
                        }
                        Err(error) => error,
                    },
                    Err(error) => error,
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether the view shows `path` holding `text`, as it did when a server was asked.
    fn still_shows(&self, path: &Path, text: &str, cx: &Context<Self>) -> bool {
        *self.shown.borrow() == path && *self.editor.read(cx).text() == text
    }

    /// The files of `client`'s navigated away from with unsaved edits, and their texts.
    fn left_edited(&self, client: &Arc<Client>, cx: &Context<Self>) -> Vec<(PathBuf, String)> {
        (self.unsaved.iter())
            .filter(|(path, _)| {
                crate::lsp::running(self.repo.root(), path, cx)
                    .is_some_and(|running| Arc::ptr_eq(&running, client))
            })
            .map(|(path, (_, edited))| (path.clone(), edited.clone()))
            .collect()
    }

    /// The rename box by the name it is for, while it is open.
    pub(super) fn rename_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.renaming {
            return None;
        }
        let editor = self.editor.read(cx);
        let (text, cursor) = (editor.text().to_string(), editor.cursor());
        let (named, name) = detente_core::navigate::word_at(&text, cursor)?;
        let viewport = editor.input_bounds();
        let left = (editor.range_to_bounds(&named)).map_or(viewport.left(), |name| name.left());
        let (corner, y, _) = self.beside_line(named.start, cx);
        let theme = cx.theme();
        let panel = v_flex()
            .id("rename")
            .debug_selector(|| "rename".into())
            .w(px(320.).min(viewport.size.width))
            .gap_1()
            .p_1()
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .rounded_md()
            .shadow_md()
            .occlude()
            .child(Input::new(&self.rename_box).small())
            .child(
                h_flex()
                    .px_1()
                    .gap_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(div().flex_1().truncate().child(format!("Rename {name}")))
                    .child("enter to rename, esc to close"),
            )
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.rename_close(window, cx);
            }));
        Some(gpui::deferred(
            gpui::anchored()
                .anchor(corner)
                // The box's text is at the name.
                .position(gpui::point(left - px(13.), y))
                .snap_to_window()
                .child(panel),
        ))
    }

    /// Lists the code actions the server offers at the cursor, or for the selection, in the
    /// picker (`CodeActions`); picking one makes its edits.
    pub fn code_actions_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (client, path, text, _) = self.at_cursor(cx);
        if self.read_only().is_some() || client.is_err() {
            self.can_ask_server("code actions", cx);
            return;
        }
        let Ok(client) = client else {
            return;
        };
        let range = self.editor.read(cx).selected_range();
        let asked = (client.clone(), path.clone(), text.clone());
        let left = self.left_edited(&client, cx);
        let asking = Some((cx.entity_id(), self.all_unsaved(cx)));
        let tell = crate::lsp::tell_changes(self.repo.root(), asking, cx);
        let root = self.repo.root().to_owned();
        let found = cx.background_spawn(async move {
            let (client, path, text) = asked;
            let before = tell();
            give_all(&client, &left)?;
            let actions = client.code_actions(&path, &text, range, crate::lsp::WAIT)?;
            let edits: Vec<_> = (actions.iter())
                .flat_map(|action| action.edits.clone())
                .collect();
            crate::lsp::unchanged_since(&root, before.as_ref(), &client, &edits)?;
            Ok::<_, String>(actions)
        });
        let cursor = self.editor.read(cx).cursor_position();
        let at = Location {
            path: path.clone(),
            line: cursor.line as usize,
            column: cursor.character as usize,
        };
        self.status = "asking for code actions...".into();
        let focused = window.focused(cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match found {
                    Ok(_) if !this.still_shows(&path, &text, cx) => {
                        this.status = "the file changed meanwhile".into();
                    }
                    Ok(actions) if actions.is_empty() => {
                        this.status = "no code actions here".into();
                    }
                    Ok(_) if window.focused(cx) != focused => {
                        this.status = "there are code actions: ask again to list them".into();
                    }
                    Ok(actions) => {
                        this.close_find();
                        this.found_query.clear();
                        let titles = actions.iter().map(|a| a.title.clone()).collect();
                        this.list(vec![at.clone(); actions.len()], Some(titles), cx);
                        let others = (actions.iter().flat_map(|action| &action.edits))
                            .filter(|file| file.path != path)
                            .map(|file| (file.path.clone(), this.disk_stamp_of(&file.path)))
                            .collect();
                        this.actions = actions;
                        this.offered = Some(Offered {
                            client,
                            path,
                            text,
                            others,
                        });
                        this.lay_choices(cx);
                        this.status = match this.actions.len() {
                            1 => "1 code action".into(),
                            n => format!("{n} code actions"),
                        };
                        this.choices_title = this.status.clone();
                        window.focus(&this.picker, cx);
                    }
                    Err(error) => this.status = error,
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Makes the edits of code action `ix` of those listed, closing the picker, unless the files
    /// changed since. False when the picker lists no code actions.
    pub(super) fn take_action(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.finding || self.actions.is_empty() {
            return false;
        }
        let actions = std::mem::take(&mut self.actions);
        let offered = self.offered.take();
        self.clear_choices();
        let (Some(action), Some(offered)) = (actions.get(ix), offered) else {
            return true;
        };
        let unchanged = self.still_shows(&offered.path, &offered.text, cx)
            && (offered.others.iter()).all(|(path, stamp)| self.disk_stamp_of(path) == *stamp);
        self.status = match unchanged {
            true => match self.apply_file_edits(&offered.client, &action.edits, window, cx) {
                Ok(_) => action.title.clone(),
                Err(error) => error,
            },
            false => "the files changed meanwhile; ask for code actions again".into(),
        };
        self.editor.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
        true
    }

    /// Makes `files`' edits: in the shown text, in the unsaved edits of a file navigated away
    /// from, else in the work tree's file, written. Returns how many edits in how many files.
    /// Nothing is changed when one cannot be made.
    pub(crate) fn apply_file_edits(
        &mut self,
        client: &Arc<Client>,
        files: &[FileEdit],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(usize, usize), String> {
        let shown = self.shown.borrow().clone();
        let mut made = Vec::new();
        for file in files.iter().filter(|f| !f.edits.is_empty()) {
            let before = self.text_given(client, &file.path, cx)?;
            made.push(Made {
                path: file.path.clone(),
                after: client.apply(&before, &file.edits)?,
                before,
            });
        }
        let on_disk = |path: &Path| *path != *shown && !self.unsaved.contains_key(path);
        let written: Vec<&Made> = made.iter().filter(|m| on_disk(&m.path)).collect();
        write_files(self.repo.root(), &written)?;
        for file in &made {
            let (path, before, after) = (&file.path, &file.before, &file.after);
            if *path == shown {
                let edits = files.iter().find(|f| f.path == *path);
                let moves = edits
                    .and_then(|f| client.byte_edits(before, &f.edits).ok())
                    .unwrap_or_default();
                let moves: Vec<(Range<usize>, usize)> =
                    moves.into_iter().map(|(r, with)| (r, with.len())).collect();
                self.replace_changed(before, after, &moves, window, cx);
                continue;
            }
            if let Some((_, edited)) = self.unsaved.get_mut(path) {
                edited.clone_from(after);
            }
            // The server reads no file it has open from disk.
            if client.is_open(path) {
                crate::lsp::give(client.clone(), path.clone(), after.clone(), cx);
            }
        }
        let here = made.iter().any(|file| file.path == shown);
        self.together = (here && made.len() > 1).then(|| Together {
            made: made.clone(),
            here: shown,
            undone: false,
        });
        let edits = files.iter().map(|f| f.edits.len()).sum();
        Ok((edits, made.len()))
    }

    /// How many files the last edit made in several wrote.
    fn others_written(&self) -> usize {
        self.together.as_ref().map_or(0, |together| {
            let others = together.made.iter().filter(|f| f.path != together.here);
            let kept = |file: &&Made| self.unsaved.contains_key(&file.path);
            others.filter(|file| !kept(file)).count()
        })
    }

    /// Once the last edit made in several files is undone in the shown one, takes it back in the
    /// others, and makes it there again once it is redone. A file changed since stays as it is.
    pub(super) fn follow_together(&mut self, cx: &mut Context<Self>) {
        let Some(together) = &mut self.together else {
            return;
        };
        let to = |file: &Made, undone: bool| match undone {
            true => file.before.clone(),
            false => file.after.clone(),
        };
        let undone = !together.undone;
        let (here, text) = (&together.here, self.editor.read(cx).text());
        let shown = together.made.iter().find(|file| file.path == *here);
        if *self.shown.borrow() != *here || shown.is_none_or(|file| *text != *to(file, undone)) {
            return;
        }
        together.undone = undone;
        let others: Vec<Made> = (together.made.iter())
            .filter(|file| file.path != *here)
            .map(|file| Made {
                path: file.path.clone(),
                before: to(file, !undone),
                after: to(file, undone),
            })
            .collect();
        let mut left = Vec::new();
        for file in &others {
            let made = match self.unsaved.get_mut(&file.path) {
                Some((_, edited)) if *edited == file.before => {
                    edited.clone_from(&file.after);
                    true
                }
                Some(_) => false,
                None => self.write_unchanged(file, cx),
            };
            if !made {
                left.push(file.path.display().to_string());
                continue;
            }
            if let Some(client) = crate::lsp::running(self.repo.root(), &file.path, cx)
                && client.is_open(&file.path)
            {
                crate::lsp::give(client, file.path.clone(), file.after.clone(), cx);
            }
        }
        let done = match undone {
            true => "undone",
            false => "redone",
        };
        let others = crate::activity::counted(others.len(), "other file");
        self.status = match left.is_empty() {
            true => format!("{done} in {others} too"),
            false => format!("not {done} in {}, changed since", left.join(", ")),
        };
        cx.notify();
    }

    /// Writes `file` in the work tree, when it is there as it was before and no view has unsaved
    /// edits of it.
    fn write_unchanged(&self, file: &Made, cx: &Context<Self>) -> bool {
        let at = self.repo.root().join(&file.path);
        let there = std::fs::read_to_string(at).is_ok_and(|text| text == file.before);
        there
            && !self.unsaved_elsewhere(&file.path, cx)
            && write_files(self.repo.root(), &[file]).is_ok()
    }

    /// The text of `path` that the edits `client` answered with are made to. An error when they
    /// may be of another text: another view has unsaved edits of the file, or the file changed.
    fn text_given(
        &self,
        client: &Arc<Client>,
        path: &Path,
        cx: &Context<Self>,
    ) -> Result<String, String> {
        let text = match self.unsaved.get(path) {
            _ if *self.shown.borrow() == path => self.editor.read(cx).text().to_string(),
            Some((_, edited)) => edited.clone(),
            None if self.unsaved_elsewhere(path, cx) => return Err(crate::files::unsaved(path)),
            None => std::fs::read_to_string(self.repo.root().join(path))
                .map_err(|e| format!("could not read {}: {e}", path.display()))?,
        };
        if client.is_open(path) && !client.holds(path, &text) {
            // For it to be asked again.
            crate::lsp::give(client.clone(), path.to_owned(), text, cx);
            return Err(format!("{} changed meanwhile; try again", path.display()));
        }
        Ok(text)
    }

    /// Replaces the shown text `before` with `after` as one edit, over the bytes between
    /// what they start and end with alike, keeping the cursor where it was among the edits
    /// `moves` (each the bytes it replaced and the length of its new text).
    pub(super) fn replace_changed(
        &mut self,
        before: &str,
        after: &str,
        moves: &[(Range<usize>, usize)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (range, with) = changed_span(before, after);
        let cursor = moved(self.editor.read(cx).cursor(), moves);
        self.replace_span(before, range, with, window, cx);
        self.editor.update(cx, |state, cx| {
            let cursor = cursor.min(after.len());
            state.set_selected_range_with_direction(cursor..cursor, false, cx);
        });
    }

    /// Replaces the bytes `range` of the shown text `before` with `with`, as one edit. Where the
    /// cursor is after it is the caller's to say.
    pub(super) fn replace_span(
        &mut self,
        before: &str,
        range: Range<usize>,
        with: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.update(cx, |state, cx| {
            // Undoing it selects what was selected before it: not what it replaced, which typing
            // would then replace. One in vim's normal mode is undone by that.
            if range.is_empty() || !state.is_editable() {
                state.set_selected_range_with_direction(range, false, cx);
                state.replace(with.to_owned(), window, cx);
            } else {
                let units = |text: &str| text.encode_utf16().count();
                let start = units(&before[..range.start]);
                let range = start..start + units(&before[range]);
                state.replace_text_in_range(Some(range), with, window, cx);
            }
        });
    }
}

/// Writes the files `made` in the work tree at `root`. When one cannot be written, those before it are put
/// back as they were.
fn write_files(root: &Path, made: &[&Made]) -> Result<(), String> {
    for (i, file) in made.iter().enumerate() {
        if let Err(error) = files::write_over(&root.join(&file.path), &file.after) {
            for file in &made[..=i] {
                if let Err(error) = files::write_over(&root.join(&file.path), &file.before) {
                    log::warn!("could not put {} back: {error}", file.path.display());
                }
            }
            return Err(format!("could not write {}: {error}", file.path.display()));
        }
    }
    Ok(())
}

/// The bytes of `before` that differ from `after`, between what both start and end with,
/// and what replaces them.
pub fn changed_span<'a>(before: &str, after: &'a str) -> (Range<usize>, &'a str) {
    let mut start = (before.bytes().zip(after.bytes()))
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(start) || !after.is_char_boundary(start) {
        start -= 1;
    }
    let most = before.len().min(after.len()) - start;
    let mut end = (before.bytes().rev().zip(after.bytes().rev()))
        .take(most)
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(before.len() - end) || !after.is_char_boundary(after.len() - end)
    {
        end -= 1;
    }
    (start..before.len() - end, &after[start..after.len() - end])
}

/// Where byte `offset` is once `moves` (each the bytes it replaced, in order, and the length
/// of its new text) are made: at the start of one it was inside.
pub fn moved(offset: usize, moves: &[(Range<usize>, usize)]) -> usize {
    let mut shift: isize = 0;
    for (range, len) in moves {
        if range.start >= offset {
            break;
        }
        if range.end > offset {
            return (range.start as isize + shift) as usize;
        }
        shift += *len as isize - range.len() as isize;
    }
    (offset as isize + shift).max(0) as usize
}

/// The box a new name is typed in, entered with enter.
pub(super) fn rename_box(window: &mut Window, cx: &mut Context<CodeView>) -> Entity<InputState> {
    let input = cx.new(|cx| InputState::new(window, cx).placeholder("New name"));
    cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
        if let InputEvent::PressEnter { .. } = event {
            this.rename_entered(window, cx);
        }
    })
    .detach();
    input
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_changed_span_is_between_what_is_alike() {
        assert_eq!(
            changed_span("let a = a;", "let bb = bb;"),
            (4..9, "bb = bb")
        );
        assert_eq!(changed_span("same", "same"), (4..4, ""));
        assert_eq!(changed_span("aéb", "aèb"), (1..3, "è"), "whole characters");
        assert_eq!(changed_span("ab", "aab"), (1..1, "a"));
    }

    #[test]
    fn files_written_are_put_back_when_another_cannot_be() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.rs"), "a\n").unwrap();
        std::fs::create_dir(dir.path().join("b.rs")).unwrap();
        let made = ["a.rs", "b.rs"].map(|path| Made {
            path: path.into(),
            before: "a\n".into(),
            after: "b\n".into(),
        });
        let error = write_files(dir.path(), &[&made[0], &made[1]]).unwrap_err();
        assert!(error.starts_with("could not write b.rs"), "{error}");
        let text = || std::fs::read_to_string(dir.path().join("a.rs")).unwrap();
        assert_eq!(text(), "a\n");
        write_files(dir.path(), &[&made[0]]).unwrap();
        assert_eq!(text(), "b\n");
    }

    #[test]
    fn the_cursor_moves_with_the_edits_before_it() {
        let moves = [(4..5, 2), (8..9, 2)];
        assert_eq!(moved(2, &moves), 2, "before them");
        assert_eq!(moved(4, &moves), 4, "at the start of one");
        assert_eq!(moved(7, &moves), 8, "after one");
        assert_eq!(moved(12, &moves), 14, "after both");
        let inside = [(4..8, 1)];
        assert_eq!(moved(6, &inside), 4, "inside one");
    }
}
