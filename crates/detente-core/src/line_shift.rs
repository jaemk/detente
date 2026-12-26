//! Where the lines of a text are after an edit, for the places kept in it (NAVIGA-3).

use std::ops::Range;

use similar::Algorithm;

use crate::command::Lines;
use crate::diff::shared;

/// What an edit did to the lines of a text, all of them counted from 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineShift {
    /// The runs of lines that others took the place of, in order: which they were, and which took
    /// it. Either may be none.
    changed: Vec<(Range<usize>, Range<usize>)>,
    /// The last line now.
    last: usize,
}

impl LineShift {
    /// The edit that made `after` of `before`.
    pub fn between(before: &str, after: &str) -> LineShift {
        let old: Vec<&str> = before.split('\n').collect();
        let new: Vec<&str> = after.split('\n').collect();
        let same = |(a, b): &(&&str, &&str)| a == b;
        let start = old.iter().zip(&new).take_while(same).count();
        let (rest, now) = (&old[start..], &new[start..]);
        let end = rest.iter().rev().zip(now.iter().rev());
        let end = end.take_while(same).count();
        let (rest, now) = (&rest[..rest.len() - end], &now[..now.len() - end]);
        let mut changed = Vec::new();
        if !in_place(rest, now) {
            // Between the lines both have, and after the last.
            let (mut was, mut is) = (0, 0);
            let kept = shared(Algorithm::Patience, rest, now);
            for (a, b) in kept.into_iter().chain([(rest.len(), now.len())]) {
                if was < a || is < b {
                    changed.push((start + was..start + a, start + is..start + b));
                }
                (was, is) = (a + 1, b + 1);
            }
        }
        // The empty line after a final line break is none to go to.
        let ended = new.len() > 1 && new.ends_with(&[""]);
        LineShift {
            changed,
            last: new.len() - 1 - usize::from(ended),
        }
    }

    /// This edit of a part of a text as one of the whole, where `above` lines are over the part and
    /// `last` is the last line now.
    pub fn within(self, above: usize, last: usize) -> LineShift {
        let down = |lines: Range<usize>| lines.start + above..lines.end + above;
        let changed = self.changed.into_iter();
        LineShift {
            changed: changed.map(|(was, is)| (down(was), down(is))).collect(),
            last,
        }
    }

    /// Where `line` went, or when it was deleted, the line now in its place as the error. One among
    /// lines rewritten is still there, by its number in them.
    pub fn line(&self, line: usize) -> Result<usize, usize> {
        let before = self.changed.iter().take_while(|(was, _)| was.start <= line);
        let Some((was, is)) = before.last() else {
            return Ok(line);
        };
        if line >= was.end {
            return Ok(line - was.end + is.end);
        }
        match is.is_empty() {
            true => Err(is.start.min(self.last)),
            false => Ok((is.start + line - was.start).min(is.end - 1)),
        }
    }

    /// The line nearest to where `line` went.
    pub fn nearest(&self, line: usize) -> usize {
        self.line(line).unwrap_or_else(|instead| instead)
    }

    /// Where `lines` went, those deleted left out: the line now in their place when all were.
    pub fn lines(&self, lines: Lines) -> Lines {
        let is = |line: usize| self.line(line - 1).ok().map(|line| line + 1);
        let mut left = (lines.start.max(1)..=lines.end).filter_map(is);
        let Some(start) = left.next() else {
            let line = self.nearest(lines.start.max(1) - 1) + 1;
            return Lines {
                start: line,
                end: line,
            };
        };
        Lines {
            start,
            end: left.next_back().unwrap_or(start),
        }
    }
}

/// Whether each of the lines `old` was changed where it is, or not at all: there are as many in
/// `new`, and no more of them are found elsewhere than there. Indenting lines makes some of them
/// what the ones after or before them were.
fn in_place(old: &[&str], new: &[&str]) -> bool {
    old.len() == new.len() && {
        let there = old.iter().zip(new).filter(|(a, b)| a.trim() == b.trim());
        there.count() >= shared(Algorithm::Patience, old, new).len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where each line of `before` is in `after`: `-` and the line in its place for one deleted.
    fn went(before: &str, after: &str) -> String {
        let shift = LineShift::between(before, after);
        let lines = 0..before.lines().count();
        let went = lines.map(|line| match shift.line(line) {
            Ok(at) => at.to_string(),
            Err(at) => format!("-{at}"),
        });
        went.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn lines_added_and_deleted_shift_those_after() {
        assert_eq!(went("a\nb\nc\n", "a\nb\nc\n"), "0 1 2");
        assert_eq!(went("a\nb\nc\n", "x\na\nb\nc\n"), "1 2 3");
        assert_eq!(went("a\nb\nc\n", "a\nx\ny\nb\nc\n"), "0 3 4");
        assert_eq!(went("a\nb\nc\n", "a\nb\nc\nx\n"), "0 1 2");
        assert_eq!(went("a\nb\nc\nd\n", "a\nd\n"), "0 -1 -1 1");
        assert_eq!(went("a\nb\nc\n", "a\nb\n"), "0 1 -1", "to the last line");
        assert_eq!(went("a\nb\nc", "a\nb"), "0 1 -1");
        assert_eq!(went("a\nb\n", ""), "-0 -0", "an empty line is left");
        assert_eq!(went("", "a\nb\n"), "");
        // In two places at once, as a formatter or a checkout does.
        assert_eq!(went("a\nb\nc\nd\ne\n", "x\na\nb\nd\ne\n"), "1 2 -3 3 4");
    }

    #[test]
    fn a_range_keeps_the_lines_left_of_it() {
        let to = |before: &str, after: &str, start, end| {
            let went = LineShift::between(before, after).lines(Lines { start, end });
            went.to_string()
        };
        assert_eq!(to("a\nb\nc\n", "x\na\nb\nc\n", 2, 3), "3-4");
        assert_eq!(
            to("a\nb\nc\n", "a\nb\nx\nc\n", 2, 3),
            "2-4",
            "one put in it"
        );
        assert_eq!(
            to("a\nb\nc\nd\n", "a\nc\nd\n", 2, 3),
            "2",
            "its first deleted"
        );
        assert_eq!(
            to("a\nb\nc\nd\n", "a\nb\nd\n", 2, 3),
            "2",
            "its last deleted"
        );
        assert_eq!(
            to("a\nb\nc\nd\n", "a\nd\n", 2, 3),
            "2",
            "the line in their place"
        );
        assert_eq!(to("a\nb\nc\n", "a\n", 2, 3), "1");
    }

    #[test]
    fn lines_like_the_ones_beside_them_are_told_apart() {
        // Both start with what the line before or after them does.
        assert_eq!(went("ab\nac\nad\n", "ab\nad\n"), "0 -1 1");
        let (one, two) = ("    foo();\n", "    bar();\n");
        assert_eq!(went(two, &format!("{one}{two}")), "1");
        assert_eq!(went(&format!("{two}{one}"), one), "-0 0");
        assert_eq!(went("  }\n}\nx\n", "}\nx\n"), "-0 0 1");
    }

    #[test]
    fn lines_rewritten_stay_where_they_are() {
        assert_eq!(went("a\nb\nc\n", "a\nx\nc\n"), "0 1 2");
        assert_eq!(went("a\nb\nc\nd\n", "a\nb c\nd\n"), "0 1 1 2", "joined");
        assert_eq!(went("a\nb c\nd\n", "a\nb\nc\nd\n"), "0 1 3", "broken");
        assert_eq!(went("a1\n}\na2\n}\n", "b1\n}\nb2\n}\n"), "0 1 2 3");
        // Indented, the third is what the fourth was.
        let block = "  if x {\n    y\n  }\n}\n";
        let indented = "    if x {\n      y\n    }\n  }\n";
        assert_eq!(went(block, indented), "0 1 2 3");
        assert_eq!(went(indented, block), "0 1 2 3");
        assert_eq!(went("a\r\nb\r\n", "a\nb\n"), "0 1");
        // As many lines as before, but others: one deleted, one added.
        assert_eq!(went("a\nb\nc\nd\n", "b\nc\nx\nd\n"), "-0 0 1 3");
    }
}
