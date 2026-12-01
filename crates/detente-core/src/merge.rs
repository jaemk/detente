//! Three-way merge of a base text and two sides, by lines, with a finer word-level pass (the
//! magic wand, CONFLI-3) for the regions that conflict by lines.

use similar::{Algorithm, DiffOp, capture_diff_slices};

/// How a region that both sides could have touched was settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// Only ours changed it.
    Ours,
    /// Only theirs changed it.
    Theirs,
    /// Both made the same change.
    Both,
    /// Both changed it, in places that don't overlap word by word (CONFLI-3).
    Combined,
}

/// One region of a merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chunk {
    /// Text neither side changed.
    Unchanged(String),
    /// Text one or both sides changed, merged without a conflict; `base` is what it replaced.
    Resolved {
        text: String,
        base: String,
        how: How,
    },
    /// Text both sides changed differently.
    Conflict(Conflict),
}

/// The three versions of a conflicting region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub base: String,
    pub ours: String,
    pub theirs: String,
}

impl Conflict {
    /// The word-level merge of the three versions, when it has no conflicts (CONFLI-3).
    pub fn combine(&self) -> Option<String> {
        merge(&words(&self.base), &words(&self.ours), &words(&self.theirs)).text()
    }
}

/// A merge result: the file as a sequence of chunks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merge {
    pub chunks: Vec<Chunk>,
}

impl Merge {
    /// Merges by lines; regions both sides changed differently are conflicts.
    pub fn lines(base: &str, ours: &str, theirs: &str) -> Merge {
        merge(&lines(base), &lines(ours), &lines(theirs))
    }

    /// Settles every conflict that merges cleanly word by word (CONFLI-3).
    pub fn magic_wand(self) -> Merge {
        let chunks = self
            .chunks
            .into_iter()
            .map(|chunk| match chunk {
                Chunk::Conflict(c) => match c.combine() {
                    Some(text) => Chunk::Resolved {
                        text,
                        base: c.base,
                        how: How::Combined,
                    },
                    None => Chunk::Conflict(c),
                },
                other => other,
            })
            .collect();
        Merge { chunks }
    }

    pub fn conflicts(&self) -> impl Iterator<Item = &Conflict> {
        self.chunks.iter().filter_map(|c| match c {
            Chunk::Conflict(c) => Some(c),
            _ => None,
        })
    }

    /// The merged text, when nothing conflicts.
    pub fn text(&self) -> Option<String> {
        let mut out = String::new();
        for chunk in &self.chunks {
            match chunk {
                Chunk::Unchanged(text) | Chunk::Resolved { text, .. } => out.push_str(text),
                Chunk::Conflict(_) => return None,
            }
        }
        Some(out)
    }

    /// The merged text with each conflict written as `diff3`-style markers.
    pub fn text_with_markers(&self, ours_label: &str, theirs_label: &str) -> String {
        let mut out = String::new();
        let marker = |out: &mut String, m: &str, label: &str| {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(m);
            if !label.is_empty() {
                out.push(' ');
                out.push_str(label);
            }
            out.push('\n');
        };
        for chunk in &self.chunks {
            match chunk {
                Chunk::Unchanged(text) | Chunk::Resolved { text, .. } => out.push_str(text),
                Chunk::Conflict(c) => {
                    marker(&mut out, "<<<<<<<", ours_label);
                    out.push_str(&c.ours);
                    marker(&mut out, "|||||||", "base");
                    out.push_str(&c.base);
                    marker(&mut out, "=======", "");
                    out.push_str(&c.theirs);
                    marker(&mut out, ">>>>>>>", theirs_label);
                }
            }
        }
        out
    }
}

/// Lines, each with its line ending.
fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// Runs of word characters, runs of whitespace, and single other characters.
fn words(text: &str) -> Vec<&str> {
    #[derive(PartialEq)]
    enum Class {
        Word,
        Space,
        Other,
    }
    let class = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            Class::Word
        } else if c.is_whitespace() {
            Class::Space
        } else {
            Class::Other
        }
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut prev: Option<Class> = None;
    for (i, c) in text.char_indices() {
        let k = class(c);
        let joins = matches!(&prev, Some(p) if *p == k && k != Class::Other);
        if !joins && i > start {
            out.push(&text[start..i]);
            start = i;
        }
        prev = Some(k);
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// A side's change: base tokens `start..end` replaced by the side's tokens `repl`.
#[derive(Debug, Clone)]
struct Change {
    start: usize,
    end: usize,
    repl: std::ops::Range<usize>,
}

fn changes(base: &[&str], side: &[&str]) -> Vec<Change> {
    let mut out: Vec<Change> = Vec::new();
    for op in capture_diff_slices(Algorithm::Myers, base, side) {
        let (start, end, repl) = match op {
            DiffOp::Equal { .. } => continue,
            DiffOp::Delete {
                old_index,
                old_len,
                new_index,
            } => (old_index, old_index + old_len, new_index..new_index),
            DiffOp::Insert {
                old_index,
                new_index,
                new_len,
            } => (old_index, old_index, new_index..new_index + new_len),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => (
                old_index,
                old_index + old_len,
                new_index..new_index + new_len,
            ),
        };
        match out.last_mut() {
            Some(last) if last.end == start && last.repl.end == repl.start => {
                last.end = end;
                last.repl.end = repl.end;
            }
            _ => out.push(Change { start, end, repl }),
        }
    }
    out
}

/// A side's text over base `start..end`, given the side's changes inside that range.
fn side_text(base: &[&str], side: &[&str], changes: &[Change], start: usize, end: usize) -> String {
    let mut out = String::new();
    let mut pos = start;
    for c in changes {
        out.extend(base[pos..c.start].iter().copied());
        out.extend(side[c.repl.clone()].iter().copied());
        pos = c.end;
    }
    out.extend(base[pos..end].iter().copied());
    out
}

fn merge(base: &[&str], ours: &[&str], theirs: &[&str]) -> Merge {
    let a = changes(base, ours);
    let b = changes(base, theirs);
    let (mut i, mut j, mut pos) = (0, 0, 0);
    let mut chunks = Vec::new();
    loop {
        let start = match (a.get(i), b.get(j)) {
            (None, None) => break,
            (Some(x), None) => x.start,
            (None, Some(y)) => y.start,
            (Some(x), Some(y)) => x.start.min(y.start),
        };
        if pos < start {
            chunks.push(Chunk::Unchanged(base[pos..start].concat()));
        }
        // Grow the region while either side has a change overlapping or touching it.
        let (i0, j0) = (i, j);
        let mut end = start;
        loop {
            let mut grew = false;
            while let Some(x) = a.get(i).filter(|x| x.start <= end) {
                end = end.max(x.end);
                i += 1;
                grew = true;
            }
            while let Some(y) = b.get(j).filter(|y| y.start <= end) {
                end = end.max(y.end);
                j += 1;
                grew = true;
            }
            if !grew {
                break;
            }
        }
        let ours_text = side_text(base, ours, &a[i0..i], start, end);
        let theirs_text = side_text(base, theirs, &b[j0..j], start, end);
        let base_text = base[start..end].concat();
        chunks.push(if i0 == i {
            Chunk::Resolved {
                text: theirs_text,
                base: base_text,
                how: How::Theirs,
            }
        } else if j0 == j {
            Chunk::Resolved {
                text: ours_text,
                base: base_text,
                how: How::Ours,
            }
        } else if ours_text == theirs_text {
            Chunk::Resolved {
                text: ours_text,
                base: base_text,
                how: How::Both,
            }
        } else {
            Chunk::Conflict(Conflict {
                base: base_text,
                ours: ours_text,
                theirs: theirs_text,
            })
        });
        pos = end;
    }
    if pos < base.len() {
        chunks.push(Chunk::Unchanged(base[pos..].concat()));
    }
    Merge { chunks }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_split_by_class() {
        assert_eq!(
            words("let x_1 = f(a, b);\n"),
            [
                "let", " ", "x_1", " ", "=", " ", "f", "(", "a", ",", " ", "b", ")", ";", "\n"
            ]
        );
        assert_eq!(words(""), Vec::<&str>::new());
    }

    #[test]
    fn one_sided_and_identical_changes_resolve() {
        let base = "a\nb\nc\nd\n";
        let m = Merge::lines(base, "A\nb\nc\nd\n", "a\nb\nc\nD\n");
        assert_eq!(m.text().unwrap(), "A\nb\nc\nD\n");
        let hows: Vec<_> = m
            .chunks
            .iter()
            .filter_map(|c| match c {
                Chunk::Resolved { how, .. } => Some(*how),
                _ => None,
            })
            .collect();
        assert_eq!(hows, [How::Ours, How::Theirs]);

        let m = Merge::lines(base, "a\nX\nc\nd\n", "a\nX\nc\nd\n");
        assert_eq!(m.text().unwrap(), "a\nX\nc\nd\n");
        assert!(matches!(
            m.chunks[1],
            Chunk::Resolved { how: How::Both, .. }
        ));
    }

    #[test]
    fn unchanged_sides_merge_to_base() {
        let m = Merge::lines("a\nb\n", "a\nb\n", "a\nb\n");
        assert_eq!(m.chunks, [Chunk::Unchanged("a\nb\n".into())]);
        assert_eq!(Merge::lines("", "", "").chunks, []);
    }

    #[test]
    fn overlapping_changes_conflict() {
        let m = Merge::lines("a\nb\nc\n", "a\nours\nc\n", "a\ntheirs\nc\n");
        assert_eq!(
            m.conflicts().collect::<Vec<_>>(),
            [&Conflict {
                base: "b\n".into(),
                ours: "ours\n".into(),
                theirs: "theirs\n".into(),
            }]
        );
        assert_eq!(m.text(), None);
        assert_eq!(
            m.text_with_markers("HEAD", "topic"),
            "a\n<<<<<<< HEAD\nours\n||||||| base\nb\n=======\ntheirs\n>>>>>>> topic\nc\n"
        );
    }

    #[test]
    fn adjacent_line_changes_conflict_by_lines() {
        // Touching changes from different sides are one region, as in git.
        let m = Merge::lines("a\nb\n", "A\nb\n", "a\nB\n");
        assert_eq!(m.conflicts().count(), 1);
    }

    #[test]
    fn magic_wand_combines_non_overlapping_word_changes() {
        let base = "fn f(a: u32, b: u32) -> u32 {\n";
        let ours = "fn f(a: u64, b: u32) -> u32 {\n";
        let theirs = "fn f(a: u32, b: u32) -> u64 {\n";
        let m = Merge::lines(base, ours, theirs);
        assert_eq!(m.conflicts().count(), 1);
        let m = m.magic_wand();
        assert_eq!(m.text().unwrap(), "fn f(a: u64, b: u32) -> u64 {\n");
        assert!(matches!(
            m.chunks[0],
            Chunk::Resolved {
                how: How::Combined,
                ..
            }
        ));
    }

    #[test]
    fn magic_wand_leaves_real_conflicts() {
        let m = Merge::lines("x = 1\n", "x = 2\n", "x = 3\n").magic_wand();
        assert_eq!(m.conflicts().count(), 1);
    }

    #[test]
    fn insertions_at_the_same_point_conflict_unless_equal() {
        let m = Merge::lines("a\n", "a\nb\n", "a\nc\n");
        assert_eq!(m.conflicts().count(), 1);
        let m = Merge::lines("a\n", "a\nb\n", "a\nb\n");
        assert_eq!(m.text().unwrap(), "a\nb\n");
    }

    #[test]
    fn deletion_on_one_side() {
        let m = Merge::lines("a\nb\nc\n", "a\nc\n", "a\nb\nc\nd\n");
        assert_eq!(m.text().unwrap(), "a\nc\nd\n");
    }
}
