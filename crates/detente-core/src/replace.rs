//! Replacing text in every tracked file of the work tree (NAVIGA-13): the lines holding it, and
//! the patch that replaces it, to be shown and applied as a proposed one is (`crate::patch`).

use std::collections::HashSet;
use std::fmt::Write;
use std::ops::Range;
use std::path::PathBuf;

use crate::git::{Error, Repo};
use crate::navigate::{Location, is_word};
use crate::within::Within;

/// The most files one replacement changes.
pub const MOST_FILES: usize = 1000;

/// The unchanged lines a patch shows around a changed one, as git's do.
const CONTEXT: usize = 3;

/// Which occurrences of the text count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Matching {
    /// Only those with the same case.
    pub case: bool,
    /// Only whole words.
    pub word: bool,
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

/// The bytes of `text` where `query` is.
pub fn places(text: &str, query: &str, matching: Matching) -> Vec<Range<usize>> {
    match pattern(query, matching) {
        Some(pattern) => places_of(text, &pattern, matching.word),
        None => Vec::new(),
    }
}

/// `query` as it is, not as an expression.
fn pattern(query: &str, matching: Matching) -> Option<regex::Regex> {
    if query.is_empty() {
        return None;
    }
    regex::RegexBuilder::new(&regex::escape(query))
        .case_insensitive(!matching.case)
        .build()
        .ok()
}

fn places_of(text: &str, pattern: &regex::Regex, word: bool) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(m) = pattern.find_at(text, at) {
        let whole = !text[..m.start()].chars().next_back().is_some_and(is_word)
            && !text[m.end()..].chars().next().is_some_and(is_word);
        if whole || !word {
            found.push(m.range());
            at = m.end();
        } else {
            // One that is a whole word may start inside it.
            at = m.start() + text[m.start()..].chars().next().map_or(1, char::len_utf8);
        }
    }
    found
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
    /// The lines of the work tree's tracked files in `within` holding `query`, each at its first
    /// occurrence, cut to `limit`.
    pub fn lines_holding(
        &self,
        query: &str,
        matching: Matching,
        within: &Within,
        limit: usize,
    ) -> Result<Vec<Location>, Error> {
        let Some(pattern) = pattern(query, matching) else {
            return Ok(Vec::new());
        };
        let mut args = vec!["-F"];
        if !matching.case {
            args.push("-i");
        }
        args.extend(["-e", query]);
        let mut found = self.search(None, &args, within, |line| {
            (places_of(line, &pattern, matching.word).first())
                .map(|at| line[..at.start].chars().count())
                .into_iter()
                .collect()
        })?;
        found.truncate(limit);
        Ok(found)
    }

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
        let Some(pattern) =
            pattern(query, matching).filter(|_| !query.contains('\n') && !with.contains('\n'))
        else {
            return Err(failed("the text to replace is part of a line".into()));
        };
        let mut args = vec!["grep", "-l", "-z", "-I", "--no-color", "-F"];
        args.push("--no-recurse-submodules");
        if !matching.case {
            args.push("-i");
        }
        args.extend(["-e", query, "--"]);
        let within = within.pathspecs();
        args.extend(within.iter().map(String::as_str));
        let mut paths: Vec<PathBuf> = (self.grep(&args)?.split(|b| *b == 0))
            .filter(|path| !path.is_empty())
            .map(|path| PathBuf::from(String::from_utf8_lossy(path).into_owned()))
            .collect();
        paths.sort();
        paths.dedup();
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
                let found = places_of(line, &pattern, matching.word);
                let mut after = String::with_capacity(line.len());
                let mut copied = 0;
                for at in &found {
                    after.push_str(&line[copied..at.start]);
                    after.push_str(with);
                    copied = at.end;
                }
                after.push_str(&line[copied..]);
                if after != line {
                    places += found.len();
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
    fn places_match_case_and_whole_words_as_asked() {
        let matching = |case, word| Matching { case, word };
        let text = "run Run rerun run";
        assert_eq!(
            places(text, "run", matching(true, false)),
            [0..3, 10..13, 14..17]
        );
        assert_eq!(places(text, "run", matching(true, true)), [0..3, 14..17]);
        assert_eq!(
            places(text, "run", matching(false, true)),
            [0..3, 4..7, 14..17]
        );
        assert_eq!(places("a.c abc", "a.c", AS_TYPED).len(), 1, "as it is");
        assert_eq!(places("xa-a-a", "a-a", matching(true, true)).len(), 1);
        assert!(places("text", "", AS_TYPED).is_empty());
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

    #[test]
    fn lines_holding_the_text_are_listed_as_it_is_matched() {
        let (_dir, repo) = repo(&[("a.txt", b"Run\n rerun run\nrerun\n")]);
        let listed = |matching, limit| {
            (repo
                .lines_holding("run", matching, &Within::default(), limit)
                .unwrap()
                .iter())
            .map(|at| (at.line, at.column))
            .collect::<Vec<_>>()
        };
        assert_eq!(listed(AS_TYPED, 9), [(1, 3), (2, 2)]);
        let words = Matching {
            case: false,
            word: true,
        };
        assert_eq!(listed(words, 9), [(0, 0), (1, 7)]);
        assert_eq!(listed(words, 1), [(0, 0)]);
    }
}
