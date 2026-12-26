//! Where a place gone to is shown in the view, and going back to it as it was left (NAVIGA-3).
//! Keeping what is read in place when the lines wrap anew (WORKSP-3).
//!
//! The editor keeps how far it is scrolled in pixels. In a view made narrower the lines above
//! take more rows, so what was read goes down out of view: when it is split, or a panel opens
//! beside it. The editor follows its cursor itself, but only one in view, with the keys.

use std::cell::Cell;
use std::rc::Rc;

use detente_core::navigate::Location;
use gpui::base::input::RopeExt;
use gpui::component::input::{EditorState, Position};
use gpui::prelude::*;
use gpui::{App, Pixels, Window, point, px};

use super::CodeView;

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

/// How the view shows a place it goes to.
#[derive(Clone, Copy)]
pub(super) enum Landing {
    /// It stays when the lines from the place to this one are in view, else the place goes a
    /// third down it.
    Through(usize),
    AsLeft(Seen),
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
    /// The place the view is at, to come back to.
    pub(crate) fn visited(&self, cx: &App) -> Visited {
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
                kept.place.set(Some(Place {
                    rows: drawn,
                    at,
                    kept: offset,
                    under,
                }));
            },
        )
        .absolute()
        .size_0()
    }
}

/// Scrolls the editor down to `y`, and sideways to `left` when it is given.
fn scroll(state: &mut EditorState, left: Option<Pixels>, y: f64, cx: &mut Context<EditorState>) {
    if let Some(left) = left {
        state.set_scroll_offset(point(left, px(y as f32)), cx);
    }
    state.set_scroll_y_f64(y, cx);
}
