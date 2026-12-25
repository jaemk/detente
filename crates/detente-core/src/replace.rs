//! Replacing text in every tracked file of the work tree (NAVIGA-13): the lines holding it, and
//! the patch that replaces it, to be shown and applied as a proposed one is (`crate::patch`).

use std::collections::HashSet;
use std::fmt::Write;
use std::path::PathBuf;

use crate::git::{Error, Repo};
use crate::matching::{Matcher, Matching};
use crate::within::Within;

/// The most files one replacement changes.
pub const MOST_FILES: usize = 1000;

/// The unchanged lines a patch shows around a changed one, as git's do.
const CONTEXT: usize = 3;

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

/// The patch of file `path` from the lines of `text` to those in `changed` (their 0-based
/// number, and what they become), in order.
fn file_patch(path: &str, text: &str, changed: &[(usize, String)]) -> String {
    // Git ends a name holding a space with a tab.
    let tab = if path.contains(' ') { "\t" } else { "" };
    let mut patch = format!("diff --git a/{path} b/{path}\n--- a/{path}{tab}\n+++ b/{path}{tab}\n");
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
    /// Replaces `query` with `with` in the work tree's tracked files that are in `within`, as a
    /// patch; nothing is written. Both are parts of a line.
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
            // Git would quote its name in a patch.
            let plain = !name.contains(|c: char| c.is_control() || matches!(c, '"' | '\\'));
            let text = match self.read(None, &path) {
                Ok(text) if plain => text,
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
        ]);
        std::fs::write(dir.path().join("untracked.txt"), "old\n").unwrap();

        let made = repo
            .replacement("old", "$1", AS_TYPED, &Within::default())
            .unwrap();
        assert_eq!((made.places, made.skipped.len()), (7, 0));
        assert_eq!(
            repo.patch_paths(&made.patch).unwrap(),
            [PathBuf::from("far.txt"), PathBuf::from("src/my file.txt")]
        );
        let hunks = made.patch.lines().filter(|l| l.starts_with("@@"));
        assert_eq!(
            hunks.collect::<Vec<_>>(),
            ["@@ -1,12 +1,12 @@", "@@ -15,6 +15,6 @@", "@@ -1,3 +1,3 @@"]
        );
        let within = |typed| {
            let made = (repo.replacement("old", "new", AS_TYPED, &Within::read(typed))).unwrap();
            repo.patch_paths(&made.patch).unwrap()
        };
        assert_eq!(within("src"), [PathBuf::from("src/my file.txt")]);
        assert_eq!(within("!src, *.txt"), [PathBuf::from("far.txt")]);
        let read = |path: &str| std::fs::read_to_string(dir.path().join(path)).unwrap();
        assert_eq!(read("far.txt"), far, "nothing is written");
        repo.patch_trees(&made.patch).unwrap();
        repo.apply_patch(&made.patch, None).unwrap();
        assert_eq!(read("far.txt"), far.replace("old", "$1"));
        assert_eq!(read("src/my file.txt"), "Old\n\n  $1");
        assert_eq!(read("untracked.txt"), "old\n");
        repo.revert_patch(&made.patch, Some(&["src/my file.txt".into()]))
            .unwrap();
        assert_eq!(read("src/my file.txt"), "Old\n\n  old");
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
