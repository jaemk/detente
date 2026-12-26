//! A file's history (NAVIGA-12): the commit each of its lines last changed in, and the commits
//! that changed it.

use std::path::{Path, PathBuf};

use crate::git::{Error, Repo};

/// The ids of the tree with no files, in SHA-1 and SHA-256 repositories.
const EMPTY_TREES: [&str; 2] = [
    "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
    "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321",
];

/// Whether `id` is that of the tree with no files, which a root commit is compared with.
pub fn is_empty_tree(id: &str) -> bool {
    EMPTY_TREES.contains(&id)
}

/// The commit a line last changed in (see [`Repo::blame`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blamed {
    /// The full hash; all zeros for a line not committed yet.
    pub hash: String,
    pub author: String,
    /// When it was authored, in seconds since the Unix epoch.
    pub time: i64,
    pub summary: String,
    /// The file's path in that commit, relative to the root.
    pub path: PathBuf,
    /// The commit before that one and the file's path in it; `None` when it added the file.
    pub previous: Option<(String, PathBuf)>,
    /// The clone's history starts at the commit (a shallow clone), so an earlier one may have
    /// changed the line.
    pub or_earlier: bool,
}

impl Blamed {
    /// Whether the line is in a commit, not only in the work tree.
    pub fn committed(&self) -> bool {
        !self.hash.bytes().all(|b| b == b'0')
    }
}

/// A commit that changed a file (see [`Repo::file_log`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileCommit {
    /// The abbreviated hash.
    pub hash: String,
    pub author: String,
    /// When it was authored, in seconds since the Unix epoch.
    pub time: i64,
    pub subject: String,
    /// The file's path in that commit, relative to the root: another before a rename.
    pub path: PathBuf,
    /// The lines it added to the file and removed from it; `None` of a binary file, and of a
    /// merge.
    pub lines: Option<(usize, usize)>,
}

/// A commit of a branch (see [`Repo::history`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggedCommit {
    /// The abbreviated hash.
    pub hash: String,
    pub author: String,
    /// When it was authored, in seconds since the Unix epoch.
    pub time: i64,
    pub subject: String,
}

impl Repo {
    /// The commit each line of `path` last changed in, one for each line, as of revision `rev`;
    /// in the work tree when `None`, holding `text` (unsaved edits included) when given, its
    /// changed lines not committed yet.
    pub fn blame(
        &self,
        rev: Option<&str>,
        path: &Path,
        text: Option<&str>,
    ) -> Result<Vec<Blamed>, Error> {
        let shown = path.to_string_lossy();
        let mut args = vec!["blame", "--line-porcelain"];
        let rev = rev.map(|rev| self.revision("blame", rev)).transpose()?;
        match (rev, text) {
            (Some(rev), _) => args.push(rev),
            (None, Some(_)) => args.extend(["--contents", "-"]),
            (None, None) => {}
        }
        args.extend(["--", &shown]);
        let out = match (rev, text) {
            (None, Some(text)) => self.git_with(&args, &[], text.as_bytes())?,
            _ => self.git(&args)?,
        };
        let mut blamed = parse_blame(&String::from_utf8_lossy(&out), path);
        // git says it of a repository's first commit too.
        if blamed.iter().any(|line| line.or_earlier) {
            let cut = self.shallow();
            for line in &mut blamed {
                line.or_earlier = cut.contains(&line.hash);
            }
        }
        Ok(blamed)
    }

    /// The commits a shallow clone's history starts at; none in a whole clone.
    pub(crate) fn shallow(&self) -> Vec<String> {
        let file = self.git(&["rev-parse", "--git-path", "shallow"]).ok();
        let file = file.map(|out| String::from_utf8_lossy(&out).trim_end().to_owned());
        file.and_then(|file| std::fs::read_to_string(self.root().join(file)).ok())
            .map(|text| text.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    /// The last `count` commits of revision `rev` (`HEAD` when `None`) that changed `path`,
    /// newest first, following it through renames.
    pub fn file_log(
        &self,
        rev: Option<&str>,
        path: &Path,
        count: usize,
    ) -> Result<Vec<FileCommit>, Error> {
        let rev = match rev {
            Some(rev) => self.revision("log", rev)?,
            None if self.has_commit("HEAD") => "HEAD",
            None => return Ok(Vec::new()),
        };
        // Not with `--skip`: git follows no rename in a commit it skips.
        let count = format!("-n{count}");
        let shown = literal(path);
        let out = self.git(&[
            "log",
            &count,
            "--follow",
            "--no-show-signature",
            "--format=%x1e%h%x00%an%x00%at%x00%s",
            "--numstat",
            "-z",
            rev,
            "--",
            &shown,
        ])?;
        let out = String::from_utf8_lossy(&out);
        let commits = out
            .split('\x1e')
            .filter_map(|record| {
                let mut fields = record.split('\0');
                let hash = fields.next()?.trim().to_owned();
                let author = fields.next()?.to_owned();
                let time = fields.next()?.parse().unwrap_or(0);
                let subject = fields.next()?.to_owned();
                // Then `ADDED\tREMOVED\tPATH`, whose path is empty for a rename: the old and
                // the new one come after it.
                let counted = fields.next().unwrap_or_default().trim_start();
                let mut counts = counted.splitn(3, '\t');
                let mut lines = || counts.next()?.parse().ok();
                let lines = lines().zip(lines());
                let named =
                    (counts.next().filter(|name| !name.is_empty())).or_else(|| fields.nth(1));
                Some(FileCommit {
                    hash,
                    author,
                    time,
                    subject,
                    path: named.map_or_else(|| path.to_owned(), PathBuf::from),
                    lines,
                })
            })
            .filter(|c| !c.hash.is_empty())
            .collect();
        Ok(commits)
    }

    /// The commit before the one whose whole hash is `id`, or with `newer` the one after it on
    /// the checked out branch, abbreviated: among those that changed the file or folder at
    /// `path` (its path in `id`) when one is given, with its path there. `None` when there is
    /// none.
    pub fn commit_beside(
        &self,
        id: &str,
        path: Option<&Path>,
        newer: bool,
    ) -> Result<Option<(String, Option<PathBuf>)>, Error> {
        let id = self.revision("log", id)?;
        let Some(path) = path else {
            let beside = match newer {
                true => self.child(id)?,
                false => self.commit(&format!("{id}^")).map(|commit| commit.hash),
            };
            return Ok(beside.map(|hash| (hash, None)));
        };
        let folder = self
            .git(&[
                "cat-file",
                "-t",
                &format!("{id}:{}", path.to_string_lossy()),
            ])
            .is_ok_and(|kind| kind.trim_ascii() == b"tree");
        if !newer && !folder {
            let before = self.file_log(Some(id), path, 2)?;
            let before = before.into_iter().find(|c| !id.starts_with(&c.hash));
            return Ok(before.map(|c| (c.hash, Some(c.path))));
        }
        let (within, after) = (literal(path), format!("{id}..HEAD"));
        let args: &[&str] = match newer {
            true if !self.has_commit("HEAD") => return Ok(None),
            true => &["--reverse", "--ancestry-path", &after],
            false => &["-n2", id],
        };
        let log = ["log", "--no-show-signature", "--format=%h"];
        let out = self.git(&[&log, args, &["--", &within]].concat())?;
        let out = String::from_utf8_lossy(&out);
        let Some(hash) = out.lines().find(|hash| !id.starts_with(hash)) else {
            return Ok(None);
        };
        // A file it renamed is at another path from there on.
        let renamed = match newer && !folder {
            true => (self
                .changed(&self.parent_or_empty(hash), Some(hash), None)?
                .into_iter())
            .find(|file| file.from.as_deref() == Some(path))
            .map(|file| file.path),
            false => None,
        };
        let path = renamed.unwrap_or_else(|| path.to_owned());
        Ok(Some((hash.to_owned(), Some(path))))
    }

    /// The commit made on `id` that the checked out branch has: the one it went on with, where
    /// others were made on it too.
    fn child(&self, id: &str) -> Result<Option<String>, Error> {
        if !self.has_commit("HEAD") {
            return Ok(None);
        }
        let after = format!("{id}..HEAD");
        // The oldest one after it, which is made on it, or no other in between is.
        let oldest = |how: &str| -> Result<Option<(String, bool)>, Error> {
            let out = self.git(&["log", "--no-show-signature", how, "--format=%h %P", &after])?;
            let out = String::from_utf8_lossy(&out);
            Ok(out.lines().last().map(|line| {
                let mut hashes = line.split(' ');
                let hash = hashes.next().unwrap_or_default().to_owned();
                (hash, hashes.next() == Some(id))
            }))
        };
        if let Some((hash, true)) = oldest("--first-parent")? {
            return Ok(Some(hash));
        }
        Ok(oldest("--ancestry-path")?.map(|(hash, _)| hash))
    }

    /// Up to `count` commits of the checked out branch, newest first, after the newest `skip`;
    /// none before the first commit.
    pub fn history(&self, skip: usize, count: usize) -> Result<Vec<LoggedCommit>, Error> {
        if !self.has_commit("HEAD") {
            return Ok(Vec::new());
        }
        let (skip, count) = (format!("--skip={skip}"), format!("-n{count}"));
        let out = self.git(&[
            "log",
            &skip,
            &count,
            "--no-show-signature",
            "--format=%h%x00%an%x00%at%x00%s",
            "HEAD",
        ])?;
        let commits = String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|line| {
                let mut fields = line.splitn(4, '\0');
                Some(LoggedCommit {
                    hash: fields.next()?.to_owned(),
                    author: fields.next()?.to_owned(),
                    time: fields.next()?.parse().unwrap_or(0),
                    subject: fields.next()?.to_owned(),
                })
            })
            .collect();
        Ok(commits)
    }

    /// The base to diff commit `rev` from to show what it changed: its first parent, else
    /// the empty tree.
    pub fn parent_or_empty(&self, rev: &str) -> String {
        let parent = format!("{rev}^");
        match self.has_commit(&parent) {
            true => parent,
            false => self.empty_tree(),
        }
    }

    /// The id of the tree with no files, as this repository's object format names it
    /// (WORKSP-8). git knows the tree without it being stored.
    pub fn empty_tree(&self) -> String {
        self.git(&["hash-object", "-t", "tree", "/dev/null"])
            .ok()
            .and_then(|id| String::from_utf8(id).ok())
            .map_or_else(|| EMPTY_TREES[0].to_owned(), |id| id.trim().to_owned())
    }
}

/// `path` as git is to take it: as a name, not a pattern (`:gen` or `app/[id]`).
fn literal(path: &Path) -> String {
    format!(":(literal){}", path.to_string_lossy())
}

/// The lines of `git blame --line-porcelain`'s output, one for each line of the file: each a
/// header naming the commit, its fields, then the line after a tab. `path` stands for a
/// commit's missing `filename`.
fn parse_blame(out: &str, path: &Path) -> Vec<Blamed> {
    let mut blamed = Vec::new();
    let mut current: Option<Blamed> = None;
    for line in out.lines() {
        if line.starts_with('\t') {
            blamed.extend(current.take());
            continue;
        }
        let Some(at) = current.as_mut() else {
            let hash = line.split(' ').next().unwrap_or_default();
            current = Some(Blamed {
                hash: hash.to_owned(),
                author: String::new(),
                time: 0,
                summary: String::new(),
                path: path.to_owned(),
                previous: None,
                or_earlier: false,
            });
            continue;
        };
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        match key {
            "author" => at.author = value.to_owned(),
            "author-time" => at.time = value.parse().unwrap_or(0),
            "boundary" => at.or_earlier = true,
            "summary" => at.summary = value.to_owned(),
            "filename" => at.path = PathBuf::from(value),
            "previous" => {
                let previous = value.split_once(' ');
                at.previous = previous.map(|(hash, path)| (hash.to_owned(), PathBuf::from(path)));
            }
            _ => {}
        }
    }
    blamed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str], at: &str) {
        let ok = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "init.defaultBranch=main"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_DATE", at)
            .env("GIT_COMMITTER_DATE", at)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    }

    /// A repository where `a.txt` is committed, changed, then renamed to `b.txt`.
    fn repo() -> (tempfile::TempDir, Repo) {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"], "1000000000 +0000");
        std::fs::write(d.join("a.txt"), "one\ntwo\n").unwrap();
        git(d, &["add", "."], "1000000000 +0000");
        git(d, &["commit", "-qm", "add a"], "1000000000 +0000");
        std::fs::write(d.join("a.txt"), "one\n2\n").unwrap();
        git(d, &["commit", "-qam", "change two"], "1000086400 +0000");
        git(d, &["mv", "a.txt", "b.txt"], "1000172800 +0000");
        git(
            d,
            &["commit", "-qm", "rename\n\nThe body."],
            "1000172800 +0000",
        );
        let repo = Repo::discover(d).unwrap();
        (dir, repo)
    }

    #[test]
    fn a_sha256_repository_compares_its_root_commit_with_its_own_empty_tree() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let init = Command::new("git")
            .args(["init", "-q", "--object-format=sha256"])
            .current_dir(d)
            .output()
            .unwrap();
        if !init.status.success() {
            eprintln!("skipped: this git has no SHA-256 repositories");
            return;
        }
        std::fs::write(d.join("a.txt"), "one\n").unwrap();
        git(d, &["add", "."], "1000000000 +0000");
        git(d, &["commit", "-qm", "add a"], "1000000000 +0000");
        let repo = Repo::discover(d).unwrap();

        let base = repo.parent_or_empty("HEAD");
        assert_eq!(base.len(), 64);
        assert!(is_empty_tree(&base));
        let changed = repo.changed(&base, Some("HEAD"), None).unwrap();
        assert_eq!(changed.len(), 1);
    }

    #[test]
    fn blame_tells_where_a_shallow_clone_s_history_starts() {
        let (_dir, whole) = repo();
        let into = tempfile::tempdir().unwrap();
        let from = format!("file://{}", whole.root().display());
        let at = "1000259200 +0000";
        git(
            into.path(),
            &["clone", "-q", "--depth", "1", &from, "c"],
            at,
        );
        let clone = into.path().join("c");
        std::fs::write(clone.join("b.txt"), "one\ntwo\n").unwrap();
        git(&clone, &["commit", "-qam", "again"], at);
        let repo = Repo::discover(&clone).unwrap();
        let blamed = repo.blame(None, Path::new("b.txt"), None).unwrap();
        let said: Vec<_> = (blamed.iter())
            .map(|line| (line.summary.as_str(), line.or_earlier))
            .collect();
        assert_eq!(said, [("rename", true), ("again", false)]);
    }

    #[test]
    fn blame_names_each_line_s_commit() {
        let (_dir, repo) = repo();
        let b = Path::new("b.txt");
        let blamed = repo.blame(None, b, None).unwrap();
        let summary: Vec<(&str, i64, &str)> = (blamed.iter())
            .map(|l| (l.summary.as_str(), l.time, l.path.to_str().unwrap()))
            .collect();
        assert_eq!(
            summary,
            [
                ("add a", 1000000000, "a.txt"),
                ("change two", 1000086400, "a.txt")
            ],
            "through the rename"
        );
        assert_eq!(blamed[0].author, "t");
        assert!(blamed.iter().all(Blamed::committed));
        assert_eq!(blamed[0].previous, None, "the first commit added it");
        assert!(!blamed.iter().any(|line| line.or_earlier));
        let previous = blamed[1].previous.as_ref().expect("an earlier commit");
        assert_eq!(
            (&previous.0, &previous.1),
            (&blamed[0].hash, &blamed[0].path)
        );

        // Unsaved text: changed and added lines are not committed yet.
        let blamed = repo.blame(None, b, Some("one\nTWO\nthree\n")).unwrap();
        let committed: Vec<bool> = blamed.iter().map(Blamed::committed).collect();
        assert_eq!(committed, [true, false, false]);

        // A revision's file.
        let blamed = repo
            .blame(Some("HEAD~1"), Path::new("a.txt"), None)
            .unwrap();
        assert_eq!(blamed.len(), 2);
        assert!(repo.blame(Some("-x"), b, None).is_err(), "not a revision");
    }

    #[test]
    fn file_logs_follow_renames_newest_first() {
        let (_dir, repo) = repo();
        let log = repo.file_log(None, Path::new("b.txt"), 10).unwrap();
        let summary: Vec<_> = (log.iter())
            .map(|c| {
                (
                    c.subject.as_str(),
                    c.path.to_str().unwrap(),
                    c.time,
                    c.lines,
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("rename", "b.txt", 1000172800, Some((0, 0))),
                ("change two", "a.txt", 1000086400, Some((1, 1))),
                ("add a", "a.txt", 1000000000, Some((2, 0)))
            ]
        );
        assert_eq!(log[0].author, "t");
        assert_eq!(log[0].hash.len(), 7);
        assert_eq!(repo.file_log(None, Path::new("b.txt"), 1).unwrap().len(), 1);
        assert_eq!(
            repo.file_log(Some("HEAD~2"), Path::new("a.txt"), 10)
                .unwrap()
                .len(),
            1
        );

        assert_eq!(
            repo.parent_or_empty(&log[0].hash),
            format!("{}^", log[0].hash)
        );
        assert_eq!(repo.parent_or_empty(&log[2].hash), repo.empty_tree());
        assert!(is_empty_tree(&repo.empty_tree()));

        let subjects = |skip, count| -> Vec<String> {
            let history = repo.history(skip, count).unwrap();
            history.into_iter().map(|c| c.subject).collect()
        };
        assert_eq!(subjects(0, 2), ["rename", "change two"]);
        assert_eq!(subjects(2, 2), ["add a"]);
        assert!(subjects(3, 2).is_empty());
        let newest = &repo.history(0, 1).unwrap()[0];
        assert_eq!((newest.author.as_str(), newest.time), ("t", 1000172800));
        assert_eq!(newest.hash, log[0].hash);
    }

    /// The subject of the commit beside `rev` and the path given with it.
    fn beside(repo: &Repo, rev: &str, path: Option<&str>, newer: bool) -> Option<String> {
        let id = repo.commit(rev).unwrap().id;
        let (hash, path) = repo
            .commit_beside(&id, path.map(Path::new), newer)
            .unwrap()?;
        let subject = repo.commit(&hash).unwrap().subject().to_owned();
        Some(match path {
            Some(path) => format!("{subject}: {}", path.display()),
            None => subject,
        })
    }

    #[test]
    fn the_commits_beside_one_are_those_of_the_file_or_of_the_branch() {
        let (dir, repo) = repo();
        let d = dir.path();
        std::fs::create_dir(d.join("in")).unwrap();
        std::fs::write(d.join("in/[c].txt"), "c\n").unwrap();
        git(d, &["add", "."], "1000259200 +0000");
        git(d, &["commit", "-qm", "add c"], "1000259200 +0000");
        std::fs::write(d.join("in/[c].txt"), "c\nd\n").unwrap();
        std::fs::write(d.join("in/c.txt"), "of another name\n").unwrap();
        std::fs::write(d.join("b.txt"), "one\n2\n3\n").unwrap();
        git(d, &["add", "."], "1000345600 +0000");
        git(d, &["commit", "-qm", "change all"], "1000345600 +0000");

        // A file's, through its rename both ways.
        let step = |rev, path, newer| beside(&repo, rev, Some(path), newer);
        let found = |text: &str| Some(text.to_owned());
        assert_eq!(step("HEAD", "b.txt", false), found("rename: b.txt"));
        assert_eq!(step("HEAD~2", "b.txt", false), found("change two: a.txt"));
        assert_eq!(step("HEAD~4", "a.txt", false), None);
        assert_eq!(step("HEAD~4", "a.txt", true), found("change two: a.txt"));
        assert_eq!(step("HEAD~3", "a.txt", true), found("rename: b.txt"));
        assert_eq!(step("HEAD~2", "b.txt", true), found("change all: b.txt"));
        assert_eq!(step("HEAD", "b.txt", true), None);
        // One from a commit that left the file alone.
        assert_eq!(step("HEAD~1", "b.txt", false), found("rename: b.txt"));
        // The path is a name, not a pattern.
        assert_eq!(
            step("HEAD", "in/[c].txt", false),
            found("add c: in/[c].txt")
        );
        assert_eq!(step("HEAD", "in/c.txt", false), None);
        // A folder's.
        assert_eq!(step("HEAD", "in", false), found("add c: in"));
        assert_eq!(step("HEAD~1", "in", true), found("change all: in"));

        // The branch's, which goes on with its own where another was made on the same one.
        let step = |rev, newer| beside(&repo, rev, None, newer);
        assert_eq!(step("HEAD", false), found("add c"));
        assert_eq!(step("HEAD~4", false), None);
        assert_eq!(step("HEAD", true), None);
        git(d, &["switch", "-qc", "side", "HEAD~1"], "1000350000 +0000");
        std::fs::write(d.join("side.txt"), "s\n").unwrap();
        git(d, &["add", "."], "1000350000 +0000");
        git(d, &["commit", "-qm", "on the side"], "1000300000 +0000");
        assert_eq!(step("main", true), None, "not on this branch");
        git(d, &["switch", "-q", "main"], "1000350000 +0000");
        git(
            d,
            &["merge", "-q", "--no-ff", "-m", "merge", "side"],
            "1000350000 +0000",
        );
        assert_eq!(step("HEAD~2", true), found("change all"));
        assert_eq!(step("side", true), found("merge"));
        assert_eq!(step("HEAD", false), found("change all"));
        assert!(repo.commit_beside("-x", None, true).is_err());
    }
}
