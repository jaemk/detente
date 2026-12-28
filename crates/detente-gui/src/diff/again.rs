//! Showing a file whose diff was computed again: the reader stays where they are, though the rows
//! are other ones now.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use detente_core::command::Lines;
use detente_core::diff::{Diff, Row};
use detente_core::line_shift::{Trail, Version};
use gpui::{Context, ListOffset, Pixels, px};

use super::{DiffView, Item, Mark};

/// Where the file of this path goes to once it shows, in place of its first change.
pub(super) type Again = (PathBuf, Place);

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Place {
    /// It is the shown one, read again: the reader stays where they are by then.
    Here,
    /// A line of its old and its new version.
    Line(Option<usize>, Option<usize>),
}

/// What is at the top of the view of a diff.
#[derive(Clone, Copy)]
pub(super) struct Top {
    /// The row there, or the last one above it.
    row: Option<usize>,
    /// How many items below that row's it is: a comment, for one.
    below: usize,
    /// How much of it is scrolled out of view.
    offset: Pixels,
}

/// The line of a row in the old and the new version, those it is in.
pub(super) fn lines(row: Row) -> (Option<usize>, Option<usize>) {
    match row {
        Row::Same { old, new } => (Some(old), Some(new)),
        Row::Added { new } => (None, Some(new)),
        Row::Removed { old } => (Some(old), None),
    }
}

/// The row at a line of the old and the new version, else the first one past it, or the last.
pub(super) fn row_at(rows: &[Row], old: Option<usize>, new: Option<usize>) -> usize {
    let at = |row: &Row| match lines(*row) {
        (_, Some(line)) => Some(line) == new,
        (line, None) => line == old,
    };
    let past = |row: &Row| match lines(*row) {
        (_, Some(line)) => new.is_some_and(|new| line >= new),
        (line, None) => new.is_none() && line.zip(old).is_some_and(|(line, old)| line >= old),
    };
    (rows.iter().position(at))
        .or_else(|| rows.iter().position(past))
        .unwrap_or(rows.len().saturating_sub(1))
}

fn text(diff: &Diff, row: usize) -> Option<&str> {
    diff.text.get(diff.spans.get(row)?.clone())
}

/// The row of `now` with the line of `was`'s row `row`: the same text, at the same place of the
/// old version, or as far after the unchanged line before it, or at the same place of the new
/// version.
fn same_row(was: &Diff, row: usize, now: &Diff) -> Option<usize> {
    let line = text(was, row)?;
    let in_old = |old| now.rows.iter().position(|r| lines(*r).0 == Some(old));
    let in_new = |new| now.rows.iter().position(|r| lines(*r).1 == Some(new));
    let is = |at: &usize| text(now, *at) == Some(line);
    let (old, new) = lines(*was.rows.get(row)?);
    // Lines added or removed above it moved it by as much as the unchanged one before it.
    let moved = || {
        let new = new?;
        let before = was.rows[..row].iter().rev();
        let (old, at) = (before.copied()).find_map(|r| match r {
            Row::Same { old, new } => Some((old, new)),
            _ => None,
        })?;
        in_new(lines(now.rows[in_old(old)?]).1? + (new - at))
    };
    (old.and_then(in_old).filter(is))
        .or_else(|| moved().filter(is))
        .or_else(|| new.and_then(in_new).filter(is))
}

/// The row of `now` for `was`'s row `row`: with its line, else at the place it was.
fn row_for(was: &Diff, row: usize, now: &Diff) -> usize {
    same_row(was, row, now).unwrap_or_else(|| {
        let (old, new) = was.rows.get(row).map_or((None, None), |row| lines(*row));
        row_at(&now.rows, old, new)
    })
}

/// The rows of `now` with the lines of `was`'s `rows`, when they are as they were.
fn same_rows(was: &Diff, rows: Range<usize>, now: &Diff) -> Option<Range<usize>> {
    let start = same_row(was, rows.start, now)?;
    let to = start..start + rows.len();
    let kind = |diff: &Diff, row: usize| diff.rows.get(row).map(std::mem::discriminant);
    rows.zip(to.clone())
        .all(|(a, b)| kind(was, a) == kind(now, b) && text(was, a) == text(now, b))
        .then_some(to)
}

impl DiffView {
    /// The text of the new version of `path`, when it can be told at once: as it is now in the work
    /// tree, or in a commit as the diff shows it.
    pub(super) fn new_text(&self, path: &Path) -> Option<Arc<str>> {
        if self.rev.is_none() {
            let text = std::fs::read_to_string(self.repo.root().join(path));
            return text.ok().map(Arc::from);
        }
        let shown = path == self.path() && !self.diff.rows.is_empty();
        shown.then(|| {
            let rows = self.diff.rows.iter().enumerate();
            let new = rows.filter(|(_, row)| lines(**row).1.is_some());
            let text = new.filter_map(|(row, _)| Some(format!("{}\n", text(&self.diff, row)?)));
            text.collect::<String>().into()
        })
    }

    /// Refuses `lines` unless they are in the new version of `path`, as far as that can be told at
    /// once.
    pub(crate) fn check_lines(&self, path: &Path, lines: Lines) -> Result<(), String> {
        if self.rev.is_none() {
            return crate::instance::check_new_lines(&self.repo, None, path, lines);
        }
        match self.new_text(path) {
            Some(text) => lines.check(&text, &format!("the new version of {}", path.display())),
            None => Ok(()),
        }
    }

    /// Moves the comments waiting for the agent on the shown file of the work tree to where their
    /// lines are now.
    pub(super) fn follow_notes(&mut self) {
        let path = self.path().to_path_buf();
        let Some(was) = self.noted_in.get(&path).filter(|_| self.rev.is_none()) else {
            return;
        };
        let Some(now) = self.new_text(&path).map(Version::of) else {
            return;
        };
        if *was == now {
            return;
        }
        let shift = was.shift_to(&now);
        for note in self.for_agent.iter_mut().filter(|note| note.path == path) {
            if let Some(lines) = &mut note.new {
                *lines = shift.lines(*lines);
            }
        }
        self.noted_in.insert(path, now);
    }

    /// Moves the highlights of the shown file, whose diff was computed again, to where their lines
    /// are now. Bookmarks are found by their text.
    pub(super) fn follow_marks(&mut self) {
        self.follow_notes();
        let path = self.path().to_path_buf();
        let here = |mark: &Mark| mark.path == path && mark.bookmark.is_none();
        if !self.marks.iter().any(here) {
            return;
        }
        let Some(now) = self.new_text(&path) else {
            return;
        };
        let now = Version::of(now);
        for mark in self.marks.iter_mut().filter(|mark| here(mark)) {
            let was = self.marked_in.remove(&mark.id);
            let mut trail = Trail::default();
            if let Some((was, been)) = was {
                trail = been;
                if was != now {
                    let shift = |from: &Version| from.shift_to(&now);
                    mark.lines = trail.follow(&was, mark.lines, &now, shift);
                }
            }
            self.marked_in.insert(mark.id, (now.clone(), trail));
        }
    }

    /// What is at the top of the view. Nothing is when that is in another file, above or below
    /// the shown one, or above its first row.
    pub(super) fn top(&self) -> Top {
        let top = self.lines.logical_scroll_top();
        // The list's top is in the shown file, not in another above or below it.
        let at = (self
            .first_item()
            .and_then(|first| top.item_ix.checked_sub(first)))
        .filter(|&at| self.all.is_none() || at < self.items.len());
        let above = at.map_or(&[][..], |at| &self.items[..self.items.len().min(at + 1)]);
        let row = (above.iter().enumerate().rev()).find_map(|(item, shown)| {
            let row = match shown {
                Item::Row(row) => Some(*row),
                Item::Fold(rows) => Some(rows.start),
                Item::Pair(left, right) => left.or(*right),
                _ => None,
            };
            Some((row?, above.len() - 1 - item))
        });
        Top {
            row: row.map(|(row, _)| row),
            below: row.map_or(0, |(_, below)| below),
            offset: top.offset_in_item,
        }
    }

    /// Lays the list out again with `top` at the top of the view.
    pub(super) fn lay_out_at(&mut self, top: Top) {
        self.lay_out_from_top();
        self.others_changed();
        let first = self.first_item().unwrap_or(0);
        if let Some(&item) = top.row.and_then(|row| self.item_of_row.get(row)) {
            // As far below the row as there still is something between it and the next one.
            let between = self.items[item + 1..]
                .iter()
                .take_while(|item| !matches!(item, Item::Row(_) | Item::Pair(..) | Item::Fold(_)));
            let below = top.below.min(between.count());
            let offset_in_item = match below == top.below {
                true => top.offset,
                false => px(0.),
            };
            self.lines.scroll_to(ListOffset {
                item_ix: first + item + below,
                offset_in_item,
            });
        }
    }

    /// Keeps the reader where they were in `was`, the diff of the shown file before it was
    /// computed again, with `top` at the top of the view: the cursor on its line, what was
    /// selected or unfolded, and an open comment box with the keys in it.
    pub(super) fn stay(&mut self, was: &Diff, mut top: Top, cx: &mut Context<Self>) {
        self.close_hover(cx);
        let now = &self.diff;
        let anchor = self.anchor.and_then(|anchor| {
            let rows = anchor.min(self.cursor)..anchor.max(self.cursor) + 1;
            let to = same_rows(was, rows.clone(), now)?;
            Some((
                to.start + anchor - rows.start,
                to.start + self.cursor - rows.start,
            ))
        });
        let drafting = self.drafting.clone().map(|rows| match rows.is_empty() {
            true => (rows, true),
            false => match same_rows(was, rows.clone(), now) {
                Some(rows) => (rows, true),
                None => {
                    let ends = [rows.start, rows.end - 1].map(|row| row_for(was, row, now));
                    (ends[0].min(ends[1])..ends[0].max(ends[1]) + 1, false)
                }
            },
        });
        let unfolded = (self.unfolded.iter()).filter_map(|rows| {
            let ends = [rows.start, rows.end.checked_sub(1)?].map(|row| same_row(was, row, now));
            let (start, end) = (ends[0]?, ends[1]?);
            (start <= end).then_some(start..end + 1)
        });
        let unfolded = unfolded.collect();
        // The caret, and text selected within lines, stay only in the same text.
        let on = same_row(was, self.cursor, now);
        let cursor = on.unwrap_or_else(|| row_for(was, self.cursor, now));
        top.row = top.row.map(|row| row_for(was, row, now));
        self.unfolded = unfolded;
        self.caret.take_if(|_| on.is_none());
        self.columns.take_if(|_| anchor.is_none());
        (self.anchor, self.cursor) = match anchor {
            Some((anchor, cursor)) => (Some(anchor), cursor),
            None => (None, cursor),
        };
        if let Some((rows, same)) = drafting {
            self.put_draft_on(&rows);
            self.drafting = Some(rows);
            if !same {
                self.notice = Some("the lines your comment is on changed".into());
            }
        }
        self.lay_out_at(top);
        self.unfold_cursor(top);
    }

    /// Unfolds the cursor's row, when it is in a fold, with `top` at the top of the view.
    fn unfold_cursor(&mut self, top: Top) {
        let item = self.item_of_row.get(self.cursor);
        if let Some(Item::Fold(rows)) = item.and_then(|&item| self.items.get(item)).cloned() {
            self.unfolded.push(rows);
            self.lay_out_at(top);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The row of the line `line`.
    fn row(diff: &Diff, line: &str) -> usize {
        (0..diff.rows.len())
            .find(|row| text(diff, *row) == Some(line))
            .unwrap()
    }

    #[test]
    fn a_line_is_found_again_where_it_moved_to() {
        let old = "a\nb\nc\nd\ne\n";
        let was = Diff::lines(old, "a\nb\nnew\nother\nc\nd\ne\n");
        let now = Diff::lines(old, "top\na\nb\nnew\nother\nc\nd\ne\n");
        for line in ["a", "new", "other", "e"] {
            let at = same_row(&was, row(&was, line), &now);
            assert_eq!(at, Some(row(&now, line)), "{line}");
        }
        let rows = row(&was, "b")..row(&was, "c") + 1;
        let to = row(&now, "b")..row(&now, "c") + 1;
        assert_eq!(same_rows(&was, rows.clone(), &now), Some(to));
        // One of them is another line now.
        let now = Diff::lines(old, "a\nb\nnew\nelse\nc\nd\ne\n");
        assert_eq!(same_rows(&was, rows, &now), None);
        assert_eq!(same_row(&was, row(&was, "other"), &now), None);
        assert_eq!(row_for(&was, row(&was, "other"), &now), row(&now, "else"));
    }

    #[test]
    fn a_row_past_the_end_is_the_last_one() {
        let was = Diff::lines("a\n", "a\nb\nc\n");
        let now = Diff::lines("a\n", "a\nx\n");
        assert_eq!(row_for(&was, row(&was, "c"), &now), now.rows.len() - 1);
        assert_eq!(row_for(&was, 0, &Diff::lines("", "")), 0);
    }
}
