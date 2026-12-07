//! The diff view (WORKSP-8): the files changed between two revisions, or a revision and the
//! work tree, listed beside a unified diff of the selected one in a read-only editor with
//! syntax highlighting, removed and added lines filled and marked in the gutter and on the
//! scrollbar.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use detente_core::diff::{Change, Changed, Diff, Row, Status};
use detente_core::git::Repo;
use detente_core::github::{self, Client, PullRequest, PullState, ReviewThread, Side, Viewed};
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::checkbox::Checkbox;
use gpui::component::input::{
    Editor, EditorState, GutterDecoration, GutterDecorationCollection, OverviewRulerDecoration,
    OverviewRulerDecorationCollection, OverviewRulerLane, Position, RangeDecoration,
    RangeDecorationCollection, RangeDecorationStyle,
};
use gpui::component::text::TextView;
use gpui::component::{ActiveTheme, h_flex, v_flex};
use gpui::{
    AnyElement, App, Context, Entity, Global, ScrollStrategy, UniformListScrollHandle, Window, div,
    prelude::*, px, uniform_list,
};

use crate::{NextChange, NextFile, PreviousChange, PreviousFile, ToggleViewed};

/// Makes the client changes to pull requests are sent to GitHub with (REVIEW-3); tests set
/// their own.
#[derive(Clone)]
pub struct GitHub(pub Arc<dyn Fn() -> Result<Client, String> + Send + Sync>);

impl Global for GitHub {}

impl Default for GitHub {
    fn default() -> Self {
        GitHub(Arc::new(|| Ok(Client::new(github::http(github::token()?)))))
    }
}

pub struct DiffView {
    repo: Repo,
    /// The file or directory the diff is limited to; the whole repository when `None`.
    pub scope: Option<PathBuf>,
    /// The revision compared with `rev`.
    pub base: String,
    /// The revision shown, or the work tree when `None`.
    pub rev: Option<String>,
    /// The files changed, by path.
    pub files: Vec<Changed>,
    /// The index in `files` of the file shown.
    pub selected: usize,
    /// The shown file's diff; empty when it could not be read.
    pub diff: Diff,
    /// Why the shown file's diff could not be read.
    pub error: Option<String>,
    pub editor: Entity<EditorState>,
    fills: RangeDecorationCollection,
    gutter: GutterDecorationCollection,
    ruler: OverviewRulerDecorationCollection,
    list: UniformListScrollHandle,
    /// The pull request the diff is of (REVIEW-1), from its merge base to its head.
    pub pull: Option<PullRequest>,
    /// Whether the pull request's description is shown.
    pub description: bool,
    /// Why the last change sent to GitHub failed.
    pub sync_error: Option<String>,
}

/// The diff of `path` from `base` to `rev` (the work tree when `None`). A file missing on one
/// side diffs as empty there.
pub fn compute(repo: &Repo, path: &Path, base: &str, rev: Option<&str>) -> Result<Diff, String> {
    match (repo.read(Some(base), path), repo.read(rev, path)) {
        (Err(_), Err(error)) => Err(format!("{}: {error}", path.display())),
        (old, new) => Ok(Diff::lines(
            &old.unwrap_or_default(),
            &new.unwrap_or_default(),
        )),
    }
}

/// The files changed from `base` to `rev` within `scope`, refusing when there are none.
pub fn changed(
    repo: &Repo,
    base: &str,
    rev: Option<&str>,
    scope: Option<&Path>,
) -> Result<Vec<Changed>, String> {
    let files = repo.changed(base, rev, scope).map_err(|e| e.to_string())?;
    if files.is_empty() {
        let within = scope
            .map(|s| format!(" in {}", s.display()))
            .unwrap_or_default();
        return Err(format!(
            "nothing changed from {base} to {}{within}",
            rev.unwrap_or("the work tree")
        ));
    }
    Ok(files)
}

impl DiffView {
    /// A view of `files`, changed from `base` to `rev` within `scope` in `repo`, showing the
    /// first file at its first change.
    pub fn new(
        repo: Repo,
        scope: Option<PathBuf>,
        base: String,
        rev: Option<String>,
        files: Vec<Changed>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx.new(|cx| EditorState::new(window, cx));
        cx.observe(&editor, |_, _, cx| cx.notify()).detach();
        let (fills, gutter, ruler) = editor.update(cx, |state, cx| {
            (
                state.create_range_decorations_collection(Vec::new(), cx),
                state.create_gutter_decorations_collection(Vec::new(), cx),
                state.create_overview_ruler_decorations_collection(Vec::new(), cx),
            )
        });
        let mut view = DiffView {
            repo,
            scope,
            base,
            rev,
            files,
            selected: 0,
            diff: Diff::default(),
            error: None,
            editor,
            fills,
            gutter,
            ruler,
            list: UniformListScrollHandle::new(),
            pull: None,
            description: false,
            sync_error: None,
        };
        view.select(0, window, cx);
        view
    }

    /// Shows the view as pull request `pull`, with its description open when it has one.
    pub fn set_pull(&mut self, pull: PullRequest, window: &mut Window, cx: &mut Context<Self>) {
        self.description = !pull.body.trim().is_empty();
        self.pull = Some(pull);
        self.decorate(cx);
        window.set_window_title(&self.title());
        cx.notify();
    }

    /// The pull request's review threads on the shown file (REVIEW-4), as indexes into its
    /// `threads` with the diff rows each is on: in row order, then outdated ones (no rows) by
    /// their original line.
    pub fn threads(&self) -> Vec<(usize, Option<Range<usize>>)> {
        let Some(pull) = &self.pull else {
            return Vec::new();
        };
        let path = self.path();
        let mut threads: Vec<_> = pull
            .threads
            .iter()
            .enumerate()
            .filter(|(_, t)| Path::new(&t.path) == path)
            .map(|(i, t)| (i, self.thread_rows(t)))
            .collect();
        threads.sort_by_key(|(i, rows)| {
            let original = pull.threads[*i].original_line;
            (rows.is_none(), rows.as_ref().map(|r| r.start), original)
        });
        threads
    }

    /// The rows of the shown diff thread `thread` is on, unless it is outdated.
    fn thread_rows(&self, thread: &ReviewThread) -> Option<Range<usize>> {
        let row_of = |line: u64| {
            let line = line as usize;
            self.diff
                .rows
                .iter()
                .position(|row| match (thread.side, row) {
                    (Side::Right, Row::Same { new, .. } | Row::Added { new }) => *new == line,
                    (Side::Left, Row::Same { old, .. } | Row::Removed { old }) => *old == line,
                    _ => false,
                })
        };
        let end = row_of(thread.line?)?;
        let start = thread.start_line.and_then(row_of).unwrap_or(end).min(end);
        Some(start..end + 1)
    }

    /// Moves the cursor to the first line of thread `index` of the pull request, when it is on
    /// the shown file and not outdated.
    pub fn show_thread(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self
            .threads()
            .into_iter()
            .find(|(i, _)| *i == index)
            .and_then(|(_, rows)| rows);
        if let Some(rows) = rows {
            self.move_to(rows.start, window, cx);
        }
    }

    /// The byte range of diff row `row` in the editor's text.
    fn row_bytes(&self, row: usize) -> Range<usize> {
        let text = self.diff.text.as_str();
        let start: usize = text.split_inclusive('\n').take(row).map(str::len).sum();
        let len = text[start..].find('\n').unwrap_or(text.len() - start);
        start..start + len
    }

    /// The path of the file shown.
    pub fn path(&self) -> &Path {
        self.files
            .get(self.selected)
            .map_or(Path::new(""), |f| f.path.as_path())
    }

    /// Lists the changed files again, keeping the shown one when it is still changed.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let files = changed(
            &self.repo,
            &self.base,
            self.rev.as_deref(),
            self.scope.as_deref(),
        )?;
        let shown = self.path().to_path_buf();
        let selected = files.iter().position(|f| f.path == shown).unwrap_or(0);
        self.files = files;
        self.select(selected, window, cx);
        Ok(())
    }

    /// Shows file `index` at its first change.
    pub fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.files.get(index) else {
            return;
        };
        self.selected = index;
        let path = file.path.clone();
        let (diff, error) = match compute(&self.repo, &path, &self.base, self.rev.as_deref()) {
            Ok(diff) => (diff, None),
            Err(error) => (Diff::default(), Some(error)),
        };
        let first = diff.hunks().first().copied().unwrap_or(0);
        let language = crate::language_for(&path).unwrap_or("text");
        self.editor.update(cx, |state, cx| {
            state.set_highlighter(language, cx);
            state.set_value(diff.text.clone(), window, cx);
            state.set_cursor_position(Position::new(first as u32, 0), window, cx);
        });
        self.diff = diff;
        self.error = error;
        self.decorate(cx);
        self.list.scroll_to_item(index, ScrollStrategy::Nearest);
        window.set_window_title(&self.title());
        cx.notify();
    }

    /// Shows the changed file `path` at line `line` of its new version (its first change when
    /// `None`, or when the line is not in the new version).
    pub fn show_file(
        &mut self,
        path: &Path,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let index = self
            .files
            .iter()
            .position(|f| f.path == path)
            .ok_or(format!("{} did not change", path.display()))?;
        self.select(index, window, cx);
        let row = line.and_then(|line| {
            self.diff.rows.iter().position(|row| match row {
                Row::Same { new, .. } | Row::Added { new } => *new == line,
                Row::Removed { .. } => false,
            })
        });
        if let Some(row) = row {
            self.move_to(row, window, cx);
        }
        Ok(())
    }

    fn cursor_line(&self, cx: &App) -> usize {
        self.editor.read(cx).cursor_position().line as usize
    }

    fn move_to(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |state, cx| {
            state.set_cursor_position(Position::new(row as u32, 0), window, cx)
        });
        cx.notify();
    }

    /// Goes to the next hunk, or the next file's first.
    pub fn next_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.cursor_line(cx);
        match self.diff.hunks().into_iter().find(|&h| h > at) {
            Some(row) => self.move_to(row, window, cx),
            None if self.selected + 1 < self.files.len() => {
                self.select(self.selected + 1, window, cx)
            }
            None => {}
        }
    }

    /// Goes to the previous hunk, or the previous file's last.
    pub fn previous_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.cursor_line(cx);
        match self.diff.hunks().into_iter().rfind(|&h| h < at) {
            Some(row) => self.move_to(row, window, cx),
            None if self.selected > 0 => {
                self.select(self.selected - 1, window, cx);
                if let Some(last) = self.diff.hunks().last().copied() {
                    self.move_to(last, window, cx);
                }
            }
            None => {}
        }
    }

    /// Shows the file `by` files after the shown one, if there is one.
    pub fn step_file(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.selected as isize + by;
        if to >= 0 && (to as usize) < self.files.len() {
            self.select(to as usize, window, cx);
        }
    }

    fn decorate(&self, cx: &mut Context<Self>) {
        let theme = cx.theme();
        let changes: Vec<_> = self
            .diff
            .changes()
            .into_iter()
            .map(|(change, _, bytes)| {
                let color = match change {
                    Change::Removed => theme.red,
                    Change::Added => theme.success,
                };
                (bytes, color)
            })
            .collect();
        let fills = changes
            .iter()
            .map(|(bytes, color)| {
                RangeDecoration::new(bytes.clone())
                    .with_style(RangeDecorationStyle::Fill)
                    .with_color(color.opacity(0.2))
            })
            .collect();
        let gutter = changes
            .iter()
            .map(|(bytes, color)| GutterDecoration::new(bytes.clone()).with_color(*color))
            .collect();
        let threads = self.threads().into_iter().filter_map(|(_, rows)| {
            let rows = rows?;
            let bytes = self.row_bytes(rows.start).start..self.row_bytes(rows.end - 1).end;
            Some(
                OverviewRulerDecoration::new(bytes)
                    .with_lane(OverviewRulerLane::Right)
                    .with_color(theme.info),
            )
        });
        let ruler = changes
            .iter()
            .map(|(bytes, color)| {
                OverviewRulerDecoration::new(bytes.clone())
                    .with_lane(OverviewRulerLane::Left)
                    .with_color(*color)
            })
            .chain(threads)
            .collect();
        self.fills.set(fills, cx);
        self.gutter.set(gutter, cx);
        self.ruler.set(ruler, cx);
    }

    /// The byte ranges filled in the editor, in drawing order.
    pub fn decorated(&self, cx: &App) -> Vec<Range<usize>> {
        self.fills.get_ranges(cx)
    }

    /// The repository shown.
    pub fn repo(&self) -> &Repo {
        &self.repo
    }

    /// `base..rev`, with the work tree named.
    pub fn revs(&self) -> String {
        format!(
            "{}..{}",
            crate::short_rev(&self.base),
            self.rev
                .as_deref()
                .map_or("work tree".into(), crate::short_rev)
        )
    }

    /// The window title for the view.
    pub fn title(&self) -> String {
        match &self.pull {
            Some(pull) => format!("detente: #{} {}", pull.number, pull.title),
            None => format!("detente: {} {}", self.path().display(), self.revs()),
        }
    }

    /// Whether the user marked file `path` viewed on GitHub, for a pull request.
    pub fn viewed(&self, path: &Path) -> Option<Viewed> {
        let pull = self.pull.as_ref()?;
        let path = path.to_str()?;
        pull.files.iter().find(|f| f.path == path).map(|f| f.viewed)
    }

    /// Marks file `path` of the pull request viewed, or not, here and then on GitHub. When
    /// GitHub refuses, the file goes back to how it was and the error is shown.
    pub fn set_viewed(
        &mut self,
        path: &Path,
        viewed: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let shown = path.display().to_string();
        let pull = self.pull.as_mut().ok_or("not a pull request")?;
        let file = pull
            .files
            .iter_mut()
            .find(|f| f.path == shown)
            .ok_or(format!("{shown} is not a file of the pull request"))?;
        let was = file.viewed;
        let now = if viewed {
            Viewed::Viewed
        } else {
            Viewed::Unviewed
        };
        if was == now {
            return Ok(());
        }
        file.viewed = now;
        self.sync_error = None;
        cx.notify();
        let (id, connect) = (pull.id.clone(), cx.default_global::<GitHub>().clone());
        let path = shown.clone();
        let sent = cx.background_spawn(async move { connect.0()?.set_viewed(&id, &path, viewed) });
        cx.spawn(async move |this, cx| {
            let Err(error) = sent.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let file = this
                    .pull
                    .as_mut()
                    .and_then(|p| p.files.iter_mut().find(|f| f.path == shown));
                if let Some(file) = file.filter(|f| f.viewed == now) {
                    file.viewed = was;
                }
                this.sync_error = Some(format!("{shown}: {error}"));
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Marks the shown file viewed, or unviewed when it is.
    pub fn toggle_viewed(&mut self, cx: &mut Context<Self>) {
        let path = self.path().to_path_buf();
        let viewed = self.viewed(&path) == Some(Viewed::Viewed);
        if let Err(error) = self.set_viewed(&path, !viewed, cx) {
            self.sync_error = Some(error);
            cx.notify();
        }
    }

    /// The pull request's title, state, branches, and description.
    fn pull_header(&self, pull: &PullRequest, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let (state, color) = match (pull.state, pull.draft) {
            (PullState::Open, true) => ("draft", muted),
            (PullState::Open, false) => ("open", theme.success),
            (PullState::Merged, _) => ("merged", theme.info),
            (PullState::Closed, _) => ("closed", theme.red),
        };
        let author = pull.author.as_deref().unwrap_or("ghost");
        let summary = format!(
            "{author} wants {} into {}: {} files, +{} -{}",
            pull.head_ref,
            pull.base_ref,
            pull.files.len(),
            pull.additions,
            pull.deletions
        );
        let has_body = !pull.body.trim().is_empty();
        let toggle = has_body.then(|| {
            Button::new("description")
                .ghost()
                .label(if self.description {
                    "Hide description"
                } else {
                    "Description"
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.description = !this.description;
                    cx.notify();
                }))
        });
        let body = (has_body && self.description).then(|| {
            div()
                .id("pull-body")
                .max_h(px(280.))
                .overflow_y_scroll()
                .px_3()
                .pb_2()
                .child(TextView::markdown(
                    ("pull-description", pull.number as usize),
                    pull.body.clone(),
                ))
        });
        v_flex()
            .border_b_1()
            .border_color(border)
            .child(
                h_flex()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .child(div().text_color(color).child(state))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(format!("#{} {}", pull.number, pull.title)),
                    )
                    .children(toggle),
            )
            .child(
                div()
                    .px_3()
                    .pb_2()
                    .text_sm()
                    .text_color(muted)
                    .child(summary),
            )
            .children(self.sync_error.clone().map(|error| {
                div()
                    .px_3()
                    .pb_2()
                    .text_sm()
                    .text_color(theme.red)
                    .child(error)
            }))
            .children(body)
            .into_any_element()
    }

    /// The old and new line numbers of the cursor's row, where it has them.
    pub fn cursor_row(&self, cx: &App) -> Option<Row> {
        self.diff.rows.get(self.cursor_line(cx)).copied()
    }

    fn file_row(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let file = &self.files[i];
        let (mark, color) = match file.status {
            Status::Added => ("A", theme.success),
            Status::Modified => ("M", theme.muted_foreground),
            Status::Deleted => ("D", theme.red),
        };
        let state = self.viewed(&file.path);
        let changed = (state == Some(Viewed::Dismissed)).then_some("changed");
        let path = file.path.clone();
        let check = state.map(|state| {
            Checkbox::new(("viewed", i))
                .checked(state == Viewed::Viewed)
                .tooltip("Viewed")
                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    if let Err(error) = this.set_viewed(&path, *checked, cx) {
                        this.sync_error = Some(error);
                        cx.notify();
                    }
                }))
        });
        let muted = theme.muted_foreground;
        h_flex()
            .id(("file", i))
            .w_full()
            .gap_2()
            .px_2()
            .when(i == self.selected, |d| d.bg(theme.list_active))
            .child(div().flex_none().text_color(color).child(mark))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(file.path.display().to_string()),
            )
            .children(changed.map(|c| div().flex_none().text_xs().text_color(muted).child(c)))
            .children(check.map(|c| div().flex_none().child(c)))
            .on_click(cx.listener(move |this, _, window, cx| this.select(i, window, cx)))
            .into_any_element()
    }

    /// The shown file's review threads, beside the diff; `None` when it has none.
    fn threads_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pull = self.pull.as_ref()?;
        let threads = self.threads();
        if threads.is_empty() {
            return None;
        }
        let at = self.cursor_line(cx);
        let theme = cx.theme();
        let (muted, border, active, info) = (
            theme.muted_foreground,
            theme.border,
            theme.list_active,
            theme.info,
        );
        let cards = threads.into_iter().map(|(i, rows)| {
            let thread = &pull.threads[i];
            let line = |l: Option<u64>| l.map_or("?".into(), |l| l.to_string());
            let side = match thread.side {
                Side::Left => "old ",
                Side::Right => "",
            };
            let lines = match (thread.start_line, thread.line) {
                (Some(start), Some(end)) if start != end => format!("{side}lines {start}-{end}"),
                (_, Some(end)) => format!("{side}line {end}"),
                (_, None) => format!("was {side}line {}", line(thread.original_line)),
            };
            let tags = [
                thread.outdated.then_some("outdated"),
                thread.resolved.then_some("resolved"),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", ");
            let here = rows.as_ref().is_some_and(|r| r.contains(&at));
            let comments = thread.comments.iter().enumerate().map(|(j, comment)| {
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(comment.author.clone().unwrap_or("ghost".into())),
                    )
                    .child(TextView::markdown(
                        ("thread-comment", i * 1000 + j),
                        comment.body.clone(),
                    ))
            });
            v_flex()
                .id(("thread", i))
                .gap_2()
                .p_2()
                .border_1()
                .rounded_md()
                .border_color(if here { info } else { border })
                .when(here, |d| d.bg(active))
                .when(rows.is_none() || thread.resolved, |d| d.opacity(0.7))
                .child(
                    h_flex()
                        .gap_2()
                        .text_xs()
                        .text_color(muted)
                        .child(lines)
                        .child(tags),
                )
                .children(comments)
                .when(rows.is_some(), |d| {
                    d.cursor_pointer().on_click(
                        cx.listener(move |this, _, window, cx| this.show_thread(i, window, cx)),
                    )
                })
        });
        Some(
            v_flex()
                .id("threads")
                .w(px(360.))
                .h_full()
                .flex_none()
                .gap_2()
                .p_2()
                .overflow_y_scroll()
                .border_l_1()
                .border_color(border)
                .children(cards)
                .into_any_element(),
        )
    }
}

impl Render for DiffView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (bg, fg, border, muted, red, green) = (
            theme.background,
            theme.foreground,
            theme.border,
            theme.muted_foreground,
            theme.red,
            theme.success,
        );
        let (removed, added) = self.diff.counts();
        let at = match self.cursor_row(cx) {
            Some(Row::Same { old, new }) => format!("{old} -> {new}"),
            Some(Row::Removed { old }) => format!("{old} removed"),
            Some(Row::Added { new }) => format!("{new} added"),
            None => String::new(),
        };
        let count = self.files.len();
        let place = if count > 1 {
            format!("file {} of {count}", self.selected + 1)
        } else {
            String::new()
        };
        // The editor stays drawn when the file could not be read, so it keeps the focus.
        let error = self
            .error
            .clone()
            .map(|error| div().px_2().py_1().text_color(muted).child(error));
        let body = div().flex_1().min_h_0().child(
            Editor::new(&self.editor)
                .h(gpui::relative(1.0))
                .readonly(true),
        );
        let diff = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                h_flex()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(border)
                    .text_color(muted)
                    .child(format!("{} {}", self.path().display(), self.revs()))
                    .child(div().text_color(red).child(format!("-{removed}")))
                    .child(div().text_color(green).child(format!("+{added}"))),
            )
            .children(error)
            .child(body)
            .child(
                h_flex()
                    .justify_between()
                    .px_2()
                    .py_1()
                    .border_t_1()
                    .border_color(border)
                    .child(at)
                    .child(div().text_color(muted).child(place)),
            );
        let header = self.pull.clone().map(|pull| self.pull_header(&pull, cx));
        let threads = self.threads_panel(cx);
        let files = (count > 1 || self.pull.is_some()).then(|| {
            uniform_list(
                "files",
                count,
                cx.processor(|this, range: Range<usize>, _window, cx| {
                    range.map(|i| this.file_row(i, cx)).collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.list)
            .w(px(260.))
            .h_full()
            .flex_none()
            .py_1()
            .border_r_1()
            .border_color(border)
        });
        v_flex()
            .key_context(crate::DIFF_CONTEXT)
            .size_full()
            .bg(bg)
            .text_color(fg)
            .children(header)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .children(files)
                    .child(diff)
                    .children(threads),
            )
            .on_action(cx.listener(|this, _: &NextChange, window, cx| this.next_change(window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousChange, window, cx| {
                    this.previous_change(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &NextFile, window, cx| this.step_file(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousFile, window, cx| this.step_file(-1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleViewed, _, cx| this.toggle_viewed(cx)))
    }
}
