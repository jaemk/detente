//! Fetching, pulling, and pushing the branch checked out (GITOPS-3). Each runs git as the user's
//! configuration has it, reports its progress to the [`crate::wait::Wait`] it is part of, and
//! says what it did in a line.

use crate::git::{Error, Head, Repo};
use crate::operation::Started;
use crate::wait::CANCELLED;

/// `1 commit`, `2 commits`.
fn commits(count: usize) -> String {
    match count {
        1 => "1 commit".into(),
        count => format!("{count} commits"),
    }
}

/// What `error` says of git's, without the lines that are advice or name the remote's URL, and
/// with what to do when git would have asked for a password.
fn said(error: &Error) -> String {
    if error.message == CANCELLED {
        return CANCELLED.into();
    }
    let lines: Vec<&str> = (error.message.lines())
        .filter(|line| !line.starts_with("hint: ") && *line != "hint:" && !line.starts_with("To "))
        .collect();
    let message = lines.join("\n");
    let asked = ["terminal prompts disabled", "could not read Username"];
    match asked.iter().any(|asked| message.contains(asked)) {
        true => format!(
            "{message}\ngit has no credentials for the remote: run `gh auth setup-git`, or the \
             command once in a terminal"
        ),
        false => message,
    }
}

impl Repo {
    /// The names of the remotes.
    pub fn remotes(&self) -> Result<Vec<String>, Error> {
        let out = self.git(&["remote"])?;
        let names = String::from_utf8_lossy(&out);
        Ok(names.lines().map(str::to_owned).collect())
    }

    /// The value of configuration `key`, when it has one.
    fn config(&self, key: &str) -> Option<String> {
        let out = self.git(&["config", "--get", key]).ok()?;
        Some(String::from_utf8_lossy(&out).trim_end().to_owned())
    }

    /// What is checked out, with how far it is from its upstream.
    pub fn head(&self) -> Result<Head, String> {
        self.status_and_head()
            .map(|(_, head)| head)
            .map_err(|e| e.to_string())
    }

    /// Fetches the commit with the whole hash `sha` from `remote`, which its host must have on a
    /// branch, a tag, or a pull request.
    pub fn fetch_commit(&self, remote: &str, sha: &str) -> Result<(), String> {
        self.fetch_ref(remote, sha)
    }

    /// Fetches `refspec` from `remote`.
    pub(crate) fn fetch_ref(&self, remote: &str, refspec: &str) -> Result<(), String> {
        self.git_transfer(&["fetch", "--quiet", "--no-tags", "--", remote, refspec])
            .map_err(|e| format!("could not fetch it: {}", said(&e)))
    }

    /// Fetches from the branch's remote (`git fetch`), and says how far the branch is from its
    /// upstream then.
    pub fn fetch(&self) -> Result<String, String> {
        self.git_transfer(&["fetch", "--quiet"])
            .map_err(|e| format!("could not fetch: {}", said(&e)))?;
        let head = self.head()?;
        let (Some(branch), Some(upstream)) = (&head.branch, &head.upstream) else {
            return Ok("fetched".into());
        };
        if head.gone {
            return Ok(format!(
                "fetched: {upstream}, the upstream of {branch}, is gone"
            ));
        }
        Ok(match (head.ahead, head.behind) {
            (0, 0) => format!("fetched: {branch} is up to date with {upstream}"),
            (ahead, 0) => format!(
                "fetched: {branch} is {} ahead of {upstream}",
                commits(ahead)
            ),
            (0, behind) => format!("fetched: {branch} is {} behind {upstream}", commits(behind)),
            (ahead, behind) => format!(
                "fetched: {branch} is {} ahead of {upstream} and {} behind",
                commits(ahead),
                commits(behind)
            ),
        })
    }

    /// Brings the branch up to its upstream (`git pull`), by a merge or a rebase as git is
    /// configured. A branch that has commits of its own, with neither configured, is left as it
    /// is.
    pub fn pull(&self) -> Result<Started, String> {
        let head = self.head()?;
        let Some(branch) = head.branch else {
            return Err("could not pull: no branch is checked out".into());
        };
        let Some(upstream) = head.upstream else {
            return Err(format!("could not pull: {branch} has no upstream"));
        };
        let before = self.head_id();
        if let Err(error) = self.git_transfer(&["pull", "--quiet"]) {
            // What git says of conflicts is not on its standard error.
            if (self.operation()).is_some_and(|op| self.conflicted(op, &error)) {
                return Ok(Started::Conflicts);
            }
            let now = self.head()?;
            let rebase = format!("branch.{branch}.rebase");
            let set = ["pull.rebase", "pull.ff", &rebase];
            if error.message != CANCELLED
                && now.ahead > 0
                && now.behind > 0
                && set.iter().all(|key| self.config(key).is_none())
            {
                return Err(format!(
                    "could not pull: {branch} and {upstream} both have commits the other does \
                     not. Choose how git joins them: `git config pull.rebase false` merges, \
                     `true` rebases"
                ));
            }
            return Err(format!("could not pull: {}", said(&error)));
        }
        let new = before.map_or(0, |before| {
            let range = format!("{before}..@{{upstream}}");
            let out = self.git(&["rev-list", "--count", &range]);
            out.ok()
                .and_then(|out| String::from_utf8_lossy(&out).trim().parse().ok())
                .unwrap_or(0)
        });
        Ok(self.went_through(match new {
            0 => format!("{branch} is up to date with {upstream}"),
            new => format!("pulled {} from {upstream} into {branch}", commits(new)),
        }))
    }

    /// The remote a branch without an upstream is pushed to: the one configured, `origin`, or
    /// the only one.
    fn push_remote(&self, branch: &str) -> Result<String, String> {
        let configured = [
            format!("branch.{branch}.pushRemote"),
            "remote.pushDefault".into(),
            format!("branch.{branch}.remote"),
        ];
        // `.` is this repository: the branch's upstream is another one here.
        let set = configured.iter().filter_map(|key| self.config(key));
        if let Some(remote) = set.into_iter().find(|remote| remote != ".") {
            return Ok(remote);
        }
        let mut remotes = self.remotes().map_err(|e| e.to_string())?;
        match remotes.iter().position(|r| r == "origin") {
            Some(origin) => Ok(remotes.swap_remove(origin)),
            None if remotes.len() == 1 => Ok(remotes.swap_remove(0)),
            None if remotes.is_empty() => Err("there is no remote to push to".into()),
            None => Err(format!(
                "which remote to push {branch} to is not known: set `git config \
                 remote.pushDefault` to one of {}",
                remotes.join(", ")
            )),
        }
    }

    /// Pushes the branch checked out to its upstream (`git push`). One without an upstream, or
    /// made from another branch's, goes to a branch of its own name, its upstream from then on.
    /// `force` replaces commits there that were seen here (`--force-with-lease`), not ones
    /// pushed since.
    pub fn push_branch(&self, force: bool) -> Result<String, String> {
        let failed = |why: String| format!("could not push: {why}");
        let head = self.head()?;
        let Some(branch) = head.branch else {
            return Err(failed("no branch is checked out".into()));
        };
        if self.head_id().is_none() {
            return Err(failed(format!("{branch} has no commits")));
        }
        let own = head.upstream.filter(|upstream| {
            upstream
                .split_once('/')
                .is_some_and(|(_, name)| name == branch)
                || self.config("push.default").is_some()
        });
        let mut args = vec!["push", "--quiet"];
        // Of one that is gone no commits were seen that a lease could name.
        if force && !head.gone {
            args.extend(["--force-with-lease", "--force-if-includes"]);
        }
        let remote;
        let to = match &own {
            Some(upstream) => upstream.clone(),
            None => {
                remote = self.push_remote(&branch).map_err(failed)?;
                args.extend(["--set-upstream", &remote, &branch]);
                format!("{remote}/{branch}")
            }
        };
        self.git_transfer(&args).map_err(|error| {
            let message = &error.message;
            let behind = ["(non-fast-forward)", "(fetch first)"];
            if behind.iter().any(|why| message.contains(why)) {
                return failed(format!(
                    "{to} has commits {branch} does not. Pull them first, or replace them with \
                     Push with Force"
                ));
            }
            if ["(stale info)", "(remote ref updated since checkout)"]
                .iter()
                .any(|why| message.contains(why))
            {
                return failed(format!(
                    "{to} has commits that were not seen here. Fetch, and look at them first"
                ));
            }
            failed(said(&error))
        })?;
        Ok(match (own, force, head.ahead) {
            (None, ..) => format!("pushed {branch} to {to}, its upstream now"),
            (Some(_), ..) if head.gone => format!("pushed {branch} to {to}, which was gone"),
            (Some(_), true, _) => format!("pushed {branch} to {to}, replacing what it had"),
            (Some(_), false, 0) => format!("{to} is up to date with {branch}"),
            (Some(_), false, ahead) => format!("pushed {} to {to}", commits(ahead)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operation::STASH_CONFLICTS;
    use std::path::Path;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn commit(dir: &Path, file: &str, text: &str) {
        std::fs::write(dir.join(file), text).unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", &format!("{file}: {}", text.trim())]);
    }

    /// A bare repository, `ours` cloned from it with a commit on `main`, and `theirs`.
    fn clones() -> (tempfile::TempDir, Repo, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q", "--bare", "-b", "main", "hub"]);
        for name in ["ours", "theirs"] {
            git(d, &["clone", "-q", "hub", name]);
            let clone = d.join(name);
            git(&clone, &["config", "user.name", "Me"]);
            git(&clone, &["config", "user.email", "me@example.com"]);
            // The user's own does not decide what the tests see.
            git(&clone, &["config", "commit.gpgsign", "false"]);
        }
        let (ours, theirs) = (d.join("ours"), d.join("theirs"));
        git(&ours, &["switch", "-qC", "main"]);
        commit(&ours, "a", "one\n");
        git(&ours, &["push", "-q", "-u", "origin", "main"]);
        git(&theirs, &["fetch", "-q"]);
        git(&theirs, &["switch", "-qC", "main", "origin/main"]);
        (dir, Repo::discover(&ours).unwrap(), theirs)
    }

    #[test]
    fn fetch_pull_and_push_say_what_they_did() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root().to_owned();
        assert_eq!(
            ours.fetch().unwrap(),
            "fetched: main is up to date with origin/main"
        );
        commit(&theirs, "b", "1\n");
        commit(&theirs, "b", "2\n");
        git(&theirs, &["push", "-q"]);
        assert_eq!(
            ours.fetch().unwrap(),
            "fetched: main is 2 commits behind origin/main"
        );
        let done = |said: &str| Ok(Started::Done(said.into()));
        assert_eq!(
            ours.pull(),
            done("pulled 2 commits from origin/main into main")
        );
        assert_eq!(std::fs::read_to_string(d.join("b")).unwrap(), "2\n");
        assert_eq!(ours.pull(), done("main is up to date with origin/main"));

        commit(&d, "a", "two\n");
        assert_eq!(
            ours.fetch().unwrap(),
            "fetched: main is 1 commit ahead of origin/main"
        );
        assert_eq!(
            ours.push_branch(false).unwrap(),
            "pushed 1 commit to origin/main"
        );
        assert_eq!(
            ours.push_branch(false).unwrap(),
            "origin/main is up to date with main"
        );
    }

    #[test]
    fn a_branch_without_an_upstream_gets_one_of_its_name() {
        let (_dir, ours, _) = clones();
        let d = ours.root();
        git(d, &["switch", "-qc", "fix"]);
        assert_eq!(
            ours.pull(),
            Err("could not pull: fix has no upstream".into())
        );
        let said = "pushed fix to origin/fix, its upstream now";
        assert_eq!(ours.push_branch(false).unwrap(), said);
        assert_eq!(
            git(d, &["rev-parse", "--abbrev-ref", "@{upstream}"]),
            "origin/fix"
        );
        // One made from `origin/main` is not pushed there.
        git(d, &["switch", "-qc", "other", "--track", "origin/main"]);
        commit(d, "a", "other\n");
        let said = "pushed other to origin/other, its upstream now";
        assert_eq!(ours.push_branch(false).unwrap(), said);

        git(d, &["switch", "-q", "--detach"]);
        for said in [ours.push_branch(false), ours.pull().map(|_| String::new())] {
            assert!(said.unwrap_err().ends_with("no branch is checked out"));
        }
        git(d, &["switch", "-qc", "alone"]);
        git(d, &["remote", "remove", "origin"]);
        assert_eq!(
            ours.push_branch(false),
            Err("could not push: there is no remote to push to".into())
        );
    }

    #[test]
    fn a_branch_whose_upstream_is_gone_is_made_there_again() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root();
        git(d, &["config", "fetch.prune", "true"]);
        git(d, &["switch", "-qc", "fix"]);
        commit(d, "a", "fix\n");
        ours.push_branch(false).unwrap();
        for force in [false, true] {
            git(&theirs, &["push", "-q", "origin", ":fix"]);
            assert_eq!(
                ours.fetch().unwrap(),
                "fetched: origin/fix, the upstream of fix, is gone"
            );
            assert!(ours.head().unwrap().gone);
            let said = "pushed fix to origin/fix, which was gone";
            assert_eq!(ours.push_branch(force).unwrap(), said);
            assert!(!ours.head().unwrap().gone);
        }
    }

    #[test]
    fn what_the_remote_has_is_replaced_only_when_it_was_seen() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root();
        commit(&theirs, "b", "theirs\n");
        git(&theirs, &["push", "-q"]);
        commit(d, "b", "ours\n");
        let refused = ours.push_branch(false).unwrap_err();
        assert!(refused.contains("Pull them first"), "{refused}");
        let refused = ours.push_branch(true).unwrap_err();
        assert!(refused.contains("not seen here"), "{refused}");

        // An amended commit replaces the one pushed.
        git(d, &["reset", "-q", "--hard", "origin/main"]);
        ours.pull().unwrap();
        commit(d, "a", "two\n");
        ours.push_branch(false).unwrap();
        git(d, &["commit", "-q", "--amend", "-m", "better"]);
        assert!(ours.push_branch(false).is_err());
        assert_eq!(
            ours.push_branch(true).unwrap(),
            "pushed main to origin/main, replacing what it had"
        );
        assert_eq!(
            git(d, &["log", "-1", "--format=%s", "origin/main"]),
            "better"
        );
    }

    #[test]
    fn diverged_branches_are_joined_as_configured_and_may_conflict() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root();
        commit(&theirs, "a", "theirs\n");
        git(&theirs, &["push", "-q"]);
        commit(d, "b", "ours\n");
        // Whatever the user's own configuration says.
        if ["pull.rebase", "pull.ff"]
            .iter()
            .all(|key| ours.config(key).is_none())
        {
            let refused = ours.pull().unwrap_err();
            assert!(
                refused.contains("both have commits the other does not"),
                "{refused}"
            );
        }
        git(d, &["config", "pull.rebase", "true"]);
        assert_eq!(
            ours.pull(),
            Ok(Started::Done(
                "pulled 1 commit from origin/main into main".into()
            ))
        );
        assert_eq!(
            git(d, &["log", "--format=%s"]),
            "b: ours\na: theirs\na: one"
        );

        git(d, &["config", "pull.rebase", "false"]);
        git(d, &["config", "pull.ff", "true"]);
        commit(&theirs, "a", "theirs again\n");
        git(&theirs, &["push", "-q"]);
        commit(d, "a", "ours\n");
        assert_eq!(ours.pull(), Ok(Started::Conflicts));
        assert_eq!(ours.unmerged().unwrap(), [Path::new("a")]);
        // Again, while it is in progress.
        assert_eq!(ours.pull(), Ok(Started::Conflicts));

        // Resolved by git, as they were before.
        git(d, &["config", "rerere.enabled", "true"]);
        git(d, &["config", "rerere.autoupdate", "true"]);
        git(d, &["merge", "--abort"]);
        assert_eq!(ours.pull(), Ok(Started::Conflicts));
        commit(d, "a", "both\n");
        git(d, &["reset", "-q", "--hard", "HEAD~"]);
        assert_eq!(ours.pull(), Ok(Started::Conflicts));
        assert!(ours.unmerged().unwrap().is_empty());
        assert_eq!(ours.operation(), Some(crate::operation::Operation::Merge));
    }

    #[test]
    fn a_pull_says_that_stashed_changes_conflict_with_it() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root();
        git(d, &["config", "pull.rebase", "true"]);
        git(d, &["config", "rebase.autoStash", "true"]);
        commit(&theirs, "a", "theirs\n");
        git(&theirs, &["push", "-q"]);
        std::fs::write(d.join("a"), "mine\n").unwrap();
        let said = format!("pulled 1 commit from origin/main into main, {STASH_CONFLICTS}");
        assert_eq!(ours.pull(), Ok(Started::StashConflicts(said)));
        assert_eq!(ours.unmerged().unwrap(), [Path::new("a")]);
    }

    #[test]
    fn advice_is_left_out_and_missing_credentials_say_what_to_run() {
        let error = |message: &str| Error {
            command: "push".into(),
            message: message.into(),
        };
        let refused = "To github.com:o/r\n ! [remote rejected] main (protected branch)\n\
                       hint: see\nhint:\nerror: failed to push some refs";
        assert_eq!(
            said(&error(refused)),
            " ! [remote rejected] main (protected branch)\nerror: failed to push some refs"
        );
        let asked = "fatal: could not read Username for 'https://github.com': terminal prompts \
                     disabled";
        assert!(said(&error(asked)).contains("gh auth setup-git"));
        assert_eq!(said(&error(CANCELLED)), CANCELLED);
    }

    #[test]
    fn a_branch_on_a_local_one_is_pushed_to_the_remote() {
        let (_dir, ours, _) = clones();
        let d = ours.root().to_owned();
        git(&d, &["switch", "-q", "-c", "next", "--track", "main"]);
        commit(&d, "b", "1\n");
        assert_eq!(
            ours.push_branch(false).unwrap(),
            "pushed next to origin/next, its upstream now"
        );
        let hub = d.parent().unwrap().join("hub");
        assert_eq!(
            git(&hub, &["rev-parse", "next"]),
            git(&d, &["rev-parse", "HEAD"])
        );
    }
}
