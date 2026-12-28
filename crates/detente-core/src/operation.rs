//! Finishing a merge, rebase, cherry-pick, or revert that stopped for conflicts (GITOPS-6).

use std::fmt;
use std::path::{Path, PathBuf};

use crate::branches::Back;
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

    /// What doing it with `rev` is called: `merge fix`, `rebase onto main`.
    fn describe(self, rev: &str) -> String {
        match self {
            Operation::Rebase => format!("rebase onto {rev}"),
            op => format!("{op} {rev}"),
        }
    }

    /// What is said once it is done with `rev`.
    fn done(self, rev: &str) -> String {
        match self {
            Operation::Merge => format!("merged {rev}"),
            Operation::Rebase => format!("rebased onto {rev}"),
            Operation::CherryPick => format!("cherry-picked {rev}"),
            Operation::Revert => format!("reverted {rev}"),
            Operation::Am => format!("applied {rev}"),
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

/// What starting an operation (GITOPS-5), or a pull (GITOPS-3), did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Started {
    /// It went through; said in a line.
    Done(String),
    /// It did, but not all of the changes set aside for it ([`Repo::with_changes_aside`]) are back:
    /// the rest is in the stash; said in a line.
    StashKept(String),
    /// It stopped for conflicts, to be resolved and continued. git resolved and staged them all
    /// when they are as before and `rerere.autoupdate` is set.
    Conflicts,
    /// There are conflicts to resolve, and changes that were not committed are in the stash; said
    /// in a line. It went through and those changes, set aside for it (`rebase.autoStash`,
    /// `merge.autoStash`, [`Repo::with_changes_aside`]), conflict with it, or it stopped itself.
    StashConflicts(String),
    /// It is not begun: changes that are not committed are in the way.
    WouldLose,
    /// A pull is not begun: `branch` has `ours` and its `upstream` has `theirs`, commits the other
    /// does not have, and nothing says how to join them ([`crate::remotes::Join`]).
    Apart {
        branch: String,
        upstream: String,
        ours: usize,
        theirs: usize,
    },
}

/// What is said of [`Started::StashConflicts`], after what was done.
pub const STASH_CONFLICTS: &str =
    "but your uncommitted changes conflict with it: they are kept in the stash too";

/// What `core.commentChar=auto` chooses from.
pub(crate) const COMMENT_MARKS: [&str; 10] = ["#", ";", "@", "!", "$", "%", "^", "&", "|", ":"];

/// What follows the mark on the line git cuts a message at (`commit.cleanup=scissors`).
const SCISSORS: &str = "------------------------ >8 ------------------------";

/// Writes `message` to the file at `path`, for git to read.
fn write_message(path: &Path, message: &str) -> Result<(), Error> {
    std::fs::write(path, format!("{}\n", message.trim_end())).map_err(|e| Error {
        command: "write the commit message".into(),
        message: e.to_string(),
    })
}

impl Repo {
    /// Starts `op` with `rev`: merges it, rebases the branch checked out onto it, or makes what
    /// it changed, or the opposite, a commit. One that fails without conflicts leaves things as
    /// they were.
    pub fn start_operation(&self, op: Operation, rev: &str) -> Result<Started, String> {
        self.begin(op, rev, &[])
    }

    /// [`Self::start_operation`], with `set` before the command, settings (`-c`) for git.
    pub(crate) fn begin(&self, op: Operation, rev: &str, set: &[&str]) -> Result<Started, String> {
        // A full hash is said by its start.
        let full = rev.len() >= 40 && rev.bytes().all(|b| b.is_ascii_hexdigit());
        let shown = if full { &rev[..8] } else { rev };
        let failed = |why: String| format!("could not {}: {why}", op.describe(shown));
        if let Some(other) = self.operation() {
            return Err(failed(format!("a {other} is in progress")));
        }
        let rev = self.revision(op.command(), rev);
        let rev = rev.map_err(|e| failed(e.message))?;
        let merge = self.has_commit(&format!("{rev}^2"));
        let mut args = set.to_vec();
        args.push(op.command());
        match op {
            Operation::Merge | Operation::Revert => args.push("--no-edit"),
            Operation::Rebase => args.push("--quiet"),
            _ => {}
        }
        if merge && matches!(op, Operation::CherryPick | Operation::Revert) {
            // What it changed in the branch it was merged into.
            args.extend(["--mainline", "1"]);
        }
        args.push(rev);
        let before = self.head_id();
        let staged = self.has_staged();
        let Err(error) = self.git(&args) else {
            // As with `--squash` or `--no-commit` in `branch.NAME.mergeOptions`.
            let ready = self.operation() == Some(op) || (!staged && self.has_staged());
            if self.head_id() == before && ready {
                let done = format!("{}, not committed yet: commit it", op.done(shown));
                return Ok(self.went_through(done));
            }
            let moves = matches!(op, Operation::Merge | Operation::Rebase);
            let was = before.as_deref().filter(|_| moves);
            return Ok(self.went_through(match (self.head_id() == before, was) {
                (true, _) => format!("nothing to do: {shown} is in the branch already"),
                (false, Some(was)) => format!("{}, was at {}", op.done(shown), &was[..8]),
                (false, None) => op.done(shown),
            }));
        };
        let empty = self.operation() == Some(op) && self.picks_nothing(op);
        self.stopped(error).map_err(|why| {
            failed(match empty {
                true => "that changes nothing here".into(),
                false => why,
            })
        })
    }

    /// What an operation git did came to, `said` in a line. The only files git then leaves
    /// unmerged are those of the changes it had stashed, which it says on its standard error alone.
    pub(crate) fn went_through(&self, said: String) -> Started {
        match self.has_unmerged() {
            true => Started::StashConflicts(format!("{said}, {STASH_CONFLICTS}")),
            false => Started::Done(said),
        }
    }

    fn has_staged(&self) -> bool {
        self.git(&["diff", "--cached", "--quiet"]).is_err()
    }

    pub(crate) fn has_unmerged(&self) -> bool {
        self.unmerged().is_ok_and(|files| !files.is_empty())
    }

    /// What starting an operation came to when git failed with `error`: conflicts to resolve,
    /// changes in the way, or else why, once what it left in progress is aborted.
    pub(crate) fn stopped(&self, error: Error) -> Result<Started, String> {
        if let Some(op) = self.operation() {
            if self.conflicted(op, &error) {
                return Ok(Started::Conflicts);
            }
            self.abort_operation(op).map_err(|e| e.message)?;
        }
        match error.of_changes_in_the_way() {
            true => Ok(Started::WouldLose),
            false => Err(error.message.trim().to_owned()),
        }
    }

    /// Does `work`, named `what`, with the changes that are not committed in a stash, and puts
    /// them back. They stay there when it stops for conflicts, or when they can not be put back.
    pub fn with_changes_aside(
        &self,
        what: &str,
        work: impl FnOnce(&Repo) -> Result<Started, String>,
    ) -> Result<Started, String> {
        // A stash would end it, or keep it from going on.
        if let Some(op) = self.operation() {
            return Err(format!("could not {what}: a {op} is in progress"));
        }
        let stash = self.set_aside(&format!("before the {what}"))?;
        let kept = "your changes are in the stash (Git > Stashes...)";
        let done = work(self);
        if self.operation().is_some() {
            return match done {
                Ok(_) => Ok(Started::StashConflicts(format!(
                    "the {what} stopped for conflicts: {kept}"
                ))),
                Err(why) => Err(format!("{why}. {kept}")),
            };
        }
        let back = self.put_back(&stash);
        if let Ok(Back::Done(but)) = &back {
            return match done {
                Ok(Started::Done(said)) => {
                    let said = format!("{said}, and put your changes back{but}");
                    Ok(match but.is_empty() {
                        true => Started::Done(said),
                        false => Started::StashKept(said),
                    })
                }
                Err(why) if !but.is_empty() => Err(format!("{why}. Your changes are back{but}")),
                done => done,
            };
        }
        let said = match done {
            Ok(Started::Done(said)) | Err(said) => said,
            Ok(_) => format!("the {what} was not begun"),
        };
        match back {
            Ok(Back::Done(but) | Back::Conflicts(but)) => Ok(Started::StashConflicts(format!(
                "{said}, {STASH_CONFLICTS}{but}"
            ))),
            Err(why) => Err(format!("{said}, but {kept}: {why}")),
        }
    }

    /// Whether `op`, in progress, failed with `error` for conflicts, which git may have resolved.
    pub(crate) fn conflicted(&self, op: Operation, error: &Error) -> bool {
        self.has_unmerged() || error.resolved_as_before() && !self.picks_nothing(op)
    }

    /// Whether the commit `op` stopped on changes nothing, as staged now, which a cherry-pick or
    /// revert does not go on with: it is skipped. Not one that could not be committed, as when
    /// signing it failed.
    pub fn picks_nothing(&self, op: Operation) -> bool {
        matches!(op, Operation::CherryPick | Operation::Revert)
            && !self.between_commits(op)
            && self.git(&["diff", "--cached", "--quiet"]).is_ok()
    }

    /// Whether `op`, a cherry-pick or revert of several commits, is at none of them: the one it
    /// stopped on was committed by hand, and the rest are still to be made.
    pub(crate) fn between_commits(&self, op: Operation) -> bool {
        let head = match op {
            Operation::CherryPick => "CHERRY_PICK_HEAD",
            Operation::Revert => "REVERT_HEAD",
            _ => return false,
        };
        self.git(&["rev-parse", "-q", "--verify", head]).is_err()
    }

    /// The unmerged files whose conflicts git has not resolved as they were resolved before
    /// (`rerere.enabled`); `None` when it does not do that.
    pub(crate) fn not_resolved_before(&self) -> Option<Vec<PathBuf>> {
        let set = self.text(&["config", "--type=bool", "--get", "rerere.enabled"]);
        let does = match set.as_deref() {
            Some(set) => set == "true",
            None => self.git_path("rr-cache").ok()?.is_dir(),
        };
        let left = does
            .then(|| self.git(&["rerere", "remaining"]).ok())
            .flatten()?;
        let left = String::from_utf8_lossy(&left).into_owned();
        Some(left.lines().map(PathBuf::from).collect())
    }

    /// The cherry-pick or revert that has commits left to make, by git's list of them.
    fn sequence(&self) -> Option<Operation> {
        let left = std::fs::read_to_string(self.git_path("sequencer/todo").ok()?).ok()?;
        match left.split_whitespace().next()? {
            "pick" => Some(Operation::CherryPick),
            "revert" => Some(Operation::Revert),
            _ => None,
        }
    }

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
        .or_else(|| self.sequence())
    }

    /// Names for the two sides of the conflicts: the branch checked out, or the commit when
    /// detached; and the branch or commit being merged, picked, or reverted, or the stash
    /// applied, or `None` when nothing is. In a rebase ours is what the commits are replayed
    /// onto (`onto main`) and theirs is the commit being replayed (`your commit 2 of 3: subject`),
    /// as ours is the commits replayed already.
    pub fn side_names(&self) -> (Option<String>, Option<String>) {
        let rebase = (self.operation() == Some(Operation::Rebase)).then(|| self.rebase_sides());
        let (onto, step) = rebase.unwrap_or_default();
        let ours = onto.or_else(|| {
            let branch = self.checked_out().ok();
            branch.or_else(|| self.name_commit("HEAD"))
        });
        let theirs = step
            .or_else(|| self.stash_name())
            .or_else(|| self.their_head().and_then(|head| self.name_commit(head)));
        (ours, theirs)
    }

    /// What a rebase replays onto, and the commit it stopped on, as [`Self::side_names`] says them.
    fn rebase_sides(&self) -> (Option<String>, Option<String>) {
        let (dir, at, last) = match self.git_path("rebase-merge") {
            Ok(dir) if dir.is_dir() => ("rebase-merge", "msgnum", "end"),
            _ => ("rebase-apply", "next", "last"),
        };
        let read = |name: &str| {
            let text = std::fs::read_to_string(self.git_path(&format!("{dir}/{name}")).ok()?);
            Some(text.ok()?.trim().to_owned()).filter(|text| !text.is_empty())
        };
        let onto = read("onto").and_then(|onto| self.name_commit(&onto));
        let step = (|| {
            let subject = self.text(&[
                "log",
                "-1",
                "--no-show-signature",
                "--format=%s",
                "REBASE_HEAD",
                "--",
            ])?;
            Some(format!(
                "your commit {} of {}: {subject}",
                read(at)?,
                read(last)?
            ))
        })();
        (onto.map(|onto| format!("onto {onto}")), step)
    }

    /// `your stash: MESSAGE` while the conflicts are those of a stash applied.
    fn stash_name(&self) -> Option<String> {
        let applied = self.stash_applied()?;
        let stashes = self.stashes().ok()?;
        let stash = stashes.iter().find(|stash| stash.oid == applied.oid)?;
        // `On main: message`, or `WIP on main: 1a2b3c4 subject` with none.
        let message = match stash.message.split_once(": ") {
            Some((made, message)) if made.starts_with("On ") || made.starts_with("WIP on ") => {
                message
            }
            _ => &stash.message,
        };
        Some(format!("your stash: {message}"))
    }

    /// The commits of the sides [`Self::side_names`] names, which stay the same when a branch
    /// at one is made, moved, or renamed.
    pub fn side_commits(&self) -> (Option<String>, Option<String>) {
        let theirs = self
            .their_head()
            .and_then(|head| self.text(&["rev-parse", head]));
        (self.head_id(), theirs)
    }

    /// A local branch at `rev`, or a remote one (`origin/main`, which a pull merges), or else its
    /// short id and subject.
    fn name_commit(&self, rev: &str) -> Option<String> {
        let branches = [
            "for-each-ref",
            "--points-at",
            rev,
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
        ];
        let refs = self.text(&branches).unwrap_or_default();
        let named = |prefix: &str| {
            let mut names = refs.lines().filter(|name| !name.ends_with("/HEAD"));
            names.find_map(|name| name.strip_prefix(prefix).map(str::to_owned))
        };
        named("refs/heads/")
            .or_else(|| named("refs/remotes/"))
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

    /// Commits the resolution and goes on, with the message git prepared
    /// ([`Self::operation_message`]). Stops again, with an error, when a later commit of a rebase
    /// or sequence conflicts.
    pub fn continue_operation(&self, op: Operation) -> Result<(), Error> {
        match self.operation_message(op)? {
            Some(message) => self.continue_with(op, &message),
            None => self.go_on(op, None),
        }
    }

    /// [`Self::continue_operation`] with `message` in place of git's, every line of it: git
    /// would drop those that start with `#` as comments.
    pub fn continue_with(&self, op: Operation, message: &str) -> Result<(), Error> {
        if op == Operation::Rebase {
            self.amend_edited(message)?;
        }
        self.set_message(op, message)?;
        if let Some(planned) = self.planned_message() {
            write_message(&planned, message)?;
        }
        let used = |mark: &str| message.lines().any(|line| line.starts_with(mark));
        let mark = match used(&self.comment_mark()) {
            true => (COMMENT_MARKS.into_iter().find(|mark| !used(mark))).map(str::to_owned),
            false => self.planned_mark(),
        };
        let mark = mark.as_deref();
        let done = self.go_on(op, mark);
        // The next commit that conflicts has notes with that mark, which git run elsewhere would
        // not take for any.
        if let Some(mark) = mark
            && done.is_err()
            && let Ok(Some(next)) = self.without_notes(op, mark)
        {
            self.set_message(op, &next)?;
        }
        done
    }

    /// Gives the commit an interactive rebase stopped after, to `edit` it, the message `message`,
    /// and what is staged. Git reads no message there.
    fn amend_edited(&self, message: &str) -> Result<(), Error> {
        let at = std::fs::read_to_string(self.git_path("rebase-merge/amend")?).ok();
        let stopped = at.is_some_and(|at| self.head_id().as_deref() == Some(at.trim()));
        let has = || self.text(&["log", "-1", "--format=%B"]);
        if !stopped || has().as_deref() == Some(message.trim()) {
            return Ok(());
        }
        let mut args = vec!["commit", "--amend", "--quiet", "--allow-empty"];
        args.extend(["--file=-", "--cleanup=whitespace"]);
        self.git_long_with(&args, message.as_bytes()).map(drop)
    }

    /// Runs `git OP --continue`, with `mark` starting comments in place of the configured one.
    fn go_on(&self, op: Operation, mark: Option<&str>) -> Result<(), Error> {
        let mark = mark.map(|mark| format!("core.commentChar={mark}"));
        // No editor shows the status git adds to a message for one, and `commit.cleanup` may keep
        // it.
        let mut args = vec!["-c", "commit.status=false"];
        if let Some(mark) = &mark {
            args.extend(["-c", mark]);
        }
        args.extend([op.command(), "--continue"]);
        self.git(&args).map(drop).map_err(|e| Error {
            command: format!("{op} --continue"),
            ..e
        })
    }

    /// What starts the lines of a message that git takes for comments.
    pub(crate) fn comment_mark(&self) -> String {
        if let Some(mark) = self.planned_mark() {
            return mark;
        }
        let keys = r"^core\.comment(char|string)$";
        let set = self.text(&["config", "--get-regexp", keys]);
        let last = set.as_deref().and_then(|set| set.lines().last());
        // With `auto` git chooses one for each message it edits, not for those it prepares.
        let mark = (last.and_then(|line| line.split_once(' ')))
            .map(|(_, mark)| mark)
            .filter(|mark| *mark != "auto");
        mark.unwrap_or("#").to_owned()
    }

    /// The message for the commit that continuing `op` makes: the one an interactive rebase gives
    /// it, else the one git prepared, without the notes it added. `None` when there is none, and
    /// for `git am`, whose messages are the patches'.
    pub fn operation_message(&self, op: Operation) -> Result<Option<String>, Error> {
        if op == Operation::Am {
            return Ok(None);
        }
        match (self.planned_message()).and_then(|path| std::fs::read_to_string(path).ok()) {
            Some(message) => Ok(Some(message.trim().to_owned())),
            None => self.without_notes(op, &self.comment_mark()),
        }
    }

    /// The message in the file continuing `op` reads, without git's notes, which start with
    /// `mark`.
    pub(crate) fn without_notes(&self, op: Operation, mark: &str) -> Result<Option<String>, Error> {
        let Ok(text) = std::fs::read_to_string(self.message_path(op)?) else {
            return Ok(None);
        };
        let lines: Vec<&str> = text.lines().collect();
        // The files that conflict come last, with `commit.cleanup=scissors` below a line to cut at.
        let (cut, conflicts) = (format!("{mark} {SCISSORS}"), format!("{mark} Conflicts:"));
        let end = (lines.iter().position(|line| *line == cut))
            .or_else(|| lines.iter().rposition(|line| *line == conflicts))
            .unwrap_or(lines.len());
        // Notes are also among the lines git writes for a merge (a tag's signature) and for commits
        // joined (what each message is). A commit's own lines are left as they are, and so are those
        // typed before a hook refused them.
        let first = lines.first().copied().unwrap_or_default();
        let among = match op {
            Operation::Merge => first.starts_with("Merge "),
            Operation::Rebase if first.starts_with(&format!("{mark} ")) => {
                self.git_path("rebase-merge/message-squash")?.exists()
            }
            _ => false,
        };
        let kept = (lines[..end].iter().copied()).filter(|line| !(among && line.starts_with(mark)));
        let message = kept.collect::<Vec<_>>().join("\n").trim().to_owned();
        Ok((!message.is_empty()).then_some(message))
    }

    /// The message git prepared for the commit that ends the merge, cherry-pick, or revert in
    /// progress, as `git commit` starts from it. A rebase makes its commits itself.
    pub fn prepared_message(&self) -> Option<String> {
        // Asked for often: without the file there is nothing in progress to look for.
        self.git_path("MERGE_MSG").ok().filter(|at| at.exists())?;
        let ends = [Operation::Merge, Operation::CherryPick, Operation::Revert];
        let op = self.operation().filter(|op| ends.contains(op))?;
        self.operation_message(op).ok().flatten()
    }

    /// What `commit.template` starts a message with, without its comments.
    pub fn message_template(&self) -> Option<String> {
        let path = self.text(&["config", "--path", "--get", "commit.template"])?;
        let text = std::fs::read_to_string(self.root().join(path)).ok()?;
        let mark = self.comment_mark();
        let kept: Vec<&str> = text
            .lines()
            .filter(|line| !line.starts_with(&mark))
            .collect();
        let kept = kept.join("\n").trim().to_owned();
        (!kept.is_empty()).then_some(kept)
    }

    /// Makes `message` what continuing `op` reads.
    pub(crate) fn set_message(&self, op: Operation, message: &str) -> Result<(), Error> {
        write_message(&self.message_path(op)?, message)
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

    pub(crate) fn git_path(&self, name: &str) -> Result<PathBuf, Error> {
        let out = self.git(&["rev-parse", "--git-path", name])?;
        Ok(self.root().join(String::from_utf8_lossy(&out).trim_end()))
    }

    /// The commit the branch was at when `op`, in progress, began, to go back to with
    /// `git reset --hard` once it is done. `None` for one that only adds commits.
    pub fn began_at(&self, op: Operation) -> Option<String> {
        let oid = match op {
            Operation::Merge => {
                let head = self.git(&["rev-parse", "--verify", "HEAD"]).ok()?;
                String::from_utf8_lossy(&head).into_owned()
            }
            Operation::Rebase => ["rebase-merge", "rebase-apply"].iter().find_map(|folder| {
                let noted = self.git_path(&format!("{folder}/orig-head")).ok()?;
                std::fs::read_to_string(noted).ok()
            })?,
            _ => return None,
        };
        Some(oid.trim().to_owned()).filter(|oid| oid.len() >= 8)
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
        let mark = self.planned_mark().unwrap_or_else(|| self.comment_mark());
        let mark = format!("core.commentChar={mark}");
        self.git(&["-c", &mark, op.command(), "--skip"]).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::branches::Applied;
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
    fn a_merge_set_not_to_commit_is_said_to_wait() {
        let (dir, repo) = diverged();
        let d = dir.path();
        git(d, &["switch", "-qc", "side", "main~"]);
        std::fs::write(d.join("other"), "x").unwrap();
        git(d, &["add", "other"]);
        git(d, &["commit", "-qm", "other"]);
        git(d, &["switch", "-q", "main"]);
        for option in ["--squash", "--no-commit"] {
            git(d, &["config", "branch.main.mergeOptions", option]);
            let done = repo.start_operation(Operation::Merge, "side");
            let said = matches!(&done, Ok(Started::Done(said)) if said.contains("not committed"));
            assert!(said, "{option}: {done:?}");
            git(d, &["reset", "-q", "--hard"]);
        }
    }

    #[test]
    fn changes_in_the_way_are_set_aside_and_put_back() {
        let ops = [
            (Operation::Merge, "topic"),
            (Operation::Rebase, "topic"),
            (Operation::CherryPick, "topic"),
            (Operation::Revert, "main"),
        ];
        for (op, rev) in ops {
            let (dir, repo) = diverged();
            let d = dir.path();
            // On `clean`, which has none of what `topic` changed: `g` of it is changed here too.
            git(d, &["switch", "-qc", "clean", "topic~2"]);
            if op == Operation::Revert {
                git(d, &["merge", "-q", "main"]);
            }
            let changed = match op {
                Operation::CherryPick => "g",
                _ => "f",
            };
            std::fs::write(d.join(changed), "mine\n").unwrap();
            std::fs::write(d.join("new"), "n\n").unwrap();
            let start = |repo: &Repo| repo.start_operation(op, rev);
            assert_eq!(start(&repo), Ok(Started::WouldLose), "{op}");
            assert_eq!(repo.operation(), None);

            let said = match repo.with_changes_aside(op.command(), start).unwrap() {
                Started::StashConflicts(said) => said,
                other => panic!("{op}: {other:?}"),
            };
            assert!(said.ends_with(STASH_CONFLICTS), "{said}");
            assert_eq!(repo.unmerged().unwrap(), [Path::new(changed)]);
            let stashes = repo.stashes().unwrap();
            assert_eq!(stashes[0].message, format!("On clean: before the {op}"));
            let now = std::fs::read_to_string(d.join(changed)).unwrap();
            assert!(now.contains("<<<<<<<"), "{now}");
        }
    }

    #[test]
    fn what_was_staged_comes_back_staged() {
        let (dir, repo) = diverged();
        let d = dir.path();
        std::fs::write(d.join("f"), "main\nstaged\n").unwrap();
        git(d, &["add", "f"]);
        std::fs::write(d.join("f"), "main\nstaged\nmore\n").unwrap();
        let picks =
            |rev: &'static str| move |repo: &Repo| repo.start_operation(Operation::CherryPick, rev);
        assert_eq!(picks("topic")(&repo), Ok(Started::WouldLose));
        let status = |repo: &Repo| {
            let out = repo.git(&["status", "--porcelain"]).unwrap();
            String::from_utf8(out).unwrap()
        };
        let done = repo.with_changes_aside("cherry-pick", picks("topic"));
        let said = "cherry-picked topic, and put your changes back";
        assert_eq!(done, Ok(Started::Done(said.into())));
        assert_eq!(status(&repo), "MM f\n");
        assert_eq!(repo.stashes().unwrap(), []);

        // One that stops keeps them in the stash, and one that fails leaves all as it was.
        let failed = repo.with_changes_aside("cherry-pick", picks("no-such"));
        assert!(failed.unwrap_err().starts_with("could not cherry-pick"));
        assert_eq!(status(&repo), "MM f\n");
        std::fs::write(d.join("new"), "mine\n").unwrap();
        let taken = repo.with_changes_aside("cherry-pick", |repo| {
            std::fs::write(repo.root().join("new"), "of a hook\n").unwrap();
            Err("it failed".into())
        });
        let said = "it failed. Your changes are back, but for new: something else is in its place, \
                    and yours is in the stash (Git > Stashes...)";
        assert_eq!(taken, Err(said.into()));
        assert_eq!(status(&repo), "MM f\n?? new\n");
        std::fs::remove_file(d.join("new")).unwrap();
        let kept = repo.stashes().unwrap().remove(0).oid;
        repo.drop_stash(&kept).unwrap();
        let stopped = repo.with_changes_aside("cherry-pick", picks("topic~1"));
        let said = "the cherry-pick stopped for conflicts: your changes are in the stash \
                    (Git > Stashes...)";
        assert_eq!(stopped, Ok(Started::StashConflicts(said.into())));
        assert_eq!(repo.stashes().unwrap().len(), 1);

        // None are set aside while it goes on: the stash would end it.
        std::fs::write(d.join("f"), "both\n").unwrap();
        git(d, &["add", "f"]);
        let refused = repo.with_changes_aside("merge", |_| panic!("it was begun"));
        let said = "could not merge: a cherry-pick is in progress";
        assert_eq!(refused, Err(said.into()));
        assert_eq!(repo.operation(), Some(Operation::CherryPick));
        assert_eq!(repo.stashes().unwrap().len(), 1);
    }

    #[test]
    fn nothing_in_progress() {
        let (_dir, repo) = diverged();
        assert_eq!(repo.operation(), None);
    }

    #[test]
    fn operations_start_and_say_what_they_did() {
        let (dir, repo) = diverged();
        let d = dir.path();
        let done = |said: &str| Ok(Started::Done(said.into()));
        let at = |rev: &str| {
            let at = repo.git(&["rev-parse", "--short=8", rev]).unwrap();
            String::from_utf8(at).unwrap().trim().to_owned()
        };
        assert_eq!(
            repo.start_operation(Operation::CherryPick, "topic"),
            done("cherry-picked topic")
        );
        assert_eq!(head(d), "topic g");
        assert_eq!(
            repo.start_operation(Operation::Revert, "HEAD"),
            done("reverted HEAD")
        );
        assert_eq!(std::fs::read_to_string(d.join("g")).unwrap(), "g\n");
        git(d, &["switch", "-qc", "clean", "HEAD~2"]);
        assert_eq!(
            repo.start_operation(Operation::Rebase, "main"),
            done(&format!("rebased onto main, was at {}", at("clean@{1}")))
        );
        assert_eq!(
            repo.start_operation(Operation::Merge, "main"),
            done("nothing to do: main is in the branch already")
        );
        // What a merge brought is picked from its first parent's side.
        git(d, &["switch", "-qc", "other", "topic"]);
        git(d, &["commit", "-q", "--allow-empty", "-m", "empty"]);
        git(d, &["switch", "-qC", "merged", "topic~2"]);
        assert_eq!(
            repo.start_operation(Operation::Merge, "topic"),
            done(&format!("merged topic, was at {}", at("topic~2")))
        );
        git(d, &["merge", "-q", "--no-ff", "--no-edit", "other"]);
        git(d, &["switch", "-qC", "clean", "topic"]);
        let nothing = repo.start_operation(Operation::CherryPick, "merged");
        assert_eq!(
            nothing,
            Err("could not cherry-pick merged: that changes nothing here".into())
        );
        assert_eq!(repo.operation(), None);
        let refused = repo.start_operation(Operation::Merge, "no-such");
        assert!(
            refused
                .unwrap_err()
                .starts_with("could not merge no-such: ")
        );
        assert!(repo.start_operation(Operation::Merge, "--abort").is_err());
    }

    #[test]
    fn an_operation_that_conflicts_stops_for_them() {
        for op in [Operation::Merge, Operation::Rebase] {
            let (_dir, repo) = diverged();
            assert_eq!(repo.start_operation(op, "topic"), Ok(Started::Conflicts));
            assert_eq!(repo.operation(), Some(op));
            let refused = repo.start_operation(Operation::Merge, "topic");
            let why = format!("could not merge topic: a {op} is in progress");
            assert_eq!(refused, Err(why));
        }
    }

    /// [`diverged`], where git resolves the conflict in `f` as `text` and stages it.
    fn resolved_before(text: &str) -> (tempfile::TempDir, Repo) {
        let (dir, repo) = diverged();
        let d = dir.path();
        git(d, &["config", "rerere.enabled", "true"]);
        git(d, &["config", "rerere.autoupdate", "true"]);
        assert!(!try_git(d, &["merge", "-q", "topic"]), "conflicts");
        std::fs::write(d.join("f"), text).unwrap();
        git(d, &["commit", "-qam", "merged"]);
        git(d, &["reset", "-q", "--hard", "HEAD~"]);
        (dir, repo)
    }

    #[test]
    fn conflicts_resolved_as_before_are_left_to_continue() {
        for (op, rev) in [
            (Operation::Merge, "topic"),
            (Operation::Rebase, "topic"),
            (Operation::CherryPick, "topic~1"),
        ] {
            let (dir, repo) = resolved_before("both\n");
            assert_eq!(repo.start_operation(op, rev), Ok(Started::Conflicts));
            assert_eq!(repo.operation(), Some(op));
            assert!(repo.unmerged().unwrap().is_empty());
            repo.continue_operation(op).unwrap();
            assert_eq!(repo.operation(), None);
            let text = std::fs::read_to_string(dir.path().join("f")).unwrap();
            assert_eq!(text, "both\n", "{op}");
        }

        let (_dir, repo) = resolved_before("main\n");
        let nothing = repo.start_operation(Operation::CherryPick, "topic~1");
        assert!(nothing.unwrap_err().ends_with("that changes nothing here"));
        assert_eq!(repo.operation(), None);
    }

    #[test]
    fn stashed_changes_that_conflict_are_said() {
        for (op, key, done) in [
            (Operation::Rebase, "rebase.autoStash", "rebased onto main"),
            (Operation::Merge, "merge.autoStash", "merged main"),
        ] {
            let (dir, repo) = diverged();
            let d = dir.path();
            git(d, &["config", key, "true"]);
            git(d, &["checkout", "-qb", "side", "topic~2"]);
            std::fs::write(d.join("g"), "side\n").unwrap();
            git(d, &["commit", "-qam", "side g"]);
            std::fs::write(d.join("f"), "mine\n").unwrap();
            let was = &repo.head_id().unwrap()[..8];
            let said = format!("{done}, was at {was}, {STASH_CONFLICTS}");
            let started = repo.start_operation(op, "main");
            assert_eq!(started, Ok(Started::StashConflicts(said)), "{op}");
            assert_eq!(repo.operation(), None);
            assert_eq!(repo.unmerged().unwrap(), [Path::new("f")]);
            assert_eq!(repo.stashes().unwrap().len(), 1, "kept");
        }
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

    /// Each operation continuing commits the message given in place of git's.
    #[test]
    fn continuing_takes_the_message_given() {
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
            // A rebase commits by itself.
            let offered = (op != Operation::Rebase).then(|| prepared.clone());
            assert_eq!(repo.prepared_message(), offered, "{op}");
            assert!(!prepared.contains("Conflicts:"), "{prepared}");
            std::fs::write(d.join("f"), "both\n").unwrap();
            repo.add(Path::new("f")).unwrap();
            repo.continue_with(op, "mine\n\nwhy\n").unwrap();
            assert_eq!(repo.operation(), None, "{op}");
            assert_eq!(repo.prepared_message(), None, "{op}");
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

    /// [`diverged`], where the messages of topic's commits, and of one more that conflicts too,
    /// have lines that start with `#`.
    fn numbered() -> (tempfile::TempDir, Repo) {
        let (dir, repo) = diverged();
        let d = dir.path();
        let commit = |args: &[&str], message: &str| {
            let message = ["commit", "-q", "--cleanup=verbatim", "-m", message];
            git(d, &[&message[..], args].concat());
        };
        git(d, &["checkout", "-qB", "topic", "topic~2"]);
        std::fs::write(d.join("f"), "topic\n").unwrap();
        commit(&["-a"], "#1 topic f\n\n# why\n");
        std::fs::write(d.join("g"), "topic g\n").unwrap();
        commit(&["-a"], "topic g\n\n#2 too\n");
        std::fs::write(d.join("f"), "again\n").unwrap();
        commit(&["-a"], "again\n\n#3 too\n");
        git(d, &["checkout", "-q", "main"]);
        (dir, repo)
    }

    /// The messages of the commits after `rev`, oldest first.
    fn messages(repo: &Repo, rev: &str) -> Vec<String> {
        let range = format!("{rev}..HEAD");
        let log = repo.text(&["log", "--reverse", "--format=%B%x1e", &range]);
        let log = log.unwrap_or_default();
        (log.split('\u{1e}').map(|m| m.trim().to_owned()))
            .filter(|m| !m.is_empty())
            .collect()
    }

    fn resolve(repo: &Repo, text: &str) {
        std::fs::write(repo.root().join("f"), text).unwrap();
        repo.add(Path::new("f")).unwrap();
    }

    #[test]
    fn a_message_keeps_its_lines_that_look_like_comments() {
        let typed = "#9 typed\n\n; both\n# marks";
        for (cleanup, mark) in [
            ("default", "#"),
            ("scissors", "#"),
            ("whitespace", "#"),
            ("strip", ";"),
        ] {
            for op in [Operation::Merge, Operation::CherryPick, Operation::Rebase] {
                let (dir, repo) = numbered();
                let d = dir.path();
                git(d, &["config", "commit.cleanup", cleanup]);
                git(d, &["config", "core.commentChar", mark]);
                match op {
                    Operation::Merge => assert!(!try_git(d, &["merge", "-q", "topic"])),
                    Operation::CherryPick => {
                        assert!(!try_git(d, &["cherry-pick", "main~..topic~"]));
                    }
                    _ => {
                        git(d, &["checkout", "-q", "topic"]);
                        assert!(!try_git(d, &["rebase", "-q", "main"]));
                    }
                }
                let case = format!("{op}, {cleanup}, {mark}");
                let own = match op {
                    Operation::Merge => "Merge branch 'topic'",
                    _ => "#1 topic f\n\n# why",
                };
                let prepared = repo.operation_message(op).unwrap();
                assert_eq!(prepared.as_deref(), Some(own), "{case}");

                resolve(&repo, "both\n");
                let went = repo.continue_with(op, typed);
                match op {
                    Operation::Merge => assert_eq!(messages(&repo, "main^2"), ["main f", typed]),
                    Operation::CherryPick => {
                        let picked = messages(&repo, "main~2");
                        assert_eq!(picked, [typed, "topic g\n\n#2 too"], "{case}");
                    }
                    _ => {
                        assert!(went.is_err(), "{case}: the last one conflicts too");
                        let file = d.join(".git/rebase-merge/message");
                        let next = std::fs::read_to_string(file).unwrap();
                        assert_eq!(next, "again\n\n#3 too\n", "{case}: no notes are left");
                        let rebased = messages(&repo, "main");
                        assert_eq!(rebased, [typed, "topic g\n\n#2 too"], "{case}");
                        // As it is without one typed.
                        resolve(&repo, "again\n");
                        repo.continue_operation(op).unwrap();
                        assert_eq!(messages(&repo, "main")[2], "again\n\n#3 too", "{case}");
                    }
                }
                assert_eq!(repo.operation(), None, "{case}");
            }
        }
    }

    #[test]
    fn a_message_a_hook_refused_is_offered_again() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, repo) = diverged();
        let d = dir.path();
        assert!(!try_git(d, &["merge", "-q", "topic"]));
        resolve(&repo, "both\n");
        let hook = d.join(".git/hooks/commit-msg");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, "#!/bin/sh\necho no >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        let refused = repo.continue_with(Operation::Merge, "#9 typed");
        assert_eq!(refused.unwrap_err().to_string(), "git merge --continue: no");
        let offered = repo.operation_message(Operation::Merge).unwrap();
        assert_eq!(offered.as_deref(), Some("#9 typed"));
    }

    #[test]
    fn a_squash_that_conflicts_offers_the_messages_joined() {
        let (dir, repo) = numbered();
        let d = dir.path();
        git(d, &["checkout", "-q", "topic"]);
        let mut plan = repo.rebase_plan(Some("topic~")).unwrap();
        plan.base = Some("main".into());
        plan.steps[1].action = crate::rebase::Action::Squash;
        assert_eq!(repo.rebase(&plan), Ok(Started::Conflicts));
        let prepared = repo.operation_message(Operation::Rebase).unwrap().unwrap();
        assert!(!prepared.contains("combination"), "{prepared}");
        assert!(prepared.starts_with("topic g"), "{prepared}");
        assert!(prepared.contains("\n#2 too"), "{prepared}");
        assert!(prepared.ends_with("again\n\n#3 too"), "{prepared}");
        resolve(&repo, "both\n");
        (repo.continue_with(Operation::Rebase, "#9 joined\n\n#2 and #3")).unwrap();
        assert_eq!(messages(&repo, "main"), ["#9 joined\n\n#2 and #3"]);
    }

    #[test]
    fn a_pick_of_several_goes_on_after_a_commit_by_hand() {
        let (dir, repo) = diverged();
        let d = dir.path();
        let op = Operation::CherryPick;
        assert!(!try_git(d, &["cherry-pick", "main..topic"]));
        std::fs::write(d.join("f"), "both\n").unwrap();
        git(d, &["commit", "-qam", "by hand"]);
        assert_eq!(repo.operation(), Some(op));
        assert!(!repo.picks_nothing(op), "it is at none");
        let how = crate::staging::CommitAs {
            amend: false,
            signoff: false,
            skip_hooks: false,
        };
        assert_eq!(
            repo.commit_staged("more", how),
            Err("nothing is staged".into())
        );
        repo.continue_operation(op).unwrap();
        assert_eq!((repo.operation(), head(d)), (None, "topic g".into()));
    }

    #[test]
    fn a_message_typed_where_a_rebase_stops_to_edit_is_taken() {
        let (dir, repo) = diverged();
        let d = dir.path();
        git(d, &["checkout", "-q", "topic"]);
        let edit = "sequence.editor=sed -i -e 1s/pick/edit/";
        git(d, &["-c", edit, "rebase", "-q", "-i", "topic~2"]);
        assert_eq!(repo.operation(), Some(Operation::Rebase));
        repo.continue_with(Operation::Rebase, "#1 said better\n\nand why")
            .unwrap();
        assert_eq!(repo.operation(), None);
        let made = ["#1 said better\n\nand why", "topic g"];
        assert_eq!(messages(&repo, "topic~2"), made);
    }

    #[test]
    fn a_conflict_git_resolves_as_before_shows_resolved() {
        let (dir, repo) = resolved_before("both\n");
        let d = dir.path();
        git(d, &["config", "rerere.autoupdate", "false"]);
        assert!(!try_git(d, &["merge", "-q", "topic"]));
        let session = crate::resolution::Session::load(&repo).unwrap();
        assert_eq!((session.files.len(), session.open_count()), (1, 0));
        assert_eq!(session.files[0].result(), "both\n");
        assert!(!session.files[0].edited_by_hand(&repo).unwrap());
        git(d, &["config", "rerere.enabled", "false"]);
        let session = crate::resolution::Session::load(&repo).unwrap();
        assert_eq!(session.open_count(), 1);
    }

    #[test]
    fn a_message_only_of_the_template_is_refused() {
        let (dir, repo) = diverged();
        let d = dir.path();
        assert_eq!(repo.message_template(), None);
        std::fs::write(d.join("template"), "# say why\nwhat:\n\nwhy:\n").unwrap();
        git(d, &["config", "commit.template", "template"]);
        let template = repo.message_template().unwrap();
        assert_eq!(template, "what:\n\nwhy:");
        std::fs::write(d.join("f"), "more\n").unwrap();
        repo.add(Path::new("f")).unwrap();
        let how = || crate::staging::CommitAs {
            amend: false,
            signoff: false,
            skip_hooks: false,
        };
        let refused = repo.commit_staged(&template, how()).unwrap_err();
        assert!(refused.contains("only the template"), "{refused}");
        repo.commit_staged("what: more", how()).unwrap();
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

        // A pull merges what it fetched, which a remote branch names.
        git(d, &["update-ref", "refs/remotes/origin/topic", "topic"]);
        git(
            d,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/topic",
            ],
        );
        git(d, &["branch", "-qD", "topic"]);
        assert!(!try_git(d, &["merge", "-q", "origin/topic"]));
        let (ours, theirs) = repo.side_names();
        assert_eq!(ours.as_deref(), Some("main"));
        assert_eq!(theirs.as_deref(), Some("origin/topic"));
        repo.abort_operation(Operation::Merge).unwrap();
        git(d, &["branch", "-q", "topic", "origin/topic"]);
        git(d, &["symbolic-ref", "--delete", "refs/remotes/origin/HEAD"]);
    }

    #[test]
    fn a_rebase_names_what_it_goes_onto_and_the_commit_it_replays() {
        let (dir, repo) = diverged();
        let d = dir.path();
        std::fs::write(d.join("g"), "main g\n").unwrap();
        git(d, &["commit", "-qam", "main g"]);
        git(d, &["checkout", "-q", "topic"]);
        assert!(!try_git(d, &["rebase", "-q", "main"]));
        let commits = repo.side_commits();
        assert!(commits.0.is_some() && commits.1.is_some() && commits.0 != commits.1);
        let (ours, theirs) = repo.side_names();
        assert_eq!(ours.as_deref(), Some("onto main"));
        assert_eq!(theirs.as_deref(), Some("your commit 1 of 2: topic f"));

        // The second stop has the first commit replayed under it, and still goes onto `main`.
        std::fs::write(d.join("f"), "both\n").unwrap();
        repo.add(Path::new("f")).unwrap();
        assert!(repo.continue_operation(Operation::Rebase).is_err());
        assert_eq!(repo.operation(), Some(Operation::Rebase));
        let (ours, theirs) = repo.side_names();
        assert_eq!(ours.as_deref(), Some("onto main"));
        assert_eq!(theirs.as_deref(), Some("your commit 2 of 2: topic g"));
    }

    #[test]
    fn a_stash_that_conflicts_is_the_name_of_theirs() {
        let (dir, repo) = diverged();
        let d = dir.path();
        std::fs::write(d.join("f"), "stashed\n").unwrap();
        repo.stash("cents wording").unwrap();
        std::fs::write(d.join("f"), "committed\n").unwrap();
        git(d, &["commit", "-qam", "committed"]);
        let oid = repo.stashes().unwrap().remove(0).oid;
        assert_eq!(repo.apply_stash(&oid, true), Ok(Applied::Conflicts));
        let (ours, theirs) = repo.side_names();
        assert_eq!(ours.as_deref(), Some("main"));
        assert_eq!(theirs.as_deref(), Some("your stash: cents wording"));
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

    #[test]
    fn a_pick_resolved_to_what_is_there_picks_nothing() {
        let (dir, repo) = diverged();
        let d = dir.path();
        assert!(!try_git(d, &["cherry-pick", "topic~1"]));
        let op = Operation::CherryPick;
        std::fs::write(d.join("f"), "topic\n").unwrap();
        repo.add(Path::new("f")).unwrap();
        assert!(!repo.picks_nothing(op), "something is staged");
        std::fs::write(d.join("f"), "main\n").unwrap();
        repo.add(Path::new("f")).unwrap();
        assert!(repo.picks_nothing(op));
        assert!(
            !repo.picks_nothing(Operation::Merge),
            "a merge is committed as it is"
        );
    }

    #[test]
    fn a_pick_that_cannot_be_signed_says_so() {
        let (dir, repo) = diverged();
        let d = dir.path();
        git(d, &["config", "commit.gpgsign", "true"]);
        git(d, &["config", "gpg.program", "false"]);
        let refused = repo.start_operation(Operation::CherryPick, "topic");
        let refused = refused.unwrap_err();
        assert!(refused.contains("failed to sign"), "{refused}");
        assert_eq!(repo.operation(), None);
        assert_eq!(std::fs::read_to_string(d.join("g")).unwrap(), "g\n");
    }
}
