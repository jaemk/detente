//! Finishing a merge, rebase, cherry-pick, or revert that stopped for conflicts (GITOPS-6).

use std::fmt;
use std::path::PathBuf;

use crate::git::{Error, Repo};

/// An operation in progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
    /// `git am` applying patches.
    Am,
}

impl Operation {
    /// The git subcommand that runs the operation.
    pub fn command(self) -> &'static str {
        match self {
            Operation::Merge => "merge",
            Operation::Rebase => "rebase",
            Operation::CherryPick => "cherry-pick",
            Operation::Revert => "revert",
            Operation::Am => "am",
        }
    }

    /// Whether the operation can skip the commit it stopped on. A merge has only one.
    pub fn can_skip(self) -> bool {
        self != Operation::Merge
    }
}

impl fmt::Display for Operation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.command())
    }
}

impl Repo {
    /// The operation in progress, if any. A rebase (or `git am`) is checked first, since its
    /// steps can leave the refs of the other operations behind.
    pub fn operation(&self) -> Option<Operation> {
        let path = |name: &str| {
            let out = self.git(&["rev-parse", "--git-path", name]).ok()?;
            Some(self.root().join(String::from_utf8_lossy(&out).trim_end()))
        };
        let present = |name: &str| path(name).is_some_and(|p| p.exists());
        // `git am` shares rebase-apply with the apply backend of rebase, and marks it its own.
        if present("rebase-apply/applying") {
            return Some(Operation::Am);
        }
        if present("rebase-merge") || present("rebase-apply") {
            return Some(Operation::Rebase);
        }
        [
            ("MERGE_HEAD", Operation::Merge),
            ("CHERRY_PICK_HEAD", Operation::CherryPick),
            ("REVERT_HEAD", Operation::Revert),
        ]
        .into_iter()
        .find(|(head, _)| self.git(&["rev-parse", "-q", "--verify", head]).is_ok())
        .map(|(_, op)| op)
    }

    /// Names for the two sides of the conflicts: the branch checked out, or the commit when
    /// detached (as in a rebase); and the branch or commit being merged, picked, reverted, or
    /// rebased, or `None` when nothing is.
    pub fn side_names(&self) -> (Option<String>, Option<String>) {
        let ours = self
            .text(&["symbolic-ref", "--short", "-q", "HEAD"])
            .or_else(|| self.name_commit("HEAD"));
        let theirs = self.their_head().and_then(|head| self.name_commit(head));
        (ours, theirs)
    }

    /// A local branch at `rev`, or else its short id and subject.
    fn name_commit(&self, rev: &str) -> Option<String> {
        let branches = [
            "for-each-ref",
            "--points-at",
            rev,
            "--format=%(refname:short)",
        ];
        self.text(&[&branches[..], &["refs/heads"]].concat())
            .and_then(|names| names.lines().next().map(str::to_owned))
            .or_else(|| {
                let log = [
                    "log",
                    "-1",
                    "--no-show-signature",
                    "--format=%h %s",
                    rev,
                    "--",
                ];
                self.text(&log)
            })
    }

    /// The trimmed output of `git ARGS`, when it succeeds with any.
    fn text(&self, args: &[&str]) -> Option<String> {
        let out = self.git(args).ok()?;
        let text = String::from_utf8_lossy(&out).trim().to_owned();
        (!text.is_empty()).then_some(text)
    }

    /// Commits the resolution and goes on, keeping git's commit message. Stops again, with an
    /// error, when a later commit of a rebase or sequence conflicts.
    pub fn continue_operation(&self, op: Operation) -> Result<(), Error> {
        self.git(&[op.command(), "--continue"]).map(drop)
    }

    /// The message git prepared for the commit that continuing `op` makes, without its comment
    /// lines; `None` when there is none, and for `git am`, whose messages are the patches'.
    pub fn operation_message(&self, op: Operation) -> Result<Option<String>, Error> {
        if op == Operation::Am {
            return Ok(None);
        }
        let Ok(text) = std::fs::read_to_string(self.message_path(op)?) else {
            return Ok(None);
        };
        let lines: Vec<&str> = text.lines().filter(|l| !l.starts_with('#')).collect();
        let message = lines.join("\n").trim().to_owned();
        Ok((!message.is_empty()).then_some(message))
    }

    /// Makes `message` the commit's message when the operation in progress continues.
    pub fn set_operation_message(&self, op: Operation, message: &str) -> Result<(), Error> {
        let path = self.message_path(op)?;
        std::fs::write(&path, format!("{}\n", message.trim_end())).map_err(|e| Error {
            command: "write the commit message".into(),
            message: e.to_string(),
        })
    }

    /// The file continuing `op` reads its message from: a rebase keeps its own, in a place
    /// that depends on its backend, and the others read `MERGE_MSG`.
    fn message_path(&self, op: Operation) -> Result<PathBuf, Error> {
        if op != Operation::Rebase {
            return self.git_path("MERGE_MSG");
        }
        if self.git_path("rebase-merge")?.is_dir() {
            self.git_path("rebase-merge/message")
        } else {
            self.git_path("rebase-apply/final-commit")
        }
    }

    fn git_path(&self, name: &str) -> Result<PathBuf, Error> {
        let out = self.git(&["rev-parse", "--git-path", name])?;
        Ok(self.root().join(String::from_utf8_lossy(&out).trim_end()))
    }

    /// Ends the operation and restores the branch as it was before it.
    pub fn abort_operation(&self, op: Operation) -> Result<(), Error> {
        self.git(&[op.command(), "--abort"]).map(drop)
    }

    /// Drops the commit the operation stopped on and goes on.
    pub fn skip_operation(&self, op: Operation) -> Result<(), Error> {
        if !op.can_skip() {
            return Err(Error {
                command: format!("{op} --skip"),
                message: format!("a {op} has no commit to skip"),
            });
        }
        self.git(&[op.command(), "--skip"]).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    fn try_git(dir: &Path, args: &[&str]) -> bool {
        Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap()
            .status
            .success()
    }

    fn git(dir: &Path, args: &[&str]) {
        assert!(try_git(dir, args), "git {args:?}");
    }

    /// A repository on `main` where `f` was changed differently on `main` and on `topic`, with
    /// a second commit on `topic` that changes `g`. The identity is in the repository's own
    /// config, so `Repo`'s commands can commit.
    fn diverged() -> (tempfile::TempDir, Repo) {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q", "-b", "main"]);
        git(d, &["config", "user.name", "t"]);
        git(d, &["config", "user.email", "t@example.com"]);
        std::fs::write(d.join("f"), "base\n").unwrap();
        std::fs::write(d.join("g"), "g\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "base"]);
        git(d, &["checkout", "-qb", "topic"]);
        std::fs::write(d.join("f"), "topic\n").unwrap();
        git(d, &["commit", "-qam", "topic f"]);
        std::fs::write(d.join("g"), "topic g\n").unwrap();
        git(d, &["commit", "-qam", "topic g"]);
        git(d, &["checkout", "-q", "main"]);
        std::fs::write(d.join("f"), "main\n").unwrap();
        git(d, &["commit", "-qam", "main f"]);
        let repo = Repo::discover(d).unwrap();
        (dir, repo)
    }

    fn head(dir: &Path) -> String {
        let out = Command::new("git")
            .args(["log", "-1", "--format=%s"])
            .current_dir(dir)
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    #[test]
    fn nothing_in_progress() {
        let (_dir, repo) = diverged();
        assert_eq!(repo.operation(), None);
    }

    #[test]
    fn merge_continues_with_git_s_message() {
        let (dir, repo) = diverged();
        let d = dir.path();
        assert!(!try_git(d, &["merge", "-q", "topic"]), "conflicts");
        assert_eq!(repo.operation(), Some(Operation::Merge));

        std::fs::write(d.join("f"), "both\n").unwrap();
        repo.add(Path::new("f")).unwrap();
        repo.continue_operation(Operation::Merge).unwrap();
        assert_eq!(repo.operation(), None);
        assert_eq!(head(d), "Merge branch 'topic'");
        assert!(repo.skip_operation(Operation::Merge).is_err());
    }

    /// Each operation continuing commits the message set in place of git's.
    #[test]
    fn continuing_takes_the_message_set() {
        let continued = |op: Operation, start: &[&str]| {
            let (dir, repo) = diverged();
            let d = dir.path();
            if op == Operation::Rebase {
                git(d, &["checkout", "-q", "topic"]);
            }
            if op == Operation::Revert {
                std::fs::write(d.join("f"), "later\n").unwrap();
                git(d, &["commit", "-qam", "later"]);
            }
            assert!(!try_git(d, start), "{op}: conflicts");
            let prepared = repo.operation_message(op).unwrap().unwrap();
            assert!(!prepared.lines().any(|l| l.starts_with('#')), "{prepared}");
            std::fs::write(d.join("f"), "both\n").unwrap();
            repo.add(Path::new("f")).unwrap();
            repo.set_operation_message(op, "mine\n\nwhy\n").unwrap();
            repo.continue_operation(op).unwrap();
            assert_eq!(repo.operation(), None, "{op}");
            let subjects = repo.log(2).unwrap();
            assert!(
                subjects.iter().any(|c| c.subject == "mine"),
                "{op}: {subjects:?}"
            );
            prepared
        };
        let merge = continued(Operation::Merge, &["merge", "-q", "topic"]);
        assert_eq!(merge, "Merge branch 'topic'");
        continued(Operation::Rebase, &["rebase", "-q", "main"]);
        continued(Operation::Rebase, &["rebase", "-q", "--apply", "main"]);
        continued(Operation::CherryPick, &["cherry-pick", "topic~1"]);
        continued(Operation::Revert, &["revert", "--no-edit", "HEAD~1"]);
    }

    #[test]
    fn merge_aborts() {
        let (dir, repo) = diverged();
        let d = dir.path();
        assert!(!try_git(d, &["merge", "-q", "topic"]));
        repo.abort_operation(Operation::Merge).unwrap();
        assert_eq!(repo.operation(), None);
        assert_eq!(std::fs::read_to_string(d.join("f")).unwrap(), "main\n");
    }

    #[test]
    fn rebase_continues_skips_and_aborts() {
        let (dir, repo) = diverged();
        let d = dir.path();
        git(d, &["checkout", "-q", "topic"]);
        assert!(!try_git(d, &["rebase", "-q", "main"]), "conflicts");
        assert_eq!(repo.operation(), Some(Operation::Rebase));
        assert_eq!(repo.their_head(), Some("REBASE_HEAD"));

        std::fs::write(d.join("f"), "both\n").unwrap();
        repo.add(Path::new("f")).unwrap();
        repo.continue_operation(Operation::Rebase).unwrap();
        assert_eq!(repo.operation(), None, "the second commit applies cleanly");
        assert_eq!(head(d), "topic g");
        assert_eq!(std::fs::read_to_string(d.join("f")).unwrap(), "both\n");

        git(d, &["reset", "-q", "--hard", "ORIG_HEAD"]);
        assert!(!try_git(d, &["rebase", "-q", "main"]));
        repo.skip_operation(Operation::Rebase).unwrap();
        assert_eq!(repo.operation(), None);
        assert_eq!(std::fs::read_to_string(d.join("f")).unwrap(), "main\n");

        git(d, &["reset", "-q", "--hard", "ORIG_HEAD"]);
        assert!(!try_git(d, &["rebase", "-q", "main"]));
        repo.abort_operation(Operation::Rebase).unwrap();
        assert_eq!(repo.operation(), None);
        assert_eq!(head(d), "topic g");
    }

    #[test]
    fn am_is_not_taken_for_a_rebase() {
        let (dir, repo) = diverged();
        let d = dir.path();
        let patches = tempfile::tempdir().unwrap();
        let out = patches.path().to_str().unwrap();
        git(d, &["format-patch", "-q", "-o", out, "main..topic"]);
        let first = patches.path().join("0001-topic-f.patch");
        let first = first.to_str().unwrap();
        assert!(!try_git(d, &["am", "-q", "-3", first]), "conflicts");
        assert_eq!(repo.operation(), Some(Operation::Am));

        std::fs::write(d.join("f"), "both\n").unwrap();
        repo.add(Path::new("f")).unwrap();
        repo.continue_operation(Operation::Am).unwrap();
        assert_eq!(repo.operation(), None);
        assert_eq!(head(d), "topic f");

        git(d, &["reset", "-q", "--hard", "HEAD~1"]);
        assert!(!try_git(d, &["am", "-q", "-3", first]));
        repo.abort_operation(Operation::Am).unwrap();
        assert_eq!(repo.operation(), None);
        assert_eq!(head(d), "main f");

        // The apply backend of rebase is still a rebase.
        git(d, &["checkout", "-q", "topic"]);
        assert!(!try_git(d, &["rebase", "-q", "--apply", "main"]));
        assert_eq!(repo.operation(), Some(Operation::Rebase));
    }

    #[test]
    fn sides_are_named_by_branch_or_commit() {
        let (dir, repo) = diverged();
        let d = dir.path();
        assert_eq!(repo.side_names(), (Some("main".into()), None));

        assert!(!try_git(d, &["merge", "-q", "topic"]));
        assert_eq!(
            repo.side_names(),
            (Some("main".into()), Some("topic".into()))
        );
        repo.abort_operation(Operation::Merge).unwrap();

        // A rebase is detached on `main`, replaying topic's first commit.
        git(d, &["checkout", "-q", "topic"]);
        assert!(!try_git(d, &["rebase", "-q", "main"]));
        let (ours, theirs) = repo.side_names();
        assert_eq!(ours.as_deref(), Some("main"));
        let theirs = theirs.unwrap();
        assert!(theirs.ends_with(" topic f"), "{theirs}");
    }

    #[test]
    fn cherry_pick_and_revert_are_detected() {
        let (dir, repo) = diverged();
        let d = dir.path();
        assert!(!try_git(d, &["cherry-pick", "topic~1"]));
        assert_eq!(repo.operation(), Some(Operation::CherryPick));
        repo.abort_operation(Operation::CherryPick).unwrap();

        std::fs::write(d.join("f"), "later\n").unwrap();
        git(d, &["commit", "-qam", "later"]);
        assert!(!try_git(d, &["revert", "--no-edit", "HEAD~1"]));
        assert_eq!(repo.operation(), Some(Operation::Revert));
        repo.skip_operation(Operation::Revert).unwrap();
        assert_eq!(repo.operation(), None);
    }
}
