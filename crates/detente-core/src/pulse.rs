//! Whether anything in a work tree changed, for as little as one `git status`: what is read of it in
//! full (its diff, its marks) takes many commands, and is read again only when this differs.

use std::path::{Path, PathBuf};

use crate::git::{Error, Repo};

/// What of a file changes when it is written, replaced, or removed.
type Stamp = Option<(u64, std::time::SystemTime, (i64, i64), u64)>;

/// A work tree as it was looked at: another one is of files, an index, a commit, or an operation
/// that differ.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pulse {
    /// What `git status` lists: the branch, the commit, and what is changed and staged.
    status: Vec<u8>,
    /// The commits of the revisions asked for, and those the changed submodules are at.
    commits: Vec<Option<Vec<u8>>>,
    /// Of the files listed, whose text changes without the list doing so, and of those in git's
    /// directory that say what is in progress.
    stamps: Vec<Stamp>,
}

/// The files in a work tree's git directory that say what it is in the middle of.
const PROGRESS: [&str; 8] = [
    "MERGE_HEAD",
    "MERGE_MSG",
    "SQUASH_MSG",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "rebase-merge",
    "rebase-apply",
    "rebase-apply/applying",
];

impl Repo {
    /// The [`Pulse`] of the work tree, and of the commits that `revs` are.
    pub fn pulse(&self, revs: &[&str]) -> Result<Pulse, Error> {
        let status = self.git(&[
            "status",
            "--porcelain=v2",
            "--branch",
            "--no-renames",
            "-z",
            "--untracked-files=all",
        ])?;
        let commit = |repo: &Repo, rev: &str| {
            let commit = format!("{rev}^{{commit}}");
            repo.git(&["rev-parse", "--verify", "-q", "--end-of-options", &commit])
                .ok()
        };
        // The status names `HEAD`, and a hash can not come to be another commit.
        let moving = |rev: &&&str| !matches!(**rev, "HEAD" | "") && !is_hash(rev);
        let submodules = listed(&status).filter(|(_, submodule)| *submodule);
        let commits = (revs.iter().filter(moving).map(|rev| commit(self, rev)))
            .chain(submodules.map(|(path, _)| commit(&Repo::at(self.root().join(path)), "HEAD")))
            .collect();
        let own = git_dir(self.root());
        let shared = std::fs::read_to_string(own.join("commondir"))
            .map_or_else(|_| own.clone(), |dir| own.join(dir.trim_end()));
        let stamps = (listed(&status).map(|(path, _)| self.root().join(path)))
            .chain(PROGRESS.iter().map(|name| own.join(name)))
            .chain([shared.join("config")])
            .map(|path| stamp(&path))
            .collect();
        Ok(Pulse {
            status,
            commits,
            stamps,
        })
    }
}

fn is_hash(rev: &str) -> bool {
    matches!(rev.len(), 40 | 64) && rev.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The git directory of the work tree at `root`, which a linked work tree has a file to.
fn git_dir(root: &Path) -> PathBuf {
    let dir = root.join(".git");
    let named = std::fs::read_to_string(&dir).ok();
    match named
        .as_deref()
        .and_then(|text| text.strip_prefix("gitdir: "))
    {
        Some(at) => root.join(at.trim_end()),
        None => dir,
    }
}

/// The paths in `status`, as `git status --porcelain=v2 -z --no-renames` prints it, and whether each
/// is a submodule.
fn listed(status: &[u8]) -> impl Iterator<Item = (PathBuf, bool)> + '_ {
    status.split(|b| *b == 0).filter_map(|entry| {
        // The fields before the path, by the kind of entry.
        let fields = match entry.first()? {
            b'1' => 8,
            b'u' => 10,
            b'?' => 1,
            _ => return None,
        };
        let path = entry.splitn(fields + 1, |b| *b == b' ').nth(fields)?;
        // `1 .M SC.. ...`
        let submodule = entry[0] != b'?' && entry.get(5) == Some(&b'S');
        Some((path_of(path), submodule))
    })
}

#[cfg(unix)]
fn path_of(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt as _;

    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

#[cfg(not(unix))]
fn path_of(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::symlink_metadata(path).ok()?;
    #[cfg(unix)]
    let (changed, file) = {
        use std::os::unix::fs::MetadataExt as _;
        ((meta.ctime(), meta.ctime_nsec()), meta.ino())
    };
    #[cfg(not(unix))]
    let (changed, file) = ((0, 0), 0);
    Some((meta.len(), meta.modified().ok()?, changed, file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let done = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            done.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&done.stderr)
        );
    }

    #[test]
    fn a_pulse_differs_after_each_change_to_a_work_tree_and_only_then() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q", "-b", "main"]);
        for name in ["a b.txt", "c.txt"] {
            std::fs::write(d.join(name), "one\n").unwrap();
        }
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        git(d, &["branch", "other"]);
        let linked = dir.path().join("linked");
        git(d, &["worktree", "add", "-q", "--detach", "linked"]);
        std::fs::write(d.join(".git/info/exclude"), "linked\n").unwrap();

        let repo = Repo::at(d.to_path_buf());
        let read = || repo.pulse(&["HEAD", "other"]).unwrap();
        let mut last = read();
        assert_eq!(read(), last, "nothing changed");
        let mut differs = |what: &str| {
            let now = read();
            assert_ne!(now, last, "{what}");
            assert_eq!(read(), now, "nothing changed after: {what}");
            last = now;
        };
        std::fs::write(d.join("a b.txt"), "two\n").unwrap();
        differs("a file is changed");
        std::fs::write(d.join("a b.txt"), "six\n").unwrap();
        differs("a changed file is changed again");
        git(d, &["add", "a b.txt"]);
        differs("it is staged");
        std::fs::write(d.join("new"), "n").unwrap();
        differs("a file is new");
        std::fs::write(d.join("new"), "m").unwrap();
        differs("a new file is changed");
        git(d, &["commit", "-qm", "two"]);
        differs("it is committed");
        git(d, &["branch", "-qf", "other", "HEAD"]);
        differs("the revision compared with moves");
        std::fs::write(d.join(".git/MERGE_MSG"), "Merge x\n").unwrap();
        differs("a merge is prepared");
        git(d, &["remote", "add", "origin", "elsewhere"]);
        differs("a remote is new");
        git(d, &["switch", "-q", "other"]);
        differs("another branch is checked out");
        for name in ["two", "three", "four"] {
            // The status is the same from the second on.
            let at = d.join("sub");
            if name == "two" {
                git(d, &["init", "-q", "sub"]);
                git(&at, &["commit", "-qm", "one", "--allow-empty"]);
                git(d, &["add", "sub"]);
                differs("a submodule is added");
            }
            git(&at, &["commit", "-qm", name, "--allow-empty"]);
            differs("a submodule is at another commit");
        }

        let repo = Repo::at(linked.clone());
        let before = repo.pulse(&[]).unwrap();
        let own = d.join(".git/worktrees/linked");
        std::fs::write(own.join("MERGE_MSG"), "Merge x\n").unwrap();
        assert_ne!(repo.pulse(&[]).unwrap(), before, "in a linked work tree");
    }

    #[test]
    fn the_files_of_a_status_are_those_it_lists() {
        let oid = "0".repeat(40);
        let status = [
            "# branch.oid (initial)".to_owned(),
            format!("1 .M N... 100644 100644 100644 {oid} {oid} a b/c d.txt"),
            format!("u UU N... 100644 100644 100644 100644 {oid} {oid} {oid} in conflict"),
            format!("1 .M SC.. 160000 160000 160000 {oid} {oid} sub"),
            "? new Sile".to_owned(),
        ]
        .join("\0");
        let paths: Vec<_> = listed(status.as_bytes()).collect();
        let expected = [
            ("a b/c d.txt", false),
            ("in conflict", false),
            ("sub", true),
            ("new Sile", false),
        ];
        assert_eq!(
            paths,
            expected.map(|(path, sub)| (PathBuf::from(path), sub))
        );
    }
}
