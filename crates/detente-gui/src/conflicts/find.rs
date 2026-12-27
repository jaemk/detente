//! Find in the shown file across the conflict view's columns (CONFLI-6): a bar above the rows
//! takes the text, every match is filled, and enter, F3, or `n` in vim mode go to the next.

use std::ops::Range;

use detente_core::matching::Matching;
use detente_core::resolution::{Cursor, FileResolution, Region};
use gpui::component::input::{InputEvent, InputState};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ListOffset, Window, px,
};

use super::cell::Spot;
use super::{ConflictView, Show, Side};
use crate::find_bar::{FIND_CONTEXT, Part, Sought, find_bar, matching_keys, matching_part};

/// Text found in a column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub region: usize,
    /// The column; the result's for unchanged text, which every column has.
    pub side: Side,
    /// The line of the region's text, from 0.
    pub line: usize,
    /// The bytes of the line.
    pub columns: Range<usize>,
}

/// A match's place in the order they are gone through: down the regions, and in each a column
/// at a time, left to right.
type Place = (usize, usize, usize, usize);

impl Match {
    fn place(&self) -> Place {
        let side = match self.side {
            Side::Base => 0,
            Side::Ours => 1,
            Side::Result => 2,
            Side::Theirs => 3,
        };
        (self.region, side, self.line, self.columns.start)
    }
}

/// What the matches are of: what is looked for, whether the base's column shows, and the file.
type FoundOf = (Sought, bool, FileResolution);

/// What a [`ConflictView`] keeps for finding text.
pub struct FindState {
    input: Entity<InputState>,
    /// Whether the bar shows.
    pub open: bool,
    pub matching: Matching,
    pub found: Vec<Match>,
    of: Option<FoundOf>,
    /// The index in `found` of the match last gone to, and its place.
    pub at: Option<usize>,
    here: Option<Place>,
    /// The line of an unchanged region shown though it is far from its ends.
    revealed: Option<(usize, usize)>,
    /// Where the match gone to was drawn last.
    spot: Spot,
}

impl FindState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<ConflictView>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
        cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                // As one types, the first match from the current conflict on.
                InputEvent::Change => this.find_step(0, window, cx),
                // Vim's enter takes the match shown, which `n` goes on from.
                InputEvent::PressEnter { .. } if crate::settings::settings(cx).vim => {
                    window.focus(&this.focus, cx);
                    cx.notify();
                }
                // shift-enter is bound to the previous.
                InputEvent::PressEnter { .. } => this.find_step(1, window, cx),
                _ => {}
            }
        })
        .detach();
        FindState {
            input,
            open: false,
            matching: Matching::default(),
            found: Vec::new(),
            of: None,
            at: None,
            here: None,
            revealed: None,
            spot: Spot::default(),
        }
    }

    /// Whether there is text to find, which `n` and F3 go on through also while the bar is shut.
    pub(super) fn searching(&self, cx: &App) -> bool {
        !self.input.read(cx).value().is_empty()
    }

    /// Forgets the places in a file no longer shown.
    pub(super) fn left_file(&mut self) {
        self.of = None;
        self.found.clear();
        self.at = None;
        self.here = None;
        self.revealed = None;
    }

    /// How much of unchanged region `region` shows.
    pub(super) fn show_in(&self, region: usize) -> Show {
        match self.revealed {
            Some((r, line)) if r == region => Show::Around(line),
            _ => Show::Ends,
        }
    }

    /// The match gone to, while the bar shows.
    fn current(&self) -> Option<&Match> {
        self.at
            .filter(|_| self.open)
            .and_then(|i| self.found.get(i))
    }

    /// The matches in line `line` of region `region` in `side`, and whether each is the one
    /// gone to.
    pub(super) fn on_line(
        &self,
        region: usize,
        side: Side,
        line: usize,
        text: &str,
    ) -> Vec<(Range<usize>, bool)> {
        let Some((sought, _, file)) = self.of.as_ref().filter(|_| self.open) else {
            return Vec::new();
        };
        let unchanged = matches!(file.regions.get(region), Some(Region::Unchanged(_)));
        let current = self
            .current()
            .filter(|m| (m.region, m.line) == (region, line) && (unchanged || m.side == side));
        (sought.places(text).into_iter())
            .map(|columns| {
                let here = current.is_some_and(|m| m.columns == columns);
                (columns, here)
            })
            .collect()
    }

    /// The line of region `region` in `side` the match gone to is on.
    pub(super) fn spot(&self, region: usize, side: Side) -> Option<(usize, Spot)> {
        let at = self.current()?;
        ((at.region, at.side) == (region, side)).then(|| (at.line, self.spot.clone()))
    }
}

/// The matches of `sought` in `file`, in the order they are gone through; in the base too, when
/// `base`.
fn matches((sought, base, file): &FoundOf) -> Vec<Match> {
    let mut found = Vec::new();
    for (region, r) in file.regions.iter().enumerate() {
        let result = r.result();
        let sides = match r {
            Region::Unchanged(text) => vec![(Side::Result, Some(text.as_str()))],
            _ => vec![
                (Side::Base, base.then(|| r.base())),
                (Side::Ours, Some(r.ours())),
                (Side::Result, result.as_deref()),
                (Side::Theirs, Some(r.theirs())),
            ],
        };
        for (side, text) in sides {
            for (line, text) in text.unwrap_or_default().lines().enumerate() {
                found.extend(sought.places(text).into_iter().map(|columns| Match {
                    region,
                    side,
                    line,
                    columns,
                }));
            }
        }
    }
    found
}

impl ConflictView {
    /// Shows the find bar with its text selected, to type over it.
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = true;
        self.find.input.update(cx, |input, cx| {
            input.select_all(window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// Hides the find bar and its fills, giving the rows the keys; F3 still goes to the text it
    /// had.
    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Finds the bar's text again when it, the file, or a conflict's state changed.
    pub(super) fn find_again(&mut self, cx: &App) {
        let (query, matching) = (self.find.input.read(cx).value(), self.find.matching);
        let Some(file) = self.session.files.get(self.file) else {
            return self.find.left_file();
        };
        if self.find.of.as_ref().is_some_and(|(of, base, f)| {
            of.is(&query, matching) && *base == self.show_base && f == file
        }) {
            return;
        }
        let of = (Sought::new(&query, matching), self.show_base, file.clone());
        self.find.found = matches(&of);
        self.find.of = Some(of);
        let here = self.find.here;
        self.find.at = (self.find.found.iter()).position(|m| Some(m.place()) == here);
    }

    /// Goes to the match after the last one gone to (`by` 1), before it (-1), or at or after it
    /// (0), wrapping at the file's ends; the first time, from the current conflict. Says when
    /// there is none.
    pub fn find_step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        self.find_again(cx);
        let sought = self.find.of.as_ref().map(|of| &of.0);
        let Some(sought) = sought.filter(|sought| sought.matcher().is_some()) else {
            // An expression half typed goes on from there.
            if self.find.input.read(cx).value().is_empty() {
                self.find.here = None;
            }
            self.status = sought.map_or_else(String::new, |sought| sought.not_found(""));
            return;
        };
        let start = (self.cursor.map_or(0, |c| c.region), 0, 0, 0);
        let from = self.find.here.unwrap_or(start);
        let started = self.find.here.is_some();
        let found = &self.find.found;
        let to = match by.signum() {
            -1 => found.iter().rposition(|m| m.place() < from),
            1 if started => found.iter().position(|m| m.place() > from),
            _ => found.iter().position(|m| m.place() >= from),
        };
        let wrapped = if by < 0 {
            found.len().checked_sub(1)
        } else {
            Some(0)
        };
        let Some(i) = to.or(wrapped).filter(|&i| i < found.len()) else {
            self.find.at = None;
            self.status = sought.not_found("this file");
            return;
        };
        self.go_to_match(i, window, cx);
    }

    /// Turns a part of what counts as a match on or off, and finds again.
    fn find_as(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        *part(&mut self.find.matching) ^= true;
        self.find_step(0, window, cx);
    }

    fn go_to_match(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.find.found[i].clone();
        self.find.at = Some(i);
        self.find.here = Some(to.place());
        self.find.spot.set(None);
        self.status = self.summary();
        let region = &self.session.files[self.file].regions[to.region];
        if matches!(region, Region::Conflict { .. }) {
            self.confirming = None;
            self.cursor = Some(Cursor {
                file: self.file,
                region: to.region,
            });
        }
        // A line the collapsed text leaves out is shown, with those around it.
        let count = region.ours().lines().count();
        let hidden = matches!(region, Region::Unchanged(_)) && !Show::Ends.shows(to.line, count);
        let reveal = hidden.then_some((to.region, to.line));
        if self.find.revealed != reveal {
            for (region, _) in [self.find.revealed, reveal].into_iter().flatten() {
                self.rows.remeasure_items(self.rows_of(region));
            }
            self.find.revealed = reveal;
        }
        // The row comes into view, then, once it is drawn, the match's line in it.
        let view = self.rows.viewport_bounds();
        let row = self.row_at(to.region, to.line);
        let at = self.rows.bounds_for_item(row);
        if !at.is_some_and(|at| at.intersects(&view)) {
            self.rows.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
        }
        cx.on_next_frame(window, |_, window, cx| {
            cx.notify();
            cx.on_next_frame(window, |this, _, cx| this.show_match(cx));
        });
    }

    /// Scrolls to the line of the match gone to when it was drawn out of view.
    fn show_match(&mut self, cx: &mut Context<Self>) {
        let Some(line) = self.find.spot.get() else {
            return;
        };
        let view = self.rows.viewport_bounds();
        if line.top() < view.top() || line.bottom() > view.bottom() {
            // A few lines of context above it.
            self.rows
                .scroll_by(line.top() - view.top() - line.size.height * 3.);
            cx.notify();
        }
    }

    /// Where the match gone to is among the matches, and how many there are.
    pub fn find_place(&self) -> String {
        let sought = self.find.of.as_ref().map(|of| &of.0);
        sought.map_or_else(String::new, |sought| {
            sought.place(self.find.at, self.find.found.len())
        })
    }

    pub(super) fn find_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The whole result's editor, in the columns' place, has its own.
        let whole = (self.editing.as_ref()).is_some_and(|e| e.whole && e.at.file == self.file);
        if !self.find.open || whole {
            return None;
        }
        let view = cx.entity().downgrade();
        let close = view.clone();
        let matching = matching_part(self.find.matching, FIND_CONTEXT, Self::find_as, cx);
        let bar = find_bar(
            &self.find.input,
            self.find_place(),
            crate::CONFLICTS_CONTEXT,
            move |by, window, cx| {
                let _ = view.update(cx, |view, cx| view.find_step(by, window, cx));
            },
            move |window, cx| {
                let _ = close.update(cx, |view, cx| view.close_find(window, cx));
            },
            matching.into_any_element(),
            cx,
        );
        let bar = matching_keys(bar, Self::find_as, cx);
        Some(bar.into_any_element())
    }
}
