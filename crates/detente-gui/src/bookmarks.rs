//! The user's highlights kept between runs (WORKSP-4): each window shows them in the views of
//! their files, and lists the shown repository's over the activity.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use detente_core::bookmarks::{self, Bookmark};
use detente_core::command::{Lines, Owner, Style};
use detente_core::diff;
use detente_core::git::Repo;
use detente_core::navigate::Location;
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::tooltip::Tooltip;
use gpui::component::{ActiveTheme, Sizable, StyledExt, h_flex, v_flex};
use gpui::{AnyElement, App, Context, SharedString, Window, div, prelude::*, px};

use crate::chrome::{name_text, path_text};
use crate::code::{CodeView, Highlight, style_color};
use crate::diff::{DiffView, Mark};
use crate::ids::{self, Counted};
use crate::palette::Entry;
use crate::workspace::Workspace;

/// The bookmarks of the repositories shown, which every window shares.
#[derive(Default)]
pub struct Bookmarks {
    /// Where they are kept. Only the app sets it (`init`); in tests they last as long as the
    /// app unless a test sets one.
    dir: Option<PathBuf>,
    repositories: HashMap<PathBuf, Kept>,
    /// The id given last.
    last: u64,
    /// Counts the changes, so a view knows whether it shows the latest.
    version: u64,
}

impl gpui::Global for Bookmarks {}

/// A repository's bookmarks, by id.
#[derive(Default)]
struct Kept {
    marks: Vec<(u64, Bookmark)>,
    /// Whether they changed since they were last written.
    changed: bool,
    /// Whether they are being written.
    writing: bool,
    /// Whether they were read: before, nothing is written over what is there, and when they
    /// cannot be read, nothing is at all.
    read: bool,
}

/// The bookmarks a code or diff view shows.
#[derive(Default)]
pub(crate) struct Shown {
    /// The version, revision, and file it last showed them for.
    seen: Option<(u64, Option<String>, PathBuf)>,
    /// Whether the user edited the text since it was read, taking the lines along.
    edited: bool,
    /// Whether the lines are to be found again in the text, which changed.
    due: bool,
}

impl Shown {
    /// The user edited the text.
    pub(crate) fn edited(&mut self) {
        self.edited = true;
        self.due = true;
    }

    /// Another text took the place of the one shown.
    pub(crate) fn replaced(&mut self) {
        self.seen = None;
        self.edited = false;
        self.due = true;
    }

    fn is(&self, version: u64, rev: Option<&str>, path: &Path) -> bool {
        (self.seen.as_ref())
            .is_some_and(|(v, r, p)| *v == version && r.as_deref() == rev && p == path)
    }
}

/// The count of changes made to the bookmarks.
fn version(cx: &App) -> u64 {
    cx.try_global::<Bookmarks>().map_or(0, |all| all.version)
}

/// Keeps bookmarks in the user's directory.
pub fn init(cx: &mut App) {
    if let Some(dir) = bookmarks::dir() {
        init_at(dir, cx);
    }
}

/// Keeps bookmarks in `dir`.
pub fn init_at(dir: PathBuf, cx: &mut App) {
    cx.default_global::<Bookmarks>().dir = Some(dir);
}

/// Those of the repository at `root`, by file and line.
pub fn of(root: &Path, cx: &App) -> Vec<(u64, Bookmark)> {
    let kept = cx.try_global::<Bookmarks>();
    let kept = kept.and_then(|all| all.repositories.get(root));
    let mut marks = kept.map(|kept| kept.marks.clone()).unwrap_or_default();
    marks.sort_by(|(_, a), (_, b)| {
        (&a.path, a.lines.start, a.lines.end).cmp(&(&b.path, b.lines.start, b.lines.end))
    });
    marks
}

/// Reads those of the repository at `root`, once, off the UI thread.
fn read(root: &Path, cx: &mut App) {
    let all = cx.default_global::<Bookmarks>();
    if all.repositories.contains_key(root) {
        return;
    }
    let kept = all.repositories.entry(root.to_path_buf()).or_default();
    let Some(dir) = all.dir.clone() else {
        kept.read = true;
        return;
    };
    let root = root.to_path_buf();
    let reading = {
        let root = root.clone();
        cx.background_spawn(async move { bookmarks::load(&dir, &root) })
    };
    cx.spawn(async move |cx| {
        let found = reading.await;
        cx.update(|cx| match found {
            Ok(found) => {
                let all = cx.default_global::<Bookmarks>();
                let first = all.last + 1;
                all.last += found.len() as u64;
                let kept = all.repositories.entry(root.clone()).or_default();
                kept.marks.extend((first..).zip(found));
                kept.read = true;
                shown_again(cx);
                write(root, cx);
            }
            Err(error) => log::warn!("the highlights kept were not read: {error}"),
        });
    })
    .detach();
}

/// Has every window show the latest.
fn shown_again(cx: &mut App) {
    cx.default_global::<Bookmarks>().version += 1;
    cx.refresh_windows();
}

/// Changes those of the repository at `root` with `change`, and writes them.
fn change<R>(root: &Path, cx: &mut App, change: impl FnOnce(&mut Vec<(u64, Bookmark)>) -> R) -> R {
    read(root, cx);
    let all = cx.default_global::<Bookmarks>();
    let kept = all.repositories.entry(root.to_path_buf()).or_default();
    let result = change(&mut kept.marks);
    kept.changed = true;
    shown_again(cx);
    write(root.to_path_buf(), cx);
    result
}

/// Writes those of the repository at `root` when they changed, one write at a time.
fn write(root: PathBuf, cx: &mut App) {
    let all = cx.default_global::<Bookmarks>();
    let Some(kept) = all.repositories.get_mut(&root) else {
        return;
    };
    if !kept.changed || !kept.read || kept.writing {
        return;
    }
    kept.changed = false;
    let Some(dir) = all.dir.clone() else {
        return;
    };
    kept.writing = true;
    let latest = kept.marks.iter().map(|(_, mark)| mark.clone()).collect();
    let writing = {
        let root = root.clone();
        cx.background_spawn(async move { bookmarks::save(&dir, &root, latest) })
    };
    cx.spawn(async move |cx| {
        let written = writing.await;
        cx.update(|cx| {
            if let Err(error) = written {
                log::warn!("the highlights were not kept: {error}");
            }
            let all = cx.default_global::<Bookmarks>();
            if let Some(kept) = all.repositories.get_mut(&root) {
                kept.writing = false;
            }
            write(root, cx);
        });
    })
    .detach();
}

fn add(root: &Path, mark: Bookmark, cx: &mut App) -> u64 {
    let all = cx.default_global::<Bookmarks>();
    all.last += 1;
    let id = all.last;
    change(root, cx, |marks| marks.push((id, mark)));
    id
}

/// Removes those of `ids` of the repository at `root`.
pub(crate) fn remove(root: &Path, ids: &[u64], cx: &mut App) {
    if !ids.is_empty() {
        change(root, cx, |marks| marks.retain(|(id, _)| !ids.contains(id)));
    }
}

/// Has those of the work tree at `root` that are in the files at or in `from`, moved to `to`, go
/// with them.
pub(crate) fn follow_paths(root: &Path, from: &Path, to: &Path, cx: &mut App) {
    change(root, cx, |marks| {
        for (_, mark) in marks.iter_mut().filter(|(_, mark)| mark.rev.is_none()) {
            if let Some(path) = detente_core::files::moved(&mark.path, from, to) {
                mark.path = path;
            }
        }
    });
}

/// Where what a view shows is kept: its repository's root, and the revision.
fn place(repo: &Repo, rev: Option<&str>) -> Option<(PathBuf, Option<String>)> {
    let kept = Bookmark::keeps(rev) && !repo.root().as_os_str().is_empty();
    kept.then(|| (repo.root().to_path_buf(), rev.map(str::to_owned)))
}

/// What a note is written on.
#[derive(Debug, Clone, PartialEq)]
pub enum NoteOn {
    /// Bookmark `id` of the repository at `root`.
    Kept { root: PathBuf, id: u64 },
    /// Lines `lines` of what view `view` shows, not highlighted yet.
    Lines { view: u64, lines: Lines },
}

/// Write a note on lines, none when it is empty: the choice made in the palette's list.
#[derive(Debug, Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct WriteNote {
    pub on: NoteOn,
    pub note: String,
}

/// Go to bookmark `id` of the repository at `root`: the choice made in the list of them.
#[derive(Debug, Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct ShowBookmark {
    pub root: PathBuf,
    pub id: u64,
}

impl Workspace {
    /// Where view `view`'s highlights by the user are kept, when they are.
    fn bookmarked_in(&self, view: u64, cx: &App) -> Option<(PathBuf, Option<String>)> {
        if let Some(diff) = self.diff(view) {
            let diff = diff.read(cx);
            return place(diff.repo(), diff.rev.as_deref());
        }
        let code = self.view(view)?.read(cx);
        (code.outside().is_none())
            .then(|| place(code.repo(), code.rev.as_deref()))
            .flatten()
    }

    /// Highlights `lines` of view `view` as the user's, with `note`, kept when what it shows
    /// can be. Returns the highlight.
    pub(crate) fn bookmark(
        &mut self,
        view: u64,
        lines: Lines,
        note: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let highlight = self.mark(
            view,
            None,
            lines,
            Style::Info,
            Owner::User,
            note.clone(),
            cx,
        )?;
        let Some((root, rev)) = self.bookmarked_in(view, cx) else {
            return Ok(highlight);
        };
        let (path, text) = match self.diff(view) {
            Some(diff) => {
                let diff = diff.read(cx);
                let first = diff.new_line(lines.start).unwrap_or_default();
                (diff.path().to_path_buf(), first.trim().to_owned())
            }
            None => {
                let code = self.code_view(view, cx)?;
                let code = code.read(cx);
                let text = code.editor.read(cx).text().to_string();
                let first = bookmarks::first_line(&text, lines.start);
                (code.location.path.clone(), first)
            }
        };
        let mark = Bookmark {
            rev,
            path,
            lines,
            text,
            note,
        };
        let id = add(&root, mark, cx);
        // This view has it already.
        if let Some(diff) = self.diff(view).cloned() {
            diff.update(cx, |diff, _| {
                for mark in diff.marks.iter_mut().filter(|m| m.id == highlight) {
                    mark.bookmark = Some(id);
                }
            });
        } else {
            let code = self.code_view(view, cx)?;
            code.update(cx, |code, _| {
                for h in code.highlights.iter_mut().filter(|h| h.id == highlight) {
                    h.bookmark = Some(id);
                }
            });
        }
        Ok(highlight)
    }

    /// Shows the bookmarks of each view's repository and revision in it, reading them first
    /// when they were not. Called as the window is drawn; a view that has the latest is left.
    pub(crate) fn sync_bookmarks(&mut self, cx: &mut Context<Self>) {
        let views: Vec<u64> = self.tabs().map(|tab| tab.id).collect();
        for view in views {
            let version = version(cx);
            let (rev, path) = match (self.diff(view), self.view(view)) {
                (Some(diff), _) => {
                    let diff = diff.read(cx);
                    let (rev, path) = (&diff.rev, diff.path());
                    if diff.bookmarks.is(version, rev.as_deref(), path) {
                        continue;
                    }
                    (rev.clone(), path.to_path_buf())
                }
                (None, Some(code)) => {
                    let code = code.read(cx);
                    let (rev, path) = (&code.rev, &code.location.path);
                    if code.bookmarks.is(version, rev.as_deref(), path) {
                        continue;
                    }
                    (rev.clone(), path.clone())
                }
                _ => continue,
            };
            let seen = Some((version, rev, path));
            let place = self.bookmarked_in(view, cx);
            let marks: Vec<(u64, Bookmark)> = match &place {
                Some((root, rev)) => {
                    read(root, cx);
                    let mut marks = of(root, cx);
                    marks.retain(|(_, mark)| mark.rev == *rev);
                    marks
                }
                None => Vec::new(),
            };
            if let Some(diff) = self.diff(view).cloned() {
                diff.update(cx, |diff, cx| {
                    diff.bookmarks.seen = seen;
                    diff.show_bookmarks(marks, cx);
                });
            } else if let Some(code) = self.view(view).cloned() {
                code.update(cx, |code, cx| {
                    code.bookmarks.seen = seen;
                    code.show_bookmarks(marks, cx);
                });
            }
        }
    }

    /// Asks for a note on the selected lines (`NoteLines`), highlighting them, with the one they
    /// have typed already.
    pub fn ask_note(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let selected = self.selection(None, cx)?;
        if self.only_old_lines_selected(cx) {
            return Err("the selected lines are not in the new version".into());
        }
        let (view, lines) = (selected.view.view, selected.lines);
        let mine = self.listed_highlights(cx).into_iter().find(|h| {
            let here = h.view == view && h.path == selected.view.path;
            here && h.owner == Owner::User && h.lines == lines
        });
        let kept = mine.as_ref().and_then(|mine| mine.bookmark);
        let on = match (kept, self.bookmarked_in(view, cx)) {
            (Some(id), Some((root, _))) => NoteOn::Kept { root, id },
            _ => NoteOn::Lines { view, lines },
        };
        let note = mine.and_then(|mine| mine.note).unwrap_or_default();
        self.bookmark_note(on, &note, window, cx);
        Ok(())
    }

    fn bookmark_note(
        &mut self,
        on: NoteOn,
        note: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette_show(Vec::new(), "A note, in Markdown", "type a note", window, cx);
        let had = !note.is_empty();
        let write = move |text: &str| {
            let note = text.trim().to_owned();
            let title = match note.is_empty() {
                false => format!("Note: {note}"),
                true if had => "Remove the note".into(),
                true => return None,
            };
            let on = on.clone();
            Some(Entry::new(WriteNote { on, note }, title, None))
        };
        self.palette_types(note, Box::new(write), window, cx);
        // Taking the text out removes the note.
        self.palette_types_empty();
    }

    /// Writes the note chosen in the palette.
    pub(crate) fn write_note(
        &mut self,
        write: &WriteNote,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let note = Some(write.note.clone()).filter(|note| !note.is_empty());
        match &write.on {
            NoteOn::Kept { root, id } => change(root, cx, |marks| {
                if let Some((_, mark)) = marks.iter_mut().find(|(of, _)| of == id) {
                    mark.note = note;
                }
            }),
            NoteOn::Lines { view, lines } => {
                self.highlight_as_user(*view, *lines, note, cx)?;
            }
        }
        cx.notify();
        Ok(())
    }

    /// Lists the shown repository's bookmarks to go to one (`GoToHighlight`).
    pub(crate) fn choose_bookmark(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let root = self.tree_repository(cx).ok_or("no repository is shown")?;
        read(&root, cx);
        let marks = of(&root, cx).into_iter();
        let entries: Vec<_> = marks
            .map(|(id, mark)| {
                let root = root.clone();
                let Row { what, detail } = row(&mark);
                let folder = (mark.path.parent())
                    .map(path_text)
                    .filter(|folder| !folder.is_empty());
                let title = match folder {
                    Some(folder) => format!("{folder}/{what}"),
                    None => what,
                };
                Entry::new(ShowBookmark { root, id }, title, Some(detail)).found_by_doc()
            })
            .collect();
        if entries.is_empty() {
            return Err("no lines are highlighted: Highlight Lines marks the selected ones".into());
        }
        let (asked, none) = ("Go to a highlight, by its file or note", "none matches");
        self.palette_show(entries, asked, none, window, cx);
        Ok(())
    }

    /// Goes to bookmark `id` of the repository at `root`: in a view that shows it, else in a
    /// code view.
    pub(crate) fn show_bookmark(
        &mut self,
        id: u64,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mark = of(root, cx).into_iter().find(|(of, _)| *of == id);
        let (_, mark) = mark.ok_or("the highlight was removed")?;
        let shown = self.listed_highlights(cx).into_iter();
        if let Some(shown) = shown.into_iter().find(|h| h.bookmark == Some(id)) {
            return self.show_highlight(shown.id, window, cx);
        }
        let repo = Repo::at(root.to_path_buf());
        let text = (repo.read(mark.rev.as_deref(), &mark.path)).map_err(|e| e.to_string())?;
        let to = Location {
            path: mark.path.clone(),
            line: mark.locate(&text).start.saturating_sub(1),
            column: 0,
        };
        let rev = mark.rev.clone();
        self.show_text(repo, rev, to, Some(text), None, window, cx)
            .map(drop)
    }

    /// The shown repository's bookmarks, to go to, write a note on, or remove.
    pub(crate) fn bookmarks_section(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let root = self.tree_repository(cx)?;
        read(&root, cx);
        let marks = of(&root, cx);
        if marks.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let (muted, active, fg) = (theme.muted_foreground, theme.list_active, theme.foreground);
        let color = style_color(Style::Info, theme);
        let count = marks.len();
        let rows = marks.into_iter().enumerate().map(|(i, (id, mark))| {
            let whole = SharedString::from(summary(&mark));
            let Row { what, detail } = row(&mark);
            let note = mark.note.clone().unwrap_or_default();
            let on = NoteOn::Kept {
                root: root.clone(),
                id,
            };
            let button = |id: (&'static str, usize), icon, tooltip: &'static str| {
                Button::new(id).ghost().xsmall().icon(icon).tooltip(tooltip)
            };
            let write = button(("bookmark-note", i), IconName::Pencil, "Write its note")
                .debug_selector(move || format!("bookmark-note-{i}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.bookmark_note(on.clone(), &note, window, cx)
                }));
            let from = root.clone();
            let gone = button(("bookmark-remove", i), IconName::X, "Remove the highlight")
                .debug_selector(move || format!("bookmark-remove-{i}"))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    remove(&from, &[id], cx)
                }));
            let root = root.clone();
            h_flex()
                .id(("bookmark", i))
                .debug_selector(move || format!("bookmark-{i}"))
                .w_full()
                .gap_2()
                .px_2()
                .py_1()
                .rounded_md()
                .text_sm()
                .hover(|d| d.bg(active))
                .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
                .child(div().w(px(3.)).h_4().flex_none().bg(color))
                .child(div().min_w_0().truncate().child(what))
                .child(
                    div()
                        .min_w(px(40.))
                        .flex_1()
                        .truncate()
                        .text_xs()
                        .text_color(muted)
                        .child(detail),
                )
                .child(write)
                .child(gone)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Err(error) = this.show_bookmark(id, &root, window, cx) {
                        this.tell(error, cx);
                    }
                }))
        });
        let header = h_flex()
            .gap_1()
            .text_sm()
            .font_semibold()
            .text_color(fg)
            .child("Your highlights")
            .child(
                div()
                    .font_normal()
                    .text_xs()
                    .text_color(muted)
                    .child(count.to_string()),
            );
        Some(
            v_flex()
                .flex_none()
                .gap_1()
                .p_3()
                .child(header)
                .child(
                    v_flex()
                        .id("bookmarks")
                        .max_h_64()
                        .overflow_y_scroll()
                        .children(rows),
                )
                .into_any_element(),
        )
    }
}

/// A bookmark as its row shows it.
struct Row {
    /// Its file by name, so that it stays in view, and its lines: `a.rs:3-4`.
    what: String,
    /// Its note's first line, or the code of its own.
    detail: String,
}

fn row(mark: &Bookmark) -> Row {
    let name = name_text(&mark.path);
    let mut what = format!("{name}:{}", mark.lines);
    if let Some(rev) = &mark.rev {
        what.push_str(&format!(" @ {}", crate::short_rev(rev)));
    }
    let note = mark.note.as_deref().unwrap_or_default();
    let detail = match note.lines().find(|line| !line.trim().is_empty()) {
        Some(first) => crate::activity::plain_markdown(first),
        None => mark.text.clone(),
    };
    Row { what, detail }
}

/// Where a bookmark is, with its whole path, and its whole note.
fn summary(mark: &Bookmark) -> String {
    let mut line = format!("{}:{}", path_text(&mark.path), mark.lines);
    if let Some(rev) = &mark.rev {
        line.push_str(&format!(" @ {}", crate::short_rev(rev)));
    }
    if let Some(note) = &mark.note {
        line.push('\n');
        line.push_str(note.trim());
    }
    line
}

impl CodeView {
    /// Shows `marks`, the bookmarks of its repository and revision: those of the shown file are
    /// added, and those gone removed.
    fn show_bookmarks(&mut self, marks: Vec<(u64, Bookmark)>, cx: &mut Context<Self>) {
        if marks.is_empty() && self.highlights.iter().all(|h| h.bookmark.is_none()) {
            return;
        }
        let mut kept: HashMap<u64, &Bookmark> = marks.iter().map(|(id, m)| (*id, m)).collect();
        self.highlights.retain_mut(|h| {
            let Some(id) = h.bookmark else {
                return true;
            };
            let Some(mark) = kept.remove(&id) else {
                return false;
            };
            h.note = mark.note.clone();
            true
        });
        let text = self.editor.read(cx).text().to_string();
        for (id, mark) in &marks {
            if !kept.contains_key(id) || mark.path != self.location.path {
                continue;
            }
            self.highlights.push(Highlight {
                id: ids::next(Counted::Highlight, cx),
                path: mark.path.clone(),
                lines: match self.rev {
                    None => mark.locate(&text),
                    Some(_) => mark.lines,
                },
                columns: None,
                style: Style::Info,
                owner: Owner::User,
                note: mark.note.clone(),
                bookmark: Some(*id),
            });
            // Where it was found is kept too.
            self.bookmarks.due = true;
        }
        self.decorate(cx);
        cx.notify();
    }

    /// Keeps where the shown file's bookmarks are now that its text changed: where the user's
    /// edits took them once they are saved, else where the lines are found in what another
    /// program wrote.
    pub(crate) fn settle_bookmarks(&mut self, cx: &mut Context<Self>) {
        if !self.bookmarks.due || self.rev.is_some() || self.modified(cx) {
            return;
        }
        self.bookmarks.due = false;
        let edited = std::mem::take(&mut self.bookmarks.edited);
        let path = self.location.path.clone();
        let here = |h: &Highlight| h.path == path && h.bookmark.is_some();
        if !self.highlights.iter().any(here) {
            return;
        }
        let root = self.repo().root().to_path_buf();
        let mut kept: HashMap<u64, Bookmark> = of(&root, cx).into_iter().collect();
        let text = self.editor.read(cx).text().to_string();
        let mut moved = Vec::new();
        for h in self.highlights.iter_mut().filter(|h| here(h)) {
            let Some((id, mut mark)) = h.bookmark.and_then(|id| kept.remove_entry(&id)) else {
                continue;
            };
            let was = mark.clone();
            if edited {
                mark.lines = h.lines;
                mark.text = bookmarks::first_line(&text, h.lines.start);
            } else {
                mark.lines = mark.locate(&text);
                h.lines = mark.lines;
            }
            if mark != was {
                moved.push((id, mark));
            }
        }
        self.decorate(cx);
        if moved.is_empty() {
            return;
        }
        change(&root, cx, |marks| {
            for (id, mark) in marks.iter_mut() {
                if let Some((_, now)) = moved.iter().find(|(moved, _)| moved == id) {
                    *mark = now.clone();
                }
            }
        });
    }
}

impl DiffView {
    /// Shows `marks`, the bookmarks of its repository and revision, on the files that changed.
    fn show_bookmarks(&mut self, marks: Vec<(u64, Bookmark)>, cx: &mut Context<Self>) {
        let had: HashMap<u64, u64> = (self.marks.iter())
            .filter_map(|m| Some((m.bookmark?, m.id)))
            .collect();
        if marks.is_empty() && had.is_empty() {
            return;
        }
        let shown = self.path().to_path_buf();
        let files: HashSet<&Path> = self.files.iter().map(|f| f.path.as_path()).collect();
        let marks: Vec<Mark> = (marks.into_iter())
            .filter(|(_, mark)| files.contains(mark.path.as_path()))
            .map(|(id, mark)| Mark {
                id: (had.get(&id).copied()).unwrap_or_else(|| ids::next(Counted::Highlight, cx)),
                lines: match self.rev.is_none() && mark.path == shown {
                    true => self.locate(&mark),
                    false => mark.lines,
                },
                path: mark.path,
                columns: None,
                style: Style::Info,
                owner: Owner::User,
                note: mark.note,
                bookmark: Some(id),
            })
            .collect();
        self.marks.retain(|m| m.bookmark.is_none());
        self.marks.extend(marks);
        self.lay_out();
        cx.notify();
    }

    /// Where `mark`'s lines are in the rows shown, as [`Bookmark::locate`] finds them in a
    /// whole file.
    fn locate(&self, mark: &Bookmark) -> Lines {
        let text: Vec<&str> = (self.diff.rows.iter().enumerate())
            .filter(|(_, row)| !matches!(row, diff::Row::Removed { .. }))
            .map(|(at, _)| &self.diff.text[self.diff.spans[at].clone()])
            .collect();
        mark.locate(&text.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bookmark_is_named_by_its_lines_and_note() {
        let mut mark = Bookmark {
            rev: None,
            path: "src/a.rs".into(),
            lines: Lines { start: 3, end: 3 },
            text: String::new(),
            note: None,
        };
        let said = |mark: &Bookmark| {
            let Row { what, detail } = row(mark);
            (what, detail, summary(mark))
        };
        mark.text = "let x = 1;".into();
        assert_eq!(
            said(&mark),
            ("a.rs:3".into(), "let x = 1;".into(), "src/a.rs:3".into())
        );
        mark.lines.end = 5;
        mark.rev = Some("0a".repeat(20));
        mark.note = Some("\n**why** this\nmore".into());
        assert_eq!(
            said(&mark),
            (
                "a.rs:3-5 @ 0a0a0a0".into(),
                "why this".into(),
                "src/a.rs:3-5 @ 0a0a0a0\n**why** this\nmore".into()
            )
        );
    }
}
