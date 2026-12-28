//! Interactive rebase (GITOPS-5): the commits of a branch read as steps, and rebased as they were
//! edited.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::git::{Error, Repo};
use crate::operation::{COMMENT_MARKS, Operation, Started};

/// What the rebase does with a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Pick,
    /// Picks it with this message.
    Reword(String),
    /// Adds it to the one before, with both messages.
    Squash,
    /// Adds it to the one before, with that one's message.
    Fixup,
    Drop,
}

/// A commit to rebase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub hash: String,
    /// Its whole message.
    pub message: String,
    pub author: String,
    /// Whether a remote's branch has it, so that the branch then has to be pushed with force.
    pub pushed: bool,
    /// The other branches at it, that are not checked out elsewhere.
    pub branches: Vec<String>,
    pub action: Action,
}

impl Step {
    /// The first line of the message it will have.
    pub fn subject(&self) -> &str {
        let message = match &self.action {
            Action::Reword(message) => message,
            _ => &self.message,
        };
        message.lines().next().unwrap_or_default()
    }
}

/// The commits to rebase, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The commit they are on, or `None` when the first has no parent.
    pub base: Option<String>,
    /// The branch checked out as they were read, and the commit it was at.
    pub branch: Option<String>,
    pub head: String,
    pub steps: Vec<Step>,
    /// Whether the other branches at the commits move along (`rebase.updateRefs`).
    pub moves_branches: bool,
}

impl Plan {
    /// The other branches at the commits, each with its commit.
    pub fn others(&self) -> Vec<(String, String)> {
        let of = |step: &Step| {
            let hash = step.hash.clone();
            (step.branches.clone().into_iter()).map(move |name| (name, hash.clone()))
        };
        self.steps.iter().flat_map(of).collect()
    }

    /// Why it cannot be done, when it cannot.
    pub fn problem(&self) -> Option<&'static str> {
        let kept = self.steps.iter().find(|s| s.action != Action::Drop);
        let empty = |step: &Step| matches!(&step.action, Action::Reword(m) if m.trim().is_empty());
        match kept {
            Some(Step {
                action: Action::Squash | Action::Fixup,
                ..
            }) => Some("the first commit has none before it to be added to"),
            _ if self.steps.iter().any(empty) => Some("a reworded commit needs a message"),
            _ => None,
        }
    }

    /// The todo list for git, with the messages of reworded commits in files of `dir`.
    fn todo(&self, dir: &Path) -> Result<String, String> {
        let mut todo = String::new();
        let quoted = |name: &str| {
            let path = dir.join(name).to_string_lossy().into_owned();
            // One line per step.
            match path.contains('\n') {
                true => Err("the repository's path has a line break".to_owned()),
                false => Ok(quoted(&path)),
            }
        };
        for (at, step) in self.steps.iter().enumerate() {
            let hash = &step.hash;
            match &step.action {
                Action::Pick => todo += &format!("pick {hash}\n"),
                Action::Squash => todo += &format!("squash {hash}\n"),
                Action::Fixup => todo += &format!("fixup {hash}\n"),
                Action::Drop => todo += &format!("drop {hash}\n"),
                Action::Reword(message) => {
                    let name = format!("message-{at}");
                    let text = format!("{}\n", message.trim());
                    std::fs::write(dir.join(&name), text).map_err(|e| e.to_string())?;
                    let (message, before) = (quoted(&name)?, quoted("before")?);
                    // A pick that conflicts can be skipped: the commit before it is then not
                    // the one to reword.
                    todo += &format!(
                        "exec git rev-parse HEAD > {before}\n\
                         pick {hash}\n\
                         exec test \"$(git rev-parse HEAD)\" = \"$(cat {before})\" || \
                         git commit --quiet --amend --allow-empty --cleanup=whitespace -F {message}\n"
                    );
                }
            }
            if self.moves_branches {
                for branch in &step.branches {
                    todo += &format!("update-ref refs/heads/{branch}\n");
                }
            }
        }
        Ok(todo)
    }
}

/// `text` as one word of a shell command.
pub(crate) fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// The setting for one rebase to move the branches at its commits `along`, or to leave them. As an
/// option git knows it since 2.38, and refuses it before.
pub(crate) fn moving(along: bool) -> &'static str {
    match along {
        true => "rebase.updateRefs=true",
        false => "rebase.updateRefs=false",
    }
}

/// Unlikely in a message, unlike the line breaks it has.
const END: char = '\u{1e}';

impl Repo {
    /// The commits from `from` to `HEAD`, or without it those its upstream (else the remote's
    /// default branch) does not have, to rebase where they are.
    pub fn rebase_plan(&self, from: Option<&str>) -> Result<Plan, String> {
        let text = |args: &[&str]| -> Result<String, String> {
            let out = self.git(args).map_err(|e| e.message.trim().to_owned())?;
            Ok(String::from_utf8_lossy(&out).trim().to_owned())
        };
        if let Some(op) = self.operation() {
            return Err(format!("a {op} is in progress"));
        }
        let head = self.head_id().ok_or("there are no commits yet")?;
        let base = match from {
            Some(from) => {
                let from = self.revision("rebase", from).map_err(|e| e.message)?;
                if text(&["merge-base", "--is-ancestor", from, "HEAD"]).is_err() {
                    return Err("that commit is not in the branch checked out".into());
                }
                let parent = format!("{from}^");
                match self.has_commit(&parent) {
                    true => Some(text(&["rev-parse", &parent])?),
                    // As a commit without a parent it would share no history with any other.
                    false if self.shallow().contains(&text(&["rev-parse", from])?) => {
                        return Err("the commits before that one are not here, as the clone is \
                                    shallow: fetch them first, or begin at the next one"
                            .into());
                    }
                    false => None,
                }
            }
            None => {
                let known = ["@{upstream}", "refs/remotes/origin/HEAD"];
                let known = known.into_iter().find(|rev| self.has_commit(rev));
                let onto = known.ok_or(
                    "the branch has no upstream: choose the first commit in the commit graph",
                )?;
                let shared = text(&["merge-base", onto, "HEAD"]).map_err(|why| match &*why {
                    "" => match self.shallow().is_empty() {
                        true => "the branch and its upstream have no commit in common".into(),
                        false => "the commit the branch and its upstream have in common is not \
                                  here: the clone is shallow, so fetch the older commits first"
                            .to_owned(),
                    },
                    _ => why,
                })?;
                Some(shared)
            }
        };
        let range = match &base {
            Some(base) => format!("{base}..HEAD"),
            None => "HEAD".into(),
        };
        let merges = text(&["rev-list", "--merges", "-n1", &range])?;
        if !merges.is_empty() {
            return Err(format!(
                "there is a merge among these commits, {}, which would be lost",
                &merges[..8]
            ));
        }
        let seen = format!("--glob={}*", crate::github::SEEN);
        let unpushed = text(&["rev-list", &range, "--not", "--remotes", &seen])?;
        let mut branches = self.other_branches().map_err(|e| e.message)?;
        let format = format!("--format=%H%x00%an%x00%B{END}");
        let log = text(&[
            "log",
            "--reverse",
            "--topo-order",
            "--no-show-signature",
            &format,
            &range,
            "--",
        ])?;
        let steps: Vec<Step> = (log.split(END))
            .filter_map(|commit| {
                let mut fields = commit.trim_start().splitn(3, '\0');
                let hash = fields.next().filter(|hash| !hash.is_empty())?.to_owned();
                Some(Step {
                    author: fields.next()?.to_owned(),
                    message: fields.next()?.trim().to_owned(),
                    pushed: !unpushed.lines().any(|line| line == hash),
                    branches: branches.remove(&hash).unwrap_or_default(),
                    action: Action::Pick,
                    hash,
                })
            })
            .collect();
        if steps.is_empty() {
            return Err(
                "the branch has no commits its upstream does not. Interactive Rebase from Here... \
                 in the menu of a commit begins at that one"
                    .into(),
            );
        }
        let moves = text(&["config", "--type=bool", "--get", "rebase.updateRefs"]);
        Ok(Plan {
            base,
            branch: self.checked_out().ok(),
            head,
            steps,
            moves_branches: moves.is_ok_and(|on| on == "true"),
        })
    }

    /// The local branches by the commit each is at, but for the one checked out and those another
    /// work tree has checked out: a rebase moves none of these.
    pub(crate) fn other_branches(&self) -> Result<BTreeMap<String, Vec<String>>, Error> {
        let current = self.git(&["symbolic-ref", "-q", "HEAD"]);
        let current = String::from_utf8_lossy(&current.unwrap_or_default()).into_owned();
        let refs = self.git(&[
            "for-each-ref",
            "--format=%(objectname) %(refname) %(worktreepath)",
            "refs/heads",
        ])?;
        let mut branches: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for line in String::from_utf8_lossy(&refs).lines() {
            let mut fields = line.splitn(3, ' ');
            // The path is of a work tree that has it checked out.
            if let (Some(hash), Some(name)) = (fields.next(), fields.next())
                && fields.next().unwrap_or_default().is_empty()
                && name != current.trim_end()
            {
                let name = name.trim_start_matches("refs/heads/").to_owned();
                branches.entry(hash.to_owned()).or_default().push(name);
            }
        }
        Ok(branches)
    }

    /// Rebases as `plan` says. One that fails without conflicts, as when a hook refuses a
    /// message, leaves the branch as it was.
    pub fn rebase(&self, plan: &Plan) -> Result<Started, String> {
        let failed = |why: String| format!("could not rebase: {why}");
        if let Some(why) = plan.problem() {
            return Err(failed(why.into()));
        }
        if let Some(op) = self.operation() {
            return Err(failed(format!("a {op} is in progress")));
        }
        self.still_on(plan.branch.as_deref()).map_err(failed)?;
        // Commits made since the plan was read are not in it, and would be lost.
        if self.head_id().as_ref() != Some(&plan.head) {
            return Err(failed("the branch has moved since: start again".into()));
        }
        // Nor are those made on the branches that move along, which git takes the list's word on.
        if plan.moves_branches {
            let now = self.other_branches().map_err(|e| failed(e.message))?;
            let there = |name: &String, hash| now.get(hash).is_some_and(|at| at.contains(name));
            if let Some((name, _)) = (plan.others().iter()).find(|(name, hash)| !there(name, hash))
            {
                return Err(failed(format!(
                    "{name} has moved, or was checked out elsewhere, since: start again"
                )));
            }
        }
        let dir = self.git_path("detente/rebase").map_err(|e| e.message)?;
        // What the last one left: messages are read while it lasts, also after conflicts.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| failed(e.to_string()))?;
        let dir = dir.canonicalize().map_err(|e| failed(e.to_string()))?;
        let todo = dir.join("todo");
        let text = plan.todo(&dir).map_err(failed)?;
        std::fs::write(&todo, text).map_err(|e| failed(e.to_string()))?;
        // git runs this with the path of its own list after it.
        let editor = format!("cp {}", quoted(&todo.to_string_lossy()));
        let mark = self.free_mark(plan);
        if let Some(mark) = &mark {
            let kept = format!("{}\n{mark}\n", plan.head);
            std::fs::write(dir.join("mark"), kept).map_err(|e| failed(e.to_string()))?;
        }
        let commented = mark.as_ref().map(|mark| format!("core.commentChar={mark}"));
        let mut args = match &commented {
            Some(mark) => vec!["-c", mark],
            None => Vec::new(),
        };
        args.extend([
            "-c",
            moving(plan.moves_branches),
            "rebase",
            "--interactive",
            "--quiet",
            "--no-autosquash",
            "--no-rebase-merges",
            // One that changes nothing any more is kept: nothing goes unless dropped.
            "--empty=keep",
            plan.base.as_deref().unwrap_or("--root"),
        ]);
        let env = [("GIT_SEQUENCE_EDITOR", Path::new(&editor))];
        match self.git_with(&args, &env, &[]) {
            Ok(_) => {
                let _ = std::fs::remove_dir_all(&dir);
                let same = self.head_id().as_ref() == Some(&plan.head);
                let done = self.went_through(match same {
                    true => "the rebase changed nothing".into(),
                    false => format!("rebased: the branch was at {}", &plan.head[..8]),
                });
                Ok(self.with_moved(done, &plan.others()))
            }
            Err(error) => {
                let stopped = self.stopped(error).map_err(failed);
                // Git's notes have that mark, which git run elsewhere would not take for any.
                if let (Ok(Started::Conflicts), Some(mark)) = (&stopped, &mark)
                    && let Ok(Some(message)) = self.without_notes(Operation::Rebase, mark)
                {
                    let _ = self.set_message(Operation::Rebase, &message);
                }
                stopped
            }
        }
    }

    /// What is to start git's comments while `plan` is rebased, when a message has lines that start
    /// with what does now: git takes those out of the messages of commits it joins.
    fn free_mark(&self, plan: &Plan) -> Option<String> {
        let used = |mark: &str| {
            let messages = plan.steps.iter().map(|step| match &step.action {
                Action::Reword(message) => message,
                _ => &step.message,
            });
            messages
                .flat_map(|m| m.lines())
                .any(|line| line.starts_with(mark))
        };
        if !used(&self.comment_mark()) {
            return None;
        }
        (COMMENT_MARKS.into_iter().find(|mark| !used(mark))).map(str::to_owned)
    }

    /// The mark [`Self::rebase`] chose for the rebase in progress.
    pub(crate) fn planned_mark(&self) -> Option<String> {
        let kept = self.git_path("detente/rebase/mark").ok()?;
        let kept = std::fs::read_to_string(kept).ok()?;
        let (head, mark) = kept.trim_end().split_once('\n')?;
        (self.began_at(Operation::Rebase).as_deref() == Some(head)).then(|| mark.to_owned())
    }

    /// The file with the message of the commit the rebase stopped on, when [`Self::rebase`]
    /// rewords it: what git does next is to give the commit that message.
    pub(crate) fn planned_message(&self) -> Option<PathBuf> {
        let left = self.git_path("rebase-merge/git-rebase-todo").ok()?;
        let left = std::fs::read_to_string(left).ok()?;
        let next = left.lines().next()?;
        let dir = self.git_path("detente/rebase").ok()?.canonicalize().ok()?;
        let reads =
            |file: &PathBuf| next.ends_with(&format!(" -F {}", quoted(&file.to_string_lossy())));
        let mut files = (dir.read_dir().ok()?).filter_map(|entry| Some(entry.ok()?.path()));
        files.find(reads)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn commit(dir: &Path, file: &str, text: &str, message: &str) {
        std::fs::write(dir.join(file), text).unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", message]);
    }

    /// A repository, in a directory whose name has a quote and a space, with the commits "zero"
    /// to "three", each of its own file.
    fn repo() -> (tempfile::TempDir, std::path::PathBuf, Repo) {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("it's here");
        std::fs::create_dir(&d).unwrap();
        git(&d, &["init", "-q", "-b", "main"]);
        git(&d, &["config", "user.name", "Me"]);
        git(&d, &["config", "user.email", "me@example.com"]);
        git(&d, &["config", "commit.gpgsign", "false"]);
        for name in ["zero", "one", "two", "three"] {
            commit(&d, name, name, &format!("{name}\n\nabout {name}"));
        }
        let repo = Repo::discover(&d).unwrap();
        (dir, d, repo)
    }

    fn subjects(d: &Path) -> Vec<String> {
        let log = git(d, &["log", "--reverse", "--format=%s"]);
        log.lines().map(str::to_owned).collect()
    }

    fn done(started: Result<Started, String>) {
        assert!(matches!(started, Ok(Started::Done(_))), "{started:?}");
    }

    #[test]
    fn a_plan_lists_the_commits_from_one() {
        let (_dir, d, repo) = repo();
        git(&d, &["branch", "stacked", "HEAD~"]);
        let plan = repo.rebase_plan(Some("HEAD~2")).unwrap();
        assert_eq!(plan.base, Some(git(&d, &["rev-parse", "HEAD~3"])));
        let names: Vec<&str> = plan.steps.iter().map(Step::subject).collect();
        assert_eq!(names, ["one", "two", "three"]);
        assert_eq!(plan.steps[1].message, "two\n\nabout two");
        assert_eq!(plan.steps[1].branches, ["stacked"]);
        assert_eq!(plan.steps[2].branches, [""; 0]);
        assert!(plan.steps.iter().all(|s| !s.pushed));

        // From the first commit, which has no parent.
        let whole = repo.rebase_plan(Some("HEAD~3")).unwrap();
        assert_eq!((whole.base, whole.steps.len()), (None, 4));

        let none = repo.rebase_plan(None).unwrap_err();
        assert!(none.contains("no upstream"), "{none}");
        // What a remote has is known to be pushed, and is not listed unasked.
        git(&d, &["update-ref", "refs/remotes/origin/main", "HEAD~"]);
        git(&d, &["config", "branch.main.remote", "origin"]);
        git(&d, &["config", "branch.main.merge", "refs/heads/main"]);
        git(&d, &["config", "remote.origin.url", "nowhere"]);
        let fetch = "+refs/heads/*:refs/remotes/origin/*";
        git(&d, &["config", "remote.origin.fetch", fetch]);
        assert_eq!(repo.rebase_plan(None).unwrap().steps.len(), 1);
        let pushed = repo.rebase_plan(Some("HEAD~")).unwrap();
        let pushed: Vec<bool> = pushed.steps.iter().map(|s| s.pushed).collect();
        assert_eq!(pushed, [true, false]);
    }

    #[test]
    fn commits_are_moved_reworded_joined_and_dropped() {
        let (_dir, d, repo) = repo();
        let mut plan = repo.rebase_plan(Some("HEAD~3")).unwrap();
        // three, zero+two as "# both", and one dropped.
        plan.steps[0].action = Action::Reword("# both\n\nit's \"quoted\" $HOME".into());
        plan.steps[1].action = Action::Drop;
        plan.steps[2].action = Action::Fixup;
        let last = plan.steps.pop().unwrap();
        plan.steps.insert(0, last);
        done(repo.rebase(&plan));
        assert_eq!(subjects(&d), ["three", "# both"]);
        let body = git(&d, &["log", "-1", "--format=%b"]);
        assert_eq!(body, "it's \"quoted\" $HOME");
        let files = git(&d, &["ls-files"]);
        assert_eq!(files, "three\ntwo\nzero");
        assert!(!d.join(".git/detente/rebase").exists());

        let mut plan = repo.rebase_plan(Some("HEAD~")).unwrap();
        plan.steps[1].action = Action::Squash;
        done(repo.rebase(&plan));
        assert_eq!(subjects(&d), ["three"]);
        let message = git(&d, &["log", "-1", "--format=%B"]);
        assert!(message.contains("about three"), "{message}");
        assert!(message.contains("$HOME"), "{message}");
    }

    #[test]
    fn joined_commits_keep_lines_like_comments() {
        let (_dir, d, repo) = repo();
        commit(&d, "one", "1", "#12 first\n\n; and #include");
        commit(&d, "two", "2", "#13 second");
        commit(&d, "one", "3", "#14 third\n\n# more");
        let message = |rev: &str| git(&d, &["log", "-1", "--format=%B", rev]);
        let kept = [
            "#12 first",
            "; and #include",
            "#13 second",
            "#14 third",
            "# more",
        ];
        let mut plan = repo.rebase_plan(Some("HEAD~2")).unwrap();
        plan.steps[1].action = Action::Squash;
        plan.steps[2].action = Action::Squash;
        done(repo.rebase(&plan));
        let joined = message("HEAD");
        assert!(kept.iter().all(|line| joined.contains(line)), "{joined}");
        assert!(!joined.contains("combination"), "{joined}");

        // Also when it stops for a conflict on the way.
        commit(&d, "one", "4", "#15 fourth");
        commit(&d, "one", "5", "#16 fifth");
        commit(&d, "two", "6", "#17 sixth");
        let mut plan = repo.rebase_plan(Some("HEAD~2")).unwrap();
        plan.steps.swap(0, 1);
        plan.steps[1].action = Action::Squash;
        plan.steps[2].action = Action::Squash;
        assert!(matches!(repo.rebase(&plan), Ok(Started::Conflicts)));
        let mut stops = 0;
        while let Some(op) = repo.operation() {
            stops += 1;
            std::fs::write(d.join("one"), format!("both {stops}")).unwrap();
            git(&d, &["add", "."]);
            let message = repo.operation_message(op).unwrap().unwrap();
            assert!(!message.contains("combination"), "{message}");
            let _ = repo.continue_with(op, &message);
        }
        let joined = message("HEAD");
        let kept = ["#15 fourth", "#16 fifth", "#17 sixth"];
        assert!(kept.iter().all(|line| joined.contains(line)), "{joined}");
        assert!(!joined.contains("combination"), "{joined}");
    }

    #[test]
    fn a_shallow_clone_is_not_cut_off_from_its_history() {
        let (dir, d, _) = repo();
        git(&d, &["branch", "old", "HEAD~3"]);
        let url = format!("file://{}", d.display());
        let args = [
            "clone",
            "-q",
            "--depth=2",
            "--no-single-branch",
            &url,
            "shallow",
        ];
        git(dir.path(), &args);
        let cut = dir.path().join("shallow");
        let repo = Repo::discover(&cut).unwrap();
        let refused = repo.rebase_plan(Some("HEAD~")).unwrap_err();
        assert!(refused.contains("shallow"), "{refused}");
        assert_eq!(repo.rebase_plan(Some("HEAD")).unwrap().steps.len(), 1);
        git(&cut, &["branch", "-q", "--set-upstream-to=origin/old"]);
        let refused = repo.rebase_plan(None).unwrap_err();
        assert!(refused.contains("in common is not here"), "{refused}");
    }

    #[test]
    fn commits_seen_in_a_pull_requests_branch_are_pushed() {
        let (_dir, d, repo) = repo();
        let seen = format!("{}main", crate::github::SEEN);
        git(&d, &["update-ref", &seen, "HEAD~"]);
        let plan = repo.rebase_plan(Some("HEAD~")).unwrap();
        let pushed: Vec<bool> = plan.steps.iter().map(|s| s.pushed).collect();
        assert_eq!(pushed, [true, false]);
    }

    #[test]
    fn a_branch_that_shares_no_commit_with_its_upstream_is_said_to() {
        let (_dir, d, repo) = repo();
        git(&d, &["switch", "-q", "--orphan", "other"]);
        commit(&d, "other", "other", "other");
        git(&d, &["branch", "-q", "--set-upstream-to=main"]);
        let refused = repo.rebase_plan(None).unwrap_err();
        assert_eq!(
            refused,
            "the branch and its upstream have no commit in common"
        );
    }

    #[test]
    fn every_commit_can_be_dropped() {
        let (_dir, d, repo) = repo();
        let mut plan = repo.rebase_plan(Some("HEAD~")).unwrap();
        plan.steps
            .iter_mut()
            .for_each(|step| step.action = Action::Drop);
        done(repo.rebase(&plan));
        assert_eq!(subjects(&d), ["zero", "one"]);
    }

    #[test]
    fn what_cannot_be_done_is_refused() {
        let (_dir, d, repo) = repo();
        let mut plan = repo.rebase_plan(Some("HEAD~2")).unwrap();
        plan.steps[0].action = Action::Drop;
        plan.steps[1].action = Action::Fixup;
        assert!(plan.problem().is_some());
        assert!(repo.rebase(&plan).is_err());
        plan.steps[1].action = Action::Reword(" ".into());
        assert!(plan.problem().is_some());
        plan.steps[1].action = Action::Pick;
        assert_eq!(plan.problem(), None);

        // Nor is another branch rebased, one at the same commit.
        git(&d, &["switch", "-qc", "other"]);
        assert_eq!(
            repo.rebase(&plan),
            Err("could not rebase: main is not checked out any more".into())
        );
        git(&d, &["switch", "-q", "main"]);

        // A commit made since would be lost.
        commit(&d, "four", "four", "four");
        let refused = repo.rebase(&plan).unwrap_err();
        assert!(refused.contains("moved"), "{refused}");
        assert_eq!(subjects(&d).len(), 5);

        git(&d, &["switch", "-qc", "side", "HEAD~2"]);
        commit(&d, "side", "side", "side");
        let elsewhere = repo.rebase_plan(Some("main")).unwrap_err();
        assert!(elsewhere.contains("not in the branch"), "{elsewhere}");
        git(&d, &["merge", "-q", "--no-edit", "main"]);
        let merge = repo.rebase_plan(Some("HEAD~2")).unwrap_err();
        assert!(merge.contains("merge among"), "{merge}");
    }

    #[test]
    fn a_hook_that_refuses_a_message_leaves_the_branch() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, d, repo) = repo();
        let hook = d.join(".git/hooks/commit-msg");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, "#!/bin/sh\necho 'no such ticket' >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        let head = repo.head_id();
        let mut plan = repo.rebase_plan(Some("HEAD~2")).unwrap();
        plan.steps[1].action = Action::Reword("new".into());
        let refused = repo.rebase(&plan).unwrap_err();
        assert!(refused.contains("no such ticket"), "{refused}");
        assert_eq!((repo.head_id(), repo.operation()), (head, None));
    }

    /// Commits "a", "b", and "c" that each replace the text of one file, and a plan that drops
    /// "a" and rewords "b", which then conflicts.
    fn conflicting(d: &Path, repo: &Repo) -> Plan {
        for name in ["a", "b", "c"] {
            commit(d, "same", &format!("{name}\n"), name);
        }
        let mut plan = repo.rebase_plan(Some("HEAD~2")).unwrap();
        plan.steps[0].action = Action::Drop;
        plan.steps[1].action = Action::Reword("b again".into());
        plan
    }

    #[test]
    fn a_message_is_kept_over_a_conflict() {
        let (_dir, d, repo) = repo();
        let plan = conflicting(&d, &repo);
        assert_eq!(repo.rebase(&plan), Ok(Started::Conflicts));
        std::fs::write(d.join("same"), "b\n").unwrap();
        git(&d, &["add", "same"]);
        let shown = repo.operation_message(Operation::Rebase);
        assert_eq!(shown, Ok(Some("b again".into())));
        repo.continue_operation(Operation::Rebase).unwrap();
        assert_eq!(repo.operation(), None);
        assert_eq!(
            subjects(&d),
            ["zero", "one", "two", "three", "b again", "c"]
        );
    }

    #[test]
    fn a_message_typed_at_a_conflict_replaces_the_planned_one() {
        let (_dir, d, repo) = repo();
        let mut plan = conflicting(&d, &repo);
        plan.steps[2].action = Action::Reword("c again\n\n# Conflicts:\nnone".into());
        assert_eq!(repo.rebase(&plan), Ok(Started::Conflicts));
        std::fs::write(d.join("same"), "resolved\n").unwrap();
        git(&d, &["add", "same"]);
        let typed = "#1 typed\n\n# why";
        // "c" conflicts too, and has its own message.
        let stopped = repo.continue_with(Operation::Rebase, typed);
        assert!(stopped.is_err() && repo.operation() == Some(Operation::Rebase));
        assert_eq!(git(&d, &["log", "-1", "--format=%B"]), typed);
        let shown = repo.operation_message(Operation::Rebase);
        assert_eq!(shown, Ok(Some("c again\n\n# Conflicts:\nnone".into())));
        git(&d, &["add", "same"]);
        repo.continue_operation(Operation::Rebase).unwrap();
        assert_eq!(repo.operation(), None);
        assert_eq!(
            git(&d, &["log", "-1", "--format=%B"]),
            "c again\n\n# Conflicts:\nnone"
        );
        assert_eq!(git(&d, &["log", "-1", "--format=%s", "HEAD~"]), "#1 typed");
    }

    #[test]
    fn a_skipped_commit_does_not_reword_the_one_before() {
        let (_dir, d, repo) = repo();
        let plan = conflicting(&d, &repo);
        assert_eq!(repo.rebase(&plan), Ok(Started::Conflicts));
        // "c" conflicts too, with "b" gone.
        let _ = repo.skip_operation(Operation::Rebase);
        let _ = repo.skip_operation(Operation::Rebase);
        assert_eq!(repo.operation(), None);
        assert_eq!(subjects(&d), ["zero", "one", "two", "three"]);
    }

    #[test]
    fn branches_along_the_way_move_when_configured() {
        let (_dir, d, repo) = repo();
        git(&d, &["branch", "stacked", "HEAD~"]);
        let stacked = git(&d, &["rev-parse", "stacked"]);
        let mut plan = repo.rebase_plan(Some("HEAD~2")).unwrap();
        plan.steps[0].action = Action::Reword("first".into());
        done(repo.rebase(&plan));
        assert_eq!(git(&d, &["rev-parse", "stacked"]), stacked);

        git(&d, &["branch", "-f", "stacked", "HEAD~"]);
        git(&d, &["config", "rebase.updateRefs", "true"]);
        let mut plan = repo.rebase_plan(Some("HEAD~2")).unwrap();
        plan.steps[0].action = Action::Reword("again".into());
        done(repo.rebase(&plan));
        assert_eq!(
            git(&d, &["rev-parse", "stacked"]),
            git(&d, &["rev-parse", "main~"])
        );

        // One that got a commit since the list was read, or was checked out elsewhere, is not set
        // to what the list has.
        let refused = Err(
            "could not rebase: stacked has moved, or was checked out elsewhere, since: start \
             again"
                .into(),
        );
        let mut plan = repo.rebase_plan(Some("HEAD~2")).unwrap();
        plan.steps[0].action = Action::Reword("once more".into());
        let (was, main) = (
            git(&d, &["rev-parse", "stacked"]),
            git(&d, &["rev-parse", "main"]),
        );
        let more = git(
            &d,
            &[
                "commit-tree",
                "stacked^{tree}",
                "-p",
                "stacked",
                "-m",
                "more",
            ],
        );
        git(&d, &["branch", "-f", "stacked", &more]);
        assert_eq!(repo.rebase(&plan), refused);
        git(&d, &["branch", "-f", "stacked", &was]);
        git(&d, &["worktree", "add", "-q", "../elsewhere", "stacked"]);
        assert_eq!(repo.rebase(&plan), refused);
        assert_eq!(git(&d, &["rev-parse", "main"]), main);
        // Left where it is, it is no matter.
        plan.moves_branches = false;
        done(repo.rebase(&plan));
        assert_eq!(git(&d, &["rev-parse", "stacked"]), was);
    }
}
