//! Vim's motions over a diff's rows, with counts, and its selection of whole lines (WORKSP-12).

use detente_core::diff::Row;
use detente_core::vim::{Motion, apply};
use gpui::{Bounds, Context, InteractiveElement, Pixels, Subscription, Window, point, px};

use super::{DiffView, Item, ROW, UNDER_HEADER};
use crate::vim;

/// The largest count.
const MOST: usize = 99_999;

/// What was typed of a command.
#[derive(Default)]
pub struct Typed {
    /// The count for the next motion.
    pub count: Option<usize>,
    /// Whether motions select the rows from where `V` was pressed.
    pub lines: bool,
}

/// Where `zz`, `zt`, and `zb` put the cursor's row.
#[derive(Clone, Copy)]
enum At {
    Center,
    Top,
    Bottom,
}

impl DiffView {
    /// Drops a count that the key after it did not use.
    pub(super) fn watch_count(cx: &mut Context<Self>) -> Subscription {
        cx.observe_keystrokes(|this, event, _, _| {
            let action = event.action.as_ref().map(|action| action.as_any());
            if !action.is_some_and(|action| digit(action).is_some() || is_zero(action)) {
                this.typed.count = None;
            }
        })
    }

    /// The count typed, once.
    pub(super) fn times(&mut self) -> usize {
        self.typed.count.take().unwrap_or(1)
    }

    fn count(&mut self, digit: usize) {
        let count = self.typed.count.unwrap_or(0);
        self.typed.count = Some((count * 10 + digit).min(MOST));
    }

    /// Whether motions select rows.
    pub(super) fn selecting(&self) -> bool {
        self.typed.lines && self.anchor.is_some()
    }

    /// `V`: selects the rows from the cursor's as it moves, or stops selecting.
    fn select_lines(&mut self, cx: &mut Context<Self>) {
        let stops = self.selecting();
        self.clear_selection(cx);
        if !stops {
            self.typed.lines = true;
            self.anchor = Some(self.cursor);
        }
    }

    /// `y`: copies, and stops selecting on the selection's first row.
    pub(super) fn yank(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.copy(cx);
        if self.selecting() {
            let first = self.selected_rows().start;
            self.clear_selection(cx);
            self.move_to(first, window, cx);
        }
    }

    /// `gg` and `G`: the first row, or the last, or with a count that line of the new version.
    pub(super) fn go_to_end(&mut self, last: bool, window: &mut Window, cx: &mut Context<Self>) {
        let line = self.typed.count.take();
        let at = |line| {
            let new = |row: &Row| match row {
                Row::Same { new, .. } | Row::Added { new } => *new >= line,
                Row::Removed { .. } => false,
            };
            self.diff.rows.iter().position(new)
        };
        let to = match (line, last) {
            (Some(line), _) => at(line).unwrap_or(usize::MAX),
            (None, true) => usize::MAX,
            (None, false) => 0,
        };
        self.move_to(to, window, cx);
    }

    /// `}` and `{`: the next row without text after some, or the one before. Rows folded are
    /// passed over.
    fn paragraph(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        for _ in 0..self.times() {
            let (mut text, mut last) = (false, self.cursor);
            let mut row = self.cursor;
            while let Some(next) = row.checked_add_signed(by)
                && let Some(item) = self.item_of_row.get(next)
            {
                row = next;
                if matches!(self.items.get(*item), Some(Item::Fold(_))) {
                    text = true;
                    continue;
                }
                last = row;
                let blank = self.line(row).trim().is_empty();
                if blank && text {
                    break;
                }
                text |= !blank;
            }
            self.move_to(last, window, cx);
        }
    }

    fn line(&self, row: usize) -> &str {
        let span = self.diff.spans.get(row);
        span.map_or("", |span| &self.diff.text[span.clone()])
    }

    /// `w` and `b`: the next word's start, or the one before, on into the row beside.
    fn word(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        for _ in 0..self.times() {
            let at = self.caret().map(|(_, at)| at);
            let line = self.line(self.cursor);
            let to = match forward {
                true => {
                    let more = format!("{line}\nx");
                    let to = apply(&more, at.unwrap_or(0), Motion::NextWord, None);
                    (to < line.len()).then_some(to)
                }
                false => {
                    let more = format!("x\n{line}");
                    let to = apply(&more, at.unwrap_or(0) + 2, Motion::PreviousWord, None);
                    to.checked_sub(2)
                }
            };
            if to.is_none() {
                let row = self.cursor;
                self.move_by(if forward { 1 } else { -1 }, window, cx);
                if self.cursor == row {
                    return;
                }
            }
            let line = self.line(self.cursor);
            let to = to.unwrap_or_else(|| match forward {
                true => apply(line, 0, Motion::FirstNonBlank, None),
                false => apply(line, line.len(), Motion::PreviousWord, None),
            });
            self.caret = Some(to);
        }
        cx.notify();
    }

    /// `0`, `^`, and `$`.
    fn in_line(&mut self, motion: Motion, cx: &mut Context<Self>) {
        let at = self.caret().map_or(0, |(_, at)| at);
        self.caret = Some(apply(self.line(self.cursor), at, motion, None));
        cx.notify();
    }

    /// `*` and `#`: finds the word at the caret, or the next one in its row.
    fn find_word(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let word = (self.caret()).and_then(|(line, at)| detente_core::vim::word_at(line, at));
        let Some((start, word)) = word.map(|(start, word)| (start, word.to_owned())) else {
            self.status = Some("no word at the caret: click one, or go to it with w".into());
            return cx.notify();
        };
        // Not to where it is itself.
        self.caret = Some(start);
        self.find_word_of(&word, by, window, cx);
    }

    /// `zz`, `zt`, and `zb`.
    fn put_cursor(&mut self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut row) = self.cursor_bounds() else {
            self.reveal(self.cursor);
            return cx.notify();
        };
        let (view, height) = (self.lines.viewport_bounds().size.height, row.size.height);
        // Not under the header kept at the top.
        let top = match self.all.is_some() {
            true => ROW * UNDER_HEADER as f32,
            false => px(0.),
        };
        row.origin.y = match at {
            At::Top => top,
            At::Center => ((view - height) / 2.).max(top),
            At::Bottom => (view - height).max(top),
        };
        self.put_cursor_at(row, window, cx);
        cx.notify();
    }

    /// `ctrl-e` and `ctrl-y`: scrolls by rows, the cursor staying on its own.
    fn scroll_rows(&mut self, by: f32, cx: &mut Context<Self>) {
        let times = self.times() as f32;
        self.lines.scroll_by(ROW * by * times);
        cx.notify();
    }

    /// `H`, `M`, and `L`: the first row in view, the middle one, or the last; with a count that
    /// many rows in from the edge.
    fn go_in_view(&mut self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        let times = self.times();
        let rows = self.whole_rows_in_view();
        let Some(last) = rows.len().checked_sub(1) else {
            return;
        };
        let to = match at {
            At::Top => (times - 1).min(last),
            At::Center => last / 2,
            At::Bottom => last.saturating_sub(times - 1),
        };
        self.move_to(rows[to], window, cx);
    }

    /// The rows drawn whole, each side by side pair by one of them.
    fn whole_rows_in_view(&self) -> Vec<usize> {
        let Some(first) = self.first_item() else {
            return Vec::new();
        };
        let mut view: Bounds<Pixels> = self.lines.viewport_bounds();
        if self.all.is_some() {
            view = Bounds::from_corners(
                point(view.left(), view.top() + ROW * (UNDER_HEADER - 1) as f32),
                view.bottom_right(),
            );
        }
        let top = self.lines.logical_scroll_top().item_ix.max(first);
        (self.items.iter().enumerate().skip(top - first))
            .map_while(|(ix, item)| Some((self.lines.bounds_for_item(first + ix)?, item)))
            .filter(|(at, _)| at.top() >= view.top() && at.bottom() <= view.bottom())
            .filter_map(|(_, item)| match item {
                Item::Row(row) => Some(*row),
                Item::Pair(left, right) => right.or(*left),
                _ => None,
            })
            .collect()
    }

    /// Has `element` take these motions.
    pub(super) fn with_motions<E: InteractiveElement>(element: E, cx: &mut Context<Self>) -> E {
        element
            .on_action(cx.listener(|this, _: &vim::Count1, _, _| this.count(1)))
            .on_action(cx.listener(|this, _: &vim::Count2, _, _| this.count(2)))
            .on_action(cx.listener(|this, _: &vim::Count3, _, _| this.count(3)))
            .on_action(cx.listener(|this, _: &vim::Count4, _, _| this.count(4)))
            .on_action(cx.listener(|this, _: &vim::Count5, _, _| this.count(5)))
            .on_action(cx.listener(|this, _: &vim::Count6, _, _| this.count(6)))
            .on_action(cx.listener(|this, _: &vim::Count7, _, _| this.count(7)))
            .on_action(cx.listener(|this, _: &vim::Count8, _, _| this.count(8)))
            .on_action(cx.listener(|this, _: &vim::Count9, _, _| this.count(9)))
            .on_action(cx.listener(|this, _: &vim::LineStart, _, cx| {
                match this.typed.count.is_some() {
                    true => this.count(0),
                    false => this.in_line(Motion::LineStart, cx),
                }
            }))
            .on_action(cx.listener(|this, _: &vim::FirstNonBlank, _, cx| {
                this.in_line(Motion::FirstNonBlank, cx)
            }))
            .on_action(
                cx.listener(|this, _: &vim::LineEnd, _, cx| this.in_line(Motion::LineEnd, cx)),
            )
            .on_action(cx.listener(|this, _: &vim::NextWord, window, cx| {
                this.word(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &vim::PreviousWord, window, cx| {
                this.word(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &vim::ParagraphForward, window, cx| {
                this.paragraph(1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &vim::ParagraphBack, window, cx| {
                this.paragraph(-1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &vim::VisualLine, _, cx| this.select_lines(cx)))
            .on_action(cx.listener(|this, _: &vim::Yank, window, cx| this.yank(window, cx)))
            .on_action(cx.listener(|this, _: &vim::SearchWord, window, cx| {
                this.find_word(1, window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &vim::SearchWordBackward, window, cx| {
                    this.find_word(-1, window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &vim::ScrollDown, _, cx| this.scroll_rows(1., cx)))
            .on_action(cx.listener(|this, _: &vim::ScrollUp, _, cx| this.scroll_rows(-1., cx)))
            .on_action(
                cx.listener(|this, _: &vim::ScrollCursorCenter, window, cx| {
                    this.put_cursor(At::Center, window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &vim::ScrollCursorTop, window, cx| {
                this.put_cursor(At::Top, window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &vim::ScrollCursorBottom, window, cx| {
                    this.put_cursor(At::Bottom, window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &vim::ScreenTop, window, cx| {
                this.go_in_view(At::Top, window, cx);
            }))
            .on_action(cx.listener(|this, _: &vim::ScreenMiddle, window, cx| {
                this.go_in_view(At::Center, window, cx);
            }))
            .on_action(cx.listener(|this, _: &vim::ScreenBottom, window, cx| {
                this.go_in_view(At::Bottom, window, cx);
            }))
    }
}

/// The digit `action` adds to a count.
fn digit(action: &dyn std::any::Any) -> Option<usize> {
    [
        action.is::<vim::Count1>(),
        action.is::<vim::Count2>(),
        action.is::<vim::Count3>(),
        action.is::<vim::Count4>(),
        action.is::<vim::Count5>(),
        action.is::<vim::Count6>(),
        action.is::<vim::Count7>(),
        action.is::<vim::Count8>(),
        action.is::<vim::Count9>(),
    ]
    .iter()
    .position(|is| *is)
    .map(|at| at + 1)
}

/// Whether `action` is a 0, which is a digit only in a count.
fn is_zero(action: &dyn std::any::Any) -> bool {
    action.is::<vim::LineStart>()
}
