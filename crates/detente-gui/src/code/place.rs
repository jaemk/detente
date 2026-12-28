//! Where a place gone to is shown in the view, and going back to it as it was left (NAVIGA-3).
//! Keeping what is read in place when the lines wrap anew (WORKSP-3), and the places in a file
//! on their lines as it changes.
//!
//! The editor keeps how far it is scrolled in pixels. In a view made narrower the lines above
//! take more rows, so what was read goes down out of view: when it is split, or a panel opens
//! beside it. The editor follows its cursor itself, but only one in view, with the keys.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use detente_core::files;
use detente_core::line_shift::LineShift;
use detente_core::navigate::Location;
use gpui::base::input::RopeExt;
use gpui::component::input::{EditorState, Position, Rope};
use gpui::prelude::*;
use gpui::{EventEmitter, Pixels, Window, point, px};
use ropey::LineType;

use super::{CodeView, results};

/// How far down the view a line is put that was not in it.
const DOWN: f64 = 1. / 3.;

/// The most of the view the picker covers, from its top.
pub(super) const PICKER: f32 = 0.6;

/// What the view showed: a row, how far under the top of the view it was, and how far the text
/// was scrolled sideways.
#[derive(Debug, Clone, Copy)]
pub(super) struct Seen {
    row: Position,
    under: f64,
    left: Pixels,
}

/// A place in the history, with what the view showed when it was left.
#[derive(Debug, Clone)]
pub struct Visited {
    pub at: Location,
    /// None when the editor was not drawn there.
    seen: Option<Seen>,
}

impl PartialEq<Location> for Visited {
    fn eq(&self, other: &Location) -> bool {
        self.at == *other
    }
}

impl Visited {
    pub(super) fn landing(&self) -> Landing {
        self.seen
            .map_or(Landing::Through(self.at.line), Landing::AsLeft)
    }
}

/// Asks the window to go to `to` in the tab that keeps its file's unsaved edits
/// ([`CodeView::kept_beside`]).
pub(crate) struct GoBeside {
    pub(crate) to: Location,
    /// The last line to show with it, or none to show the file where it was left.
    pub(crate) through: Option<usize>,
}

impl EventEmitter<GoBeside> for CodeView {}

/// How the view shows a place it goes to.
#[derive(Clone, Copy)]
pub(super) enum Landing {
    /// It stays when the lines from the place to this one are in view, else the place goes a
    /// third down it.
    Through(usize),
    AsLeft(Seen),
}

impl Landing {
    /// Line `line` goes to the top of the view.
    pub(super) fn at_top(line: usize) -> Self {
        Self::AsLeft(Seen {
            row: Position::new(line as u32, 0),
            under: 0.,
            left: px(0.),
        })
    }
}

/// Where the editor is to scroll to once it is drawn: only then are its rows known.
#[derive(Clone, Copy)]
struct Goal {
    /// The cursor's line. The editor follows a cursor moved on since.
    line: u32,
    /// What to show, else the cursor's line a third down the view.
    seen: Option<Seen>,
    /// How often it may still scroll, as the rows can change with it.
    tries: u8,
}

/// The rows of the editor as it was last drawn.
struct Rows<'a> {
    state: &'a EditorState,
    height: f64,
    view: f64,
    /// How much of the view the picker covers.
    covered: f64,
    /// How far the text is scrolled, at most 0.
    scrolled: f64,
}

impl Rows<'_> {
    fn of(state: &EditorState, picking: bool) -> Option<Rows<'_>> {
        let height = state.line_height().filter(|height| *height > px(0.))?;
        Some(Rows {
            state,
            height: f64::from(f32::from(height)),
            view: f64::from(f32::from(state.input_bounds().size.height)),
            covered: if picking { f64::from(PICKER) } else { 0. },
            scrolled: state.scroll_y_f64(),
        })
    }

    /// How far under the top of the text the row of byte `offset` is.
    fn top(&self, offset: usize) -> f64 {
        self.state
            .display_map()
            .offset_to_display_row(offset, false) as f64
            * self.height
    }

    /// How far under the top of the view the last row wholly in it can be.
    fn lowest(&self) -> f64 {
        (self.view - self.height).max(0.)
    }

    /// The byte whose row is kept in place, and how far under the top of the view it is: the
    /// cursor, or the first row when the cursor is not in view.
    fn kept(&self) -> (usize, f64) {
        let cursor = self.state.cursor();
        let under = self.top(cursor) + self.scrolled;
        if (0. ..=self.lowest()).contains(&under) {
            return (cursor, under);
        }
        let first = (-self.scrolled / self.height).floor().max(0.);
        let map = self.state.display_map();
        (
            map.display_row_column_to_offset(first as usize, 0),
            first * self.height + self.scrolled,
        )
    }

    /// Whether lines `first` to `last` are in view, under the picker.
    fn show(&self, first: usize, last: usize) -> bool {
        let under = |line: usize| {
            let start = Position::new(line as u32, 0);
            self.top(self.state.text().position_to_offset(&start)) + self.scrolled
        };
        self.covered * self.view <= under(first) && under(last) <= self.lowest()
    }

    /// How far to scroll for `goal`.
    fn scroll_for(&self, goal: &Goal) -> f64 {
        let (offset, under) = match goal.seen {
            Some(seen) => (self.state.text().position_to_offset(&seen.row), seen.under),
            None => {
                let share = self.covered + (1. - self.covered) * DOWN;
                let rows = (share * self.view / self.height).floor();
                (self.state.cursor(), rows * self.height)
            }
        };
        (under.min(self.lowest()) - self.top(offset)).min(0.)
    }

    /// Whether the cursor is in view sideways.
    fn shows_column(&self) -> bool {
        let (at, view) = (self.state.cursor(), self.state.input_bounds());
        let left = view.left() + self.state.line_number_width();
        self.state
            .range_to_bounds(&(at..at))
            .is_none_or(|cursor| left <= cursor.left() && cursor.left() < view.right())
    }
}

/// What was in view when the editor was last drawn.
#[derive(Clone, Copy)]
struct Place {
    /// What the rows of the lines depend on: the widths of the editor and of its line numbers,
    /// the height of a row, and whether lines wrap.
    rows: (Pixels, Pixels, Pixels, bool),
    /// How high the view is.
    view: f64,
    /// The cursor and the text's length: with another, something else is in view on purpose.
    at: (usize, usize),
    /// The byte kept in place, and how far under the top of the view its row is.
    kept: usize,
    under: f64,
}

/// The place kept, from one frame to the next, and the one gone to.
#[derive(Clone, Default)]
pub(super) struct Kept {
    place: Rc<Cell<Option<Place>>>,
    goal: Rc<Cell<Option<Goal>>>,
}

impl CodeView {
    /// Has the places kept in the shown file follow its lines through the edits made since this
    /// was last called: those of the history, of vim mode, and of the results last listed. It is
    /// called at each change of the text, and before a place is kept or gone to by what may have
    /// changed it first. Returns the text before those edits.
    pub(crate) fn follow_lines(&mut self, cx: &mut Context<Self>) -> Option<Rope> {
        let text = self.editor.read(cx).text().clone();
        let path = self.shown.borrow().clone();
        let before = self.vim.history.placed.replace(text.clone());
        if self.rev.is_none() && !self.scratch {
            results::follow_lines(self.repo.root(), &path, before.as_ref(), &text, cx);
        }
        let mut visited = self.back.iter().chain(&self.forward);
        let kept = visited.any(|place| place.at.path == path) || self.vim.keeps_places(&path);
        let shift = (before.as_ref().filter(|_| kept)).and_then(|b| line_shift(b, &text));
        let Some(shift) = shift else {
            return before;
        };
        for place in self.back.iter_mut().chain(&mut self.forward) {
            if place.at.path == path {
                place.at.line = shift.nearest(place.at.line);
                if let Some(seen) = &mut place.seen {
                    seen.row.line = shift.nearest(seen.row.line as usize) as u32;
                }
            }
        }
        self.vim_shift(&path, &shift);
        before
    }

    /// Has the places kept in the files at or in `from`, moved to `to`, go with them. Not those in
    /// the history of a file deleted before, whose text is only here.
    pub(super) fn follow_paths(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        for place in self.back.iter_mut().chain(&mut self.forward) {
            if !self.unsaved.contains_key(&place.at.path)
                && let Some(path) = files::moved(&place.at.path, from, to)
            {
                place.at.path = path;
            }
        }
        for highlight in &mut self.highlights {
            if let Some(path) = files::moved(&highlight.path, from, to) {
                highlight.path = path;
            }
        }
        self.vim_moved(from, to);
        self.follow_lines(cx);
    }

    /// The place the view is at, to come back to.
    pub(crate) fn visited(&mut self, cx: &mut Context<Self>) -> Visited {
        self.follow_lines(cx);
        let state = self.editor.read(cx);
        let seen = match self.kept.goal.get() {
            // Not drawn since it went there.
            Some(goal) => goal.seen,
            None => Rows::of(state, self.picking()).map(|rows| {
                let (offset, under) = rows.kept();
                Seen {
                    row: state.text().offset_to_position(offset),
                    under,
                    left: state.scroll_offset().x,
                }
            }),
        };
        Visited {
            at: self.here(cx),
            seen,
        }
    }

    /// Shows the file at `path` where it was left, or else its start. The shown one stays as it is.
    pub(crate) fn open_file(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let start = Location {
            path: path.into(),
            line: 0,
            column: 0,
        };
        if self.kept_beside(path, cx) {
            let through = None;
            return cx.emit(GoBeside { to: start, through });
        }
        let here = self.visited(cx);
        let stays = here.at.path == path;
        // Those gone back from were left last.
        let mut left = (self.forward.iter()).chain(self.back.iter().rev());
        let place = match stays {
            true => Some(&here),
            false => left.find(|place| place.at.path == path),
        };
        let landing = place.map_or(Landing::Through(0), Visited::landing);
        let to = place.map_or(start, |place| place.at.clone());
        if self.show_as(to, landing, window, cx) && !stays {
            self.remember(here);
        }
    }

    /// Whether another tab of the window has the text of the work tree's file at `path`, which has
    /// unsaved edits, and this one not: it is shown there, as a second copy of it would be without
    /// them, and saving that would lose them.
    pub(super) fn kept_beside(&self, path: &Path, cx: &Context<Self>) -> bool {
        if self.rev.is_some() || self.scratch || self.keeps(path, cx) {
            return false;
        }
        let shown = *self.shown.borrow() == *path;
        let this = cx.entity_id();
        let mut others = super::views(cx).into_iter();
        !shown
            && others.any(|view| {
                view.entity_id() != this && {
                    let view = view.read(cx);
                    view.window == self.window
                        && view.rev.is_none()
                        && !view.scratch
                        && view.repo.root() == self.repo.root()
                        && view.keeps(path, cx)
                }
            })
    }

    /// Makes `here` the place to go back to, with none to go forward to.
    pub(crate) fn remember(&mut self, here: Visited) {
        self.back.push(here);
        self.forward.clear();
    }

    /// Moves the cursor to `at` and shows it as `landing` says. `other` is whether the text is
    /// another than the one drawn.
    pub(super) fn place(
        &mut self,
        at: Position,
        landing: Landing,
        other: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picking = self.picking();
        // The editor takes the keys, which a question over the window is waiting for.
        let asked = (window.focused(cx)).filter(|_| window.has_active_prompt());
        self.editor.update(cx, |state, cx| {
            state.unfold_at(at, cx);
            let seen = match landing {
                Landing::AsLeft(seen) => Some(seen),
                Landing::Through(last) => {
                    let stays = |rows: Rows| rows.show(at.line as usize, last);
                    if !other && Rows::of(state, picking).is_some_and(stays) {
                        self.kept.goal.set(None);
                        state.set_cursor_position(at, window, cx);
                        return;
                    }
                    None
                }
            };
            state.set_cursor_position(at, window, cx);
            let goal = Goal {
                line: state.cursor_position().line,
                seen,
                tries: 2,
            };
            self.kept.goal.set(Some(goal));
            // Drawn before, its rows are known well enough for the first frame.
            if let Some(y) = Rows::of(state, picking).map(|rows| rows.scroll_for(&goal)) {
                let left = seen.map(|seen| seen.left).or(other.then_some(px(0.)));
                scroll(state, left, y, cx);
            }
        });
        if let Some(asked) = asked {
            window.focus(&asked, cx);
        }
    }

    /// Drawn after the editor: scrolls it to the place gone to. Else remembers the row of the
    /// cursor, or the first row when the cursor is not in view, and scrolls it back to where it
    /// was once the lines wrapped anew.
    pub(super) fn keep_place(&self) -> impl IntoElement {
        let (editor, kept) = (self.editor.clone(), self.kept.clone());
        let (wrapped, picking) = (self.wrapped, self.picking());
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                let state = editor.read(cx);
                let rows = Rows::of(state, picking);
                let (Some(rows), Some(line_height)) = (rows, state.line_height()) else {
                    return;
                };
                let going =
                    (kept.goal.take()).filter(|goal| goal.line == state.cursor_position().line);
                if let Some(goal) = going {
                    kept.place.set(None);
                    let most = (state.content_height_f64() - rows.view).max(0.);
                    let y = rows.scroll_for(&goal).max(-most);
                    let there = (y - rows.scrolled).abs() < 1.;
                    let editor = editor.clone();
                    if !there && goal.tries > 0 {
                        let tries = goal.tries - 1;
                        kept.goal.set(Some(Goal { tries, ..goal }));
                        let left = goal.seen.map(|seen| seen.left);
                        window.defer(cx, move |_, cx| {
                            editor.update(cx, |state, cx| scroll(state, left, y, cx));
                        });
                        return;
                    }
                    // Its column is known once the line is drawn.
                    if goal.seen.is_none() && !wrapped && !rows.shows_column() {
                        let at = state.cursor();
                        window.defer(cx, move |_, cx| {
                            editor.update(cx, |state, cx| state.set_selected_range(at..at, cx));
                        });
                        return;
                    }
                }
                let drawn = (
                    state.input_bounds().size.width,
                    state.line_number_width(),
                    line_height,
                    wrapped,
                );
                let at = (state.cursor(), state.text().len());
                let place = kept.place.get();
                if let Some(old) = place.filter(|old| old.rows != drawn && old.at == at) {
                    kept.place.set(Some(Place { rows: drawn, ..old }));
                    let by = old.under.min(rows.lowest()) - rows.top(old.kept) - rows.scrolled;
                    if by.abs() >= 1. {
                        let editor = editor.clone();
                        window.defer(cx, move |_, cx| {
                            editor.update(cx, |state, cx| state.scroll_by_y_f64(by, cx));
                        });
                    }
                    return;
                }
                let (offset, under) = rows.kept();
                let view = rows.view;
                kept.place.set(Some(Place {
                    rows: drawn,
                    view,
                    at,
                    kept: offset,
                    under,
                }));
                // What opened below the editor may not cover the cursor's line.
                let covered = rows.top(at.0) + rows.scrolled - rows.lowest();
                let was_shown = |old: Place| covered < old.view - view + 1.;
                if covered >= 1. && place.is_some_and(was_shown) {
                    let editor = editor.clone();
                    window.defer(cx, move |_, cx| {
                        editor.update(cx, |state, cx| state.scroll_by_y_f64(-covered, cx));
                    });
                }
            },
        )
        .absolute()
        .size_0()
    }
}

/// What the edit that made `after` of `before` did to the lines, `None` when they are the same. Each
/// key typed asks, so only the lines from the first to the last change are read as such.
pub(super) fn line_shift(before: &Rope, after: &Rope) -> Option<LineShift> {
    let start = alike(before, after, false);
    if start == before.len() && start == after.len() {
        return None;
    }
    let above = before.byte_to_line_idx(start, LineType::LF);
    let start = before.line_to_byte_idx(above, LineType::LF);
    let end = alike(before, after, true);
    let end = end.min(before.len().min(after.len()) - start);
    // The lines both end with start after a line break that both have.
    let below = before.byte_to_line_idx(before.len() - end, LineType::LF) + 1;
    let end = match below < before.len_lines(LineType::LF) {
        true => before.len() - before.line_to_byte_idx(below, LineType::LF),
        false => 0,
    };
    let part = |text: &Rope| text.slice(start..text.len() - end).to_string();
    let shift = LineShift::between(&part(before), &part(after));
    // The empty line after a final line break is none to go to.
    let ended = after.len() > 0 && after.byte(after.len() - 1) == b'\n';
    let last = after.len_lines(LineType::LF) - 1 - usize::from(ended);
    Some(shift.within(above, last))
}

/// Whether several lines of `before` gave way to several of `after`, from the first change to the
/// last.
pub(super) fn several_lines(before: &Rope, after: &Rope) -> bool {
    let start = alike(before, after, false);
    let most = before.len().min(after.len()) - start;
    let end = alike(before, after, true).min(most);
    [before, after].iter().all(|text| {
        let line = |byte| text.byte_to_line_idx(byte, LineType::LF);
        line(start) < line(text.len() - end)
    })
}

/// How many bytes `a` and `b` start with alike, or `from_end` end with.
fn alike(a: &Rope, b: &Rope, from_end: bool) -> usize {
    let [mut a, mut b] = [a, b].map(|text| match from_end {
        true => text.chunks_at(text.len()).0.reversed(),
        false => text.chunks(),
    });
    let (mut x, mut y): (&[u8], &[u8]) = (&[], &[]);
    let mut count = 0;
    loop {
        while x.is_empty() {
            let Some(chunk) = a.next() else { return count };
            x = chunk.as_bytes();
        }
        while y.is_empty() {
            let Some(chunk) = b.next() else { return count };
            y = chunk.as_bytes();
        }
        let len = x.len().min(y.len());
        let (p, q);
        if from_end {
            (x, p) = x.split_at(x.len() - len);
            (y, q) = y.split_at(y.len() - len);
        } else {
            (p, x) = x.split_at(len);
            (q, y) = y.split_at(len);
        }
        // An edit leaves the chunks it is not in to both.
        if !std::ptr::eq(p, q) && p != q {
            let pairs = p.iter().zip(q);
            let same = |(a, b): &(&u8, &u8)| a == b;
            return count
                + match from_end {
                    true => pairs.rev().take_while(same).count(),
                    false => pairs.take_while(same).count(),
                };
        }
        count += len;
    }
}

/// Scrolls the editor down to `y`, and sideways to `left` when it is given.
fn scroll(state: &mut EditorState, left: Option<Pixels>, y: f64, cx: &mut Context<EditorState>) {
    if let Some(left) = left {
        state.set_scroll_offset(point(left, px(y as f32)), cx);
    }
    state.set_scroll_y_f64(y, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shift_told_from_what_changed_is_that_of_the_whole_text() {
        let long: String = (0..2000).map(|n| format!("line {n} \u{e9}\n")).collect();
        let cut = |at: usize| format!("{}{}", &long[..at], &long[at + 40..]);
        let texts = [
            "",
            "\n",
            "a",
            "a\n",
            "a\na\n",
            "a\na\na\n",
            "a\nb",
            "a\nb\n",
            "b\na\n",
            "a\nab\nb\n",
            "a\r\nb\r\n",
            "\u{e9}\n\u{e8}\n",
            "\u{e8}\n\u{e9}\n",
            "\u{129}\n",
            &long,
            &format!("{long}x"),
            &format!("x{long}"),
            &format!("x\n{long}x\n"),
            &cut(0),
            &cut(9000),
            &long.replace("line 1000", "one\nline"),
        ];
        for before in texts {
            for after in texts {
                let shift = line_shift(&Rope::from_str(before), &Rope::from_str(after));
                let whole = (before != after).then(|| LineShift::between(before, after));
                assert_eq!(shift, whole, "from {before:.20?} to {after:.20?}");
            }
        }
        // One that shares its chunks with the text before.
        let before = Rope::from_str(&long);
        let mut after = before.clone();
        after.insert(9000, "x\ny");
        after.remove(20..60);
        let whole = LineShift::between(&long, &after.to_string());
        assert_eq!(line_shift(&before, &after), Some(whole));
        assert_eq!(line_shift(&before, &before.clone()), None);
    }
}

/// A search everywhere begun from another view was closed without going anywhere: that view is
/// shown again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SearchLeft {
    /// The view the search was begun from.
    pub from: u64,
    /// Whether the code view was opened for the search only.
    pub opened: bool,
}

impl gpui::EventEmitter<SearchLeft> for super::CodeView {}
