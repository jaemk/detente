//! Line diffs of a file between two versions (WORKSP-8), laid out as one unified text: every
//! line of both versions in order, removed lines before the lines that replace them.

use std::ops::Range;

use similar::{Algorithm, DiffOp, capture_diff_slices};

/// A line of a unified diff, with its 1-based line numbers in the old and new versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Same { old: usize, new: usize },
    Removed { old: usize },
    Added { new: usize },
}

/// Whether a run of rows was removed or added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Removed,
    Added,
}

/// Two versions of a text as a unified diff.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Diff {
    /// The rows' lines, joined by line breaks.
    pub text: String,
    /// One row per line of `text`.
    pub rows: Vec<Row>,
    /// The byte range in `text` of each row, without its line break.
    pub spans: Vec<Range<usize>>,
}

impl Diff {
    /// The diff of `old` to `new` by lines.
    pub fn lines(old: &str, new: &str) -> Diff {
        let old: Vec<&str> = old.lines().collect();
        let new: Vec<&str> = new.lines().collect();
        let mut diff = Diff::default();
        for op in capture_diff_slices(Algorithm::Patience, &old, &new) {
            match op {
                DiffOp::Equal {
                    old_index,
                    new_index,
                    len,
                } => {
                    for i in 0..len {
                        let row = Row::Same {
                            old: old_index + i + 1,
                            new: new_index + i + 1,
                        };
                        diff.push(row, old[old_index + i]);
                    }
                }
                DiffOp::Delete {
                    old_index, old_len, ..
                } => diff.removed(&old, old_index, old_len),
                DiffOp::Insert {
                    new_index, new_len, ..
                } => diff.added(&new, new_index, new_len),
                DiffOp::Replace {
                    old_index,
                    old_len,
                    new_index,
                    new_len,
                } => {
                    diff.removed(&old, old_index, old_len);
                    diff.added(&new, new_index, new_len);
                }
            }
        }
        diff
    }

    fn removed(&mut self, old: &[&str], at: usize, len: usize) {
        for (i, line) in old.iter().enumerate().skip(at).take(len) {
            self.push(Row::Removed { old: i + 1 }, line);
        }
    }

    fn added(&mut self, new: &[&str], at: usize, len: usize) {
        for (i, line) in new.iter().enumerate().skip(at).take(len) {
            self.push(Row::Added { new: i + 1 }, line);
        }
    }

    fn push(&mut self, row: Row, line: &str) {
        if !self.rows.is_empty() {
            self.text.push('\n');
        }
        let start = self.text.len();
        self.text.push_str(line);
        self.spans.push(start..self.text.len());
        self.rows.push(row);
    }

    /// The runs of removed or added rows: each run's kind, rows, and byte range in `text`.
    pub fn changes(&self) -> Vec<(Change, Range<usize>, Range<usize>)> {
        let mut out: Vec<(Change, Range<usize>, Range<usize>)> = Vec::new();
        for (i, row) in self.rows.iter().enumerate() {
            let change = match row {
                Row::Same { .. } => continue,
                Row::Removed { .. } => Change::Removed,
                Row::Added { .. } => Change::Added,
            };
            match out.last_mut() {
                Some((kind, rows, bytes)) if *kind == change && rows.end == i => {
                    rows.end = i + 1;
                    bytes.end = self.spans[i].end;
                }
                _ => out.push((change, i..i + 1, self.spans[i].clone())),
            }
        }
        out
    }

    /// How many lines were removed and added.
    pub fn counts(&self) -> (usize, usize) {
        self.rows.iter().fold((0, 0), |(r, a), row| match row {
            Row::Same { .. } => (r, a),
            Row::Removed { .. } => (r + 1, a),
            Row::Added { .. } => (r, a + 1),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaced_lines_come_before_their_replacements() {
        let diff = Diff::lines("a\nb\nc\nd\n", "a\nB\nc\nd\ne");
        assert_eq!(diff.text, "a\nb\nB\nc\nd\ne");
        assert_eq!(
            diff.rows,
            [
                Row::Same { old: 1, new: 1 },
                Row::Removed { old: 2 },
                Row::Added { new: 2 },
                Row::Same { old: 3, new: 3 },
                Row::Same { old: 4, new: 4 },
                Row::Added { new: 5 },
            ]
        );
        assert_eq!(diff.spans[2], 4..5);
        assert_eq!(
            diff.changes(),
            [
                (Change::Removed, 1..2, 2..3),
                (Change::Added, 2..3, 4..5),
                (Change::Added, 5..6, 10..11),
            ]
        );
        assert_eq!(diff.counts(), (1, 2));
    }

    #[test]
    fn runs_join_and_crlf_is_dropped() {
        let diff = Diff::lines("x\r\ny\r\nz\r\n", "z\r\n");
        assert_eq!(diff.text, "x\ny\nz");
        assert_eq!(diff.changes(), [(Change::Removed, 0..2, 0..3)]);
        assert_eq!(diff.counts(), (2, 0));
    }

    #[test]
    fn new_and_deleted_files() {
        let added = Diff::lines("", "one\ntwo\n");
        assert_eq!(added.rows, [Row::Added { new: 1 }, Row::Added { new: 2 }]);
        assert_eq!(added.counts(), (0, 2));
        let same = Diff::lines("one\n", "one\n");
        assert!(same.changes().is_empty());
        assert_eq!(Diff::lines("", ""), Diff::default());
    }
}
