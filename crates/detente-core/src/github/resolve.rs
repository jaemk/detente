//! Resolving a pull request's conflicts with its base here (REVIEW-10): its branch is checked
//! out, the base merged into it, and the result pushed to where the branch is from.

use super::{PullRequest, Repository, named_repository};
use crate::branches::Switched;
use crate::git::Repo;
use crate::operation::Operation;

impl Repo {
    /// The remote whose URL names `repository`, [`Repo::github`]'s first. With none, a URL of
    /// it made from the URL of that one, so it is reached the same way (ssh or https).
    pub(super) fn remote_of(
        &self,
        repository: &Repository,
    ) -> Result<(Option<String>, String), String> {
        let (first, own) = self.github()?;
        if own.same(repository) {
            return Ok((Some(first.clone()), first));
        }
        let out = self.git(&["remote"]).map_err(|e| e.to_string())?;
        let url = |remote: &str| {
            let out = self.git(&["remote", "get-url", "--", remote]).ok()?;
            Some(String::from_utf8_lossy(&out).trim().to_owned())
        };
        let named = String::from_utf8_lossy(&out)
            .lines()
            .find(|remote| {
                let named = url(remote).and_then(|url| named_repository(&url));
                named.is_some_and(|r| r.same(repository))
            })
            .map(str::to_owned);
        if let Some(remote) = named {
            return Ok((Some(remote.clone()), remote));
        }
        let ours = own.full_name();
        let like = url(&first)
            .filter(|_| own.host.eq_ignore_ascii_case(&repository.host))
            .and_then(|url| {
                let at = url.rfind(&ours)?;
                let end = at + ours.len();
                Some(format!(
                    "{}{}{}",
                    &url[..at],
                    repository.full_name(),
                    &url[end..]
                ))
            });
        let like = like.unwrap_or_else(|| format!("{}.git", repository.url()));
        Ok((None, like))
    }

    /// The branches of `repository` fetched here, by name: an error when no remote names it.
    pub fn remote_branches(&self, repository: &Repository) -> Result<Vec<String>, String> {
        let (Some(remote), _) = self.remote_of(repository)? else {
            return Err(format!("no remote here is {repository}"));
        };
        Ok(self.branches_of(&remote))
    }

    /// Switches the work tree to `branch`, `pull`'s branch here, and merges the base's latest
    /// commits into it, fetched first. The branch is made at the pull request's head when there
    /// is none, and may have commits over it. Returns whether the merge stopped, for its
    /// conflicts: with none it is committed. One stopped on the branch already is gone on with.
    /// Refused during another operation, and with changes not committed, which aborting the
    /// merge could lose.
    pub fn merge_pull_base(&self, branch: &str, pull: &PullRequest) -> Result<bool, String> {
        let full = format!("refs/heads/{branch}");
        match self.operation() {
            Some(Operation::Merge) if self.on_branch(&full) => return Ok(true),
            Some(op) => return Err(format!("a {op} is in progress: finish or abort it first")),
            None => {}
        }
        let changes = ["status", "--porcelain", "--untracked-files=no"];
        if !self.git(&changes).map_err(|e| e.to_string())?.is_empty() {
            return Err("the work tree has changes: commit or stash them first".into());
        }
        let base = &pull.base_ref;
        let (remote, source) = self.remote_of(&pull.repository)?;
        let from = format!("refs/heads/{base}");
        let spec = match &remote {
            Some(remote) => format!("+{from}:refs/remotes/{remote}/{base}"),
            None => from,
        };
        let mut fetch = self.ssh_options();
        fetch.extend(["fetch", "--no-tags", "--quiet", "--", &source, &spec]);
        self.git_transfer(&fetch)
            .map_err(|e| format!("could not fetch {base}: {}", e.message.trim()))?;
        let fetched = match &remote {
            Some(remote) => format!("refs/remotes/{remote}/{base}"),
            None => "FETCH_HEAD".into(),
        };

        // With commits over the head (an earlier merge not pushed) it is switched to as it is.
        match self.check_out_pull(branch, pull)? {
            Switched::Done(_) => {}
            Switched::WouldLose => {
                return Err("files that are not in git are in the way: move them first".into());
            }
            Switched::InFolder(folder) => {
                return Err(format!("{branch} is checked out in {}", folder.display()));
            }
        }
        let message = format!("Merge branch '{base}' into {branch}");
        // `--ff` over a `merge.ff = only`, which refuses to merge.
        let merge = ["merge", "--quiet", "--ff", "-m", &message, &fetched];
        match self.git(&merge) {
            Ok(_) => Ok(false),
            Err(_) if self.operation() == Some(Operation::Merge) => Ok(true),
            Err(error) => Err(format!("could not merge {base}: {}", error.message.trim())),
        }
    }

    /// How many commits branch `branch` has over `head`, a pull request's head it was made at;
    /// `None` when it has none, is not here, or does not have `head`.
    pub fn unpushed(&self, branch: &str, head: &str) -> Option<usize> {
        let full = format!("refs/heads/{branch}");
        let over = ["merge-base", "--is-ancestor", head, &full];
        self.git(&over).ok()?;
        let range = format!("{head}..{full}");
        let count = self.git(&["rev-list", "--count", &range, "--"]).ok()?;
        let count = String::from_utf8_lossy(&count).trim().parse().ok()?;
        (count > 0).then_some(count)
    }

    /// Pushes `branch`, `pull`'s branch here, to the branch the pull request is from, in a
    /// fork when it is from one. Never forced: git refuses when that has commits `branch` lacks.
    pub fn push_pull(&self, branch: &str, pull: &PullRequest) -> Result<(), String> {
        let head = (pull.head()).ok_or("the repository the branch is from was deleted")?;
        let (_, to) = self.remote_of(&head)?;
        let spec = format!("refs/heads/{branch}:refs/heads/{}", pull.head_ref);
        let at = self.commit_hash(&format!("refs/heads/{branch}"));
        self.push(&to, &spec, branch, false)?;
        if let Ok(at) = at {
            self.pushed(branch, &at);
        }
        Ok(())
    }

    /// Pushes `spec` to `to`, a remote or URL; `branch` names it in an error.
    pub(super) fn push(
        &self,
        to: &str,
        spec: &str,
        branch: &str,
        track: bool,
    ) -> Result<(), String> {
        let mut args = self.ssh_options();
        args.extend(["push", "--quiet"]);
        if track {
            args.push("--set-upstream");
        }
        args.extend(["--", to, spec]);
        self.git_transfer(&args).map_err(|e| {
            let late = crate::remotes::cancelled_late(&e, "GitHub");
            let why = e.message.lines().find(|l| l.contains("[rejected]"));
            let why = why.map_or(e.message.as_str(), str::trim);
            format!(
                "could not push {branch}: {}",
                late.as_deref().unwrap_or(why)
            )
        })
    }

    /// Whether the branch of full name `full` is checked out.
    pub(crate) fn on_branch(&self, full: &str) -> bool {
        let head = self.git(&["symbolic-ref", "-q", "HEAD"]);
        head.is_ok_and(|head| String::from_utf8_lossy(&head).trim() == full)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command as Std;

    pub fn git(dir: &Path, args: &[&str]) -> String {
        let out = Std::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    pub fn write(dir: &Path, text: &str, message: &str) -> String {
        std::fs::write(dir.join("f"), text).unwrap();
        git(dir, &["add", "f"]);
        git(dir, &["commit", "-q", "-m", message]);
        git(dir, &["rev-parse", "HEAD"])
    }

    /// A work tree on `main` whose `origin` is `o/n` on a GitHub reached by ssh, which a
    /// script stands in for: `o/n.git` and the fork `them/n.git` are bare repositories in
    /// `dir`. `fix`, on both, changes `f` as `main` there does since, otherwise.
    pub fn work_tree(dir: &Path) -> (Repo, PullRequest) {
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        for name in ["o/n.git", "them/n.git"] {
            git(dir, &["init", "-q", "--bare", "-b", "main", name]);
        }
        let ssh = dir.join("ssh.sh");
        let script = format!("cd '{}' && eval \"git ${{2#git-}}\"\n", dir.display());
        std::fs::write(&ssh, script).unwrap();
        git(&work, &["init", "-q", "-b", "main"]);
        let ssh = format!("sh '{}'", ssh.display());
        for (key, value) in [
            ("user.name", "t"),
            ("user.email", "t@example.com"),
            ("core.sshCommand", &ssh),
            ("ssh.variant", "simple"),
        ] {
            git(&work, &["config", key, value]);
        }
        git(
            &work,
            &["remote", "add", "origin", "git@github.com:o/n.git"],
        );
        let start = write(&work, "start\n", "start");
        git(&work, &["switch", "-q", "-c", "fix"]);
        let head = write(&work, "fix\n", "fix it");
        git(&work, &["switch", "-q", "main"]);
        write(&work, "main\n", "change main");
        git(&work, &["push", "-q", "origin", "main", "fix"]);
        git(&work, &["push", "-q", "git@github.com:them/n.git", "fix"]);
        // What is here is behind.
        git(&work, &["reset", "-q", "--hard", &start]);
        git(&work, &["update-ref", "refs/remotes/origin/main", &start]);
        git(&work, &["branch", "-q", "-D", "fix"]);

        let repository = Repository::new("o", "n");
        let mut pull = PullRequest::unread(repository, 1);
        pull.base_ref = "main".into();
        pull.head_ref = "fix".into();
        pull.base_oid = start;
        pull.head_oid = head;
        pull.head_repository = Some("o/n".into());
        (Repo::discover(&work).unwrap(), pull)
    }

    #[test]
    fn the_base_is_merged_and_the_result_pushed() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, pull) = work_tree(dir.path());
        let work = repo.root().to_path_buf();
        assert_eq!(repo.unpushed("fix", &pull.head_oid), None, "not here");

        // Changes not committed are not put at risk.
        std::fs::write(work.join("f"), "mine\n").unwrap();
        let dirty = "the work tree has changes: commit or stash them first";
        assert_eq!(repo.merge_pull_base("fix", &pull), Err(dirty.into()));
        assert_eq!(git(&work, &["branch", "--show-current"]), "main");
        git(&work, &["checkout", "-q", "f"]);

        assert_eq!(repo.merge_pull_base("fix", &pull), Ok(true));
        assert_eq!(git(&work, &["branch", "--show-current"]), "fix");
        let text = std::fs::read_to_string(work.join("f")).unwrap();
        assert!(text.contains("fix\n") && text.contains("main\n"), "{text}");
        assert_eq!(repo.merge_pull_base("fix", &pull), Ok(true), "gone on with");
        assert_eq!(
            repo.merge_pull_base("other", &pull),
            Err("a merge is in progress: finish or abort it first".into())
        );
        assert_eq!(repo.unpushed("fix", &pull.head_oid), None, "not committed");

        std::fs::write(work.join("f"), "both\n").unwrap();
        repo.add(Path::new("f")).unwrap();
        repo.continue_operation(Operation::Merge).unwrap();
        assert_eq!(
            git(&work, &["log", "-1", "--format=%s"]),
            "Merge branch 'main' into fix"
        );
        // The merge, and the base's commit.
        assert_eq!(repo.unpushed("fix", &pull.head_oid), Some(2));
        git(&work, &["switch", "-q", "main"]);
        assert_eq!(
            repo.merge_pull_base("fix", &pull),
            Ok(false),
            "nothing to merge into the branch as it is here"
        );
        assert_eq!(repo.unpushed("fix", &pull.head_oid), Some(2));

        repo.push_pull("fix", &pull).unwrap();
        let here = git(&work, &["rev-parse", "fix"]);
        assert_eq!(
            git(&dir.path().join("o/n.git"), &["rev-parse", "fix"]),
            here
        );
        assert_eq!(repo.unpushed("fix", &here), None);

        // A branch of that name that is something else is left alone.
        git(&work, &["switch", "-q", "main"]);
        let other = write(&work, "other\n", "other");
        git(&work, &["branch", "-q", "-f", "fix", "main"]);
        let error = repo.merge_pull_base("fix", &pull).unwrap_err();
        assert!(error.starts_with("branch fix has 1 commit "), "{error}");
        assert_eq!(git(&work, &["rev-parse", "fix"]), other);
    }

    #[test]
    fn a_fork_s_branch_is_pushed_to_the_fork() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, mut pull) = work_tree(dir.path());
        pull.head_repository = Some("them/n".into());
        assert_eq!(repo.merge_pull_base("them/fix", &pull), Ok(true));
        repo.abort_operation(Operation::Merge).unwrap();
        let here = write(repo.root(), "more\n", "more");
        repo.push_pull("them/fix", &pull).unwrap();
        let at = |bare: &str| git(&dir.path().join(bare), &["rev-parse", "fix"]);
        assert_eq!(at("them/n.git"), here);
        assert_eq!(at("o/n.git"), pull.head_oid);

        // One it was pushed to since is not overwritten.
        git(repo.root(), &["reset", "-q", "--hard", "HEAD~1"]);
        write(repo.root(), "other\n", "other");
        let error = repo.push_pull("them/fix", &pull).unwrap_err();
        assert!(error.contains("[rejected]"), "{error}");
        assert_eq!(at("them/n.git"), here);

        // Cancelled once it was sent, it says that it may be there.
        #[cfg(unix)]
        {
            use crate::remotes::tests::{cancelled, script};
            git(repo.root(), &["reset", "-q", "--hard", &here]);
            write(repo.root(), "last\n", "last");
            let begun = dir.path().join("begun");
            let hook = dir.path().join("them/n.git/hooks/post-receive");
            std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
            script(&hook, &format!("touch '{}'\nsleep 5", begun.display()));
            let (pushed, _) = cancelled(&begun, || repo.push_pull("them/fix", &pull));
            let error = pushed.unwrap_err();
            let said = "could not push them/fix: cancelled, but GitHub may have it";
            assert!(error.starts_with(said), "{error}");
        }

        pull.head_repository = None;
        assert!(repo.push_pull("them/fix", &pull).is_err(), "a deleted fork");
    }
}
