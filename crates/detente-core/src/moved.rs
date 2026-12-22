//! Code a diff moves (REVIEW-3): lines removed in one place and added in another, unchanged but
//! for how they are indented, or with a few edits.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::diff::changed_words;
use crate::git::{Error, Repo};

/// Lines a diff removes from a file and those it adds in their place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    /// The file as the diff lists it: a renamed one at its new path.
    pub path: PathBuf,
    /// The number of the first line removed, in the old version, from 1.
    pub old: usize,
    pub removed: Vec<String>,
    /// The number of the first line added, in the new version.
    pub new: usize,
    pub added: Vec<String>,
}

/// Lines of one version of a file, by number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub path: PathBuf,
    pub lines: Range<usize>,
}

/// A block of lines moved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    /// Where it was, in the old version.
    pub from: Place,
    /// Where it is, in the new version.
    pub to: Place,
    /// Its lines that are the same but for their indentation: the number of each in the old
    /// version, and in the new one.
    pub same: Vec<(usize, usize)>,
    /// Its lines edited, as the line of the new version that took the old one's place.
    pub edited: Vec<Edit>,
}

/// A line edited in a block that moved: its number in each version, with the words that differ
/// as byte ranges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub old: (usize, Vec<Range<usize>>),
    pub new: (usize, Vec<Range<usize>>),
}

/// The fewest lines and letters or digits that are the same in a block, and the fewest lines in
/// one with edits: less is chance.
const LINES: usize = 3;
const EDITED_LINES: usize = 5;
const LETTERS: usize = 40;

/// The fewest letters or digits of a line a block is found by, and the most places such a line
/// is added in.
const TELLING: usize = 4;
const PLACES: usize = 20;

/// The most lines edited, added, or left out in a row within a block.
const GAP: usize = 3;

impl Repo {
    /// The hunks of the diff from `base` to `rev` (the work tree, untracked files included, when
    /// `None`) within `scope`, without lines around them.
    pub fn hunks(
        &self,
        base: &str,
        rev: Option<&str>,
        scope: Option<&Path>,
    ) -> Result<Vec<Hunk>, Error> {
        let base = self.revision("diff", base)?;
        let rev = rev.map(|rev| self.revision("diff", rev)).transpose()?;
        let scope = scope.map(|s| format!(":(literal){}", s.to_string_lossy()));
        // A path with a quote or a control character is quoted still: its hunks are left out.
        let mut args = vec!["-c", "core.quotePath=false", "diff", "-U0", "-M"];
        args.extend(["--inter-hunk-context=0", "--submodule=short"]);
        args.extend(["--patience", "--no-color", "--no-ext-diff", "--no-textconv"]);
        args.extend(["--src-prefix=a/", "--dst-prefix=b/", base]);
        args.extend(rev);
        args.push("--");
        args.extend(scope.as_deref());
        let out = match rev {
            Some(_) => self.git(&args)?,
            None => self.with_untracked(scope.as_deref(), |env| self.git_with(&args, env, b""))?,
        };
        Ok(read(&String::from_utf8_lossy(&out)))
    }
}

/// The hunks of `patch`, a diff in git's format without context.
fn read(patch: &str) -> Vec<Hunk> {
    let mut hunks: Vec<Hunk> = Vec::new();
    // Empty for a file whose name is not read.
    let mut path = PathBuf::new();
    // How many lines are left of those the hunk removes and adds: a line of the file can look
    // like a header.
    let mut left = (0, 0);
    for line in patch.split('\n') {
        if let (Some(hunk), true) = (hunks.last_mut(), left != (0, 0)) {
            if let Some(text) = line.strip_prefix('-') {
                left.0 -= 1;
                hunk.removed.push(text.trim_end_matches('\r').to_owned());
            } else if let Some(text) = line.strip_prefix('+') {
                left.1 -= 1;
                hunk.added.push(text.trim_end_matches('\r').to_owned());
            }
            continue;
        }
        // The new path comes last, and is `/dev/null` for a file deleted. Git ends one that has
        // a space in it with a tab.
        let named = (line.strip_prefix("--- a/")).or_else(|| line.strip_prefix("+++ b/"));
        if line.starts_with("diff --git ") {
            path = PathBuf::new();
        } else if let Some(named) = named {
            path = PathBuf::from(named.trim_end_matches('\t'));
        } else if let Some((old, new)) = ranges(line) {
            left = (old.len(), new.len());
            hunks.push(Hunk {
                path: path.clone(),
                old: old.start,
                removed: Vec::with_capacity(old.len()),
                new: new.start,
                added: Vec::with_capacity(new.len()),
            });
        }
    }
    hunks.retain(|hunk| !hunk.path.as_os_str().is_empty());
    hunks
}

/// The lines of each version that a hunk's header, `@@ -3,2 +4 @@`, names.
fn ranges(line: &str) -> Option<(Range<usize>, Range<usize>)> {
    let mut parts = line.strip_prefix("@@ ")?.split(' ');
    let mut range = |sign: char| {
        let part = parts.next()?.strip_prefix(sign)?;
        let (start, count) = part.split_once(',').unwrap_or((part, "1"));
        let start: usize = start.parse().ok()?;
        Some(start..start.checked_add(count.parse().ok()?)?)
    };
    Some((range('-')?, range('+')?))
}

fn letters(line: &str) -> usize {
    line.chars().filter(|c| c.is_alphanumeric()).count()
}

/// A block as it is found: the indexes of its same lines among those a hunk removes and those
/// another adds.
struct Block {
    to: usize,
    same: Vec<(usize, usize)>,
    letters: usize,
}

impl Block {
    /// The lines it takes of each hunk.
    fn span(&self) -> (Range<usize>, Range<usize>) {
        let (first, last) = (self.same[0], self.same[self.same.len() - 1]);
        (first.0..last.0 + 1, first.1..last.1 + 1)
    }

    /// Whether so much of it is the same that it is no chance, nor another thing by now.
    fn moved(&self) -> bool {
        let (old, new) = self.span();
        let (same, whole) = (self.same.len(), old.len().max(new.len()));
        let fewest = if same < whole { EDITED_LINES } else { LINES };
        same >= fewest && self.letters >= LETTERS && same * 3 >= whole * 2
    }
}

/// The blocks of lines that `hunks` remove in one and add in another, in the order removed.
pub fn moved(hunks: &[Hunk]) -> Vec<Moved> {
    // Where each line that tells something is added.
    let mut added: HashMap<&str, Vec<(usize, usize)>> = HashMap::new();
    for (h, hunk) in hunks.iter().enumerate() {
        for (at, line) in hunk.added.iter().enumerate() {
            let line = line.trim();
            if letters(line) >= TELLING {
                added.entry(line).or_default().push((h, at));
            }
        }
    }
    // The lines added that a block has.
    let mut taken: Vec<Vec<bool>> = hunks.iter().map(|h| vec![false; h.added.len()]).collect();
    let mut out = Vec::new();
    for (h, hunk) in hunks.iter().enumerate() {
        let (mut from, mut at) = (0, 0);
        while at < hunk.removed.len() {
            let places = added.get(hunk.removed[at].trim());
            let block = (places.filter(|places| places.len() <= PLACES).into_iter())
                .flatten()
                // Lines changed where they are did not move.
                .filter(|&&(to, _)| to != h)
                .filter(|&&(to, line)| !taken[to][line])
                .map(|&(to, line)| {
                    let lines = (&hunk.removed[..], &hunks[to].added[..]);
                    grow(lines, &taken[to], from, (at, line), to)
                })
                .filter(Block::moved)
                .reduce(|best, block| {
                    if block.letters > best.letters {
                        block
                    } else {
                        best
                    }
                });
            let Some(block) = block else {
                at += 1;
                continue;
            };
            let (old, new) = block.span();
            taken[block.to][new].fill(true);
            (from, at) = (old.end, old.end);
            out.push(numbered(hunk, &hunks[block.to], &block));
        }
    }
    out
}

/// The block around the line `at` of `removed` and of `added`, which is the same in both: past
/// `from` in `removed`, and of the lines of `added` not `taken`.
fn grow(
    (removed, added): (&[String], &[String]),
    taken: &[bool],
    from: usize,
    at: (usize, usize),
    to: usize,
) -> Block {
    let same = |old: usize, new: usize| removed[old].trim() == added[new].trim();
    let (mut old, mut new) = at;
    while old > from && new > 0 && !taken[new - 1] && same(old - 1, new - 1) {
        (old, new) = (old - 1, new - 1);
    }
    let mut pairs = Vec::new();
    let end = (at.1..added.len())
        .find(|&line| taken[line])
        .unwrap_or(added.len());
    'lines: while old < removed.len() && new < end {
        if same(old, new) {
            pairs.push((old, new));
            (old, new) = (old + 1, new + 1);
            continue;
        }
        // On after the fewest lines edited, by a line that tells something.
        for gap in 1..=2 * GAP {
            for skipped in gap.saturating_sub(GAP)..=gap.min(GAP) {
                let (mut o, mut n) = (old + gap - skipped, new + skipped);
                let there = o < removed.len() && n < end;
                if there && same(o, n) && letters(&removed[o]) >= TELLING {
                    while o > old && n > new && same(o - 1, n - 1) {
                        (o, n) = (o - 1, n - 1);
                    }
                    (old, new) = (o, n);
                    continue 'lines;
                }
            }
        }
        break;
    }
    Block {
        to,
        letters: pairs.iter().map(|&(old, _)| letters(&removed[old])).sum(),
        same: pairs,
    }
}

/// `block`, from the lines `old` removes to those `new` adds, by the numbers of its lines.
fn numbered(old: &Hunk, new: &Hunk, block: &Block) -> Moved {
    let (was, now) = block.span();
    let mut edited = Vec::new();
    for pair in block.same.windows(2) {
        let (old_gap, new_gap) = (pair[0].0 + 1..pair[1].0, pair[0].1 + 1..pair[1].1);
        for (o, n) in old_gap.zip(new_gap) {
            let (removed, added) = changed_words(&old.removed[o], &new.added[n]);
            edited.push(Edit {
                old: (old.old + o, removed),
                new: (new.new + n, added),
            });
        }
    }
    Moved {
        from: Place {
            path: old.path.clone(),
            lines: old.old + was.start..old.old + was.end,
        },
        to: Place {
            path: new.path.clone(),
            lines: new.new + now.start..new.new + now.end,
        },
        same: (block.same.iter())
            .map(|&(o, n)| (old.old + o, new.new + n))
            .collect(),
        edited,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FUNCTION: &str = "fn total(prices: &[u32]) -> u32 {
    let mut total = 0;
    for price in prices {
        total += price;
    }
    total
}
";

    fn commit(repo: &Repo, message: &str) {
        repo.git(&["add", "-A"]).unwrap();
        let name = ["-c", "user.name=t", "-c", "user.email=t@t"];
        let commit = ["commit", "-qm", message];
        repo.git(&[&name[..], &commit[..]].concat()).unwrap();
    }

    fn repository(files: &[(&str, &str)]) -> (tempfile::TempDir, Repo) {
        let dir = tempfile::tempdir().unwrap();
        let init = std::process::Command::new("git")
            .args(["init", "-q"])
            .arg(dir.path())
            .status();
        assert!(init.unwrap().success());
        let repo = Repo::discover(dir.path()).unwrap();
        write(&repo, files);
        commit(&repo, "one");
        (dir, repo)
    }

    fn write(repo: &Repo, files: &[(&str, &str)]) {
        for (name, text) in files {
            std::fs::write(repo.root().join(name), text).unwrap();
        }
    }

    /// Each block as `FILE:LINES -> FILE:LINES`, with how many lines are the same.
    fn found(repo: &Repo, rev: Option<&str>) -> Vec<String> {
        let base = if rev.is_some() { "HEAD~1" } else { "HEAD" };
        let place = |place: &Place| {
            let lines = &place.lines;
            format!("{}:{}-{}", place.path.display(), lines.start, lines.end - 1)
        };
        (moved(&repo.hunks(base, rev, None).unwrap()).iter())
            .map(|m| format!("{} -> {} {}", place(&m.from), place(&m.to), m.same.len()))
            .collect()
    }

    #[test]
    fn a_block_moved_to_another_file_is_found_with_its_edits() {
        let head = "use std::fmt;\n\n";
        let (_dir, repo) = repository(&[
            ("a b.rs", &format!("{head}{FUNCTION}\nfn last() {{}}\n")),
            ("c.rs", "mod c;\n"),
        ]);
        // Into a module of a new file, further in, with a line edited and one added.
        let inner: String = (FUNCTION.lines())
            .map(|line| match line.trim() {
                "total += price;" => {
                    "            total += price * 2;\n            // twice\n".into()
                }
                _ => format!("    {line}\n"),
            })
            .collect();
        write(
            &repo,
            &[
                ("a b.rs", &format!("{head}fn last() {{}}\n")),
                ("new.rs", &format!("mod inner {{\n{inner}}}\n")),
            ],
        );
        let expected = ["a b.rs:3-9 -> new.rs:2-9 6"];
        assert_eq!(found(&repo, None), expected, "not added yet");
        commit(&repo, "two");
        assert_eq!(found(&repo, Some("HEAD")), expected);
        let moved = moved(&repo.hunks("HEAD~1", Some("HEAD"), None).unwrap());
        assert_eq!(moved[0].same[2..4], [(5, 4), (7, 7)]);
        let line = "            total += price * 2;";
        let edit = &moved[0].edited[0];
        assert_eq!((edit.old.0, edit.new.0), (6, 5));
        let words: String = edit.new.1.iter().map(|r| &line[r.clone()]).collect();
        assert!(words.contains("* 2") && !words.contains("price"), "{words}");
    }

    #[test]
    fn hunks_have_no_lines_around_them_whatever_git_is_set_to() {
        let (_dir, repo) = repository(&[("a.rs", "1\n2\n3\n4\n"), ("b.rs", "1\n")]);
        for (name, value) in [("interHunkContext", "9"), ("context", "5")] {
            let name = format!("diff.{name}");
            repo.git(&["config", &name, value]).unwrap();
        }
        write(&repo, &[("a.rs", "one\n2\n3\nfour\n"), ("b.rs", "one\n")]);
        let hunks = repo.hunks("HEAD", None, None).unwrap();
        let at: Vec<_> = (hunks.iter())
            .map(|h| (h.path.to_str().unwrap(), h.old, h.added.join(" ")))
            .collect();
        let one = || "one".to_owned();
        let expected = [
            ("a.rs", 1, one()),
            ("a.rs", 4, "four".into()),
            ("b.rs", 1, one()),
        ];
        assert_eq!(at, expected);
    }

    /// A hunk of file `path` at line 10 of both versions.
    fn hunk(path: &str, removed: &str, added: &str) -> Hunk {
        let lines = |text: &str| text.lines().map(str::to_owned).collect();
        Hunk {
            path: path.into(),
            old: 10,
            removed: lines(removed),
            new: 10,
            added: lines(added),
        }
    }

    #[test]
    fn what_is_changed_in_place_short_or_added_twice_did_not_move_twice() {
        let indented = FUNCTION.replace('\n', "\n  ");
        assert_eq!(moved(&[hunk("a", FUNCTION, &indented)]), []);
        let short = "use std::collections::HashMap;\nuse std::path::PathBuf;\n";
        assert_eq!(moved(&[hunk("a", short, ""), hunk("b", "", short)]), []);
        let brackets = "    }\n}\n\n".repeat(9);
        assert_eq!(
            moved(&[hunk("a", &brackets, ""), hunk("b", "", &brackets)]),
            []
        );
        // Removed twice and added once, it moved from the first; the whole one goes first.
        let hunks = [
            hunk("a", FUNCTION, ""),
            hunk("b", FUNCTION, ""),
            hunk("c", "", &FUNCTION[..FUNCTION.len() - 10]),
            hunk("d", "", &format!("above\n{FUNCTION}")),
        ];
        let places: Vec<_> = (moved(&hunks).into_iter())
            .map(|m| (m.from.path, m.to.path, m.to.lines))
            .collect();
        let place = |from: &str, to: &str, lines| (from.into(), to.into(), lines);
        assert_eq!(places, [place("a", "d", 11..18), place("b", "c", 10..15)]);
    }

    #[test]
    fn blocks_keep_to_the_lines_of_their_hunks() {
        let mut seed: u64 = 9;
        let mut next = move |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let mut found = 0;
        for _ in 0..2000 {
            // Few different lines, long enough to tell something, so blocks meet and overlap.
            let mut text = |max: u64| -> String {
                let words = [
                    "    alpha beta gamma",
                    "  delta epsilon",
                    "zeta_eta(theta)",
                    "}",
                ];
                let count = next(max);
                (0..count)
                    .map(|_| format!("{}\n", words[next(4) as usize]))
                    .collect()
            };
            let hunks: Vec<Hunk> = (["a", "b", "c"].iter())
                .map(|path| hunk(path, &text(14), &text(14)))
                .collect();
            let of = |path: &Path| hunks.iter().find(|h| h.path == path).unwrap();
            let mut taken = std::collections::HashSet::new();
            for block in moved(&hunks) {
                found += 1;
                let (from, to) = (of(&block.from.path), of(&block.to.path));
                assert_ne!(from.path, to.path);
                for &(old, new) in &block.same {
                    let (was, now) = (&from.removed[old - 10], &to.added[new - 10]);
                    assert_eq!(was.trim(), now.trim());
                }
                assert!(
                    block
                        .same
                        .windows(2)
                        .all(|p| p[0].0 < p[1].0 && p[0].1 < p[1].1)
                );
                for edit in &block.edited {
                    assert!(block.from.lines.contains(&edit.old.0));
                    assert!(block.to.lines.contains(&edit.new.0));
                }
                for line in block.from.lines.clone() {
                    assert!(taken.insert((true, from.path.clone(), line)), "moved twice");
                }
                for line in block.to.lines.clone() {
                    assert!(taken.insert((false, to.path.clone(), line)), "taken twice");
                }
            }
        }
        assert!(found > 500, "{found}");
    }

    #[test]
    fn hunks_are_read_with_lines_that_look_like_headers() {
        let patch = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n\
            @@ -3,2 +3 @@ fn f() {\n--- a/y\n-@@ -1 +1 @@\n+++ b/z\n\
            \\ No newline at end of file\n\
            diff --git \"a/q\\\"\" \"b/q\\\"\"\n--- \"a/q\\\"\"\n+++ \"b/q\\\"\"\n@@ -1 +1 @@\n-of\n+x\n\
            diff --git a/gone b/gone\n--- a/gone\n+++ /dev/null\n@@ -1 +0,0 @@\n-one\r\n";
        let hunks = read(patch);
        // Those of a name git quotes are not taken for the file's before it.
        let texts: Vec<_> = (hunks.iter())
            .map(|h| (h.path.to_str().unwrap(), h.old, h.new))
            .collect();
        assert_eq!(texts, [("x", 3, 3), ("gone", 1, 0)]);
        assert_eq!(hunks[0].removed, ["-- a/y", "@@ -1 +1 @@"]);
        assert_eq!(hunks[0].added, ["++ b/z"]);
        assert_eq!(hunks[1].removed, ["one"]);
    }
}
