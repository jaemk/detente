//! The branches of a stack, each made on the commits of the one below it: moved along when the one
//! checked out is rebased, and pushed together (GITOPS-5, GITOPS-7).

use std::collections::BTreeSet;

use crate::git::{Head, Repo};
use crate::operation::{Operation, Started};
use crate::remotes::{From, Lease, Push, commits};
use crate::unsent::listed;

/// What [`Repo::push_stack`] pushes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackPush {
    /// The branch checked out, which is the top one.
    pub top: String,
    /// Those that are other on the remote than here, the lowest first.
    pub branches: Vec<ToPush>,
    /// Those the remote does not have yet, the lowest first.
    pub new: Vec<ToPush>,
    /// Those left out: gone from the remote, or a pull request's whose branch is not known.
    pub left: Vec<String>,
}

/// A branch to push.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToPush {
    pub branch: String,
    /// Where to, as it is said (`origin/fix`).
    pub to: String,
    /// How many commits it has that are not there, and how many there it does not have any more.
    pub new: usize,
    pub replaced: usize,
    remote: String,
    /// The commit it is at.
    at: String,
    /// The branch there by its full name, and what the push is held to (`--force-with-lease`).
    name: String,
    lease: Vec<String>,
    /// The ref here with the commit it was last seen at, when git does not keep it.
    seen: Option<String>,
    of_pull: bool,
    /// Whether it follows that one once pushed.
    follows: bool,
}

/// Where a branch of a stack is on the remote.
enum There {
    /// It is as it is here.
    Same,
    Other(ToPush),
    Not(ToPush),
    Left,
}

impl Repo {
    /// The local branches at the commits that the one checked out has and `but` (as `git rev-list`
    /// takes it) leaves, the lowest first, each with its commit. Not the one checked out, nor those
    /// another work tree has checked out.
    fn branches_under(&self, but: &[String]) -> Result<Vec<(String, String)>, String> {
        let mut args = vec!["rev-list", "--topo-order", "--reverse", "HEAD"];
        args.extend(but.iter().map(String::as_str));
        let out = self.git(&args).map_err(|e| e.message)?;
        let mut at = self.other_branches().map_err(|e| e.message)?;
        let mut found = Vec::new();
        for commit in String::from_utf8_lossy(&out).lines() {
            let names = at.remove(commit).unwrap_or_default();
            found.extend(names.into_iter().map(|name| (name, commit.to_owned())));
        }
        Ok(found)
    }

    /// The branches at the commits a rebase onto `rev` rebases, which it can move along: empty when
    /// git is configured to do so, or not to (`rebase.updateRefs`).
    pub fn could_move_along(&self, rev: &str) -> Result<Vec<String>, String> {
        if self.config("rebase.updateRefs").is_some() {
            return Ok(Vec::new());
        }
        let rev = self.commit_hash(rev)?;
        // It is on that already: nothing is rebased.
        if self
            .git(&["merge-base", "--is-ancestor", &rev, "HEAD"])
            .is_ok()
        {
            return Ok(Vec::new());
        }
        let under = self.branches_under(&[format!("^{rev}")])?;
        Ok(under.into_iter().map(|(name, _)| name).collect())
    }

    /// Rebases the branch checked out onto `rev`, as [`Self::start_operation`] does. The other
    /// branches at its commits move to the rebased ones when `along`, and stay at the old ones else.
    pub fn rebase_onto(&self, rev: &str, along: bool) -> Result<Started, String> {
        let onto = self.commit_hash(rev)?;
        let under = self.branches_under(&[format!("^{onto}")])?;
        let set = ["-c", crate::rebase::moving(along)];
        let done = self.begin(Operation::Rebase, rev, &set)?;
        Ok(self.with_moved(done, &under))
    }

    /// `done`, saying which of the branches that were `under` the rebased one moved along, and
    /// where they were.
    pub(crate) fn with_moved(&self, done: Started, under: &[(String, String)]) -> Started {
        let Started::Done(said) = done else {
            return done;
        };
        let moved = under.iter().filter(|(name, was)| {
            let now = self.commit_hash(&format!("refs/heads/{name}"));
            now.is_ok_and(|now| now != *was)
        });
        let moved = moved.map(|(name, was)| format!("{name} (was at {})", &was[..8]));
        let moved: Vec<String> = moved.collect();
        Started::Done(match moved.is_empty() {
            true => said,
            false => format!("{said}, with {} moved along", listed(&moved)),
        })
    }

    /// What of the stack the branch checked out is the top of is to be pushed: it and the ones at
    /// the commits below it that no remote's default branch has. Refused when one of them would take
    /// away commits of others.
    pub fn stack_to_push(&self) -> Result<StackPush, String> {
        let failed = |why: String| format!("could not push the stack: {why}");
        let top = self.checked_out().map_err(failed)?;
        let at = (self.head_id()).ok_or_else(|| failed(format!("{top} has no commits")))?;
        let (defaults, names) = self.default_branches();
        if defaults.is_empty() {
            return Err(failed(
                "the remote's default branch is not known: fetch first".into(),
            ));
        }
        let but: Vec<String> = defaults.iter().map(|name| format!("^{name}")).collect();
        let mut branches = self.branches_under(&but).map_err(failed)?;
        branches.push((top.clone(), at));
        let mut push = StackPush {
            top,
            branches: Vec::new(),
            new: Vec::new(),
            left: Vec::new(),
        };
        for (branch, at) in branches {
            if names.contains(&branch) {
                continue;
            }
            match self.to_push(&branch, &at, &but).map_err(failed)? {
                There::Same => {}
                There::Other(one) => push.branches.push(one),
                There::Not(one) => push.new.push(one),
                There::Left => push.left.push(branch),
            }
        }
        Ok(push)
    }

    /// The remotes' default branches as last seen, and their names. Where a remote's is not known
    /// (`git remote set-head`), its `main` and `master`.
    pub fn default_branches(&self) -> (Vec<String>, Vec<String>) {
        let format = "--format=%(refname) %(symref)";
        let out = self.git(&["for-each-ref", format, "refs/remotes/"]);
        let out = String::from_utf8_lossy(&out.unwrap_or_default()).into_owned();
        let refs: Vec<(&str, &str)> = (out.lines())
            .filter_map(|line| line.split_once(' '))
            .collect();
        let mut found = Vec::new();
        for remote in self.remotes().unwrap_or_default() {
            let of = |name: &str| format!("refs/remotes/{remote}/{name}");
            let head = refs
                .iter()
                .find(|(name, to)| *name == of("HEAD") && !to.is_empty());
            let known = match head {
                Some((_, to)) => vec![(*to).to_owned()],
                None => vec![of("main"), of("master")],
            };
            let there = known
                .into_iter()
                .filter(|name| refs.iter().any(|(r, _)| r == name));
            found.extend(there.map(|name| {
                let short = name[of("").len()..].to_owned();
                (name, short)
            }));
        }
        found.into_iter().unzip()
    }

    /// How `branch`, at commit `at`, is pushed. The commits of one the remote does not have are
    /// counted without those `but` leaves.
    fn to_push(&self, branch: &str, at: &str, but: &[String]) -> Result<There, String> {
        let full = format!("refs/heads/{branch}");
        let upstream = self.git(&["for-each-ref", "--format=%(upstream:short)", &full]);
        let upstream = String::from_utf8_lossy(&upstream.unwrap_or_default())
            .trim()
            .to_owned();
        let head = Head {
            branch: Some(branch.to_owned()),
            upstream: Some(upstream).filter(|name| !name.is_empty()),
            ..Head::default()
        };
        let place = self.place(&head)?;
        let Some((name, seen)) = place.seen.clone() else {
            return Err(format!("where {branch} is pushed to is not known"));
        };
        let count = |of: &str, but: &[String]| -> usize {
            let mut args = vec!["rev-list", "--count", of];
            args.extend(but.iter().map(String::as_str));
            let out = self.git(&args).unwrap_or_default();
            String::from_utf8_lossy(&out).trim().parse().unwrap_or(1)
        };
        let there = self.commit_hash(&seen).ok();
        let follows = matches!(place.from, From::New(_));
        let (new, replaced) = match &there {
            Some(there) if there == at => return Ok(There::Same),
            Some(there) => (
                count(at, &[format!("^{there}")]),
                count(there, &[format!("^{at}")]),
            ),
            None if !follows || self.made_at_pull(branch).is_some() => return Ok(There::Left),
            None => (count(at, but), 0),
        };
        let lease = match self.lease(&place, &Push::Force).map_err(|e| e.message)? {
            Lease::Held(options, _) => options,
            Lease::Others(_, others) => {
                return Err(format!(
                    "{} has {} of others that {branch} does not. Check {branch} out to look at them, \
                     and push it by itself",
                    place.to,
                    commits(others.len())
                ));
            }
        };
        let one = ToPush {
            branch: branch.to_owned(),
            seen: (!self.tracks(&place)).then_some(seen),
            to: place.to,
            new,
            replaced,
            remote: place.remote,
            at: at.to_owned(),
            name,
            lease,
            of_pull: place.of_pull,
            follows,
        };
        Ok(match there {
            Some(_) => There::Other(one),
            None => There::Not(one),
        })
    }

    /// Pushes the branches of `push` as they were when it was made, and those the remote does not
    /// have yet when `new`: all of them or, where one is refused, none.
    pub fn push_stack(&self, push: &StackPush, new: bool) -> Result<String, String> {
        let all = || (push.branches.iter()).chain(push.new.iter().filter(move |_| new));
        let remotes: BTreeSet<&str> = all().map(|one| &*one.remote).collect();
        for remote in remotes {
            let ours = || all().filter(|one| one.remote == remote);
            let mut args = vec!["push".to_owned(), "--quiet".into(), "--atomic".into()];
            args.extend(ours().flat_map(|one| one.lease.iter().cloned()));
            args.extend(["--".into(), remote.to_owned()]);
            args.extend(ours().map(|one| format!("{}:{}", one.at, one.name)));
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            if let Err(error) = self.git_transfer(&args) {
                let maybe = crate::remotes::cancelled_late(&error, remote);
                let why = maybe.unwrap_or_else(|| crate::remotes::said(&error));
                return Err(format!("could not push the stack: {why}"));
            }
            for one in ours() {
                if one.of_pull {
                    self.pushed(&one.branch, &one.at);
                }
                if let Some(seen) = &one.seen {
                    let _ = self.git(&["update-ref", seen, &one.at]);
                }
                // As `git push --set-upstream` leaves it.
                if one.follows {
                    let section = format!("branch.{}", one.branch);
                    let _ = self.git(&["config", &format!("{section}.remote"), remote]);
                    let _ = self.git(&["config", &format!("{section}.merge"), &one.name]);
                }
            }
        }
        let names: Vec<String> = all().map(|one| one.to.clone()).collect();
        Ok(match names.is_empty() {
            true => "there is nothing to push".into(),
            false => format!("pushed {}", listed(&names)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remotes::tests::{clones, commit, git};
    use std::path::Path;

    /// `ours` of [`clones`] with branches `one`, `two`, and `three`, each a commit on the one
    /// before, `three` checked out, and `main` one commit further than they start.
    fn stack() -> (tempfile::TempDir, Repo, std::path::PathBuf) {
        let (dir, repo, theirs) = clones();
        let d = repo.root().to_path_buf();
        for name in ["one", "two", "three"] {
            git(&d, &["switch", "-qc", name]);
            commit(&d, name, name);
        }
        git(&d, &["switch", "-q", "main"]);
        commit(&d, "b", "b");
        git(&d, &["push", "-q"]);
        git(&d, &["switch", "-q", "three"]);
        (dir, repo, theirs)
    }

    fn at(d: &Path, rev: &str) -> String {
        git(d, &["rev-parse", rev])
    }

    fn said(done: Result<Started, String>) -> String {
        match done.unwrap() {
            Started::Done(said) => said,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_branches_under_a_rebased_one_move_along_when_told_to() {
        let (_dir, repo, _) = stack();
        let d = repo.root();
        // One that another work tree has checked out does not move.
        git(d, &["branch", "taken", "one"]);
        git(d, &["worktree", "add", "-q", "../taken", "taken"]);
        assert_eq!(repo.could_move_along("main").unwrap(), ["one", "two"]);
        let [one, two] = ["one", "two"].map(|name| at(d, name));

        let stays = said(repo.rebase_onto("main", false));
        assert!(!stays.contains("Moved"), "{stays}");
        assert_eq!([at(d, "one"), at(d, "two")], [one.clone(), two.clone()]);
        git(d, &["reset", "-q", "--hard", "ORIG_HEAD"]);

        let moved = said(repo.rebase_onto("main", true));
        let ends = format!(
            ", with one (was at {}) and two (was at {}) moved along",
            &one[..8],
            &two[..8]
        );
        assert!(moved.ends_with(&ends), "{moved}");
        assert_eq!(repo.could_move_along("main").unwrap(), [""; 0], "on it");
        assert_eq!(
            [at(d, "one"), at(d, "two")],
            [at(d, "three~2"), at(d, "three~1")]
        );
        assert_eq!(at(d, "three~3"), at(d, "main"));
        assert_eq!(at(d, "taken"), one);

        // Nothing is asked where git is told.
        git(d, &["switch", "-q", "--detach", "main"]);
        commit(d, "c", "c");
        git(d, &["branch", "-f", "main"]);
        git(d, &["switch", "-q", "three"]);
        assert_eq!(repo.could_move_along("main").unwrap(), ["one", "two"]);
        for told in ["true", "false"] {
            git(d, &["config", "rebase.updateRefs", told]);
            assert_eq!(repo.could_move_along("main").unwrap(), [""; 0]);
        }
    }

    #[test]
    fn an_edited_rebase_says_which_branches_moved_along() {
        let (_dir, repo, _) = stack();
        let d = repo.root();
        let mut plan = repo.rebase_plan(Some("three~2")).unwrap();
        assert!(!plan.moves_branches);
        let others: Vec<String> = plan.others().into_iter().map(|(name, _)| name).collect();
        assert_eq!(others, ["one", "two"]);
        plan.moves_branches = true;
        plan.steps[0].action = crate::rebase::Action::Reword("first".into());
        let moved = said(repo.rebase(&plan));
        assert!(moved.contains(", with one (was at "), "{moved}");
        assert_eq!(git(d, &["log", "-1", "--format=%s", "heads/one"]), "first");
        assert_eq!(at(d, "two"), at(d, "three~1"));
    }

    #[test]
    fn a_stack_is_pushed_together() {
        let (_dir, repo, theirs) = stack();
        let d = repo.root();
        let shown = |branches: &[ToPush]| -> Vec<(String, usize, usize)> {
            let of = |one: &ToPush| {
                (
                    format!("{} to {}", one.branch, one.to),
                    one.new,
                    one.replaced,
                )
            };
            branches.iter().map(of).collect()
        };
        let new = repo.stack_to_push().unwrap();
        let expected = [("one", 1, 0), ("two", 2, 0), ("three", 3, 0)];
        let expected =
            expected.map(|(name, new, old)| (format!("{name} to origin/{name}"), new, old));
        assert_eq!(new.branches, []);
        assert_eq!(shown(&new.new), expected);
        assert_eq!(
            repo.push_stack(&new, false).unwrap(),
            "there is nothing to push"
        );
        assert_eq!(
            repo.push_stack(&new, true).unwrap(),
            "pushed origin/one, origin/two, and origin/three"
        );
        assert_eq!(
            git(d, &["rev-parse", "--abbrev-ref", "two@{upstream}"]),
            "origin/two"
        );
        git(d, &["branch", "own", "one"]);
        let push = repo.stack_to_push().unwrap();
        assert_eq!(push.top, "three");
        assert_eq!(push.branches, [], "all are there");

        // Rebased, each replaces what it had.
        said(repo.rebase_onto("main", true));
        commit(d, "three", "more");
        let push = repo.stack_to_push().unwrap();
        let expected = [("one", 2, 1), ("two", 3, 2), ("three", 5, 3)];
        let expected =
            expected.map(|(name, new, old)| (format!("{name} to origin/{name}"), new, old));
        assert_eq!(shown(&push.branches), expected);
        assert_eq!(shown(&push.new), [("own to origin/own".to_owned(), 1, 0)]);
        assert_eq!(
            repo.push_stack(&push, false).unwrap(),
            "pushed origin/one, origin/two, and origin/three"
        );
        git(&theirs, &["fetch", "-q"]);
        for name in ["one", "two", "three"] {
            assert_eq!(
                at(&theirs, &format!("origin/{name}")),
                at(d, name),
                "{name}"
            );
        }
        assert_eq!(repo.stack_to_push().unwrap().branches, []);

        // One that is gone there, as it was merged, is left out.
        git(&theirs, &["push", "-q", "origin", ":three"]);
        git(d, &["fetch", "-q", "--prune"]);
        let push = repo.stack_to_push().unwrap();
        assert_eq!(push.branches, []);
        assert_eq!(push.left, ["three"]);

        // One that has commits of others keeps all of them from being pushed, seen or not.
        git(&theirs, &["config", "user.name", "Ann"]);
        git(&theirs, &["config", "user.email", "ann@example.com"]);
        git(&theirs, &["switch", "-q", "one"]);
        commit(&theirs, "ann", "ann");
        git(&theirs, &["push", "-q"]);
        for name in ["one", "two", "three"] {
            git(d, &["switch", "-q", name]);
            git(
                d,
                &["commit", "-q", "--amend", "-m", &format!("{name} again")],
            );
        }
        git(d, &["switch", "-q", "two"]);
        git(d, &["rebase", "-q", "--onto", "one", "two~1", "two"]);
        let push = repo.stack_to_push().unwrap();
        let two = at(&theirs, "origin/two");
        let why = repo.push_stack(&push, true).unwrap_err();
        assert!(why.starts_with("could not push the stack: "), "{why}");
        assert!(why.contains("stale info"), "{why}");
        git(&theirs, &["fetch", "-q"]);
        assert_eq!(at(&theirs, "origin/two"), two, "none is pushed");
        git(d, &["fetch", "-q"]);
        let why = repo.stack_to_push().unwrap_err();
        let ends = "origin/one has 1 commit of others that one does not. Check one out to look at \
                    them, and push it by itself";
        assert!(why.ends_with(ends), "{why}");
    }

    #[test]
    fn the_default_branch_is_not_of_a_stack() {
        let (_dir, repo, _) = stack();
        let d = repo.root();
        git(d, &["push", "-q", "-u", "origin", "one", "two", "three"]);
        // `main` has a commit that is not pushed, which the stack is on.
        git(d, &["switch", "-q", "main"]);
        commit(d, "c", "c");
        git(d, &["switch", "-q", "three"]);
        said(repo.rebase_onto("main", true));
        let push = repo.stack_to_push().unwrap();
        let names: Vec<&str> = push.branches.iter().map(|one| &*one.branch).collect();
        assert_eq!(names, ["one", "two", "three"]);
        assert_eq!(push.new, []);
    }
}
