//! Fetching, pulling, and pushing the branch checked out (GITOPS-3). Each runs git as the user's
//! configuration has it, reports its progress to the [`crate::wait::Wait`] it is part of, and
//! says what it did in a line.

use crate::git::{Error, Head, Repo, Revision, revisions};
use crate::github::Upstream;
use crate::operation::Started;
use crate::wait::CANCELLED;

/// How to push the branch checked out ([`Repo::push_branch`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Push {
    /// What it has over its upstream.
    Plain,
    /// [`Push::Plain`], also for one that may be of a pull request ([`Pushed::OfPull`]).
    New,
    /// Replacing the commits its upstream has, when they were this branch's own.
    Force,
    /// Replacing what its upstream has, as long as it is at this commit ([`Pushed::Replaces`]).
    Over(String),
}

/// What a push came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pushed {
    /// It went through; said in a line.
    Done(String),
    /// It is not pushed: nothing says where to, and `branch` was made at the head of pull request
    /// `pull`, whose branch may be another repository's. [`Push::New`] makes it one of remote `to`.
    OfPull {
        branch: String,
        to: String,
        pull: String,
    },
    /// It is not pushed: `to` was last seen here at `at`, with `commits`, newest first, that
    /// `branch` never had. [`Push::Over`] with `at` replaces them.
    Replaces {
        branch: String,
        to: String,
        at: String,
        commits: Vec<Revision>,
    },
}

/// What a push with force may replace.
enum Lease {
    /// The options that say so, and the commit the branch there was last seen at.
    Held(Vec<String>, Option<String>),
    /// The branch there has these commits of others, up to this one.
    Others(String, Vec<Revision>),
}

/// `1 commit`, `2 commits`.
pub(crate) fn commits(count: usize) -> String {
    match count {
        1 => "1 commit".into(),
        count => format!("{count} commits"),
    }
}

/// What `error` says of git's, without the lines that are advice, name the remote's URL, or say
/// what git set out to do, and with what to do when git would have asked for a password.
fn said(error: &Error) -> String {
    if error.message == CANCELLED {
        return CANCELLED.into();
    }
    let noise = ["hint: ", "To ", "Updating "];
    let lines: Vec<&str> = (error.message.lines())
        .filter(|line| *line != "hint:" && !noise.iter().any(|noise| line.starts_with(noise)))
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
    pub(crate) fn config(&self, key: &str) -> Option<String> {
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
    /// upstream then. A remote's branch that is gone there goes here too.
    pub fn fetch(&self) -> Result<String, String> {
        self.fetching("fetch")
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

    /// Runs `git COMMAND`, a `fetch` or `pull`, for the branch checked out: from its remote, or from
    /// where its pull request is.
    fn fetching(&self, command: &str) -> Result<(), Error> {
        let from = self.checked_out().ok().and_then(|branch| {
            let upstream = self.pull_upstream(&branch)?;
            self.fetch_source(&branch, &upstream)
        });
        let mut args = vec![command, "--quiet"];
        if command == "fetch" && from.is_none() && self.prunes() {
            args.push("--prune");
        }
        if let Some([remote, spec]) = &from {
            args.extend(["--no-tags", "--", remote, spec]);
        }
        match command {
            "pull" => self.git_pull(&args),
            _ => self.git_transfer(&args),
        }
    }

    /// Whether a fetch takes away the branches here of a remote that are gone there. Unless git is
    /// configured about that, and only where nothing but what was fetched is kept: a fetch into
    /// `refs/heads`, as of a mirror, would delete branches.
    fn prunes(&self) -> bool {
        let of_any = |key: &str| {
            self.git(&["config", "--get-regexp", key])
                .unwrap_or_default()
        };
        if !of_any(r"^(fetch|remote\..*)\.prune$").is_empty() {
            return false;
        }
        let specs = of_any(r"^remote\..*\.fetch$");
        let specs = String::from_utf8_lossy(&specs);
        (specs.lines().filter_map(|line| line.rsplit_once(':')))
            .all(|(_, to)| to.starts_with("refs/remotes/"))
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
        let (before, under_way) = (self.head_id(), self.operation());
        if let Err(error) = self.fetching("pull") {
            if let Some(op) = self.operation() {
                if self.conflicted(op, &error) {
                    return Ok(Started::Conflicts);
                }
                if under_way.is_none() {
                    let left = self.abort_operation(op);
                    left.map_err(|e| format!("could not pull: {}", said(&e)))?;
                }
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
            if error.of_changes_in_the_way() {
                return Ok(Started::WouldLose);
            }
            return Err(format!("could not pull: {}", said(&error)));
        }
        let new = before.map_or(0, |before| {
            let range = format!("{before}..{}", self.seen(&branch));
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
    /// made from another branch's, goes to a branch of its own name, its upstream from then on. A
    /// pull request's goes to the branch that is from. [`Push::Force`] replaces commits there that
    /// were its own, and [`Push::Over`] others too, never ones pushed since they were seen here
    /// (`--force-with-lease`).
    pub fn push_branch(&self, how: Push) -> Result<Pushed, String> {
        let failed = |why: String| format!("could not push: {why}");
        let head = self.head()?;
        let Some(branch) = head.branch else {
            return Err(failed("no branch is checked out".into()));
        };
        if self.head_id().is_none() {
            return Err(failed(format!("{branch} has no commits")));
        }
        let pull = self.pull_upstream(&branch);
        let own = head.upstream.filter(|upstream| {
            pull.is_some()
                || (upstream.split_once('/')).is_some_and(|(_, name)| name == branch)
                || self.config("push.default").is_some()
        });
        let mut target = Vec::new();
        let to = match (&pull, &own) {
            (Some(upstream), _) => {
                let there = upstream.branch().ok_or_else(|| {
                    failed(format!(
                        "{branch} is of {}, whose branch you may not push to. Git > New \
                         Branch... makes one of your own from it",
                        upstream.shown()
                    ))
                })?;
                let spec = format!("refs/heads/{branch}:refs/heads/{there}");
                target = vec!["--".into(), upstream.remote.clone(), spec];
                upstream.shown()
            }
            (None, Some(upstream)) => upstream.clone(),
            (None, None) => {
                let remote = self.push_remote(&branch).map_err(failed)?;
                if how != Push::New
                    && let Some(pull) = self.made_at_pull(&branch)
                {
                    let to = remote;
                    return Ok(Pushed::OfPull { branch, to, pull });
                }
                let to = format!("{remote}/{branch}");
                target = vec!["--set-upstream".into(), remote, branch.clone()];
                to
            }
        };
        let mut args = vec!["push".to_owned(), "--quiet".into()];
        let mut was = None;
        // Of one that is gone no commits were seen that a lease could name.
        if matches!(how, Push::Force | Push::Over(_)) && !head.gone {
            let new = target.get(1).filter(|_| own.is_none());
            let place = self.pushed_to(&branch, pull.as_ref(), new);
            match (self.lease(&branch, &how, place)).map_err(|e| failed(said(&e)))? {
                Lease::Held(options, at) => {
                    args.extend(options);
                    was = at;
                }
                Lease::Others(at, commits) => {
                    return Ok(Pushed::Replaces {
                        branch,
                        to,
                        at,
                        commits,
                    });
                }
            }
        }
        args.extend(target);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        self.git_transfer(&args).map_err(|error| {
            let message = &error.message;
            let behind = ["(non-fast-forward)", "(fetch first)"];
            if head.replaced && message.contains(behind[0]) {
                return failed(format!(
                    "{to} has commits {branch} had before it was amended, rebased, or reset. \
                     Replace them with Push with Force"
                ));
            }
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
                return failed(not_seen(&to));
            }
            failed(said(&error))
        })?;
        self.pushed(&branch);
        Ok(Pushed::Done(match (own, was, head.ahead) {
            (Some(_), Some(was), _) => {
                let was = crate::git::short(&was);
                format!("pushed {branch} to {to}, replacing what it had: it was at {was}")
            }
            (None, ..) => format!("pushed {branch} to {to}, its upstream now"),
            (Some(_), ..) if head.gone => format!("pushed {branch} to {to}, which was gone"),
            (Some(_), ..) if how != Push::Plain || head.uncounted => {
                format!("pushed {branch} to {to}")
            }
            (Some(_), _, 0) => format!("{to} is up to date with {branch}"),
            (Some(_), _, ahead) => format!("pushed {} to {to}", commits(ahead)),
        }))
    }

    /// What keeps a push with force of `branch` to `place`, as [`Self::pushed_to`] says it, from
    /// replacing more than `how` says.
    fn lease(
        &self,
        branch: &str,
        how: &Push,
        place: Option<(String, String)>,
    ) -> Result<Lease, Error> {
        let Some((name, seen)) = place else {
            let options = ["--force-with-lease", "--force-if-includes"];
            return Ok(Lease::Held(options.map(String::from).to_vec(), None));
        };
        let at = match how {
            Push::Over(at) => at.clone(),
            // Without one there is to be none there.
            _ => self.commit_hash(&seen).unwrap_or_default(),
        };
        if *how == Push::Force && !at.is_empty() {
            let others = self.not_once_in(branch, &at)?;
            if !others.is_empty() {
                return Ok(Lease::Others(at, others));
            }
        }
        let options = vec![format!("--force-with-lease={name}:{at}")];
        Ok(Lease::Held(options, Some(at).filter(|at| !at.is_empty())))
    }

    /// The branch on its remote that `branch` is pushed to, by its full name, and the ref here with
    /// the commit it was last seen at. `pull` is what a pull request's follows, and `new` the remote
    /// it is to be pushed to first. `None` when git decides, and not on one.
    fn pushed_to(
        &self,
        branch: &str,
        pull: Option<&Upstream>,
        new: Option<&String>,
    ) -> Option<(String, String)> {
        let full = format!("refs/heads/{branch}");
        if let Some(upstream) = pull {
            return Some((upstream.name.clone(), self.seen(branch)));
        }
        if let Some(remote) = new {
            return Some((full, format!("refs/remotes/{remote}/{branch}")));
        }
        let format = "--format=%(push:remotename)%00%(push)";
        let out = self.git(&["for-each-ref", format, &full]).ok()?;
        let out = String::from_utf8_lossy(&out).into_owned();
        let (remote, seen) = out.trim_end().split_once('\0')?;
        let name = seen.strip_prefix(&format!("refs/remotes/{remote}/"))?;
        Some((format!("refs/heads/{name}"), seen.to_owned()))
    }

    /// Whether every commit the upstream of `head` has over it was once of its branch.
    pub(crate) fn replaces_its_own(&self, head: &Head) -> bool {
        let others = head.branch.as_deref().and_then(|branch| {
            let seen = self.commit_hash(&self.seen(branch)).ok()?;
            self.not_once_in(branch, &seen).ok()
        });
        others.is_some_and(|others| others.is_empty())
    }

    /// Whether a remote's branch has the commit checked out, as last seen here.
    pub fn is_pushed(&self) -> bool {
        let at = ["for-each-ref", "--count=1", "--contains=HEAD"];
        let seen = ["refs/remotes", crate::github::SEEN];
        (self.git(&[&at[..], &seen].concat())).is_ok_and(|refs| !refs.is_empty())
    }

    /// The commits up to `tip`, newest first, that `branch` does not have and never had, as far
    /// back as its log goes: they are someone else's.
    pub(crate) fn not_once_in(&self, branch: &str, tip: &str) -> Result<Vec<Revision>, Error> {
        let full = format!("refs/heads/{branch}");
        let log = self.git(&["reflog", "show", "--format=%H", &full]);
        let log = String::from_utf8_lossy(&log.unwrap_or_default()).into_owned();
        let known = log.lines().chain([full.as_str()]);
        let input = known.fold(format!("{tip}\n"), |all, rev| all + "^" + rev + "\n");
        let args = ["log", "--no-show-signature", "--format=%h%x00%s"];
        let args = [&args[..], &["--ignore-missing", "--stdin"]].concat();
        let out = self.git_with(&args, &[], input.as_bytes())?;
        Ok(revisions(&out))
    }
}

/// What is said when `to`, the remote's branch, has what would be replaced without a look at it.
fn not_seen(to: &str) -> String {
    format!("{to} has commits that were not seen here. Fetch, and look at them first")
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

    /// What a push that goes through says.
    fn pushed(repo: &Repo, how: Push) -> String {
        match repo.push_branch(how).unwrap() {
            Pushed::Done(said) => said,
            other => panic!("not pushed: {other:?}"),
        }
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
        assert_eq!(pushed(&ours, Push::Plain), "pushed 1 commit to origin/main");
        assert_eq!(
            pushed(&ours, Push::Plain),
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
        assert_eq!(pushed(&ours, Push::Plain), said);
        assert_eq!(
            git(d, &["rev-parse", "--abbrev-ref", "@{upstream}"]),
            "origin/fix"
        );
        // One made from `origin/main` is not pushed there.
        git(d, &["switch", "-qc", "other", "--track", "origin/main"]);
        commit(d, "a", "other\n");
        let said = "pushed other to origin/other, its upstream now";
        assert_eq!(pushed(&ours, Push::Plain), said);

        git(d, &["switch", "-q", "--detach"]);
        let push = ours.push_branch(Push::Plain).map(drop);
        for said in [push, ours.pull().map(drop)] {
            assert!(said.unwrap_err().ends_with("no branch is checked out"));
        }
        git(d, &["switch", "-qc", "alone"]);
        git(d, &["remote", "remove", "origin"]);
        assert_eq!(
            ours.push_branch(Push::Plain),
            Err("could not push: there is no remote to push to".into())
        );
    }

    #[test]
    fn a_branch_whose_upstream_is_gone_is_made_there_again() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root();
        git(d, &["tag", "kept"]);
        git(d, &["switch", "-qc", "fix"]);
        commit(d, "a", "fix\n");
        pushed(&ours, Push::Plain);
        for how in [Push::Plain, Push::Force] {
            git(&theirs, &["push", "-q", "origin", ":fix"]);
            assert_eq!(
                ours.fetch().unwrap(),
                "fetched: origin/fix, the upstream of fix, is gone"
            );
            assert!(ours.head().unwrap().gone);
            let said = "pushed fix to origin/fix, which was gone";
            assert_eq!(pushed(&ours, how), said);
            assert!(!ours.head().unwrap().gone);
        }
        assert_eq!(git(d, &["tag"]), "kept");

        // As git is configured, and never where it would delete branches of the user's.
        let prunes_with = |key: &str, value: &str| {
            git(d, &["config", key, value]);
            let prunes = ours.prunes();
            git(d, &["config", "--unset", key]);
            prunes
        };
        assert!(ours.prunes());
        assert!(!prunes_with("fetch.prune", "false"));
        assert!(!prunes_with("remote.origin.prune", "false"));
        assert!(!prunes_with(
            "remote.mirror.fetch",
            "+refs/heads/*:refs/heads/*"
        ));
    }

    #[test]
    fn what_the_remote_has_is_replaced_only_when_it_was_seen() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root();
        commit(&theirs, "b", "theirs\n");
        git(&theirs, &["push", "-q"]);
        commit(d, "b", "ours\n");
        let refused = ours.push_branch(Push::Plain).unwrap_err();
        assert!(refused.contains("Pull them first"), "{refused}");
        let refused = ours.push_branch(Push::Force).unwrap_err();
        assert!(refused.contains("not seen here"), "{refused}");

        // An amended commit replaces the one pushed.
        git(d, &["reset", "-q", "--hard", "origin/main"]);
        ours.pull().unwrap();
        commit(d, "a", "two\n");
        pushed(&ours, Push::Plain);
        let was = git(d, &["rev-parse", "HEAD"])[..7].to_owned();
        git(d, &["commit", "-q", "--amend", "-m", "better"]);
        assert!(ours.head().unwrap().replaced && !ours.is_pushed());
        let refused = ours.push_branch(Push::Plain).unwrap_err();
        assert!(refused.contains("had before it was amended"), "{refused}");
        assert_eq!(
            pushed(&ours, Push::Force),
            format!("pushed main to origin/main, replacing what it had: it was at {was}")
        );
        assert_eq!(
            git(d, &["log", "-1", "--format=%s", "origin/main"]),
            "better"
        );

        // Commits of others are, once they are seen, and only as they were.
        git(&theirs, &["fetch", "-q"]);
        git(&theirs, &["reset", "-q", "--hard", "origin/main"]);
        for text in ["1\n", "2\n"] {
            commit(&theirs, "c", text);
        }
        git(&theirs, &["push", "-q"]);
        ours.fetch().unwrap();
        assert!(ours.is_pushed());
        commit(d, "a", "three\n");
        let head = ours.head().unwrap();
        assert!(!head.replaced && (head.ahead, head.behind) == (1, 2));
        let over = |ours: &Repo| match ours.push_branch(Push::Force).unwrap() {
            Pushed::Replaces {
                to, at, commits, ..
            } => {
                let titles: Vec<_> = commits.into_iter().map(|c| c.subject).collect();
                assert_eq!((to.as_str(), titles[0].as_str()), ("origin/main", "c: 2"));
                (at, titles.len())
            }
            other => panic!("{other:?}"),
        };
        let (at, count) = over(&ours);
        assert_eq!((&at, count), (&git(&theirs, &["rev-parse", "HEAD"]), 2));
        commit(&theirs, "c", "3\n");
        git(&theirs, &["push", "-q"]);
        let refused = ours.push_branch(Push::Over(at)).unwrap_err();
        assert!(refused.contains("not seen here"), "{refused}");
        git(&theirs, &["reset", "-q", "--hard", "HEAD~"]);
        git(&theirs, &["push", "-q", "--force"]);
        let (at, _) = over(&ours);
        let said = pushed(&ours, Push::Over(at.clone()));
        assert!(said.ends_with(&format!("it was at {}", &at[..7])), "{said}");
    }

    #[test]
    fn a_hook_that_refuses_a_push_is_heard() {
        use std::os::unix::fs::PermissionsExt as _;
        let (_dir, ours, _) = clones();
        let hook = ours.root().join(".git/hooks/pre-push");
        std::fs::write(
            &hook,
            "#!/bin/sh\necho 2 tests failed\necho so no >&2\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        commit(ours.root(), "a", "two\n");
        let push = || ours.push_branch(Push::Plain).unwrap_err();
        for refused in [push(), crate::wait::Wait::default().during(push)] {
            let said = "could not push: 2 tests failed\nso no\nerror: failed to push some refs";
            assert!(refused.starts_with(said), "{refused}");
        }
    }

    #[test]
    fn a_first_push_with_force_replaces_only_what_was_seen() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root();
        git(&theirs, &["switch", "-qc", "fix"]);
        commit(&theirs, "b", "theirs\n");
        git(&theirs, &["push", "-q", "-u", "origin", "fix"]);
        git(d, &["switch", "-qc", "fix"]);
        commit(d, "b", "ours\n");
        let refused = ours.push_branch(Push::Force).unwrap_err();
        assert!(refused.contains("origin/fix has commits that were not seen"));
        ours.fetch().unwrap();
        let asked = ours.push_branch(Push::Force);
        assert!(matches!(asked, Ok(Pushed::Replaces { to, .. }) if to == "origin/fix"));
        git(d, &["switch", "-qc", "own", "--track", "origin/main"]);
        let said = "pushed own to origin/own, its upstream now";
        assert_eq!(pushed(&ours, Push::Force), said);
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

    /// What `work` comes to when it is cancelled once `begun` is there, and how long it took.
    #[cfg(unix)]
    fn cancelled<R>(begun: &Path, work: impl FnOnce() -> R) -> (R, std::time::Duration) {
        let wait = crate::wait::Wait::default();
        let started = std::time::Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !begun.exists() && started.elapsed().as_secs() < 30 {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                wait.cancel();
            });
            (wait.during(work), started.elapsed())
        })
    }

    #[cfg(unix)]
    fn script(at: &Path, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(at, format!("#!/bin/sh\n{text}\n")).unwrap();
        std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_cancelled_pull_ends_its_fetch_but_not_its_merge() {
        let (dir, ours, theirs) = clones();
        let d = ours.root();
        let begun = dir.path().join("begun");
        // A remote that never answers.
        let ssh = dir.path().join("ssh");
        let write = format!("echo $$ > '{0}.pid'; mv '{0}.pid' '{0}'", begun.display());
        script(&ssh, &format!("{write}; exec sleep 60"));
        git(d, &["config", "core.sshCommand", ssh.to_str().unwrap()]);
        git(d, &["config", "url.git@none:o/n.insteadOf", "nowhere"]);
        let url = git(d, &["config", "remote.origin.url"]);
        git(d, &["config", "remote.origin.url", "nowhere"]);
        let (pulled, took) = cancelled(&begun, || ours.pull());
        assert_eq!(pulled, Err("could not pull: cancelled".into()));
        assert!(took.as_secs() < 30);
        let pid = std::fs::read_to_string(&begun).unwrap();
        let pid = rustix::process::Pid::from_raw(pid.trim().parse().unwrap()).unwrap();
        let gone = || rustix::process::test_kill_process(pid).is_err();
        let ended = std::time::Instant::now();
        while !gone() && ended.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(gone(), "ssh went on");

        // Once it merges it goes through.
        git(d, &["config", "remote.origin.url", &url]);
        git(d, &["config", "pull.rebase", "false"]);
        std::fs::remove_file(&begun).unwrap();
        commit(&theirs, "b", "theirs\n");
        git(&theirs, &["push", "-q"]);
        commit(d, "c", "mine\n");
        let hook = d.join(".git/hooks/pre-merge-commit");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        script(&hook, &format!("{write}; sleep 1"));
        let (pulled, _) = cancelled(&begun, || ours.pull());
        let said = "pulled 1 commit from origin/main into main";
        assert_eq!(pulled, Ok(Started::Done(said.into())));
        assert_eq!(git(d, &["status", "--porcelain"]), "");
        assert!(!d.join(".git/detente/pull-steps").exists());
    }

    #[test]
    fn a_pull_with_changes_in_its_way_is_not_begun() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root();
        commit(&theirs, "a", "theirs\n");
        git(&theirs, &["push", "-q"]);
        std::fs::write(d.join("a"), "mine\n").unwrap();
        for rebase in ["false", "true"] {
            git(d, &["config", "pull.rebase", rebase]);
            assert_eq!(ours.pull(), Ok(Started::WouldLose), "{rebase}");
            assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "mine\n");
        }
        let done = ours.with_changes_aside("pull", Repo::pull);
        let said = format!("pulled 1 commit from origin/main into main, {STASH_CONFLICTS}");
        assert_eq!(done, Ok(Started::StashConflicts(said)));

        // A rebase that stops for a file that is not in git yet is taken back.
        git(d, &["checkout", "-q", "HEAD", "--", "a"]);
        commit(&theirs, "b", "theirs\n");
        git(&theirs, &["push", "-q"]);
        commit(d, "b", "ours\n");
        git(d, &["rm", "-q", "b"]);
        git(d, &["commit", "-qm", "no b"]);
        std::fs::write(d.join("b"), "mine\n").unwrap();
        let at = git(d, &["rev-parse", "HEAD"]);
        assert_eq!(ours.pull(), Ok(Started::WouldLose));
        assert_eq!(ours.operation(), None);
        assert_eq!(git(d, &["rev-parse", "main"]), at);
        assert_eq!(std::fs::read_to_string(d.join("b")).unwrap(), "mine\n");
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
            pushed(&ours, Push::Plain),
            "pushed next to origin/next, its upstream now"
        );
        let hub = d.parent().unwrap().join("hub");
        assert_eq!(
            git(&hub, &["rev-parse", "next"]),
            git(&d, &["rev-parse", "HEAD"])
        );
    }
}
