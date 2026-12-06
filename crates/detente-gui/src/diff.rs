//! The diff view (WORKSP-8): one file between two revisions, or a revision and the work tree,
//! as a unified diff in a read-only editor with syntax highlighting, removed and added lines
//! filled and marked in the gutter and on the scrollbar.

use std::path::{Path, PathBuf};

use detente_core::diff::{Change, Diff, Row};
use detente_core::git::Repo;
use gpui::component::input::{
    Editor, EditorState, GutterDecoration, GutterDecorationCollection, OverviewRulerDecoration,
    OverviewRulerDecorationCollection, OverviewRulerLane, Position, RangeDecoration,
    RangeDecorationCollection, RangeDecorationStyle,
};
use gpui::component::{ActiveTheme, h_flex, v_flex};
use gpui::{App, Context, Entity, Window, div, prelude::*};

pub struct DiffView {
    repo: Repo,
    pub path: PathBuf,
    /// The revision compared with `rev`.
    pub base: String,
    /// The revision shown, or the work tree when `None`.
    pub rev: Option<String>,
    pub diff: Diff,
    pub editor: Entity<EditorState>,
    fills: RangeDecorationCollection,
    gutter: GutterDecorationCollection,
    ruler: OverviewRulerDecorationCollection,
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

impl DiffView {
    /// A view of `diff`, the diff of `path` from `base` to `rev` in `repo`, at its first change.
    pub fn new(
        repo: Repo,
        path: PathBuf,
        base: String,
        rev: Option<String>,
        diff: Diff,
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
        let language = crate::language_for(&path).unwrap_or("text");
        editor.update(cx, |state, cx| state.set_highlighter(language, cx));
        let mut view = DiffView {
            repo,
            path,
            base,
            rev,
            diff: Diff::default(),
            editor,
            fills,
            gutter,
            ruler,
        };
        view.set_diff(diff, window, cx);
        view
    }

    /// Reads both versions again and shows their diff.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let diff = compute(&self.repo, &self.path, &self.base, self.rev.as_deref())?;
        self.set_diff(diff, window, cx);
        Ok(())
    }

    fn set_diff(&mut self, diff: Diff, window: &mut Window, cx: &mut Context<Self>) {
        let first = diff.changes().first().map_or(0, |(_, rows, _)| rows.start);
        self.editor.update(cx, |state, cx| {
            state.set_value(diff.text.clone(), window, cx);
            state.set_cursor_position(Position::new(first as u32, 0), window, cx);
        });
        self.diff = diff;
        self.decorate(cx);
        cx.notify();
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
        let ruler = changes
            .iter()
            .map(|(bytes, color)| {
                OverviewRulerDecoration::new(bytes.clone())
                    .with_lane(OverviewRulerLane::Left)
                    .with_color(*color)
            })
            .collect();
        self.fills.set(fills, cx);
        self.gutter.set(gutter, cx);
        self.ruler.set(ruler, cx);
    }

    /// The byte ranges filled in the editor, in drawing order.
    pub fn decorated(&self, cx: &App) -> Vec<std::ops::Range<usize>> {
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
            self.base,
            self.rev.as_deref().unwrap_or("work tree")
        )
    }

    /// The window title for the view.
    pub fn title(&self) -> String {
        format!("detente: {} {}", self.path.display(), self.revs())
    }

    /// The old and new line numbers of the cursor's row, where it has them.
    pub fn cursor_row(&self, cx: &App) -> Option<Row> {
        let at = self.editor.read(cx).cursor_position();
        self.diff.rows.get(at.line as usize).copied()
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
        v_flex()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .child(
                h_flex()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(border)
                    .text_color(muted)
                    .child(self.title())
                    .child(div().text_color(red).child(format!("-{removed}")))
                    .child(div().text_color(green).child(format!("+{added}"))),
            )
            .child(
                div().flex_1().min_h_0().child(
                    Editor::new(&self.editor)
                        .h(gpui::relative(1.0))
                        .readonly(true),
                ),
            )
            .child(
                div()
                    .px_2()
                    .py_1()
                    .border_t_1()
                    .border_color(border)
                    .child(at),
            )
    }
}
