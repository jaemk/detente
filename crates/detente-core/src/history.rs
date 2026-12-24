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
    fn shallow(&self) -> Vec<String> {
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
        let count = format!("-n{count}");
        let shown = path.to_string_lossy();
        let out = self.git(&[
            "log",
            &count,
            "--follow",
            "--no-show-signature",
            "--format=%x1e%h%x00%an%x00%at%x00%s",
            "--name-only",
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
                // The subject, then the names, each after a line break or NUL.
                let rest: Vec<&str> = fields.collect();
                let (subject, names) = rest.split_first()?;
                let (subject, first) = match subject.split_once('\n') {
                    Some((subject, after)) => (subject, Some(after)),
                    None => (*subject, None),
                };
                let named = first
                    .into_iter()
                    .chain(names.iter().copied())
                    .map(str::trim)
                    .find(|n| !n.is_empty());
                Some(FileCommit {
                    hash,
                    author,
                    time,
                    subject: subject.to_owned(),
                    path: named.map_or_else(|| path.to_owned(), PathBuf::from),
                })
            })
            .filter(|c| !c.hash.is_empty())
            .collect();
        Ok(commits)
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
        let summary: Vec<(&str, &str, i64)> = (log.iter())
            .map(|c| (c.subject.as_str(), c.path.to_str().unwrap(), c.time))
            .collect();
        assert_eq!(
            summary,
            [
                ("rename", "b.txt", 1000172800),
                ("change two", "a.txt", 1000086400),
                ("add a", "a.txt", 1000000000)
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
}
