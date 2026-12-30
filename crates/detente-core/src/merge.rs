//! Three-way merge of a base text and two sides, by lines, with a finer word-level pass (the
//! magic wand, CONFLI-3) for the regions that conflict by lines.

use similar::Algorithm;

use crate::diff::shared;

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
    /// The word-level merge of the three versions, when it has no conflicts (CONFLI-3). Text
    /// only one side has, where the base has none, is not merged: these are the lines that
    /// differ in text both sides added, and may have been left out of the other on purpose.
    pub fn combine(&self) -> Option<String> {
        if self.base.is_empty() && self.ours.is_empty() != self.theirs.is_empty() {
            return None;
        }
        merge(&words(&self.base), &words(&self.ours), &words(&self.theirs)).text()
    }
}

/// A merge result: the file as a sequence of chunks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merge {
    pub chunks: Vec<Chunk>,
}

impl Merge {
    /// Merges by lines; regions both sides changed differently are conflicts. Where both added
    /// text, only what differs in it is.
    pub fn lines(base: &str, ours: &str, theirs: &str) -> Merge {
        let merged = merge(&lines(base), &lines(ours), &lines(theirs));
        let chunks = (merged.chunks.into_iter())
            .flat_map(|chunk| match chunk {
                Chunk::Conflict(c) if c.base.is_empty() => {
                    added(&lines(&c.ours), &lines(&c.theirs))
                }
                chunk => vec![chunk],
            })
            .collect();
        Merge { chunks }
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
        self.text_with_markers_of(crate::conflict::MARKER_SIZE, ours_label, theirs_label)
    }

    /// [`Self::text_with_markers`], each of `size` characters.
    pub(crate) fn text_with_markers_of(
        &self,
        size: usize,
        ours_label: &str,
        theirs_label: &str,
    ) -> String {
        let mut out = String::new();
        let marker = |out: &mut String, m: &str, label: &str| {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&m.repeat(size));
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
                    marker(&mut out, "<", ours_label);
                    out.push_str(&c.ours);
                    marker(&mut out, "|", "base");
                    out.push_str(&c.base);
                    marker(&mut out, "=", "");
                    out.push_str(&c.theirs);
                    marker(&mut out, ">", theirs_label);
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

/// Runs of word characters, runs of whitespace, and single other characters. A number of several
/// parts, such as a version or a date, is one word: parts of two of them make one nobody wrote.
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
        let k = match joins_number(&text[start..i], &text[i..]) {
            true => Class::Word,
            false => class(c),
        };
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

/// Whether the character `rest` starts with joins a part to `number`, a word before it: `.`, `-`, or
/// `:` with a digit after it (`1.2.3`, `2026-12-26`), or `.`, `-`, or `+` with a letter when the
/// number has a dot already (`1.2.3-rc.1`).
fn joins_number(number: &str, rest: &str) -> bool {
    let digit = |text: &str| text.starts_with(|c: char| c.is_ascii_digit());
    let part = rest.get(1..).unwrap_or_default();
    match rest.as_bytes().first() {
        _ if !digit(number.strip_prefix('v').unwrap_or(number)) => false,
        Some(b'.' | b'-' | b':') if digit(part) => true,
        Some(b'.' | b'-' | b'+') => number.contains('.') && part.starts_with(char::is_alphanumeric),
        _ => false,
    }
}

/// A side's change: base tokens `start..end` replaced by the side's tokens `repl`.
#[derive(Debug, Clone)]
struct Change {
    start: usize,
    end: usize,
    repl: std::ops::Range<usize>,
}

/// The changes from `base` to `side`: what lies between the runs of tokens they share, where git
/// has it (see [`compact`]).
fn changes(base: &[&str], side: &[&str]) -> Vec<Change> {
    let (mut old_changed, mut new_changed) = (vec![true; base.len()], vec![true; side.len()]);
    for (old, new) in shared(Algorithm::Myers, base, side) {
        old_changed[old] = false;
        new_changed[new] = false;
    }
    compact(base, &mut old_changed, &gaps(&new_changed));
    compact(side, &mut new_changed, &gaps(&old_changed));

    let mut out = Vec::new();
    let (mut old, mut new) = (0, 0);
    let kept = |changed: Vec<bool>| (0..changed.len()).filter(move |&i| !changed[i]);
    // The end of both, as one more pair, closes the last change.
    let pairs = kept(old_changed)
        .zip(kept(new_changed))
        .chain([(base.len(), side.len())]);
    for (old_index, new_index) in pairs {
        if old_index > old || new_index > new {
            out.push(Change {
                start: old,
                end: old_index,
                repl: new..new_index,
            });
        }
        old = old_index + 1;
        new = new_index + 1;
    }
    out
}

/// Whether there are changed tokens before each kept one, and after the last.
fn gaps(changed: &[bool]) -> Vec<bool> {
    let mut out = vec![false];
    for &changed in changed {
        match out.last_mut() {
            Some(gap) if changed => *gap = true,
            _ => out.push(false),
        }
    }
    out
}

/// Moves each run of changed tokens to where git has it (`xdl_change_compact`). A run whose last
/// token is the same as the one before it can as well be a token higher: a deleted paragraph can
/// start with the blank line above it or end with the one below. Runs that meet are one. A run
/// ends as low as it can, or level with a change in the other text, whose [`gaps`] are `other`.
/// Without this, two versions that replaced the same lines can seem to have changed separate
/// ones.
fn compact(tokens: &[&str], changed: &mut [bool], other: &[bool]) {
    let len = tokens.len();
    // The run looked at, and how many kept tokens there are before it.
    let (mut start, mut end, mut kept) = (0, 0, 0);
    loop {
        while end < len && changed[end] {
            end += 1;
        }
        let mut size = 0;
        while end - start > size {
            size = end - start;
            while start > 0 && tokens[start - 1] == tokens[end - 1] {
                (start, end, kept) = (start - 1, end - 1, kept - 1);
                (changed[start], changed[end]) = (true, false);
                while start > 0 && changed[start - 1] {
                    start -= 1;
                }
            }
            let mut level = other[kept].then_some(end);
            while end < len && tokens[start] == tokens[end] {
                (changed[start], changed[end]) = (false, true);
                (start, end, kept) = (start + 1, end + 1, kept + 1);
                while end < len && changed[end] {
                    end += 1;
                }
                if other[kept] {
                    level = Some(end);
                }
            }
            if end - start > size {
                continue;
            }
            while level.is_some_and(|level| end > level) {
                (start, end, kept) = (start - 1, end - 1, kept - 1);
                (changed[start], changed[end]) = (true, false);
            }
        }
        if end >= len {
            return;
        }
        (start, end, kept) = (end + 1, end + 1, kept + 1);
    }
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

/// As many lines between two conflicts, or fewer, are part of one conflict when both sides added
/// them, as `git merge-file` has it.
const BETWEEN_CONFLICTS: usize = 3;

/// The lines both sides added in one place, which differ: a conflict for each place they do, and
/// the lines between, which both have, settled.
fn added(ours: &[&str], theirs: &[&str]) -> Vec<Chunk> {
    // The runs of lines both have: where each starts in ours and in theirs, and its length.
    let mut runs: Vec<(usize, usize, usize)> = Vec::new();
    for (i, j) in shared(Algorithm::Myers, ours, theirs) {
        match runs.last_mut() {
            Some((a, b, n)) if *a + *n == i && *b + *n == j => *n += 1,
            _ => runs.push((i, j, 1)),
        }
    }
    let ends = (ours.len(), theirs.len());
    runs.retain(|&(i, j, n)| {
        let words = |line: &&str| line.contains(char::is_alphanumeric);
        (i, j) == (0, 0)
            || (i + n, j + n) == ends
            || n > BETWEEN_CONFLICTS && ours[i..i + n].iter().any(words)
    });
    let mut chunks = Vec::new();
    let (mut i, mut j) = (0, 0);
    for (a, b, n) in runs.into_iter().chain([(ends.0, ends.1, 0)]) {
        if a > i || b > j {
            chunks.push(Chunk::Conflict(Conflict {
                base: String::new(),
                ours: ours[i..a].concat(),
                theirs: theirs[j..b].concat(),
            }));
        }
        if n > 0 {
            chunks.push(Chunk::Resolved {
                text: ours[a..a + n].concat(),
                base: String::new(),
                how: How::Both,
            });
        }
        (i, j) = (a + n, b + n);
    }
    chunks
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
        assert_eq!(
            words("v1.2.3-rc.1+7 2026-12-26 1..3 2.max(x.1) \u{e9}1.2"),
            [
                "v1.2.3-rc.1+7",
                " ",
                "2026-12-26",
                " ",
                "1",
                ".",
                ".",
                "3",
                " ",
                "2",
                ".",
                "max",
                "(",
                "x",
                ".",
                "1",
                ")",
                " ",
                "\u{e9}1",
                ".",
                "2"
            ]
        );
    }

    #[test]
    fn lines_both_sides_replaced_are_one_conflict() {
        // Which blank line theirs kept is not known: all it deleted goes with what it changed.
        let ours = "A\n\nb\n\nc\n\nend\n";
        let m = Merge::lines("a\n\nb\n\nc\n\nend\n", ours, "x\n\nend\n");
        let conflict = Conflict {
            base: "a\n\nb\n\nc\n".into(),
            ours: "A\n\nb\n\nc\n".into(),
            theirs: "x\n".into(),
        };
        assert_eq!(
            m.chunks,
            [
                Chunk::Conflict(conflict),
                Chunk::Unchanged("\nend\n".into())
            ]
        );
    }

    #[test]
    fn a_paragraph_moves_to_the_change_it_can_touch() {
        // Both deleted `b`, one with the blank line above it and one with the one below.
        let base = "a\n\nb\n\nc\n";
        let m = Merge::lines(base, "a\n\nc\n", "a\n\nC\n");
        assert_eq!(m.conflicts().count(), 1, "{m:?}");
        // Added text between other text stays what one side added.
        let m = Merge::lines("a\n\nb\n", "a\n\nnew\n\nb\n", "a\n\nb\nlast\n");
        assert_eq!(m.text().unwrap(), "a\n\nnew\n\nb\nlast\n");
    }

    /// The merges of `git merge-file` over random texts of few different lines: where git has no
    /// conflict there is the same text, and where it has one, so is one here.
    #[test]
    fn random_texts_merge_as_git_merges_them() {
        let dir = tempfile::tempdir().unwrap();
        let mut seed = 7_u64;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let mut wrong = Vec::new();
        for _ in 0..300 {
            let line = |k: u64| {
                if k < 3 {
                    "\n".to_owned()
                } else {
                    format!("{k}\n")
                }
            };
            let base: Vec<String> = (0..next(14) + 2).map(|_| line(next(9))).collect();
            let mut side = |name: u64| {
                let mut side = base.clone();
                for _ in 0..next(3) + 1 {
                    let at = next(side.len() as u64 + 1) as usize;
                    let end = (at + next(5) as usize).min(side.len());
                    let new: Vec<String> = (0..next(3)).map(|k| line(name * 10 + k)).collect();
                    side.splice(at..end, new);
                }
                side.concat()
            };
            let (ours, theirs) = (side(1), side(2));
            let base = base.concat();
            for (name, text) in [("base", &base), ("ours", &ours), ("theirs", &theirs)] {
                std::fs::write(dir.path().join(name), text).unwrap();
            }
            let out = std::process::Command::new("git")
                .args(["merge-file", "-p", "ours", "base", "theirs"])
                .current_dir(dir.path())
                .output()
                .unwrap();
            let git = String::from_utf8(out.stdout).unwrap();
            let git = (out.status.code() == Some(0)).then_some(git);
            let own = Merge::lines(&base, &ours, &theirs).text();
            if own != git {
                wrong.push((base, ours, theirs, git, own));
            }
        }
        assert!(wrong.is_empty(), "{}: {:#?}", wrong.len(), wrong.first());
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
        for (base, ours, theirs) in [
            ("x = 1\n", "x = 2\n", "x = 3\n"),
            // Not 0.2.1, nor 2027-12-26.
            (
                "version = \"0.1.0\"\n",
                "version = \"0.1.1\"\n",
                "version = \"0.2.0\"\n",
            ),
            ("on 2026-12-25\n", "on 2026-12-26\n", "on 2027-12-25\n"),
        ] {
            let m = Merge::lines(base, ours, theirs).magic_wand();
            assert_eq!(m.conflicts().count(), 1, "{ours}");
        }
    }

    #[test]
    fn insertions_at_the_same_point_conflict_unless_equal() {
        let m = Merge::lines("a\n", "a\nb\n", "a\nc\n");
        assert_eq!(m.conflicts().count(), 1);
        let m = Merge::lines("a\n", "a\nb\n", "a\nb\n");
        assert_eq!(m.text().unwrap(), "a\nb\n");
    }

    /// The conflicts of `git merge-file` over the texts, each as ours and theirs.
    fn conflicts_of_git(base: &str, ours: &str, theirs: &str) -> Vec<(String, String)> {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in [("ours", ours), ("base", base), ("theirs", theirs)] {
            std::fs::write(dir.path().join(name), text).unwrap();
        }
        let merged = std::process::Command::new("git")
            .args(["merge-file", "-p", "ours", "base", "theirs"])
            .current_dir(dir.path())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        let merged = String::from_utf8(merged.stdout).unwrap();
        let hunks = crate::conflict::parse(&merged).unwrap();
        hunks.into_iter().map(|h| (h.ours, h.theirs)).collect()
    }

    #[test]
    fn text_both_sides_added_conflicts_where_it_differs() {
        let file = |x: &str, y: &str, more: &str| {
            format!("use a;\n\nfn f() {{\n    {x}\n}}\n\nfn g() {{\n    {y}\n}}\n{more}")
        };
        let same = |n: usize| "same\n".repeat(n);
        let cases = [
            // One line, the second function's, a line more at the end, and one side's alone.
            ("", file("1", "2", ""), file("3", "2", "")),
            ("", file("1", "2", ""), file("1", "3", "")),
            ("", file("1", "2", ""), file("1", "2", "end\n")),
            // Few lines between, or none with a word, are in one conflict.
            (
                "",
                format!("a\n{}b\n", same(3)),
                format!("c\n{}d\n", same(3)),
            ),
            (
                "",
                format!("a\n{}b\n", same(4)),
                format!("c\n{}d\n", same(4)),
            ),
            (
                "",
                "a\n}\n\n}\n\n}\nb\n".into(),
                "c\n}\n\n}\n\n}\nd\n".into(),
            ),
            // A block both added in one place of a file.
            (
                "top\nend\n",
                format!("top\n{}end\n", file("1", "2", "")),
                format!("top\n{}end\n", file("3", "2", "")),
            ),
            // Nothing alike.
            ("", "a\nb\n".into(), "c\n".into()),
        ];
        for (base, ours, theirs) in &cases {
            let merge = Merge::lines(base, ours, theirs);
            let found: Vec<_> = (merge.conflicts())
                .map(|c| (c.ours.clone(), c.theirs.clone()))
                .collect();
            assert_eq!(
                found,
                conflicts_of_git(base, ours, theirs),
                "{ours}{theirs}"
            );
            assert_eq!(base_of(&merge), *base);
        }

        let merge = Merge::lines("", &file("1", "2", ""), &file("3", "2", ""));
        assert_eq!(
            merge.chunks[1],
            Chunk::Conflict(Conflict {
                base: String::new(),
                ours: "    1\n".into(),
                theirs: "    3\n".into(),
            })
        );
        for i in [0, 2] {
            let Chunk::Resolved { how, .. } = &merge.chunks[i] else {
                panic!("{:?}", merge.chunks[i]);
            };
            assert_eq!(*how, How::Both);
        }
        // What only one side has is the user's to settle.
        let more = Merge::lines("", "a\n", "a\nb\n").magic_wand();
        assert_eq!(more.conflicts().count(), 1);
    }

    #[test]
    fn the_wand_does_not_panic_on_changes_a_diff_reports_overlapping() {
        let m = Merge::lines("a b\nc\nb a\na b\n", "c\nb a\na\na\n", "a b\na\nb\na b\n");
        assert_eq!(m.magic_wand().conflicts().count(), 1);
    }

    /// A text of up to `max` lines from a small alphabet, so the sides overlap often.
    fn random_text(seed: &mut u64, max: u64) -> String {
        let mut next = |n: u64| {
            *seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (*seed >> 33) % n
        };
        let count = next(max + 1);
        (0..count)
            .map(|_| format!("{}\n", ["a", "b", "c", "a b", "b a"][next(5) as usize]))
            .collect()
    }

    /// The base text a merge covers, put back together from its chunks.
    fn base_of(m: &Merge) -> String {
        m.chunks
            .iter()
            .map(|c| match c {
                Chunk::Unchanged(text) => text.as_str(),
                Chunk::Resolved { base, .. } => base.as_str(),
                Chunk::Conflict(c) => c.base.as_str(),
            })
            .collect()
    }

    #[test]
    fn merges_keep_to_their_invariants() {
        let mut seed = 7;
        for _ in 0..3000 {
            let base = random_text(&mut seed, 6);
            let ours = random_text(&mut seed, 6);
            let theirs = random_text(&mut seed, 6);
            let case = format!("base {base:?} ours {ours:?} theirs {theirs:?}");
            let m = Merge::lines(&base, &ours, &theirs);
            assert_eq!(base_of(&m), base, "the chunks cover the base: {case}");
            if ours == base {
                assert_eq!(m.text().as_ref(), Some(&theirs), "{case}");
            }
            if theirs == base {
                assert_eq!(m.text().as_ref(), Some(&ours), "{case}");
            }
            if ours == theirs {
                assert_eq!(m.text().as_ref(), Some(&ours), "{case}");
            }
            let swapped = Merge::lines(&base, &theirs, &ours);
            assert_eq!(
                m.text(),
                swapped.text(),
                "swapping the sides changes the merge: {case}"
            );
            let wand = m.clone().magic_wand();
            assert_eq!(base_of(&wand), base, "the wand keeps the base: {case}");
            assert!(
                wand.conflicts().count() <= m.conflicts().count(),
                "the wand adds a conflict: {case}"
            );
            if m.text().is_some() {
                assert_eq!(wand, m, "the wand changes a clean merge: {case}");
            }
        }
    }

    #[test]
    fn word_merges_of_any_text_do_not_panic_and_agree_with_each_side() {
        let mut seed = 11;
        let text = |seed: &mut u64| -> String {
            let mut next = |n: u64| {
                *seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (*seed >> 33) % n
            };
            let count = next(12);
            (0..count)
                .map(|_| ["a", "b", " ", "\n", "(", "_", "é"][next(7) as usize])
                .collect()
        };
        for _ in 0..3000 {
            let (base, ours, theirs) = (text(&mut seed), text(&mut seed), text(&mut seed));
            let case = format!("base {base:?} ours {ours:?} theirs {theirs:?}");
            let conflict = Conflict {
                base: base.clone(),
                ours: ours.clone(),
                theirs: theirs.clone(),
            };
            let combined = conflict.combine();
            if base.is_empty() && ours.is_empty() != theirs.is_empty() {
                assert_eq!(combined, None, "{case}");
                continue;
            }
            if ours == base {
                assert_eq!(combined.as_ref(), Some(&theirs), "{case}");
            }
            if theirs == base || ours == theirs {
                assert_eq!(combined.as_ref(), Some(&ours), "{case}");
            }
        }
    }

    #[test]
    fn rewritten_files_merge_quickly() {
        let text = |side: &str| -> String { (0..20_000).map(|i| format!("{side}{i}\n")).collect() };
        let start = std::time::Instant::now();
        let m = Merge::lines(&text("base"), &text("ours"), &text("theirs")).magic_wand();
        assert_eq!(m.conflicts().count(), 1);
        // A diff that compares every line with every other takes minutes.
        assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
    }

    #[test]
    fn deletion_on_one_side() {
        let m = Merge::lines("a\nb\nc\n", "a\nc\n", "a\nb\nc\nd\n");
        assert_eq!(m.text().unwrap(), "a\nc\nd\n");
    }
}
