//! What the branch of a pull request is pulled from and pushed to once it is checked out here
//! (REVIEW-8), set as `gh pr checkout` sets it: `branch.NAME.remote`, `pushRemote`, and `merge`.
//! The branch has another name there (`fix` for `them/fix`), and in a fork no remote here names git
//! has no tracking branch for it: where it was last seen is kept in a ref of detente's own.

use std::path::PathBuf;

use super::{PullRequest, Repository, named_repository};
use crate::branches::Switched;
use crate::git::{Head, Repo};

/// The refs with the commits those branches were last seen at, by their names here.
pub(crate) const SEEN: &str = "refs/detente/upstream/";

/// What a pull request's branch follows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Upstream {
    /// A remote's name, or a URL.
    pub remote: String,
    /// The full name of the branch there, or `refs/pull/N/head` when that may not be pushed to.
    pub name: String,
    /// The other remote that `branch.NAME.pushRemote` has it pushed to, when set since.
    pub pushed_to: Option<String>,
}

impl Upstream {
    /// The branch there; `None` when it may not be pushed to.
    pub fn branch(&self) -> Option<&str> {
        self.name.strip_prefix("refs/heads/")
    }

    /// `them:fix` for a fork's, `them/fix` for a remote's, `o/n#7` for a pull request.
    pub fn shown(&self) -> String {
        let at = named_repository(&self.remote);
        let pull = self.name.strip_prefix("refs/pull/");
        let pull = pull.and_then(|name| name.strip_suffix("/head"));
        match (pull, self.branch(), at) {
            (Some(number), _, Some(at)) => format!("{at}#{number}"),
            (Some(number), _, None) => format!("pull request #{number}"),
            (_, Some(branch), Some(at)) => format!("{}:{branch}", at.owner),
            (_, branch, _) => format!("{}/{}", self.remote, branch.unwrap_or(&self.name)),
        }
    }
}

impl Repo {
    /// The branch to switch to for branch `name` of `repository` on GitHub: the local one of that
    /// name, else that of the remote that is `repository`, once it is fetched.
    pub fn branch_on(
        &self,
        repository: &Repository,
        name: &str,
    ) -> Result<crate::branches::Branch, String> {
        let find = |remote: Option<&str>| {
            let listed = self.branch_list().map_err(|e| e.to_string())?;
            let mut listed = listed.into_iter();
            Ok::<_, String>(listed.find(|b| b.name == name && b.remote.as_deref() == remote))
        };
        if let Some(local) = find(None)? {
            return Ok(local);
        }
        let remote = self.remote_naming(repository);
        let remote = remote.ok_or_else(|| format!("no remote here is {repository}"))?;
        self.fetch_from(&remote, &format!("{remote}/{name}"))?;
        find(Some(&remote))?.ok_or_else(|| format!("{repository} has no branch {name}"))
    }

    /// Checks out `pull`'s branch at its head as `branch` ([`Repo::check_out`]), pulled from and
    /// pushed to where it is from.
    pub fn check_out_pull(&self, branch: &str, pull: &PullRequest) -> Result<Switched, String> {
        let done = self.check_out(branch, &pull.head_oid);
        let done = done.map_err(|e| e.to_string())?;
        if matches!(done, Switched::Done(_)) {
            self.follow_pull(branch, pull);
        }
        Ok(done)
    }

    /// [`Self::check_out_pull`] in a folder of its own ([`Repo::check_out_beside`]).
    pub fn check_out_pull_beside(
        &self,
        branch: &str,
        pull: &PullRequest,
    ) -> Result<(PathBuf, String), String> {
        let done = self.check_out_beside(branch, &pull.head_oid);
        let done = done.map_err(|e| e.to_string())?;
        self.follow_pull(branch, pull);
        Ok(done)
    }

    /// Has `branch`, which is `pull`'s, follow the branch it is from, unless it follows one
    /// already. Best effort: without, a push asks where to.
    fn follow_pull(&self, branch: &str, pull: &PullRequest) {
        let Some(upstream) = self.upstream_for(pull) else {
            return;
        };
        let key = |name: &str| format!("branch.{branch}.{name}");
        if self.config(&key("merge")).is_none() {
            let (remote, name) = (&*upstream.remote, &*upstream.name);
            for (key, value) in [
                (key("remote"), remote),
                (key("pushRemote"), remote),
                (key("merge"), name),
            ] {
                let _ = self.git(&["config", &key, value]);
            }
        }
        let follows = |name: &str, value: &str| self.config(&key(name)).as_deref() == Some(value);
        if !follows("remote", &upstream.remote) || !follows("merge", &upstream.name) {
            return;
        }
        let head = &pull.head_oid;
        let _ = match self.tracking(branch) {
            None => self.git(&["update-ref", &format!("{SEEN}{branch}"), head]),
            // As a fetch would, unless one saw a later commit. Not one that was deleted.
            Some(seen) if pull.state == super::PullState::Open => {
                let newer = ["merge-base", "--is-ancestor", head, &seen];
                match self.git(&newer) {
                    Ok(out) => Ok(out),
                    Err(_) => self.git(&["update-ref", &seen, head]),
                }
            }
            Some(_) => return,
        };
    }

    /// What `pull`'s branch is to follow: the branch it is from, or the pull request itself when
    /// that may not be pushed to.
    fn upstream_for(&self, pull: &PullRequest) -> Option<Upstream> {
        let from = pull
            .head()
            .filter(|from| pull.can_push != Some(false) || self.remote_naming(from).is_some());
        let (repository, name) = match from {
            Some(from) => (from, format!("refs/heads/{}", pull.head_ref)),
            None => {
                let name = format!("refs/pull/{}/head", pull.number);
                (pull.repository.clone(), name)
            }
        };
        let (_, remote) = self.remote_of(&repository).ok()?;
        let pushed_to = None;
        Some(Upstream {
            remote,
            name,
            pushed_to,
        })
    }

    /// What `branch` follows, when it is as a pull request's branch does: at a URL, as a pull
    /// request, or by the name `OWNER/BRANCH` a branch it is pushed to as `BRANCH`. git pushes
    /// none of these by itself.
    pub(crate) fn pull_upstream(&self, branch: &str) -> Option<Upstream> {
        let keys = r"^branch\..*\.(remote|pushremote|merge)$";
        let out = self.git(&["config", "-z", "--get-regexp", keys]).ok()?;
        let out = String::from_utf8_lossy(&out);
        let set = |name: &str| {
            let key = format!("branch.{branch}.{name}");
            let mut all = out.split('\0').filter_map(|entry| entry.split_once('\n'));
            all.rfind(|(name, _)| *name == key)
                .map(|(_, value)| value.to_owned())
        };
        let (remote, pushes) = (set("remote")?, set("pushremote"));
        let upstream = Upstream {
            pushed_to: pushes.filter(|pushes| *pushes != remote),
            remote,
            name: set("merge")?,
        };
        let remote = &upstream.remote;
        let renamed = || {
            let owner = (upstream.branch()).and_then(|there| branch.strip_suffix(there));
            owner.is_some_and(|owner| owner.ends_with('/'))
        };
        let as_pull = upstream.name.starts_with("refs/pull/")
            || set("pushremote").as_ref() == Some(remote) && renamed()
            || remote != "." && self.remotes().is_ok_and(|all| !all.contains(remote));
        as_pull.then_some(upstream)
    }

    /// git's own ref for what `branch` follows, when it has one.
    fn tracking(&self, branch: &str) -> Option<String> {
        let full = format!("refs/heads/{branch}");
        let out = self.git(&["for-each-ref", "--format=%(upstream)", &full]);
        let name = String::from_utf8_lossy(&out.ok()?).trim().to_owned();
        (!name.is_empty()).then_some(name)
    }

    /// Where what `branch` follows was last seen: a ref, which may not be there yet.
    pub(crate) fn seen(&self, branch: &str) -> String {
        (self.tracking(branch)).unwrap_or_else(|| format!("{SEEN}{branch}"))
    }

    /// What `git fetch` and `git pull` are given for `branch`, which follows `upstream`, when git
    /// would keep no ref of what it fetches: where from, and what into the ref it is seen by.
    pub(crate) fn fetch_source(&self, branch: &str, upstream: &Upstream) -> Option<[String; 2]> {
        let none = self.tracking(branch).is_none();
        none.then(|| {
            let spec = format!("+{}:{SEEN}{branch}", upstream.name);
            [upstream.remote.clone(), spec]
        })
    }

    /// Remembers that what `branch` follows is at commit `at`, as it was pushed there.
    pub(crate) fn pushed(&self, branch: &str, at: &str) {
        if self.tracking(branch).is_none() && self.pull_upstream(branch).is_some() {
            let _ = self.git(&["update-ref", &format!("{SEEN}{branch}"), at]);
        }
    }

    /// Gives `head` the upstream git does not say, when its branch is a pull request's.
    pub(crate) fn add_pull_upstream(&self, head: &mut Head) {
        let none = head.upstream.is_none();
        let Some(branch) = head.branch.as_deref().filter(|_| none) else {
            return;
        };
        let Some(upstream) = self.pull_upstream(branch) else {
            return;
        };
        let range = format!("HEAD...{SEEN}{branch}");
        let counts = self.git(&["rev-list", "--left-right", "--count", &range, "--"]);
        let counts = String::from_utf8_lossy(&counts.unwrap_or_default()).into_owned();
        let mut counts = counts.split_whitespace().map(str::parse);
        match (counts.next(), counts.next()) {
            (Some(Ok(ahead)), Some(Ok(behind))) => (head.ahead, head.behind) = (ahead, behind),
            _ => head.uncounted = true,
        }
        head.upstream = Some(upstream.shown());
    }

    /// The pull request at whose head `branch`, `OWNER/NAME` as those of forks are, was made,
    /// when nothing says where it is pushed to: `OWNER/NAME#N`.
    pub(crate) fn made_at_pull(&self, branch: &str) -> Option<String> {
        if !branch.contains('/') {
            return None;
        }
        let log = [
            "reflog",
            "show",
            "--format=%gs",
            &format!("refs/heads/{branch}"),
        ];
        let log = self.git(&log).ok()?;
        let log = String::from_utf8_lossy(&log);
        let at = log.lines().last()?.strip_prefix("branch: Created from ")?;
        let whole = at.len() >= 40 && at.bytes().all(|b| b.is_ascii_hexdigit());
        whole.then(|| self.pull_with(at)).flatten()
    }

    /// Moves where the upstream of `from` was last seen along with it to `to`.
    pub(crate) fn seen_renamed(&self, from: &str, to: &str) {
        let (from, to) = (format!("{SEEN}{from}"), format!("{SEEN}{to}"));
        if let Ok(at) = self.commit_hash(&from) {
            let _ = self.git(&["update-ref", "-d", &from]);
            let _ = self.git(&["update-ref", &to, &at]);
        }
    }

    /// Drops where the upstreams of branches no longer here were last seen.
    pub(crate) fn prune_seen(&self) {
        let seen = self.git(&["for-each-ref", "--format=%(refname)", SEEN]);
        for name in String::from_utf8_lossy(&seen.unwrap_or_default()).lines() {
            let branch = name.strip_prefix(SEEN).unwrap_or_default();
            if !self.has_commit(&format!("refs/heads/{branch}")) {
                let _ = self.git(&["update-ref", "-d", name]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::resolve::tests::{git, work_tree, write};
    use super::*;

    #[test]
    fn a_branch_made_on_github_is_fetched_to_switch_to() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, pull) = work_tree(dir.path());
        let there = dir.path().join("o/n.git");
        git(&there, &["branch", "7-it-breaks", "main"]);
        let on = |repository: &Repository, name: &str| repo.branch_on(repository, name);
        let branch = on(&pull.repository, "7-it-breaks").unwrap();
        assert_eq!(branch.rev(), "origin/7-it-breaks");
        assert!(matches!(repo.switch_to(&branch), Ok(Switched::Done(_))));
        // It is here from then on, whatever became of it there.
        git(&there, &["branch", "-D", "7-it-breaks"]);
        let branch = on(&pull.repository, "7-it-breaks").unwrap();
        assert_eq!(
            (branch.rev().as_str(), branch.current),
            ("7-it-breaks", true)
        );
        let none = on(&pull.repository, "8-other").unwrap_err();
        assert_eq!(none, "o/n has no branch 8-other");
        let elsewhere = on(&Repository::new("x", "y"), "8-other").unwrap_err();
        assert_eq!(elsewhere, "no remote here is x/y");
    }
    use crate::operation::Started;
    use crate::remotes::{Kept, Push, Pushed};
    use std::path::Path;

    /// Has pull request `pull` be one from the fork `them/n`, checked out as `them/fix`.
    fn from_fork(repo: &Repo, pull: &mut PullRequest) -> String {
        pull.head_repository = Some("them/n".into());
        match repo.check_out_pull("them/fix", pull).unwrap() {
            Switched::Done(said) => said,
            other => panic!("not checked out: {other:?}"),
        }
    }

    fn head(repo: &Repo) -> (Option<String>, usize, usize) {
        let head = repo.head().unwrap();
        assert!(!head.uncounted);
        (head.upstream, head.ahead, head.behind)
    }

    /// Commits on branch `name` of the bare repository at `at`, as its author. Returns the commit.
    fn author_pushes(at: &Path, name: &str) -> String {
        let me = ["-c", "user.name=t", "-c", "user.email=t@t"];
        let tree = format!("{name}^{{tree}}");
        let commit = ["commit-tree", "-p", name, "-m", "theirs", &tree];
        let commit = git(at, &[&me[..], &commit].concat());
        git(at, &["update-ref", name, &commit]);
        commit
    }

    fn push(repo: &Repo, how: Push) -> String {
        match repo.push_branch(how) {
            Ok(Pushed::Done(said)) | Err(said) => said,
            Ok(other) => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_fork_s_branch_is_pushed_to_and_pulled_from_the_fork() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, mut pull) = work_tree(dir.path());
        let work = repo.root().to_path_buf();
        let (base, fork) = (dir.path().join("o/n.git"), dir.path().join("them/n.git"));
        from_fork(&repo, &mut pull);
        let set = |name: &str| git(&work, &["config", &format!("branch.them/fix.{name}")]);
        let url = "git@github.com:them/n.git";
        assert_eq!([set("remote"), set("pushRemote")], [url, url]);
        assert_eq!(set("merge"), "refs/heads/fix");
        let upstream = || Some("them:fix".to_owned());
        assert_eq!(head(&repo), (upstream(), 0, 0));
        assert_eq!(
            push(&repo, Push::Plain),
            "them:fix is up to date with them/fix"
        );

        let here = write(&work, "more\n", "more");
        assert_eq!(head(&repo), (upstream(), 1, 0));
        assert_eq!(push(&repo, Push::Plain), "pushed 1 commit to them:fix");
        assert_eq!(git(&fork, &["rev-parse", "fix"]), here);
        assert_eq!(git(&base, &["rev-parse", "fix"]), pull.head_oid);
        assert_eq!(git(&base, &["branch", "--list", "them/*"]), "");
        assert_eq!(head(&repo), (upstream(), 0, 0));

        let theirs = author_pushes(&fork, "refs/heads/fix");
        let behind = "fetched: them/fix is 1 commit behind them:fix";
        assert_eq!(repo.fetch().unwrap(), behind);
        let pulled = "pulled 1 commit from them:fix into them/fix";
        assert_eq!(repo.pull(None), Ok(Started::Done(pulled.into())));
        assert_eq!(git(&work, &["rev-parse", "HEAD"]), theirs);

        // What was seen there is replaced when asked to, and nothing else.
        let amend = ["commit", "-q", "--amend", "--allow-empty", "-m"];
        git(&work, &[&amend[..], &["better"]].concat());
        assert_eq!(head(&repo), (upstream(), 1, 1));
        let refused = |how: Push| match repo.push_branch(how).unwrap() {
            Pushed::Refused { to, has, .. } => (to, has),
            other => panic!("{other:?}"),
        };
        assert_eq!(refused(Push::Plain), ("them:fix".into(), Kept::Older));
        assert!(push(&repo, Push::Force).contains("replacing what it had"));
        let unseen = author_pushes(&fork, "refs/heads/fix");
        git(&work, &[&amend[..], &["best"]].concat());
        assert_eq!(refused(Push::Force), ("them:fix".into(), Kept::Unseen));
        repo.fetch().unwrap();
        let asked = repo.push_branch(Push::Force).unwrap();
        assert!(matches!(asked, Pushed::Replaces { at, commits, .. }
            if at == unseen && commits.len() == 1));
        assert_eq!(git(&fork, &["rev-parse", "fix"]), unseen);

        // What was committed while it was pushed is not taken for pushed.
        assert!(matches!(
            repo.push_branch(Push::Over(unseen)),
            Ok(Pushed::Done(_))
        ));
        write(&work, "again\n", "again");
        let hook = work.join(".git/hooks/pre-push");
        let commits = "#!/bin/sh\ngit commit -q --allow-empty -m later\nrm \"$0\"\n";
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, commits).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(push(&repo, Push::Plain), "pushed 1 commit to them:fix");
        assert_eq!(head(&repo), (upstream(), 1, 0));

        // To another remote once that is set, which its upstream stays apart from.
        git(&work, &["config", "branch.them/fix.pushRemote", "origin"]);
        assert_eq!(
            push(&repo, Push::Plain),
            "pushed them/fix to origin/them/fix"
        );
        let there = git(&base, &["rev-parse", "them/fix"]);
        assert_eq!(there, git(&work, &["rev-parse", "HEAD"]));
        assert_eq!(head(&repo), (upstream(), 1, 0));
        git(&work, &["config", "branch.them/fix.pushRemote", url]);

        // Where it was seen goes along with the branch.
        repo.rename_branch("them/fix", "them/other").unwrap();
        assert_eq!(head(&repo), (upstream(), 1, 0));
        git(&work, &["switch", "-q", "main"]);
        repo.delete_branch("them/other", 1).unwrap();
        assert_eq!(git(&work, &["for-each-ref", SEEN]), "");
    }

    #[test]
    fn a_fork_that_may_not_be_pushed_to_is_read_from_the_pull_request() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, mut pull) = work_tree(dir.path());
        let base = dir.path().join("o/n.git");
        git(&base, &["update-ref", "refs/pull/1/head", &pull.head_oid]);
        pull.can_push = Some(false);
        from_fork(&repo, &mut pull);
        author_pushes(&base, "refs/pull/1/head");
        assert!(matches!(repo.pull(None), Ok(Started::Done(said)) if said.contains("1 commit")));
        write(repo.root(), "more\n", "more");
        assert_eq!(head(&repo).1, 1);
        let refused = push(&repo, Push::Plain);
        assert!(
            refused.contains("whose branch you may not push to"),
            "{refused}"
        );
        assert_eq!(git(&base, &["branch", "--list", "them/*"]), "");
    }

    #[test]
    fn a_branch_of_a_remote_here_follows_that() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, mut pull) = work_tree(dir.path());
        let work = repo.root().to_path_buf();
        let base = dir.path().join("o/n.git");
        repo.check_out_pull("fix", &pull).unwrap();
        assert_eq!(head(&repo), (Some("origin/fix".into()), 0, 0));
        // Its author pushed since, and it was read again.
        pull.head_oid = author_pushes(&base, "refs/heads/fix");
        git(&work, &["fetch", "-q", "origin", &pull.head_oid]);
        let moved = repo.check_out_pull("fix", &pull).unwrap();
        assert!(matches!(moved, Switched::Done(said) if said.contains("forward 1 commit")));
        assert_eq!(head(&repo), (Some("origin/fix".into()), 0, 0));
        write(&work, "more\n", "more");
        assert_eq!(push(&repo, Push::Plain), "pushed 1 commit to origin/fix");

        let url = "git@github.com:them/n.git";
        git(&work, &["remote", "add", "them", url]);
        pull.head_oid = git(&dir.path().join("them/n.git"), &["rev-parse", "fix"]);
        from_fork(&repo, &mut pull);
        assert_eq!(head(&repo), (Some("them/fix".into()), 0, 0));
        let here = write(&work, "again\n", "again");
        assert_eq!(push(&repo, Push::Plain), "pushed 1 commit to them/fix");
        let there = git(&dir.path().join("them/n.git"), &["rev-parse", "fix"]);
        assert_eq!(there, here);
        git(&work, &["commit", "-q", "--amend", "-m", "better"]);
        assert!(push(&repo, Push::Force).contains("replacing what it had"));
        assert_eq!(git(&base, &["branch", "--list", "them/*"]), "");
        let refused = repo.head_branch().unwrap_err();
        assert!(refused.starts_with("them/fix is the branch of a pull request, them/fix"));
    }

    #[test]
    fn a_branch_nothing_is_set_for_is_not_pushed_as_another_s() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, mut pull) = work_tree(dir.path());
        let work = repo.root().to_path_buf();
        git(&work, &["switch", "-q", "--detach", &pull.head_oid]);
        pull.head_oid = write(&work, "theirs\n", "theirs");
        git(&work, &["switch", "-q", "-c", "them/fix", &pull.head_oid]);
        git(
            &work,
            &["update-ref", "refs/detente/pull/o/n/1/head", &pull.head_oid],
        );
        let asked = Pushed::OfPull {
            branch: "them/fix".into(),
            to: "origin".into(),
            pull: "o/n#1".into(),
        };
        assert_eq!(repo.push_branch(Push::Plain), Ok(asked));
        // Checked out again it has where it is from.
        git(&work, &["branch", "-q", "them/new"]);
        from_fork(&repo, &mut pull);
        assert_eq!(head(&repo).0.as_deref(), Some("them:fix"));
        // One of the user's own does not ask.
        git(&work, &["switch", "-q", "them/new"]);
        let said = "pushed them/new to origin/them/new, its upstream now";
        assert_eq!(push(&repo, Push::New), said);
        git(&work, &["switch", "-q", "-c", "me/own"]);
        assert!(push(&repo, Push::Plain).starts_with("pushed me/own to origin/me/own"));
    }
}
