//! Notes in the code view's editor (WORKSP-4): each annotation is drawn below its last line,
//! in blank spacer rows the editor makes room for, so the lines after it move down.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;

use detente_core::command::Lines;
use gpui::component::ActiveTheme;
use gpui::component::input::{EditorState, GutterDecorationCollection, Spacer, SpacerProvider};
use gpui::component::text::TextView;
use gpui::component::{h_flex, v_flex};
use gpui::{
    App, AvailableSpace, ContentMask, Entity, Hsla, Pixels, SharedString, WeakEntity, div,
    prelude::*, px, size,
};

use super::CodeView;

/// How many notes out of view are measured in a frame.
const MEASURED_PER_FRAME: usize = 16;

/// A note of the shown file.
#[derive(Clone)]
pub(super) struct Note {
    pub(super) id: u64,
    pub(super) lines: Lines,
    text: SharedString,
    color: Hsla,
}

impl Note {
    pub(super) fn new(id: u64, lines: Lines, text: &str, color: Hsla) -> Self {
        Note {
            id,
            lines,
            text: text.to_owned().into(),
            color,
        }
    }
}

/// The notes below one line (from 0), and the ids that key their measured height.
struct Group {
    line: usize,
    notes: Vec<Note>,
}

impl Group {
    fn key(&self) -> Vec<u64> {
        self.notes.iter().map(|n| n.id).collect()
    }

    /// A guess at the rows the notes take, until they are drawn and measured: a row for each
    /// line of each, and one for the space around it.
    fn estimate(&self) -> usize {
        self.notes
            .iter()
            .map(|n| n.text.lines().count().max(1) + 1)
            .sum()
    }
}

/// The spacer rows of the editor's notes: the editor asks it where to make room, and the
/// view draws the notes there.
pub(super) struct NoteRows {
    editor: WeakEntity<EditorState>,
    /// The highlights' gutter marks, whose ranges follow edits.
    gutter: GutterDecorationCollection,
    /// The note of each gutter mark, in the same order.
    pub(super) notes: RefCell<Vec<Option<Note>>>,
    /// The rows each group of notes takes at `width`, by its notes' ids.
    measured: RefCell<HashMap<Vec<u64>, usize>>,
    /// The width the notes were measured at.
    width: Cell<Option<Pixels>>,
}

impl NoteRows {
    pub(super) fn new(editor: &Entity<EditorState>, gutter: GutterDecorationCollection) -> Self {
        NoteRows {
            editor: editor.downgrade(),
            gutter,
            notes: RefCell::default(),
            measured: RefCell::default(),
            width: Cell::default(),
        }
    }

    /// The notes grouped by the line (from 0) they are drawn below, the last of their lines
    /// as edited since, in line order.
    fn groups(&self, cx: &App) -> Vec<Group> {
        let notes = self.notes.borrow();
        if notes.iter().all(Option::is_none) {
            return Vec::new();
        }
        let Some(editor) = self.editor.upgrade() else {
            return Vec::new();
        };
        let ranges = self.gutter.get_ranges(cx);
        if ranges.len() != notes.len() {
            return Vec::new();
        }
        let text = editor.read(cx).text();
        let mut groups: Vec<Group> = Vec::new();
        let mut placed: Vec<(usize, Note)> = ranges
            .iter()
            .zip(notes.iter())
            .filter_map(|(range, note)| {
                let last = range.end.saturating_sub(1).max(range.start).min(text.len());
                let line = text.byte_to_line_idx(last, ropey::LineType::LF);
                Some((line, note.clone()?))
            })
            .collect();
        placed.sort_by_key(|(line, note)| (*line, note.lines.start, note.id));
        for (line, note) in placed {
            match groups.last_mut() {
                Some(group) if group.line == line => group.notes.push(note),
                _ => groups.push(Group {
                    line,
                    notes: vec![note],
                }),
            }
        }
        groups
    }

    fn rows(&self, group: &Group) -> usize {
        self.measured
            .borrow()
            .get(&group.key())
            .copied()
            .unwrap_or_else(|| group.estimate())
    }

    /// Each line (from 0) with notes below it, and the rows they take.
    pub(super) fn spaced(&self, cx: &App) -> Vec<(usize, usize)> {
        self.groups(cx)
            .iter()
            .map(|g| (g.line, self.rows(g)))
            .collect()
    }
}

impl SpacerProvider for NoteRows {
    fn spacers(&self, lines: Range<usize>, cx: &App) -> Vec<Spacer> {
        self.groups(cx)
            .iter()
            .filter(|g| lines.contains(&g.line))
            .map(|g| Spacer::below(g.line, self.rows(g)))
            .collect()
    }
}

impl CodeView {
    /// Draws the notes in the rows made for them, over the editor. It runs after the editor
    /// is laid out, so it reads where this frame's rows are; a group drawn taller or shorter
    /// than its rows has them made again.
    pub(super) fn paint_notes(&self, cx: &App) -> impl IntoElement {
        let rows = self.notes.clone();
        let editor = self.editor.clone();
        let theme = cx.theme();
        let (muted, background) = (theme.muted_foreground, theme.secondary);
        let groups = rows.groups(cx);
        let card = move |group: &Group, width| {
            v_flex()
                .id(("note-group", group.line))
                .w(width)
                .py(px(3.))
                .gap_1()
                // Clicks and drags on a note select its text; the wheel still scrolls.
                .block_mouse_except_scroll()
                .children(group.notes.iter().map(|note| {
                    let lines = note.lines;
                    let at = match lines.start == lines.end {
                        true => format!("{}", lines.start),
                        false => format!("{}-{}", lines.start, lines.end),
                    };
                    h_flex()
                        .items_start()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .rounded(px(4.))
                        .bg(background)
                        .border_l_2()
                        .border_color(note.color)
                        .child(div().flex_none().text_sm().text_color(muted).child(at))
                        .child(div().flex_1().min_w_0().child(crate::chrome::web_links(
                            TextView::markdown(("note-text", note.id), note.text.clone()),
                            None,
                        )))
                }))
                .into_any_element()
        };
        gpui::canvas(
            move |bounds, window, cx| {
                let state = editor.read(cx);
                let Some(height) = state.line_height() else {
                    return Vec::new();
                };
                // Every line's text starts at one x, right of the line numbers: the notes are
                // level with it, and clear of the scrollbar.
                let text = state.text();
                let first = state.visible_row_range().map_or(0, |rows| rows.start);
                let first = text.line_to_byte_idx(
                    first.min(text.len_lines(ropey::LineType::LF)),
                    ropey::LineType::LF,
                );
                let left = state
                    .range_to_bounds(&(first..first))
                    .map_or(bounds.left(), |at| at.left())
                    .max(bounds.left());
                let width = (bounds.right() - left - px(12.)).max(px(120.));
                let mut changed = false;
                if rows.width.get() != Some(width) {
                    rows.width.set(Some(width));
                    rows.measured.borrow_mut().clear();
                    changed = true;
                }
                let (placed, unseen): (Vec<_>, Vec<_>) = groups
                    .into_iter()
                    .map(|group| {
                        let n = rows.rows(&group);
                        let room = height * n as f32;
                        // The rows start below the line's own; when it is scrolled out of
                        // view they end where the next line starts.
                        let top = match state.row_bounds(group.line) {
                            Some(row) => Some(row.bottom()),
                            None => state.row_bounds(group.line + 1).map(|r| r.top() - room),
                        };
                        let top =
                            top.filter(|&top| top < bounds.bottom() && top + room > bounds.top());
                        (group, n, top)
                    })
                    .partition(|(_, _, top)| top.is_some());
                let space = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
                let mut drawn = Vec::new();
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    for (group, n, top) in placed {
                        let mut card = card(&group, width);
                        let taken = card.layout_as_root(space, window, cx);
                        let fits = ((taken.height / height).ceil() as usize).max(1);
                        if fits != n {
                            rows.measured.borrow_mut().insert(group.key(), fits);
                            changed = true;
                        }
                        card.prepaint_at(gpui::point(left, top.unwrap_or_default()), window, cx);
                        drawn.push(card);
                    }
                });
                // The notes out of view are measured too, a few each frame, so their rows are
                // right before they are scrolled to.
                let mut unmeasured = unseen
                    .into_iter()
                    .filter(|(group, _, _)| !rows.measured.borrow().contains_key(&group.key()));
                for (group, n, _) in unmeasured.by_ref().take(MEASURED_PER_FRAME) {
                    let taken = card(&group, width).layout_as_root(space, window, cx);
                    let fits = ((taken.height / height).ceil() as usize).max(1);
                    rows.measured.borrow_mut().insert(group.key(), fits);
                    changed |= fits != n;
                }
                changed |= unmeasured.next().is_some();
                if changed {
                    let editor = editor.clone();
                    cx.defer(move |cx| editor.update(cx, |state, cx| state.refresh_spacers(cx)));
                }
                drawn
            },
            move |bounds, mut drawn, window, cx| {
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    for card in &mut drawn {
                        card.paint(window, cx);
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}
