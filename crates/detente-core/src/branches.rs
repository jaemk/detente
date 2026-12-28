//! Listing, creating, switching, renaming, and deleting branches (GITOPS-4), and setting changes
//! aside in stashes (GITOPS-7).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::git::{Error, Repo};
use crate::stash_out::Laid;

/// A branch, as [`Repo::branch_list`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    /// Its name, without its remote's when it is one of a remote.
    pub name: String,
    /// The remote it is of; `None` for a local one.
    pub remote: Option<String>,
    /// Whether it is the one checked out.
    pub current: bool,
    /// The other folder it is checked out in, if any ([`Repo::check_out_beside`]).
    pub folder: Option<PathBuf>,
    /// What git takes for it, longer than its name where a tag has that too: `heads/main`.
    pub short: String,
    /// Whether it is a remote's with a local one of its name, at another commit.
    pub twin: bool,
    /// The subject of its last commit, and how long ago that was made (`2 days ago`).
    pub subject: String,
    pub age: String,
}

impl Branch {
    /// What it is called: `main`, `origin/main`.
    pub fn rev(&self) -> String {
        match &self.remote {
            Some(remote) => format!("{remote}/{}", self.name),
            None => self.name.clone(),
        }
    }
}

/// What a switch to another branch did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Switched {
    /// It is checked out; said in a line.
    Done(String),
    /// It is not: changes in the work tree would be lost.
    WouldLose,
    /// It is not: it is checked out in this folder.
    InFolder(PathBuf),
}

/// What deleting a branch did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Deleted {
    /// It is gone; said in a line, with the commit it was at.
    Done(String),
    /// It is not: this many of its commits are on no other branch.
    Unmerged(usize),
    /// It is not: it is checked out in this folder, which [`Repo::remove_folder`] removes, and
    /// this many of its commits are on no other branch.
    InFolder(PathBuf, usize),
}

/// What moving a branch to another commit leaves behind ([`Repo::left_by`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    /// The branch, unless none was checked out, and the commit it was at.
    pub branch: Option<String>,
    pub at: String,
    /// How many of its commits the other does not have.
    pub commits: usize,
    /// How many of those no other branch, tag, or remote's branch has.
    pub alone: usize,
}

/// Changes set aside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stash {
    /// The commit that holds them, whose first parent is the commit they were made on.
    pub oid: String,
    /// What it was stashed as (`On main: a message`), and how long ago.
    pub message: String,
    pub age: String,
}

/// What applying a stash did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    Done(String),
    /// Files conflict, and the stash is kept.
    Conflicts,
}

/// What putting changes back that were set aside came to, with what follows that in words when not
/// all is as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Back {
    Done(String),
    /// Files conflict, and the stash is kept.
    Conflicts(String),
}

fn text(out: Vec<u8>) -> String {
    String::from_utf8_lossy(&out).trim_end().to_owned()
}

/// ` in a.rs and 2 more`, for the files git lists in `message`, each after a tab.
fn in_files(message: &str) -> String {
    let mut files = message.lines().filter_map(|line| line.strip_prefix('\t'));
    match (files.next(), files.count()) {
        (None, _) => String::new(),
        (Some(file), 0) => format!(" in {file}"),
        (Some(file), more) => format!(" in {file} and {more} more"),
    }
}

fn plain(error: Error) -> String {
    error.message.trim().to_owned()
}

/// Why git takes no branch or tag named `name`: its rules (`git check-ref-format`), told without
/// running it. [`Repo::create_branch`] and [`Repo::create_tag`] ask git itself.
pub fn refuse_name(name: &str) -> Result<(), String> {
    let refused = |c: char| c.is_ascii_control() || " ~^:?*[\\".contains(c);
    let why = if name.is_empty() {
        "no name was given".into()
    } else if let Some(c) = name.chars().find(|&c| refused(c)) {
        match c {
            ' ' => "a name has no spaces".into(),
            c if c.is_ascii_control() => "a name has no control characters".into(),
            c => format!("a name has no {c}"),
        }
    } else if let Some(part) = ["..", "@{", "//"].into_iter().find(|p| name.contains(p)) {
        format!("a name has no {part}")
    } else if name.starts_with(['-', '/']) {
        format!("a name does not start with {}", &name[..1])
    } else if name.ends_with(['.', '/']) {
        format!("a name does not end with {}", &name[name.len() - 1..])
    } else if name.split('/').any(|part| part.starts_with('.')) {
        "no part of a name starts with a dot".into()
    } else if name.split('/').any(|part| part.ends_with(".lock")) {
        "no part of a name ends with .lock".into()
    } else if ["@", "HEAD"].contains(&name) {
        format!("{name} is git's own name for what is checked out")
    } else {
        return Ok(());
    };
    Err(why)
}

/// Why there can be no branch or tag `name` beside those named `names`: git keeps `a/b` in a
/// folder `a`, so there is no `a` with it.
pub fn refuse_taken(names: &[String], name: &str) -> Result<(), String> {
    let within = |inner: &str, outer: &str| {
        (inner.strip_prefix(outer)).is_some_and(|rest| rest.starts_with('/'))
    };
    if names.iter().any(|n| n == name) {
        return Err(format!("{name} is there already"));
    }
    match names.iter().find(|n| within(n, name) || within(name, n)) {
        Some(other) => Err(format!("git cannot have {name} beside {other}")),
        None => Ok(()),
    }
}

impl Repo {
    /// The branches, the one checked out first and then by last commit, newest first. A
    /// remote's branch is after the local one of its name, and left out when it is at the same
    /// commit.
    pub fn branch_list(&self) -> Result<Vec<Branch>, Error> {
        let out = self.git(&[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname)%00%(HEAD)%00%(subject)%00%(committerdate:relative)%00%(symref)\
             %00%(worktreepath)%00%(objectname)%00%(refname:short)",
            "refs/heads",
            "refs/remotes",
        ])?;
        let remotes = self.remotes()?;
        let branches = text(out);
        let mut branches: Vec<(&str, Branch)> = (branches.lines())
            .filter_map(|line| {
                let mut fields = line.split('\0');
                let mut next = || fields.next();
                let (full, head, subject, age) = (next()?, next()?, next()?, next()?);
                // `origin/HEAD` names another.
                if next().is_some_and(|symref| !symref.is_empty()) {
                    return None;
                }
                let (name, remote) = match full.strip_prefix("refs/remotes/") {
                    None => (full.strip_prefix("refs/heads/")?, None),
                    // The longest: a remote's name can start with another's.
                    Some(rest) => (remotes.iter())
                        .filter_map(|r| Some((rest.strip_prefix(r)?.strip_prefix('/')?, Some(r))))
                        .min_by_key(|(name, _)| name.len())?,
                };
                let (folder, at, short) = (PathBuf::from(next()?), next()?, next()?);
                let branch = Branch {
                    name: name.to_owned(),
                    remote: remote.cloned(),
                    short: short.to_owned(),
                    current: head == "*",
                    folder: Some(folder).filter(|folder| head != "*" && folder.is_dir()),
                    twin: false,
                    subject: subject.to_owned(),
                    age: age.to_owned(),
                };
                Some((at, branch))
            })
            .collect();
        let local: HashMap<String, &str> = (branches.iter())
            .filter(|(_, b)| b.remote.is_none())
            .map(|(at, b)| (b.name.clone(), *at))
            .collect();
        let mut twins: HashMap<String, Vec<Branch>> = HashMap::new();
        branches.retain_mut(|(at, branch)| {
            let Some(here) = local.get(&branch.name).filter(|_| branch.remote.is_some()) else {
                return true;
            };
            if here != at {
                branch.twin = true;
                let twins = twins.entry(branch.name.clone()).or_default();
                twins.push(branch.clone());
            }
            false
        });
        branches.sort_by_key(|(_, b)| !b.current);
        let listed = branches.into_iter().flat_map(|(_, branch)| {
            let twins = twins.remove(&branch.name).unwrap_or_default();
            std::iter::once(branch).chain(twins)
        });
        Ok(listed.collect())
    }

    /// Whether `name` can be a new branch's.
    pub fn is_branch_name(&self, name: &str) -> bool {
        !name.starts_with('-') && self.git(&["check-ref-format", "--branch", name]).is_ok()
    }

    /// Checks out `branch`: a remote's as a new local one that tracks it. Changes in the work
    /// tree carry over, unless that would lose some.
    pub fn switch_to(&self, branch: &Branch) -> Result<Switched, String> {
        let rev = branch.rev();
        if rev.starts_with('-') {
            let why = "git reads its name as an option. Rename it first (Git > Rename Branch...)";
            return Err(format!("could not switch to {rev}: {why}"));
        }
        let done = match branch.remote {
            None => self.git(&["switch", "--quiet", "--no-guess", &rev]),
            Some(_) => self.git(&[
                "switch",
                "--quiet",
                "--create",
                &branch.name,
                "--track",
                &branch.short,
            ]),
        };
        match done {
            Ok(_) => Ok(Switched::Done(match branch.remote {
                None => format!("switched to {rev}"),
                Some(_) => format!("switched to {}, a new branch tracking {rev}", branch.name),
            })),
            Err(error) if error.message.contains("would be overwritten") => Ok(Switched::WouldLose),
            Err(error) => match self.elsewhere(&branch.name) {
                Some(folder) if branch.remote.is_none() => Ok(Switched::InFolder(folder)),
                _ => Err(format!("could not switch to {rev}: {}", plain(error))),
            },
        }
    }

    /// Checks out commit `rev`, and no branch.
    pub fn switch_detached(&self, rev: &str) -> Result<Switched, String> {
        let short = rev.get(..8).unwrap_or(rev);
        let failed = |e: Error| format!("could not check out {short}: {}", plain(e));
        let rev = self.revision("switch", rev).map_err(failed)?;
        match self.git(&["switch", "--quiet", "--detach", rev]) {
            Ok(_) => Ok(Switched::Done(format!(
                "checked out {short}, and no branch: commits made now are on none"
            ))),
            Err(error) if error.message.contains("would be overwritten") => Ok(Switched::WouldLose),
            Err(error) => Err(failed(error)),
        }
    }

    /// Makes branch `name` at `from` (`HEAD` when `None`) and checks it out.
    pub fn create_branch(&self, name: &str, from: Option<&str>) -> Result<Switched, String> {
        let failed = |why: String| format!("could not make branch {name}: {why}");
        if !self.is_branch_name(name) {
            return Err(failed("git does not take that name".into()));
        }
        let from = from.map(|from| self.revision("switch", from));
        let from = from.transpose().map_err(|e| failed(plain(e)))?;
        // From a remote's branch, it is a new one, not that one's copy.
        let mut args = vec!["switch", "--quiet", "--no-track", "--create", name];
        args.extend(from);
        match self.git(&args) {
            Ok(_) => Ok(Switched::Done(format!(
                "made branch {name} and switched to it"
            ))),
            Err(error) if error.message.contains("would be overwritten") => Ok(Switched::WouldLose),
            Err(error) => Err(failed(plain(error))),
        }
    }

    /// Renames local branch `from` to `to`.
    pub fn rename_branch(&self, from: &str, to: &str) -> Result<String, String> {
        let failed = |why: String| format!("could not rename {from}: {why}");
        if !self.is_branch_name(to) {
            return Err(failed("git does not take that name".into()));
        }
        self.git(&["branch", "--move", "--", from, to])
            .map_err(|e| failed(plain(e)))?;
        self.seen_renamed(from, to);
        Ok(format!("renamed {from} to {to}"))
    }

    /// Deletes local branch `name`. One with commits no other branch has, a remote's included,
    /// is deleted only when they are the `known` ones, a count, and one with a folder of its own
    /// only once that is gone.
    pub fn delete_branch(&self, name: &str, known: usize) -> Result<Deleted, String> {
        let failed = |e: Error| format!("could not delete {name}: {}", plain(e));
        let full = format!("refs/heads/{name}");
        let alone = || {
            // Not a stash made on it, which `--all` would count.
            let exclude = format!("--exclude={name}");
            let args = [
                "rev-list",
                "--count",
                &full,
                "--not",
                &exclude,
                "--branches",
                "--remotes",
                "--tags",
                "HEAD",
            ];
            let alone = text(self.git(&args).map_err(failed)?);
            Ok::<usize, String>(alone.parse().unwrap_or(0))
        };
        if let Some(folder) = self.folder_of(name) {
            return Ok(Deleted::InFolder(folder, alone()?));
        }
        let at = text(
            self.git(&[
                "rev-parse",
                "--short",
                "--verify",
                "--end-of-options",
                &full,
            ])
            .map_err(failed)?,
        );
        let alone = alone()?;
        if alone > known {
            return Ok(Deleted::Unmerged(alone));
        }
        // git's own check is against the upstream and `HEAD` alone.
        self.git(&["branch", "--delete", "--force", "--quiet", "--", name])
            .map_err(failed)?;
        self.prune_seen();
        Ok(Deleted::Done(format!(
            "deleted branch {name}, which was at {at}"
        )))
    }

    /// [`Self::delete_branch`] with `folder`, the work tree it is checked out in, removed first.
    /// Nothing is removed when it is checked out elsewhere by now, or has more than `known`
    /// commits that no other branch has.
    pub fn delete_with_folder(
        &self,
        name: &str,
        folder: &Path,
        known: usize,
    ) -> Result<Deleted, String> {
        match self.delete_branch(name, known)? {
            Deleted::InFolder(now, alone) if now == folder && alone <= known => {
                self.remove_folder(folder)?;
                self.delete_branch(name, known)
            }
            other => Ok(other),
        }
    }

    /// The commit checked out, with no branch, and how many up to it no branch, tag, nor `to` has:
    /// checking out `to` leaves them behind. `None` when there are none.
    pub fn leaves(&self, to: &str) -> Option<(String, usize)> {
        let to = self.revision("rev-list", to).ok()?;
        if self.checked_out().is_ok() || self.operation().is_some() {
            return None;
        }
        let at = self.head_id()?;
        let alone = ["rev-list", "--count", &at, "--not", to];
        let others = ["--branches", "--remotes", "--tags"];
        let count = text(self.git(&[&alone[..], &others].concat()).ok()?);
        let count = count.parse().ok().filter(|count| *count > 0)?;
        Some((at, count))
    }

    /// What the branch checked out leaves behind when moved to commit `rev`.
    pub fn left_by(&self, rev: &str) -> Result<Left, String> {
        let failed = |e: Error| format!("could not read the commits: {}", plain(e));
        let rev = self.revision("rev-list", rev).map_err(failed)?;
        let branch = self.checked_out().ok();
        let at = text(self.git(&["rev-parse", "HEAD"]).map_err(failed)?);
        let count = |others: &[&str]| {
            let args = [&["rev-list", "--count", &at, "--not", rev], others].concat();
            let out = text(self.git(&args).map_err(failed)?);
            Ok::<usize, String>(out.parse().unwrap_or(0))
        };
        let exclude = format!("--exclude={}", branch.as_deref().unwrap_or_default());
        Ok(Left {
            branch: branch.clone(),
            at: at.clone(),
            commits: count(&[])?,
            alone: count(&[&exclude, "--branches", "--remotes", "--tags"])?,
        })
    }

    /// Refuses what was asked about `branch`, or about a commit with none checked out when `None`,
    /// once something else is.
    pub fn still_on(&self, branch: Option<&str>) -> Result<(), String> {
        let now = self.checked_out().ok();
        match (branch, now) {
            (branch, now) if now.as_deref() == branch => Ok(()),
            (Some(branch), _) => Err(format!("{branch} is not checked out any more")),
            (None, now) => Err(format!("{} is checked out now", now.unwrap_or_default())),
        }
    }

    /// Moves the branch checked out to commit `rev`, when it is as it was with that `left` behind.
    /// With `keep`, what those commits changed stays in the work tree, staged. Without, it goes, and
    /// changes that are not committed stay: it is refused when that would lose some.
    pub fn reset_to(&self, rev: &str, keep: bool, left: &Left) -> Result<String, String> {
        let short = rev.get(..8).unwrap_or(rev);
        let failed = |why: String| format!("could not reset to {short}: {why}");
        if let Some(op) = self.operation() {
            return Err(failed(format!("a {op} is in progress")));
        }
        let rev = self.revision("reset", rev).map_err(|e| failed(plain(e)))?;
        self.still_on(left.branch.as_deref()).map_err(failed)?;
        let was = left.at.get(..8).unwrap_or(&left.at);
        if self.head_id().as_ref() != Some(&left.at) {
            return Err(failed(format!("it is not at {was} any more")));
        }
        // What is staged goes with it, which is only here when the file is another since.
        if !keep && let Some(path) = self.staged_only().map_err(|e| failed(plain(e)))? {
            return Err(failed(format!(
                "what is staged of {path} would be lost, as the file was changed since. Stage it \
                 again, commit, or stash first"
            )));
        }
        let how = if keep { "--soft" } else { "--keep" };
        self.git(&["reset", "--quiet", how, rev, "--"])
            .map_err(|e| {
                match ["not uptodate", "overwritten"]
                    .iter()
                    .any(|s| e.message.contains(s))
                {
                    true => failed("changes that are not committed would be lost".into()),
                    false => failed(plain(e)),
                }
            })?;
        Ok(format!("reset to {short}, was at {was}"))
    }

    /// A file whose staged version is neither the last commit's nor the work tree's.
    fn staged_only(&self) -> Result<Option<String>, Error> {
        let out = self.git(&["status", "--porcelain", "-z", "--no-renames", "-uno"])?;
        let out = String::from_utf8_lossy(&out);
        // `XY PATH`: X is the index against `HEAD`, Y the work tree against the index.
        let both = |entry: &&str| {
            let mut state = entry.chars();
            state.next().is_some_and(|x| !" D?".contains(x)) && state.next() != Some(' ')
        };
        Ok((out.split('\0').filter(|entry| entry.len() > 3).find(both))
            .map(|entry| entry[3..].to_owned()))
    }

    /// Takes back commit `oid`, the last one: the branch goes to the one before it, and what it
    /// changed stays in the work tree, staged. Returns what is said, and its message.
    pub fn undo_commit(&self, oid: &str) -> Result<(String, String), String> {
        let short = oid.get(..8).unwrap_or(oid);
        let failed = |why: &str| Err(format!("could not undo commit {short}: {why}"));
        if let Some(op) = self.operation() {
            return failed(&format!("a {op} is in progress"));
        }
        if self.head_id().as_deref() != Some(oid) {
            return failed("it is not the last one any more");
        }
        if self.has_commit(&format!("{oid}^2")) {
            return failed("it is a merge. Reset in the commit graph moves the branch before it");
        }
        let before = format!("{oid}^");
        if !self.has_commit(&before) {
            return failed("there is none before it. Amend replaces it");
        }
        let message = self.last_message().unwrap_or_default();
        if let Err(error) = self.git(&["reset", "--quiet", "--soft", &before, "--"]) {
            return failed(&plain(error));
        }
        let said = format!("undid the last commit, which was {short}: its changes are staged");
        Ok((said, message))
    }

    /// The names of the tags.
    pub fn tag_names(&self) -> Result<Vec<String>, Error> {
        let out = self.git(&["for-each-ref", "--format=%(refname)", "refs/tags"])?;
        let tags = text(out);
        let names = (tags.lines()).filter_map(|full| full.strip_prefix("refs/tags/"));
        Ok(names.map(str::to_owned).collect())
    }

    /// Makes tag `name` at commit `rev`.
    pub fn create_tag(&self, name: &str, rev: &str) -> Result<String, String> {
        let failed = |why: String| format!("could not make tag {name}: {why}");
        let full = format!("refs/tags/{name}");
        if name.starts_with('-') || self.git(&["check-ref-format", &full]).is_err() {
            return Err(failed("git does not take that name".into()));
        }
        let rev = self.revision("tag", rev).map_err(|e| failed(plain(e)))?;
        // One with no message, whatever `tag.gpgSign` says.
        self.git(&["tag", "--no-sign", "--", name, rev])
            .map_err(|e| failed(plain(e)))?;
        let short = rev.get(..8).unwrap_or(rev);
        Ok(format!("made tag {name} at {short}"))
    }

    /// Deletes tag `name` here, not on a remote.
    pub fn delete_tag(&self, name: &str) -> Result<String, String> {
        let failed = |e: Error| format!("could not delete tag {name}: {}", plain(e));
        let full = format!("refs/tags/{name}");
        let args = ["rev-parse", "--short", "--verify", "--end-of-options"];
        let at = self.git(&[&args[..], &[&full]].concat()).map_err(failed)?;
        self.git(&["tag", "--delete", "--", name]).map_err(failed)?;
        Ok(format!("deleted tag {name}, which was at {}", text(at)))
    }

    /// The stashes, newest first.
    pub fn stashes(&self) -> Result<Vec<Stash>, Error> {
        if !self.has_commit("refs/stash") {
            return Ok(Vec::new());
        }
        let out = self.git(&["stash", "list", "--format=%H%x00%gs%x00%cr"])?;
        Ok((text(out).lines())
            .filter_map(|line| {
                let mut fields = line.split('\0');
                Some(Stash {
                    oid: fields.next()?.to_owned(),
                    message: fields.next()?.to_owned(),
                    age: fields.next()?.to_owned(),
                })
            })
            .collect())
    }

    /// Sets the work tree's changes aside, the staged ones and the untracked files too, as
    /// `message` when it says something.
    pub fn stash(&self, message: &str) -> Result<String, String> {
        self.set_aside(message)
            .map(|_| "stashed the changes".into())
    }

    /// [`Self::stash`], returning the stash's commit.
    pub(crate) fn set_aside(&self, message: &str) -> Result<String, String> {
        if let Err(error) = self.git(&["rev-parse", "--verify", "-q", "HEAD"]) {
            // git says nothing of why.
            let why = match error.message.trim() {
                "" => "a stash is made on a commit, and there is none yet",
                why => why,
            };
            return Err(format!("could not stash: {why}"));
        }
        let before = self.stash_tip();
        let mut args = vec!["stash", "push", "--quiet", "--include-untracked"];
        let message = message.trim();
        if !message.is_empty() {
            args.extend(["--message", message]);
        }
        let done = self.git(&args);
        let made = self
            .stash_tip()
            .filter(|made| before.as_ref() != Some(made));
        match (done, made) {
            (Ok(_), Some(made)) => Ok(made),
            (Ok(_), None) => Err("there is nothing to stash".into()),
            // It is made before the untracked files are deleted, which not all may be.
            (Err(error), Some(made)) if self.unmake_stash(&made).is_err() => Err(format!(
                "could not take all of the changes away: {}. They are in the stash (Git > \
                 Stashes...)",
                plain(error)
            )),
            (Err(error), _) => Err(format!("could not stash: {}", plain(error))),
        }
    }

    /// Drops stash `oid`, which git stopped at once it was made, when the tracked files still have
    /// their changes, and puts the untracked ones back that are gone.
    fn unmake_stash(&self, oid: &str) -> Result<(), String> {
        self.git(&["diff", "--quiet", oid, "--"]).map_err(plain)?;
        self.untracked_back(oid, &self.there_again(oid)?)?;
        self.drop_stash(oid).map(drop)
    }

    /// Writes the untracked files of stash `oid` but for `these`.
    fn untracked_back(&self, oid: &str, these: &[String]) -> Result<(), String> {
        let files = (self.untracked_of(oid)?.into_iter())
            .filter(|path| !these.contains(path))
            .map(PathBuf::from)
            .collect::<Vec<_>>();
        if files.is_empty() {
            return Ok(());
        }
        let source = format!("--source={oid}^3");
        let args = [
            "--literal-pathspecs",
            "restore",
            &source,
            "--worktree",
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ];
        let paths = crate::staging::ended_by_nul(files.iter().map(PathBuf::as_path));
        self.git_with(&args, &[], &paths).map(drop).map_err(plain)
    }

    fn stash_tip(&self) -> Option<String> {
        let out = self.git(&["rev-parse", "-q", "--verify", "refs/stash"]);
        out.ok().map(text)
    }

    /// Makes the changes of stash `oid` in the work tree again, and with `drop` then drops it.
    /// git applies none while files are unmerged, and of one whose untracked files are there
    /// already all but those.
    pub fn apply_stash(&self, oid: &str, drop: bool) -> Result<Applied, String> {
        match self.lay(oid)? {
            Laid::Conflicts => return Ok(Applied::Conflicts),
            // As git does, for what that got wrong to be seen.
            Laid::Resolved => {
                let how = "its conflicts resolved as before, and kept it";
                return Ok(Applied::Done(format!("applied the stash, {how}")));
            }
            Laid::Clean if drop => {
                self.drop_stash(oid)?;
            }
            Laid::Clean => {}
        }
        Ok(Applied::Done(match drop {
            true => "applied the stash and dropped it".into(),
            false => "applied the stash".into(),
        }))
    }

    fn lay(&self, oid: &str) -> Result<Laid, String> {
        self.lay_of(oid, oid)
    }

    /// Applies `oid`, all or the tracked files alone of stash `of`.
    fn lay_of(&self, oid: &str, of: &str) -> Result<Laid, String> {
        let failed = |why: &str| Err(format!("could not apply the stash: {why}"));
        if self.has_unmerged() {
            return failed("there are conflicts to resolve first");
        }
        if let [first, rest @ ..] = &*self.there_again(oid)? {
            let why = match rest.len() {
                0 => format!("something is where its untracked {first} goes: move or delete it"),
                n => format!(
                    "something is where its untracked {first} and {n} more go: move or delete it"
                ),
            };
            return failed(&why);
        }
        match self.apply_keeping(&[], oid, of) {
            Err(error) if error.of_changes_in_the_way() => failed(&format!(
                "your changes{} are in its way: commit, stash, or discard them first",
                in_files(&error.message)
            )),
            Err(error) => failed(&plain(error)),
            Ok(laid) => Ok(laid),
        }
    }

    /// Makes the changes of stash `oid` again where they were made, those staged staged, and
    /// drops it. Where only that conflicts, they come back as [`Self::apply_stash`] has them.
    /// Untracked files whose place is taken, as when a pull brought them, are left as they are, and
    /// the stash is kept for them.
    pub(crate) fn put_back(&self, oid: &str) -> Result<Back, String> {
        let there = self.there_again(oid)?;
        let tracked = match there.is_empty() {
            true => oid.to_owned(),
            false => self.without_untracked(oid)?,
        };
        let laid = match self.apply_keeping(&["--index"], &tracked, oid) {
            Ok(laid) => laid,
            Err(_) => self.lay_of(&tracked, oid)?,
        };
        if !there.is_empty() {
            self.untracked_back(oid, &there)?;
        }
        let other = self.other_than_in(oid, there);
        let these = match &*other {
            [] => None,
            [one] => Some((one.clone(), "its", "is")),
            [first, rest @ ..] => {
                Some((format!("{first} and {} more", rest.len()), "their", "are"))
            }
        };
        Ok(match (laid, these) {
            (Laid::Conflicts, None) => Back::Conflicts(String::new()),
            (Laid::Conflicts, Some((these, its, are))) => Back::Conflicts(format!(
                ". {these} {are} only there: something else is in {its} place"
            )),
            (Laid::Clean, None) => {
                self.drop_stash(oid)?;
                Back::Done(String::new())
            }
            (Laid::Resolved, None) => Back::Done(
                ", their conflicts resolved as before: they are in the stash too".to_owned(),
            ),
            (_, Some((these, its, are))) => Back::Done(format!(
                ", but for {these}: something else is in {its} place, and yours {are} in the \
                 stash (Git > Stashes...)"
            )),
        })
    }

    /// A stash like `oid` of the tracked files alone.
    fn without_untracked(&self, oid: &str) -> Result<String, String> {
        let [tree, on, index] = [":", "^1", "^2"].map(|of| format!("{oid}{of}"));
        let args = ["commit-tree", &tree, "-p", &on, "-p", &index, "-m", "stash"];
        // As git makes a stash without one configured.
        let who = ["-c", "user.name=git stash", "-c", "user.email=git@stash"];
        self.git(&[&who[..], &args].concat())
            .map(text)
            .map_err(plain)
    }

    /// Which of the untracked `files` of stash `oid`, that are in the work tree, have something
    /// else there.
    fn other_than_in(&self, oid: &str, mut files: Vec<String>) -> Vec<String> {
        let hash = |args: &[&str]| self.git(args).map(text);
        files.retain(|path| {
            let here = hash(&["hash-object", "--", path]);
            let kept = hash(&["rev-parse", "--verify", &format!("{oid}^3:{path}")]);
            here.is_err() || here != kept
        });
        files
    }

    /// The untracked files stash `oid` has.
    fn untracked_of(&self, oid: &str) -> Result<Vec<String>, String> {
        let untracked = format!("{oid}^3");
        if !self.has_commit(&untracked) {
            return Ok(Vec::new());
        }
        let args = ["ls-tree", "-r", "-z", "--name-only", "--full-tree"];
        let out = self.git(&[&args[..], &[&untracked]].concat());
        let out = text(out.map_err(plain)?);
        Ok(out.split_terminator('\0').map(str::to_owned).collect())
    }

    /// The untracked files stash `oid` has whose place in the work tree is taken: by a file, or by
    /// one where a folder they are in was.
    fn there_again(&self, oid: &str) -> Result<Vec<String>, String> {
        let mut files = self.untracked_of(oid)?;
        let is = |at: &Path| at.symlink_metadata();
        files.retain(|path| {
            let at = self.root().join(path);
            let mut above = at.ancestors().skip(1).take_while(|dir| *dir != self.root());
            is(&at).is_ok() || above.any(|dir| is(dir).is_ok_and(|is| !is.is_dir()))
        });
        Ok(files)
    }

    /// Drops stash `oid`.
    pub fn drop_stash(&self, oid: &str) -> Result<String, String> {
        let failed = |why: String| format!("could not drop the stash: {why}");
        let all = self.stashes().map_err(|e| failed(plain(e)))?;
        // Its place, which is what git takes, changes as others come and go.
        let at = (all.iter().position(|stash| stash.oid == oid))
            .ok_or_else(|| failed("it is gone".into()))?;
        self.git(&["stash", "drop", "--quiet", &format!("stash@{{{at}}}")])
            .map_err(|e| failed(plain(e)))?;
        let short = oid.get(..8).unwrap_or(oid);
        Ok(format!("dropped the stash, which was {short}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operation::Operation;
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

    fn commit(dir: &Path, text: &str) {
        std::fs::write(dir.join("a"), text).unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", text.trim()]);
    }

    fn repo() -> (tempfile::TempDir, Repo) {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q", "-b", "main"]);
        for (name, value) in [
            ("user.name", "Me"),
            ("user.email", "me@example.com"),
            ("commit.gpgsign", "false"),
        ] {
            git(d, &["config", name, value]);
        }
        commit(d, "one\n");
        let repo = Repo::discover(d).unwrap();
        (dir, repo)
    }

    fn named(repo: &Repo, rev: &str) -> Branch {
        let all = repo.branch_list().unwrap();
        all.into_iter().find(|b| b.rev() == rev).unwrap()
    }

    #[test]
    fn branches_are_listed_once_and_switched_to() {
        let (dir, repo) = repo();
        let d = dir.path();
        git(d, &["branch", "old"]);
        for (remote, branch) in [("up", "main"), ("up", "theirs"), ("up/x", "deep/one")] {
            if !git(d, &["remote"]).lines().any(|r| r == remote) {
                git(d, &["config", &format!("remote.{remote}.url"), "."]);
                let fetch = format!("+refs/heads/*:refs/remotes/{remote}/*");
                git(d, &["config", &format!("remote.{remote}.fetch"), &fetch]);
            }
            let name = format!("refs/remotes/{remote}/{branch}");
            git(d, &["update-ref", &name, "HEAD"]);
        }
        let head = [
            "symbolic-ref",
            "refs/remotes/up/HEAD",
            "refs/remotes/up/main",
        ];
        git(d, &head);
        let all = repo.branch_list().unwrap();
        let mut names: Vec<_> = all.iter().map(|b| (b.rev(), b.name.as_str())).collect();
        assert!(all[0].current && names.remove(0).0 == "main");
        names.sort();
        // `up/main` is `main` here.
        let expected = [
            ("old", "old"),
            ("up/theirs", "theirs"),
            ("up/x/deep/one", "deep/one"),
        ];
        assert_eq!(names, expected.map(|(rev, name)| (rev.to_owned(), name)));
        assert_eq!(all[0].subject, "one");

        let done = |said: &str| Ok(Switched::Done(said.into()));
        assert_eq!(
            repo.switch_to(&named(&repo, "old")),
            done("switched to old")
        );
        assert_eq!(
            repo.switch_to(&named(&repo, "up/theirs")),
            done("switched to theirs, a new branch tracking up/theirs")
        );
        assert_eq!(git(d, &["config", "branch.theirs.remote"]), "up");
        assert!(named(&repo, "theirs").current);

        // A remote's that is elsewhere is after the local one.
        commit(d, "two\n");
        git(d, &["update-ref", "refs/remotes/up/x/main", "HEAD"]);
        git(d, &["update-ref", "refs/remotes/up/main", "HEAD"]);
        let all = repo.branch_list().unwrap();
        let listed: Vec<_> = all.iter().map(|b| (b.rev(), b.twin)).collect();
        let at = |rev: &str| listed.iter().position(|(r, _)| r == rev).unwrap();
        assert_eq!(listed[0], ("theirs".into(), false));
        assert_eq!(listed[1], ("up/theirs".into(), true));
        assert_eq!(listed[at("main") + 1], ("up/main".into(), true));
        assert_eq!(listed[at("main") + 2], ("up/x/main".into(), true));
        assert_eq!(listed.len(), 7);
    }

    #[test]
    fn a_branch_with_a_tag_of_its_name_is_the_branch() {
        let (dir, repo) = repo();
        let d = dir.path();
        git(d, &["tag", "same"]);
        git(d, &["switch", "-q", "-c", "same", "refs/heads/main"]);
        assert_eq!(repo.checked_out().unwrap(), "same");
        git(d, &["init", "-q", "--bare", "hub"]);
        git(d, &["config", "remote.origin.url", "hub"]);
        let fetch = "+refs/heads/*:refs/remotes/origin/*";
        git(d, &["config", "remote.origin.fetch", fetch]);
        std::fs::write(d.join(".git/info/exclude"), "hub\n").unwrap();
        commit(d, "two\n");
        let pushed = repo.push_branch(crate::remotes::Push::Plain).unwrap();
        let said = "pushed same to origin/same, its upstream now";
        assert_eq!(pushed, crate::remotes::Pushed::Done(said.into()));
        assert_eq!(git(&d.join("hub"), &["tag"]), "");

        repo.switch_to(&named(&repo, "main")).unwrap();
        let same = named(&repo, "same");
        assert_eq!((&*same.name, &*same.short), ("same", "heads/same"));
        for op in [Operation::Merge, Operation::Rebase] {
            git(d, &["reset", "-q", "--hard", "refs/tags/same"]);
            repo.start_operation(op, &same.short).unwrap();
            assert_eq!(git(d, &["show", "HEAD:a"]), "two");
        }
    }

    #[test]
    fn commits_on_no_branch_are_counted_before_they_are_left() {
        let (dir, repo) = repo();
        let d = dir.path();
        assert_eq!(repo.leaves("main"), None);
        git(d, &["switch", "-q", "--detach"]);
        assert_eq!(repo.leaves("main"), None);
        commit(d, "two\n");
        commit(d, "three\n");
        let at = repo.head_id().unwrap();
        assert_eq!(repo.leaves("main"), Some((at.clone(), 2)));
        // Of its own it is not left behind, nor in one that goes on from it.
        assert_eq!(repo.leaves(&at), None);
        git(d, &["tag", "v1", "HEAD^"]);
        assert_eq!(repo.leaves("main"), Some((at, 1)));
        git(d, &["branch", "kept"]);
        assert_eq!(repo.leaves("main"), None);
    }

    #[test]
    fn a_branch_named_as_an_option_is_to_be_renamed_first() {
        let (dir, repo) = repo();
        let d = dir.path();
        git(d, &["update-ref", "refs/heads/-lead", "HEAD"]);
        let refused = repo.switch_to(&named(&repo, "-lead")).unwrap_err();
        let why = "could not switch to -lead: git reads its name as an option.";
        assert!(refused.starts_with(why), "{refused}");
        repo.rename_branch("-lead", "lead").unwrap();
        repo.switch_to(&named(&repo, "lead")).unwrap();
    }

    #[test]
    fn a_switch_carries_changes_unless_they_would_be_lost() {
        let (dir, repo) = repo();
        let d = dir.path();
        git(d, &["branch", "old"]);
        commit(d, "two\n");
        std::fs::write(d.join("new"), "n\n").unwrap();
        let old = named(&repo, "old");
        assert!(matches!(repo.switch_to(&old), Ok(Switched::Done(_))));
        assert!(d.join("new").exists());
        std::fs::write(d.join("a"), "mine\n").unwrap();
        let main = named(&repo, "main");
        assert_eq!(repo.switch_to(&main), Ok(Switched::WouldLose));
        assert_eq!(
            repo.create_branch("from-main", Some("main")),
            Ok(Switched::WouldLose)
        );

        // Set aside, they do not stand in the way, and conflict where they come back.
        repo.stash("mine").unwrap();
        assert!(!d.join("new").exists());
        assert!(matches!(repo.switch_to(&main), Ok(Switched::Done(_))));
        let stashes = repo.stashes().unwrap();
        assert_eq!(stashes[0].message, "On old: mine");
        assert_eq!(
            repo.apply_stash(&stashes[0].oid, true),
            Ok(Applied::Conflicts)
        );
        // Its age may have moved on.
        let kept = repo.stashes().unwrap();
        assert_eq!((kept.len(), &kept[0].oid), (1, &stashes[0].oid), "kept");
    }

    #[test]
    fn a_name_is_refused_as_git_does() {
        let (_dir, repo) = repo();
        for name in [
            "fix",
            "f/2",
            "v1.2",
            "a-b",
            "a@b",
            "a{b",
            "caf\u{e9}",
            "x.locks",
            "HEAD/x",
            "a/@",
        ] {
            assert_eq!(refuse_name(name), Ok(()), "{name:?}");
            assert!(repo.is_branch_name(name), "{name:?}");
        }
        for (name, why) in [
            ("", "no name was given"),
            ("a b", "a name has no spaces"),
            ("a\tb", "a name has no control characters"),
            ("a\u{7f}", "a name has no control characters"),
            ("a~1", "a name has no ~"),
            ("a^", "a name has no ^"),
            ("a:b", "a name has no :"),
            ("a?", "a name has no ?"),
            ("a*", "a name has no *"),
            ("a[1]", "a name has no ["),
            ("a\\b", "a name has no \\"),
            ("a..b", "a name has no .."),
            ("a@{1}", "a name has no @{"),
            ("a//b", "a name has no //"),
            ("-x", "a name does not start with -"),
            ("/x", "a name does not start with /"),
            ("x/", "a name does not end with /"),
            ("x.", "a name does not end with ."),
            ("a/.b", "no part of a name starts with a dot"),
            ("a.lock/b", "no part of a name ends with .lock"),
            ("HEAD", "HEAD is git's own name for what is checked out"),
        ] {
            assert_eq!(refuse_name(name), Err(why.into()), "{name:?}");
            assert!(!repo.is_branch_name(name), "{name:?}");
        }
        assert!(refuse_name("@").is_err());
    }

    #[test]
    fn a_name_is_refused_beside_those_there() {
        let names = ["main", "fix/a"].map(String::from);
        let refused = |name| refuse_taken(&names, name);
        assert_eq!(refused("mai"), Ok(()));
        assert_eq!(refused("fix/b"), Ok(()));
        assert_eq!(refused("fixes"), Ok(()));
        assert_eq!(refused("main"), Err("main is there already".into()));
        assert_eq!(
            refused("fix"),
            Err("git cannot have fix beside fix/a".into())
        );
        assert_eq!(
            refused("main/b"),
            Err("git cannot have main/b beside main".into())
        );
        let (_dir, repo) = repo();
        assert!(repo.create_branch("main/b", None).is_err(), "as git says");
        repo.create_tag("v1", "HEAD").unwrap();
        repo.create_tag("rc/v2", "HEAD").unwrap();
        assert_eq!(repo.tag_names().unwrap(), ["rc/v2", "v1"]);
    }

    #[test]
    fn branches_are_made_renamed_and_deleted() {
        let (dir, repo) = repo();
        let d = dir.path();
        assert_eq!(
            repo.create_branch("fix", None),
            Ok(Switched::Done("made branch fix and switched to it".into()))
        );
        for name in ["-x", "a b", "a..b", ""] {
            assert!(repo.create_branch(name, None).is_err(), "{name:?}");
            assert!(repo.rename_branch("fix", name).is_err(), "{name:?}");
        }
        assert_eq!(
            repo.create_branch("fix", None),
            Err("could not make branch fix: fatal: a branch named 'fix' already exists".into())
        );
        assert_eq!(
            repo.rename_branch("fix", "f/2").unwrap(),
            "renamed fix to f/2"
        );
        commit(d, "two\n");
        assert!(repo.delete_branch("f/2", 1).is_err(), "checked out");
        git(d, &["switch", "-q", "main"]);
        assert_eq!(repo.delete_branch("f/2", 0), Ok(Deleted::Unmerged(1)));
        // On a remote too, nothing is lost.
        git(d, &["update-ref", "refs/remotes/up/f/2", "f/2"]);
        let at = git(d, &["rev-parse", "--short", "f/2"]);
        let said = format!("deleted branch f/2, which was at {at}");
        assert_eq!(repo.delete_branch("f/2", 0), Ok(Deleted::Done(said)));

        git(d, &["branch", "gone", "up/f/2"]);
        git(d, &["update-ref", "-d", "refs/remotes/up/f/2"]);
        assert_eq!(repo.delete_branch("gone", 0), Ok(Deleted::Unmerged(1)));
        // One made since it was asked about is asked about too.
        git(d, &["switch", "-q", "gone"]);
        commit(d, "three\n");
        git(d, &["switch", "-q", "main"]);
        assert_eq!(repo.delete_branch("gone", 1), Ok(Deleted::Unmerged(2)));
        assert!(matches!(
            repo.delete_branch("gone", 2),
            Ok(Deleted::Done(_))
        ));
    }

    #[test]
    fn changes_are_stashed_and_brought_back() {
        let (dir, repo) = repo();
        let d = dir.path();
        assert_eq!(repo.stashes().unwrap(), []);
        assert_eq!(repo.stash(""), Err("there is nothing to stash".into()));
        let write = |text: &str| std::fs::write(d.join("a"), text).unwrap();
        let read = || std::fs::read_to_string(d.join("a")).unwrap();
        write("first\n");
        repo.stash("").unwrap();
        write("second\n");
        std::fs::write(d.join("new"), "n\n").unwrap();
        repo.stash("with a new file").unwrap();
        assert_eq!(repo.stash("again"), Err("there is nothing to stash".into()));
        assert!(!d.join("new").exists() && read() == "one\n");

        let all = repo.stashes().unwrap();
        let messages: Vec<_> = all.iter().map(|s| s.message.as_str()).collect();
        assert_eq!(messages[0], "On main: with a new file");
        assert!(messages[1].starts_with("WIP on main: "));
        // The older one, and only it.
        assert!(repo.apply_stash(&all[1].oid, true).is_ok());
        assert_eq!(read(), "first\n");
        let left = repo.stashes().unwrap();
        // Not the ages, which go on.
        let oids = |all: &[Stash]| all.iter().map(|s| s.oid.clone()).collect::<Vec<_>>();
        assert_eq!(oids(&left), oids(&all[..1]));
        assert!(repo.drop_stash(&all[1].oid).is_err());
        let refused = "could not apply the stash: your changes in a are in its way: commit, stash, \
             or discard them first";
        assert_eq!(repo.apply_stash(&all[0].oid, true), Err(refused.into()));
        git(d, &["checkout", "-q", "."]);
        assert_eq!(
            repo.apply_stash(&all[0].oid, false),
            Ok(Applied::Done("applied the stash".into()))
        );
        assert!(d.join("new").exists());
        repo.drop_stash(&all[0].oid).unwrap();
        assert_eq!(repo.stashes().unwrap(), []);
    }

    #[test]
    fn no_stash_is_applied_over_conflicts() {
        let (dir, repo) = repo();
        let d = dir.path();
        for text in ["first\n", "second\n"] {
            std::fs::write(d.join("a"), text).unwrap();
            repo.stash("").unwrap();
        }
        std::fs::write(d.join("a"), "committed\n").unwrap();
        git(d, &["commit", "-qam", "committed"]);
        let all = repo.stashes().unwrap();
        assert_eq!(repo.apply_stash(&all[0].oid, true), Ok(Applied::Conflicts));
        let refused = "could not apply the stash: there are conflicts to resolve first";
        assert_eq!(repo.apply_stash(&all[1].oid, true), Err(refused.into()));
        assert_eq!(repo.stashes().unwrap().len(), 2, "both are kept");
    }

    #[test]
    fn a_stash_that_conflicts_is_taken_out_again() {
        let (dir, repo) = repo();
        let d = dir.path();
        let write = |name: &str, text: &str| {
            let at = d.join(name);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap()
        };
        let lines = "1\n2\n3\n4\n5\n6\n7\n8\n";
        for name in ["b", "gone", "mine", "other"] {
            write(name, lines);
        }
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "files"]);
        write("a", "stashed\n");
        write("b", &lines.replace('1', "one"));
        git(d, &["rm", "-q", "gone"]);
        write("added", "added\n");
        git(d, &["add", "added"]);
        for name in ["new", "in/a/dir", "in/kept"] {
            write(name, "new\n");
        }
        repo.stash("").unwrap();
        let oid = repo.stashes().unwrap().remove(0).oid;
        write("a", "committed\n");
        git(d, &["commit", "-qam", "committed"]);
        // Changes of its own that the stash goes along with, one in a file it changes too.
        write("b", &lines.replace('8', "eight"));
        git(d, &["add", "b"]);
        write("mine", "mine\n");
        let status = || git(d, &["status", "--porcelain", "--untracked-files=all"]);
        let before = (status(), git(d, &["diff", "HEAD"]));
        assert_eq!(repo.stash_applied(), None);
        assert_eq!(repo.apply_stash(&oid, true), Ok(Applied::Conflicts));
        let b = std::fs::read_to_string(d.join("b")).unwrap();
        assert!(b.starts_with("one") && b.ends_with("eight\n"));

        let applied = repo.stash_applied().unwrap();
        assert_eq!(applied.oid, oid);
        // One changed since is kept.
        write("in/kept", "changed\n");
        write("other", "changed\n");
        let said = "took the stash out again: it is still in Git > Stashes...";
        assert_eq!(repo.take_stash_out(&applied), Ok(said.into()));
        assert_eq!(status(), format!("{}\n M other\n?? in/kept", before.0));
        git(d, &["checkout", "-q", "other"]);
        assert_eq!(git(d, &["diff", "HEAD"]), before.1);
        assert!(!d.join("in/a").exists() && d.join("gone").exists());
        assert_eq!(repo.stashes().unwrap().len(), 1);

        // Not once something was committed, or the stash is dropped.
        assert!(repo.take_stash_out(&applied).is_err());
        std::fs::remove_file(d.join("in/kept")).unwrap();
        assert_eq!(repo.apply_stash(&oid, true), Ok(Applied::Conflicts));
        assert!(repo.stash_applied().is_some());
        repo.drop_stash(&oid).unwrap();
        assert_eq!(repo.stash_applied(), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_stash_git_stops_at_leaves_the_changes_where_they_were() {
        use std::os::unix::fs::PermissionsExt as _;
        if rustix::process::geteuid().is_root() {
            return;
        }
        let (dir, repo) = repo();
        let d = dir.path();
        std::fs::write(d.join("a"), "mine\n").unwrap();
        std::fs::write(d.join("new"), "n\n").unwrap();
        std::fs::create_dir(d.join("held")).unwrap();
        std::fs::write(d.join("held/one"), "1\n").unwrap();
        let may = |mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(d.join("held"), mode).unwrap();
        };
        may(0o555);
        let refused = repo.stash("");
        may(0o755);
        assert!(refused.unwrap_err().starts_with("could not stash: "));
        assert_eq!(repo.stashes().unwrap(), []);
        for (file, text) in [("a", "mine\n"), ("new", "n\n"), ("held/one", "1\n")] {
            assert_eq!(std::fs::read_to_string(d.join(file)).unwrap(), text);
        }
        assert_eq!(git(d, &["status", "--short"]), "M a\n?? held/\n?? new");
    }

    #[test]
    fn what_is_there_already_is_left_in_the_stash_when_the_rest_is_put_back() {
        let (dir, repo) = repo();
        let d = dir.path();
        let write = |file: &str, text: &str| std::fs::write(d.join(file), text).unwrap();
        let changed = || {
            write("a", "mine\n");
            write("new", "mine\n");
            write("other", "o\n");
            repo.set_aside("").unwrap()
        };
        let read = |file: &str| std::fs::read_to_string(d.join(file)).unwrap();
        let oid = changed();
        write("new", "theirs\n");
        let said = ", but for new: something else is in its place, and yours is in the stash \
                    (Git > Stashes...)";
        assert_eq!(repo.put_back(&oid), Ok(Back::Done(said.into())));
        let files = || ["a", "new", "other"].map(read);
        assert_eq!(files(), ["mine\n", "theirs\n", "o\n"]);
        assert_eq!(repo.stashes().unwrap().remove(0).oid, oid);
        repo.drop_stash(&oid).unwrap();

        // The same text is not lost.
        let oid = changed();
        write("new", "mine\n");
        assert_eq!(repo.put_back(&oid), Ok(Back::Done(String::new())));
        assert_eq!(files(), ["mine\n", "mine\n", "o\n"]);
        assert_eq!(repo.stashes().unwrap(), []);

        // So it is where a folder was, and when a file conflicts.
        std::fs::create_dir(d.join("in")).unwrap();
        for file in ["in/one", "in/two"] {
            write(file, "mine\n");
        }
        let oid = changed();
        write("in", "theirs\n");
        commit(d, "theirs\n");
        let said = ". in/one and 1 more are only there: something else is in their place";
        assert_eq!(repo.put_back(&oid), Ok(Back::Conflicts(said.into())));
        assert_eq!(repo.unmerged().unwrap(), [Path::new("a")]);
        assert_eq!(
            ["in", "new", "other"].map(read),
            ["theirs\n", "mine\n", "o\n"]
        );

        // Taking it out leaves what was there.
        let applied = repo.stash_applied().unwrap();
        assert_eq!(applied.oid, oid);
        repo.take_stash_out(&applied).unwrap();
        assert_eq!(["a", "in"].map(read), ["theirs\n", "theirs\n"]);
        assert_eq!(git(d, &["status", "--porcelain"]), "");
        assert_eq!(repo.stashes().unwrap().remove(0).oid, oid);
    }

    #[test]
    fn a_stash_that_deletes_what_was_changed_since_is_taken_out_again() {
        let (dir, repo) = repo();
        let d = dir.path();
        std::fs::remove_file(d.join("a")).unwrap();
        repo.stash("").unwrap();
        let oid = repo.stashes().unwrap().remove(0).oid;
        commit(d, "two\n");
        assert_eq!(repo.apply_stash(&oid, true), Ok(Applied::Conflicts));
        let applied = repo.stash_applied().unwrap();
        repo.take_stash_out(&applied).unwrap();
        assert_eq!(git(d, &["status", "--porcelain"]), "");
        assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "two\n");
    }

    #[test]
    fn a_stash_whose_conflicts_git_resolves_as_before_is_applied() {
        let (dir, repo) = repo();
        let d = dir.path();
        for key in ["rerere.enabled", "rerere.autoupdate"] {
            git(d, &["config", key, "true"]);
        }
        std::fs::write(d.join("a"), "stashed\n").unwrap();
        std::fs::write(d.join("new"), "n\n").unwrap();
        let oid = repo.set_aside("").unwrap();
        commit(d, "two\n");
        assert_eq!(repo.apply_stash(&oid, true), Ok(Applied::Conflicts));
        std::fs::write(d.join("a"), "both\n").unwrap();
        git(d, &["rerere"]);
        for back in [false, true] {
            git(d, &["reset", "-q", "--hard"]);
            let _ = std::fs::remove_file(d.join("new"));
            if back {
                let said = ", their conflicts resolved as before: they are in the stash too";
                assert_eq!(repo.put_back(&oid), Ok(Back::Done(said.into())));
            } else {
                let said = "applied the stash, its conflicts resolved as before, and kept it";
                let done = repo.apply_stash(&oid, true);
                assert_eq!(done, Ok(Applied::Done(said.into())));
            }
            assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "both\n");
            assert!(d.join("new").exists());
            assert_eq!(repo.stashes().unwrap().len(), 1);
        }
    }

    #[test]
    fn another_stash_applied_since_is_not_taken_for_the_one_applied_here() {
        let (dir, repo) = repo();
        let d = dir.path();
        let lines = "1\n2\n3\n4\n5\n6\n7\n8\n";
        std::fs::write(d.join("a"), lines).unwrap();
        git(d, &["commit", "-qam", "lines"]);
        let stash = |line: &str| {
            std::fs::write(d.join("a"), lines.replace('4', line)).unwrap();
            repo.stash(line).unwrap();
            repo.stashes().unwrap().remove(0).oid
        };
        let (first, second) = (stash("first"), stash("second"));
        std::fs::write(d.join("a"), lines.replace('4', "mine")).unwrap();
        git(d, &["commit", "-qam", "mine"]);
        let oid = || repo.stash_applied().map(|applied| applied.oid);
        assert_eq!(repo.apply_stash(&first, true), Ok(Applied::Conflicts));
        assert_eq!(oid(), Some(first.clone()));
        // Once that is dealt with, the other one in a terminal.
        git(d, &["reset", "-q", "--hard"]);
        assert!(repo.git(&["stash", "apply", &second]).is_err());
        assert!(!repo.unmerged().unwrap().is_empty());
        assert_eq!(oid(), None);

        // In a file renamed since, which the stash has under its old name.
        git(d, &["reset", "-q", "--hard"]);
        git(d, &["mv", "a", "b"]);
        git(d, &["commit", "-qm", "rename"]);
        assert_eq!(repo.apply_stash(&first, true), Ok(Applied::Conflicts));
        assert_eq!(repo.unmerged().unwrap(), [PathBuf::from("b")]);
        assert_eq!(oid(), Some(first));
    }

    #[test]
    fn a_stash_is_not_applied_in_part() {
        let (dir, repo) = repo();
        let d = dir.path();
        std::fs::write(d.join("a"), "mine\n").unwrap();
        for name in ["new", "other"] {
            std::fs::write(d.join(name), "n\n").unwrap();
        }
        repo.stash("").unwrap();
        let stash = repo.stashes().unwrap().remove(0).oid;
        let refused = || repo.apply_stash(&stash, true).unwrap_err();
        std::fs::write(d.join("other"), "again\n").unwrap();
        let one = "something is where its untracked other goes: move or delete it";
        assert!(refused().ends_with(one), "{}", refused());
        std::fs::write(d.join("new"), "again\n").unwrap();
        assert!(refused().contains("untracked new and 1 more go: "));
        assert_eq!(git(d, &["status", "--porcelain"]), "?? new\n?? other");
        for name in ["new", "other"] {
            std::fs::remove_file(d.join(name)).unwrap();
        }
        assert!(matches!(
            repo.apply_stash(&stash, true),
            Ok(Applied::Done(_))
        ));
        assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "mine\n");

        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q"]);
        std::fs::write(dir.path().join("a"), "one\n").unwrap();
        let empty = Repo::discover(dir.path()).unwrap();
        let why = "a stash is made on a commit, and there is none yet";
        assert_eq!(empty.stash(""), Err(format!("could not stash: {why}")));
    }

    #[test]
    fn the_last_commit_is_undone() {
        let (dir, repo) = repo();
        let d = dir.path();
        std::fs::write(d.join("new"), "n\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "add new", "-m", "why"]);
        let last = git(d, &["rev-parse", "HEAD"]);
        // Changes that are not committed stay as they are.
        std::fs::write(d.join("a"), "mine\n").unwrap();
        let said = format!(
            "undid the last commit, which was {}: its changes are staged",
            &last[..8]
        );
        let undone = repo.undo_commit(&last);
        assert_eq!(undone, Ok((said, "add new\n\nwhy".into())));
        assert_eq!(git(d, &["status", "--porcelain"]), "M a\nA  new");
        assert!(repo.undo_commit(&last).is_err(), "only the last one");

        let refused = |repo: &Repo| repo.undo_commit(&repo.head_id().unwrap()).unwrap_err();
        assert!(refused(&repo).ends_with("there is none before it. Amend replaces it"));
        git(d, &["checkout", "-q", "-b", "side"]);
        git(d, &["commit", "-qm", "new again"]);
        git(d, &["checkout", "-q", "main"]);
        git(d, &["merge", "-q", "--no-ff", "--no-edit", "side"]);
        assert!(refused(&repo).contains("it is a merge"));
    }

    #[test]
    fn a_branch_is_reset_to_a_commit() {
        let (dir, repo) = repo();
        let d = dir.path();
        commit(d, "two\n");
        git(d, &["branch", "kept"]);
        commit(d, "three\n");
        let at = |rev: &str| git(d, &["rev-parse", rev]);
        let (first, second, third) = (at("HEAD~2"), at("HEAD~1"), at("HEAD"));
        let left = |commits, alone| {
            Ok(Left {
                branch: Some("main".into()),
                at: at("HEAD"),
                commits,
                alone,
            })
        };
        let reset = |rev: &str, keep| repo.reset_to(rev, keep, &repo.left_by(rev).unwrap());
        // The second is on `kept` too.
        assert_eq!(repo.left_by(&first), left(2, 1));
        assert_eq!(repo.left_by(&second), left(1, 1));
        assert_eq!(repo.left_by(&third), left(0, 0));
        assert!(repo.left_by("--all").is_err());

        let said = reset(&second, true).unwrap();
        assert_eq!(
            said,
            format!("reset to {}, was at {}", &second[..8], &third[..8])
        );
        assert_eq!(at("main"), second);
        assert_eq!(git(d, &["diff", "--cached", "--name-only"]), "a");
        assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "three\n");
        // What is not committed is not lost.
        let refused = reset(&first, false).unwrap_err();
        assert!(refused.contains("would be lost"), "{refused}");
        assert_eq!(at("main"), second);
        git(d, &["checkout", "-q", "HEAD", "--", "a"]);
        std::fs::write(d.join("b"), "mine\n").unwrap();
        reset(&first, false).unwrap();
        assert_eq!(at("main"), first);
        assert_eq!(git(d, &["status", "--porcelain"]), "?? b");
        assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "one\n");
        // Nor is what is staged and nowhere else, in a file no commit changed.
        git(d, &["add", "b"]);
        std::fs::remove_file(d.join("b")).unwrap();
        let refused = reset(&third, false).unwrap_err();
        assert!(refused.contains("staged of b"), "{refused}");
        assert_eq!(at("main"), first);
        git(d, &["checkout", "-q", "--", "b"]);
        std::fs::write(d.join("a"), "staged\n").unwrap();
        git(d, &["add", "a"]);
        std::fs::write(d.join("a"), "one\n").unwrap();
        let refused = reset(&third, false).unwrap_err();
        assert!(refused.contains("staged of a"), "{refused}");
        assert_eq!(git(d, &["show", ":a"]), "staged");
        git(d, &["reset", "-q", "--", "a"]);
        // Forward too.
        reset(&third, false).unwrap();
        assert_eq!(at("main"), third);

        // Only the branch that was asked about, as it was then.
        let asked = repo.left_by(&first).unwrap();
        git(d, &["switch", "-q", "kept"]);
        let refused = repo.reset_to(&first, false, &asked).unwrap_err();
        assert!(
            refused.ends_with("main is not checked out any more"),
            "{refused}"
        );
        git(d, &["switch", "-q", "--detach"]);
        let detached = repo.left_by(&first).unwrap();
        assert_eq!(detached.branch, None);
        git(d, &["switch", "-q", "main"]);
        let refused = repo.reset_to(&first, false, &detached).unwrap_err();
        assert!(refused.ends_with("main is checked out now"), "{refused}");
        commit(d, "four\n");
        let refused = repo.reset_to(&first, false, &asked).unwrap_err();
        let said = format!("it is not at {} any more", &third[..8]);
        assert!(refused.ends_with(&said), "{refused}");

        std::fs::write(d.join(".git/MERGE_HEAD"), &first).unwrap();
        let refused = reset(&first, true).unwrap_err();
        assert!(refused.ends_with("a merge is in progress"), "{refused}");
    }

    #[test]
    fn tags_are_made_and_deleted() {
        let (dir, repo) = repo();
        let d = dir.path();
        git(d, &["config", "tag.gpgSign", "true"]);
        let at = git(d, &["rev-parse", "HEAD"]);
        let short = &at[..8];
        assert_eq!(
            repo.create_tag("v1", &at),
            Ok(format!("made tag v1 at {short}"))
        );
        assert_eq!(git(d, &["rev-parse", "v1"]), at);
        let again = repo.create_tag("v1", &at).unwrap_err();
        assert!(again.contains("already exists"), "{again}");
        for name in ["", "-d", "a b", "x..y"] {
            assert!(repo.create_tag(name, &at).is_err(), "{name}");
        }
        assert!(repo.create_tag("v2", "-d").is_err());
        let said = repo.delete_tag("v1").unwrap();
        assert!(said.starts_with("deleted tag v1, which was at "), "{said}");
        assert_eq!(git(d, &["tag"]), "");
        assert!(repo.delete_tag("v1").is_err());
    }
}
