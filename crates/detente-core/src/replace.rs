//! Replacing text in every file of the work tree (NAVIGA-13): the lines holding it, and
//! the patch that replaces it, to be shown and applied as a proposed one is (`crate::patch`).
//! Also the patch that makes an agent's edits (AGENT-7).

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write;
use std::path::PathBuf;

use similar::TextDiff;

use crate::git::{Error, Repo};
use crate::matching::{Matcher, Matching};
use crate::within::Within;

/// The most files one replacement changes.
pub const MOST_FILES: usize = 1000;

/// The unchanged lines a patch shows around a changed one, as git's do.
const CONTEXT: usize = 3;

/// `text` with the line breaks of `saved`: when every `\n` there follows a `\r`, each lone `\n`
/// of `text`, as Enter types one, becomes `\r\n`. A file with mixed endings, or none, is left as
/// typed.
pub fn keep_crlf(saved: &str, text: String) -> String {
    let crlf = saved.matches("\r\n").count();
    if crlf == 0 || crlf != saved.matches('\n').count() {
        return text;
    }
    let mut kept = String::with_capacity(text.len());
    let mut previous = None;
    for c in text.chars() {
        if c == '\n' && previous != Some('\r') {
            kept.push('\r');
        }
        kept.push(c);
        previous = Some(c);
    }
    kept
}

/// A replacement in the work tree, not made yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replacement {
    /// The unified diff making it.
    pub patch: String,
    /// How many occurrences it replaces.
    pub places: usize,
    /// Files holding the text that the patch leaves alone: git stores them otherwise than the
    /// work tree has them (its line ends converted, through a filter such as Git LFS), or they
    /// are not UTF-8.
    pub skipped: Vec<PathBuf>,
}

/// An edit to a file of the work tree: `old`, which it holds once, becomes `new`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// From the repository's root.
    pub path: PathBuf,
    pub old: String,
    pub new: String,
}

/// Whether git writes the name of file `path` in a patch as it is, not quoted.
fn plain(path: &str) -> bool {
    !path.contains(|c: char| c.is_control() || matches!(c, '"' | '\\'))
}

/// How the patch of file `path` starts.
fn patch_header(path: &str) -> String {
    // Git ends a name holding a space with a tab.
    let tab = if path.contains(' ') { "\t" } else { "" };
    format!("diff --git a/{path} b/{path}\n--- a/{path}{tab}\n+++ b/{path}{tab}\n")
}

/// The patch of file `path` from the lines of `text` to those in `changed` (their 0-based
/// number, and what they become), in order.
fn file_patch(path: &str, text: &str, changed: &[(usize, String)]) -> String {
    let mut patch = patch_header(path);
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let line = |patch: &mut String, sign: char, line: &str| {
        patch.push(sign);
        patch.push_str(line);
        if !line.ends_with('\n') {
            patch.push_str("\n\\ No newline at end of file\n");
        }
    };
    // Changes whose surroundings touch share a hunk.
    for hunk in changed.chunk_by(|a, b| b.0 - a.0 <= 2 * CONTEXT + 1) {
        let (Some(first), Some(last)) = (hunk.first(), hunk.last()) else {
            continue;
        };
        let from = first.0.saturating_sub(CONTEXT);
        let to = (last.0 + 1 + CONTEXT).min(lines.len());
        let (start, count) = (from + 1, to - from);
        let _ = writeln!(patch, "@@ -{start},{count} +{start},{count} @@");
        let mut changes = hunk.iter().peekable();
        for (n, before) in lines.iter().enumerate().take(to).skip(from) {
            match changes.next_if(|(at, _)| *at == n) {
                Some((_, after)) => {
                    line(&mut patch, '-', before);
                    line(&mut patch, '+', after);
                }
                None => line(&mut patch, ' ', before),
            }
        }
    }
    patch
}

impl Repo {
    /// Replaces `query` with `with` in the work tree's files that are in `within`, those not in
    /// git yet too but no ignored ones, as a patch; nothing is written. Both are parts of a line.
    pub fn replacement(
        &self,
        query: &str,
        with: &str,
        matching: Matching,
        within: &Within,
    ) -> Result<Replacement, Error> {
        let failed = |message: String| Error {
            command: "replace".into(),
            message,
        };
        let matcher = (Matcher::new(query, matching)?)
            .filter(|_| !query.contains('\n') && !with.contains('\n'))
            .ok_or_else(|| failed("the text to replace is part of a line".into()))?;
        let paths = self.files_matching(&matcher, within)?;
        let mut skipped = Vec::new();
        let mut files = Vec::new();
        for path in paths {
            let name = path.to_string_lossy().into_owned();
            let text = match self.read(None, &path) {
                Ok(text) if plain(&name) => text,
                _ => {
                    skipped.push(path);
                    continue;
                }
            };
            let mut changed = Vec::new();
            let mut places = 0;
            for (n, line) in text.split_inclusive('\n').enumerate() {
                let part = line.trim_end_matches(['\n', '\r']);
                let (mut after, found) = matcher.replaced(part, with);
                if after != part {
                    after.push_str(&line[part.len()..]);
                    places += found;
                    changed.push((n, after));
                }
            }
            if !changed.is_empty() {
                files.push((path, places, file_patch(&name, &text, &changed)));
            }
            if files.len() > MOST_FILES {
                return Err(failed(format!(
                    "more than {MOST_FILES} files hold \"{query}\""
                )));
            }
        }
        let converted = self.converted(files.iter().map(|(path, ..)| path))?;
        let mut patch = String::new();
        let mut places = 0;
        for (path, here, change) in files {
            if converted.contains(&path) {
                skipped.push(path);
                continue;
            }
            places += here;
            patch.push_str(&change);
        }
        skipped.sort();
        Ok(Replacement {
            patch,
            places,
            skipped,
        })
    }

    /// The patch that makes `edits` in the work tree, those of one file in turn; nothing is
    /// written. An edit whose old text is not there, or more than once, is an error.
    pub fn edited(&self, edits: &[Edit]) -> Result<String, String> {
        let mut files: BTreeMap<&PathBuf, (String, String)> = BTreeMap::new();
        for (i, Edit { path, old, new }) in edits.iter().enumerate() {
            let shown = path.display();
            let (_, text) = match files.entry(path) {
                Entry::Occupied(file) => file.into_mut(),
                Entry::Vacant(file) => {
                    let text = (self.read(None, path)).map_err(|e| format!("edit {i}: {e}"))?;
                    file.insert((text.clone(), text))
                }
            };
            // An agent reads a file's lines without their `\r`.
            let [old, new] = [old, new].map(|typed| keep_crlf(text, typed.clone()));
            // Those that overlap too: which one is meant would not be clear.
            let holds = (text.char_indices())
                .filter(|(at, _)| text[*at..].starts_with(old.as_str()))
                .count();
            match holds {
                1 => *text = text.replacen(old.as_str(), &new, 1),
                0 => return Err(format!("edit {i}: {shown} does not have the old text")),
                n => {
                    return Err(format!(
                        "edit {i}: {shown} has the old text {n} times; give more of what is \
                         around it"
                    ));
                }
            }
        }
        files.retain(|_, (before, after)| before != after);
        if files.is_empty() {
            return Err("the edits change nothing".into());
        }
        let converted = (self.converted(files.keys().copied())).map_err(|e| e.to_string())?;
        let mut patch = String::new();
        for (path, (before, after)) in &files {
            let name = path.to_string_lossy();
            if converted.contains(*path) || !plain(&name) {
                return Err(format!(
                    "{name}: git has its name or its line ends otherwise than the work tree; \
                     give a patch as `git diff` prints it"
                ));
            }
            let lines = |text| -> Vec<&str> { str::split_inclusive(text, '\n').collect() };
            let (before, after) = (lines(before), lines(after));
            let diff = TextDiff::configure()
                .newline_terminated(true)
                .diff_slices(&before, &after);
            patch.push_str(&patch_header(&name));
            let _ = write!(patch, "{}", diff.unified_diff().context_radius(CONTEXT));
        }
        Ok(patch)
    }

    /// Those of `paths` whose content git stores otherwise than the work tree has it.
    fn converted<'a>(
        &self,
        paths: impl Iterator<Item = &'a PathBuf>,
    ) -> Result<HashSet<PathBuf>, Error> {
        let paths: Vec<&PathBuf> = paths.collect();
        if paths.is_empty() {
            return Ok(HashSet::new());
        }
        let input = paths.iter().fold(String::new(), |mut input, path| {
            let _ = writeln!(input, "{}", path.display());
            input
        });
        let hashes = |options: &[&str]| -> Result<String, Error> {
            let args = [&["hash-object", "--stdin-paths"], options].concat();
            let out = self.git_with(&args, &[], input.as_bytes())?;
            Ok(String::from_utf8_lossy(&out).into_owned())
        };
        let (stored, held) = (hashes(&[])?, hashes(&["--no-filters"])?);
        Ok((paths.into_iter())
            .zip(stored.lines().zip(held.lines()))
            .filter(|(_, (stored, held))| stored != held)
            .map(|(path, _)| path.clone())
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    const AS_TYPED: Matching = Matching {
        case: true,
        word: false,
        regex: false,
    };

    fn repo(files: &[(&str, &[u8])]) -> (tempfile::TempDir, Repo) {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(dir.path())
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        for (path, text) in files {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        git(&["add", "."]);
        let repo = Repo::discover(dir.path()).unwrap();
        (dir, repo)
    }

    #[test]
    fn a_replacement_is_a_patch_of_the_files_holding_the_text() {
        let far: String = (1..=20)
            .map(|n| match n {
                2 | 9 | 18 => format!("old {n} old\n"),
                n => format!("{n}\n"),
            })
            .collect();
        let (dir, repo) = repo(&[
            ("far.txt", far.as_bytes()),
            ("src/my file.txt", b"Old\n\n  old"),
            ("other.txt", b"nothing\n"),
            (".gitignore", b"ignored.txt\n"),
        ]);
        for path in ["untracked.txt", "ignored.txt"] {
            std::fs::write(dir.path().join(path), "old\n").unwrap();
        }

        let made = repo
            .replacement("old", "$1", AS_TYPED, &Within::default())
            .unwrap();
        assert_eq!((made.places, made.skipped.len()), (8, 0));
        assert_eq!(
            repo.patch_paths(&made.patch).unwrap(),
            ["far.txt", "src/my file.txt", "untracked.txt"].map(PathBuf::from)
        );
        let hunks = made.patch.lines().filter(|l| l.starts_with("@@"));
        assert_eq!(
            hunks.collect::<Vec<_>>(),
            [
                "@@ -1,12 +1,12 @@",
                "@@ -15,6 +15,6 @@",
                "@@ -1,3 +1,3 @@",
                "@@ -1,1 +1,1 @@"
            ]
        );
        let within = |typed| {
            let made = (repo.replacement("old", "new", AS_TYPED, &Within::read(typed))).unwrap();
            repo.patch_paths(&made.patch).unwrap()
        };
        assert_eq!(within("src"), [PathBuf::from("src/my file.txt")]);
        assert_eq!(within("!src, f*.txt"), [PathBuf::from("far.txt")]);
        let read = |path: &str| std::fs::read_to_string(dir.path().join(path)).unwrap();
        assert_eq!(read("far.txt"), far, "nothing is written");
        repo.patch_trees(&made.patch).unwrap();
        repo.apply_patch(&made.patch, None).unwrap();
        assert_eq!(read("far.txt"), far.replace("old", "$1"));
        assert_eq!(read("src/my file.txt"), "Old\n\n  $1");
        assert_eq!(
            (&*read("untracked.txt"), &*read("ignored.txt")),
            ("$1\n", "old\n")
        );
        let taken_back = ["src/my file.txt", "untracked.txt"].map(PathBuf::from);
        repo.revert_patch(&made.patch, Some(&taken_back)).unwrap();
        assert_eq!(read("src/my file.txt"), "Old\n\n  old");
        assert_eq!(read("untracked.txt"), "old\n");
    }

    #[test]
    fn a_replacement_of_nothing_is_empty_and_of_lines_refused() {
        let (_dir, repo) = repo(&[("a.txt", b"one\n")]);
        let none = repo
            .replacement("two", "three", AS_TYPED, &Within::default())
            .unwrap();
        assert_eq!((none.patch.as_str(), none.places), ("", 0));
        let same = repo
            .replacement("one", "one", AS_TYPED, &Within::default())
            .unwrap();
        assert_eq!((same.patch.as_str(), same.places), ("", 0));
        for (query, with) in [("", "x"), ("a\nb", "x"), ("one", "a\nb")] {
            assert!(
                repo.replacement(query, with, AS_TYPED, &Within::default())
                    .is_err()
            );
        }
    }

    #[test]
    fn edits_make_a_patch_when_their_old_text_is_there_once() {
        let long: String = (1..=30).map(|n| format!("line {n}\n")).collect();
        let (dir, repo) = repo(&[
            (".gitattributes", b"*.bat text eol=crlf\n"),
            ("run.bat", b"old\r\n"),
            ("long.txt", long.as_bytes()),
            ("src/my file.txt", b"one\ntwo\nthree"),
        ]);
        let edit = |path: &str, old: &str, new: &str| Edit {
            path: path.into(),
            old: old.into(),
            new: new.into(),
        };
        let edits = [
            edit("src/my file.txt", "two\nthree", "2\n3\n4"),
            edit("long.txt", "line 3\nline 4\n", ""),
            edit("long.txt", "line 28", "line 28 and more\nline 28b"),
            // What the edit before made.
            edit("src/my file.txt", "3\n4", "3"),
        ];
        let patch = repo.edited(&edits).unwrap();
        let hunks = patch.lines().filter(|l| l.starts_with("@@"));
        assert_eq!(
            hunks.collect::<Vec<_>>(),
            ["@@ -1,7 +1,5 @@", "@@ -25,6 +23,7 @@", "@@ -1,3 +1,3 @@"]
        );
        let read = |path: &str| std::fs::read_to_string(dir.path().join(path)).unwrap();
        assert_eq!(read("long.txt"), long, "nothing is written");
        repo.patch_trees(&patch).unwrap();
        repo.apply_patch(&patch, None).unwrap();
        assert_eq!(
            read("long.txt"),
            (long.replace("line 3\nline 4\n", ""))
                .replace("line 28\n", "line 28 and more\nline 28b\n")
        );
        assert_eq!(read("src/my file.txt"), "one\n2\n3");

        let refused = |edits: &[Edit]| repo.edited(edits).unwrap_err();
        let twice = [
            edit("src/my file.txt", "one", "1"),
            edit("long.txt", "line 2", "x"),
        ];
        assert_eq!(
            refused(&twice),
            "edit 1: long.txt has the old text 12 times; give more of what is around it"
        );
        let none = [edit("src/my file.txt", "two", "2")];
        assert_eq!(
            refused(&none),
            "edit 0: src/my file.txt does not have the old text"
        );
        assert_eq!(
            refused(&[edit("src/my file.txt", "one", "one")]),
            "the edits change nothing"
        );
        assert!(refused(&[edit("gone.txt", "a", "b")]).starts_with("edit 0: gone.txt: "));
        assert!(refused(&[edit("run.bat", "old", "new")]).starts_with("run.bat: git has "));
    }

    #[test]
    fn edits_of_a_crlf_file_are_given_without_its_line_ends() {
        let (dir, repo) = repo(&[("a.txt", b"one\r\ntwo\r\nthree\r\n")]);
        let edit = |old: &str, new: &str| Edit {
            path: "a.txt".into(),
            old: old.into(),
            new: new.into(),
        };
        let edits = [edit("one\ntwo", "1\n1.5\n2"), edit("three\r\n", "3\r\n4\n")];
        let patch = repo.edited(&edits).unwrap();
        repo.apply_patch(&patch, None).unwrap();
        let made = std::fs::read(dir.path().join("a.txt")).unwrap();
        assert_eq!(made, b"1\r\n1.5\r\n2\r\n3\r\n4\r\n");
    }

    #[test]
    fn crlf_files_keep_their_line_breaks() {
        let kept = |saved: &str, text: &str| keep_crlf(saved, text.to_owned());
        assert_eq!(kept("a\r\nb\r\n", "a\r\nx\nb\r\n"), "a\r\nx\r\nb\r\n");
        assert_eq!(kept("a\r\n", "\n\n"), "\r\n\r\n");
        assert_eq!(kept("a\nb\n", "a\nx\nb\n"), "a\nx\nb\n", "LF stays");
        assert_eq!(kept("a\r\nb\n", "a\nb\n"), "a\nb\n", "mixed is left alone");
        assert_eq!(kept("a", "a\nb"), "a\nb", "no line break to follow");
    }

    #[test]
    fn files_git_stores_otherwise_are_left_out() {
        let (dir, repo) = repo(&[
            (".gitattributes", b"*.bat text eol=crlf\n"),
            ("run.bat", b"old\r\nold\r\n"),
            ("kept.txt", b"old\r\nlast\r\n"),
            ("latin.txt", b"old \xe9\n"),
            ("a.txt", b"old\n"),
        ]);
        let made = repo
            .replacement("old", "new", AS_TYPED, &Within::default())
            .unwrap();
        assert_eq!(made.places, 2);
        assert_eq!(made.skipped, [Path::new("latin.txt"), Path::new("run.bat")]);
        repo.apply_patch(&made.patch, None).unwrap();
        let kept = std::fs::read(dir.path().join("kept.txt")).unwrap();
        assert_eq!(kept, b"new\r\nlast\r\n");
    }
}
