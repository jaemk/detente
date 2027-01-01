//! Repository access through the `git` executable (ARCH-2).

use std::collections::BTreeSet;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;

use crate::branches::Switched;
use crate::remotes::commits;
use crate::wait::{CANCELLED, Wait, is_progress, sends, transferred};

/// A failed `git` command, or a file that was not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// The arguments after `git`; `read FILE` for a file ([`Error::unread`]), and empty when the
    /// message says it all.
    pub command: String,
    pub message: String,
}

impl Error {
    /// Whether the command was ended by its [`Wait`]. What was said by then follows in the message.
    pub(crate) fn cancelled(&self) -> bool {
        self.message.lines().next() == Some(CANCELLED)
    }

    /// The error for `file`, which was not read.
    pub(crate) fn unread(file: impl fmt::Display, message: impl Into<String>) -> Error {
        Error {
            command: format!("read {file}"),
            message: message.into(),
        }
    }

    /// [`Error::unread`] for what the system said.
    pub(crate) fn unread_as(file: impl fmt::Display, error: &std::io::Error) -> Error {
        use std::io::ErrorKind;

        let message = match error.kind() {
            ErrorKind::NotFound => "no such file".into(),
            ErrorKind::IsADirectory => "a folder, not a file".into(),
            _ => crate::files::said(error),
        };
        Error::unread(file, message)
    }

    /// Whether git, stopping for conflicts, resolved some as they were before and staged them
    /// (`rerere.autoupdate`).
    pub fn resolved_as_before(&self) -> bool {
        (self.message.lines())
            .any(|l| l.starts_with("Staged '") && l.ends_with("' using previous resolution."))
    }

    /// Whether git did not begin for changes that are not committed: it would write over some, or
    /// takes none along.
    pub(crate) fn of_changes_in_the_way(&self) -> bool {
        [
            "would be overwritten",
            "You have unstaged changes",
            "index contains uncommitted changes",
        ]
        .iter()
        .any(|why| self.message.contains(why))
    }

    /// The error `git cat-file blob REV:FILE` gave, naming `file` and `rev` plainly when one is missing.
    pub(crate) fn unread_at(self, rev: &str, file: impl fmt::Display) -> Error {
        let is = |what: &str| self.message.contains(what);
        if is("invalid object name") {
            Error::unread(file, format!("no revision {rev}"))
        } else if is("does not exist in") || is("exists on disk, but not in") {
            Error::unread(file, format!("no such file in {rev}"))
        } else if is(": bad file") {
            Error::unread(file, format!("not a file in {rev}"))
        } else {
            self
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.command.strip_prefix("read ") {
            _ if self.command.is_empty() => f.write_str(&self.message),
            Some(file) => write!(f, "{file}: {}", self.message),
            None => write!(f, "git {}: {}", self.command, self.message),
        }
    }
}

impl std::error::Error for Error {}

/// The ref holding the last review snapshot (WORKSP-9).
/// Under `refs/worktree/`, each linked work tree of a repository has its own.
pub const REVIEWED_REF: &str = "refs/worktree/detente/reviewed";

/// The message of the error for a file whose name git gave is not UTF-8.
pub const LOST_NAME: &str = "its name is not UTF-8, for git in a shell only";

/// Whether the name git gave for `path` was not UTF-8: it is not where that says, and another file
/// can be.
pub(crate) fn has_lost_name(path: &Path) -> bool {
    path.to_string_lossy().contains(char::REPLACEMENT_CHARACTER)
}

/// The message of the error for a file read as text that is not UTF-8.
pub const NOT_TEXT: &str = "not UTF-8 text";

/// A work tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    root: PathBuf,
}

/// The three index stages of an unmerged text file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stages {
    /// The merge base's version; empty when both sides added the file.
    pub base: String,
    pub ours: String,
    pub theirs: String,
}

/// The side of a conflict [`Repo::keep`] keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    Ours,
    Theirs,
}

/// A path of the work tree as [`Repo::read_unmerged`] found it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Tree {
    Absent,
    File {
        bytes: Vec<u8>,
        executable: bool,
    },
    Link(PathBuf),
    /// A directory, as a submodule's is: it is left as it is.
    Directory,
}

/// An unmerged path as it was: what [`Repo::restore_unmerged`] puts back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unmerged {
    path: PathBuf,
    /// The mode, object, and stage of each entry the index had.
    entries: Vec<(String, String, u8)>,
    tree: Tree,
}

fn is_executable(meta: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        false
    }
}

fn set_executable(at: &Path, executable: bool) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(at)?.permissions().mode();
        let mode = if executable {
            mode | 0o111
        } else {
            mode & !0o111
        };
        std::fs::set_permissions(at, std::fs::Permissions::from_mode(mode))
    }
    #[cfg(not(unix))]
    {
        let _ = (at, executable);
        Ok(())
    }
}

fn make_link(target: &Path, at: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, at)
    }
    #[cfg(not(unix))]
    {
        std::fs::write(at, target.to_string_lossy().as_bytes())
    }
}

/// What is checked out, as [`Repo::status_and_head`] reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Head {
    /// The branch; `None` when detached.
    pub branch: Option<String>,
    /// The commit checked out, abbreviated, when detached.
    pub commit: Option<String>,
    /// The branch's upstream, when it has one.
    pub upstream: Option<String>,
    /// Whether the upstream is gone: deleted on the remote, as of the last fetch that pruned it.
    pub gone: bool,
    /// Commits on the branch and not its upstream, and the other way.
    pub ahead: usize,
    pub behind: usize,
    /// Whether those are not known: it is a pull request's branch, which nothing here fetched or
    /// pushed yet.
    pub uncounted: bool,
    /// Whether both have some, and all of the upstream's were once the branch's: it was amended,
    /// rebased, or reset since, and has to be pushed with force.
    pub replaced: bool,
}

impl Head {
    /// Reads the branch line of `git status --porcelain=v1 --branch`, after its `## `:
    /// `main...origin/main [ahead 1, behind 2]`, `fix...origin/fix [gone]`, `main`,
    /// `No commits yet on main`, or `HEAD (no branch)`.
    fn parse(line: &str) -> Head {
        let line = line.trim_end();
        if line == "HEAD (no branch)" {
            return Head::default();
        }
        for unborn in ["No commits yet on ", "Initial commit on "] {
            if let Some(branch) = line.strip_prefix(unborn) {
                return Head {
                    branch: Some(branch.to_owned()),
                    ..Head::default()
                };
            }
        }
        let (refs, counts) = match line.split_once(" [") {
            Some((refs, counts)) => (refs, counts.trim_end_matches(']')),
            None => (line, ""),
        };
        let (branch, upstream) = match refs.split_once("...") {
            Some((branch, upstream)) => (branch, Some(upstream)),
            None => (refs, None),
        };
        // Said so when there is a branch here of the same name: `them/fix`, of remote `them`.
        let upstream = upstream.map(|name| name.strip_prefix("remotes/").unwrap_or(name));
        let count = |word: &str| {
            counts
                .split(", ")
                .find_map(|part| part.strip_prefix(word)?.trim().parse().ok())
                .unwrap_or(0)
        };
        Head {
            branch: Some(branch.to_owned()),
            commit: None,
            upstream: upstream.map(str::to_owned),
            gone: counts == "gone",
            ahead: count("ahead "),
            behind: count("behind "),
            uncounted: false,
            replaced: false,
        }
    }
}

/// Where a branch stands beside the commit it is to be checked out at ([`Repo::stands`]).
pub(crate) enum Stands {
    /// There is no such branch.
    Missing,
    /// It has the commit, and this many over it.
    Has(usize),
    /// It can move forward to the commit, by this many, from this one.
    Behind(usize, String),
}

/// The start of a whole hash.
pub(crate) fn short(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

/// What a work tree has, each from its root and sorted.
#[derive(Debug, Default)]
pub struct WorkTreeFiles {
    /// The files, and the submodules.
    pub files: Vec<PathBuf>,
    /// The directories that are repositories of their own: submodules, and others not added.
    pub repositories: Vec<PathBuf>,
}

/// The path git printed as `bytes`.
fn path_of(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

/// The paths git printed as `out`, each ended by a NUL.
fn paths_in(out: &[u8]) -> impl Iterator<Item = PathBuf> + '_ {
    (out.split(|b| *b == 0))
        .filter(|path| !path.is_empty())
        .map(path_of)
}

/// A commit, as [`Repo::commit`] reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    /// The abbreviated hash.
    pub hash: String,
    /// The whole hash.
    pub id: String,
    pub author: String,
    /// When it was authored, in seconds since the Unix epoch.
    pub time: i64,
    /// The whole message, without trailing blank lines.
    pub message: String,
    /// Whether the history of a shallow clone starts at it, so that all its files are as added.
    pub cut: bool,
}

impl Commit {
    /// The format git is to print a commit in for [`Commit::read`].
    pub(crate) const FORMAT: &str = "--format=%h%n%H%n%an%n%at%n%B";

    /// The commit git printed as `out`, in [`Commit::FORMAT`].
    pub(crate) fn read(out: &str) -> Option<Commit> {
        let mut parts = out.splitn(5, '\n');
        let (hash, id) = (parts.next()?, parts.next()?);
        let (author, time) = (parts.next()?, parts.next()?);
        Some(Commit {
            hash: hash.to_owned(),
            id: id.to_owned(),
            author: author.to_owned(),
            time: time.parse().ok()?,
            message: parts.next()?.trim_end().to_owned(),
            cut: false,
        })
    }

    /// The message's first line.
    pub fn subject(&self) -> &str {
        self.message.lines().next().unwrap_or_default()
    }
}

/// A branch or commit, as [`Repo::branches`] and [`Repo::log`] list them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    /// What git takes: a branch's short name (`main`, `origin/main`) or a commit's short hash.
    pub name: String,
    /// The subject of the commit it names.
    pub subject: String,
}

/// Revisions from `out`, one per line as `NAME NUL SUBJECT`.
pub(crate) fn revisions(out: &[u8]) -> Vec<Revision> {
    String::from_utf8_lossy(out)
        .lines()
        .filter_map(|line| {
            let (name, subject) = line.split_once('\0')?;
            Some(Revision {
                name: name.to_owned(),
                subject: subject.to_owned(),
            })
        })
        .collect()
}

/// Whether `base` is `rev`'s first parent as written (`REV^`, `REV^1`, `REV~`, `REV~1`): a diff
/// from it shows the commit `rev`.
pub fn is_parent_of(base: &str, rev: &str) -> bool {
    base.strip_prefix(rev)
        .is_some_and(|suffix| matches!(suffix, "^" | "^1" | "~" | "~1"))
}

impl Repo {
    /// The work tree containing `dir`.
    pub fn discover(dir: &Path) -> Result<Repo, Error> {
        let args = ["rev-parse", "--show-toplevel"];
        let mut git = git_command();
        let out = output(git.args(args).current_dir(dir), None);
        let out = out.map_err(|e| not_run(dir, "rev-parse", &e))?;
        if String::from_utf8_lossy(&out.stderr).contains(NO_REPOSITORY) {
            return Err(Error {
                command: String::new(),
                message: "not in a git repository".into(),
            });
        }
        if String::from_utf8_lossy(&out.stderr).contains("must be run in a work tree") {
            return Err(Error {
                command: String::new(),
                message:
                    "a bare repository, or a `.git` folder, has no files to show: open a work \
                          tree of it (`git worktree add`)"
                        .into(),
            });
        }
        let out = finish(dir, args.join(" "), out)?;
        let root = String::from_utf8_lossy(&out).trim_end().to_owned();
        Ok(Repo {
            root: PathBuf::from(root),
        })
    }

    /// Whether `dir` is a directory with no repository in it or above it. One that cannot be
    /// read, or holds a repository git refuses, is not: [`Repo::discover`] says why.
    pub fn is_outside(dir: &Path) -> bool {
        std::fs::canonicalize(dir)
            .is_ok_and(|dir| dir.is_dir() && !dir.ancestors().any(|d| d.join(".git").exists()))
    }

    /// The work tree at `root`, taken as it is: nothing runs git to check it.
    pub fn at(root: impl Into<PathBuf>) -> Repo {
        Repo { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn git(&self, args: &[&str]) -> Result<Vec<u8>, Error> {
        run(&self.root, args)
    }

    /// [`Self::git`] for a command that may take long, which the [`Wait`] it is part of can end.
    pub(crate) fn git_long(&self, args: &[&str]) -> Result<Vec<u8>, Error> {
        match Wait::current() {
            Some(wait) => run_long(&self.root, args, &[], &wait),
            None => self.git(args),
        }
    }

    /// [`Self::git_long`] with `input` on its standard input.
    pub(crate) fn git_long_with(&self, args: &[&str], input: &[u8]) -> Result<Vec<u8>, Error> {
        match Wait::current() {
            Some(wait) => run_long(&self.root, args, input, &wait),
            None => self.git_with(args, &[], input),
        }
    }

    /// Runs `git grep`-like `args`, where exit status 1 means no matches.
    pub(crate) fn grep(&self, args: &[&str]) -> Result<Vec<u8>, Error> {
        match run(&self.root, args) {
            Err(e) if e.message.is_empty() => Ok(Vec::new()),
            other => other,
        }
    }

    /// `rev` when it can be passed to git as a revision: a value starting with `-` would be
    /// read as an option (`--output=FILE` writes a file, `git grep -O CMD` runs one).
    pub(crate) fn revision<'a>(&self, command: &str, rev: &'a str) -> Result<&'a str, Error> {
        if rev.is_empty() || rev.starts_with('-') {
            return Err(Error {
                command: format!("{command} {rev}"),
                message: "not a revision".into(),
            });
        }
        Ok(rev)
    }

    /// The full id of the commit checked out; none before the first one.
    pub fn head_id(&self) -> Option<String> {
        let out = self.git(&["rev-parse", "--verify", "-q", "HEAD"]).ok()?;
        Some(String::from_utf8_lossy(&out).trim().to_owned())
    }

    /// The branch checked out, also before its first commit; `None` when none is.
    pub fn branch(&self) -> Option<String> {
        let out = self.git(&["symbolic-ref", "--short", "-q", "HEAD"]).ok()?;
        Some(String::from_utf8_lossy(&out).trim().to_owned())
    }

    /// The files of the work tree that differ from the index or `HEAD`, untracked ones
    /// included, each with whether it is new (untracked or added). Both names of a rename are
    /// listed; a repository inside the work tree is not.
    pub fn changed_files(&self) -> Result<Vec<(PathBuf, bool)>, Error> {
        let out = self.git(&[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--no-renames",
        ])?;
        Ok((out.split(|b| *b == 0))
            .filter_map(|entry| {
                let (marks, path) = (entry.get(..2)?, entry.get(3..)?);
                (!path.ends_with(b"/")).then(|| {
                    let path = PathBuf::from(String::from_utf8_lossy(path).into_owned());
                    (path, matches!(marks, b"??" | b"A "))
                })
            })
            .collect())
    }

    /// The files that differ between commits `old` and `new`, renamed ones by both names.
    pub fn files_between(&self, old: &str, new: &str) -> Result<Vec<PathBuf>, Error> {
        let args = ["diff", "--name-only", "-z", "--no-renames", old, new, "--"];
        Ok((self.git(&args)?.split(|b| *b == 0))
            .filter(|path| !path.is_empty())
            .map(|path| PathBuf::from(String::from_utf8_lossy(path).into_owned()))
            .collect())
    }

    /// The full hash of the commit `rev` names.
    pub fn commit_hash(&self, rev: &str) -> Result<String, String> {
        let rev = (self.revision("rev-parse", rev)).map_err(|e| e.to_string())?;
        let spec = format!("{rev}^{{commit}}");
        let out = self
            .git(&["rev-parse", "--verify", "-q", "--end-of-options", &spec])
            .map_err(|_| format!("{rev} is not a commit"))?;
        Ok(String::from_utf8_lossy(&out).trim().to_owned())
    }

    /// The commit `rev` names: its abbreviated hash and message.
    pub fn commit(&self, rev: &str) -> Option<Commit> {
        let out = self
            .git(&[
                "show",
                "-s",
                "--no-show-signature",
                Commit::FORMAT,
                "--end-of-options",
                rev,
            ])
            .ok()?;
        let mut commit = Commit::read(&String::from_utf8_lossy(&out))?;
        commit.cut = self.shallow().contains(&commit.id);
        Some(commit)
    }

    /// The local and remote-tracking branches, most recently committed to first; a remote's
    /// `HEAD` is left out.
    pub fn branches(&self) -> Result<Vec<Revision>, Error> {
        let out = self.git(&[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname:short)%00%(subject)%00%(symref)",
            "refs/heads",
            "refs/remotes",
        ])?;
        let branches = String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|line| {
                let (rest, symref) = line.rsplit_once('\0')?;
                let (name, subject) = rest.split_once('\0')?;
                symref.is_empty().then(|| Revision {
                    name: name.to_owned(),
                    subject: subject.to_owned(),
                })
            })
            .collect();
        Ok(branches)
    }

    /// The last `count` commits of `HEAD`, newest first; none before the first commit.
    pub fn log(&self, count: usize) -> Result<Vec<Revision>, Error> {
        if !self.has_commit("HEAD") {
            return Ok(Vec::new());
        }
        let count = format!("-n{count}");
        let out = self.git(&[
            "log",
            &count,
            "--no-show-signature",
            "--format=%h%x00%s",
            "HEAD",
        ])?;
        Ok(revisions(&out))
    }

    /// The best common ancestor of `a` and `b`, as a full hash.
    pub fn merge_base(&self, a: &str, b: &str) -> Result<String, Error> {
        let a = self.revision("merge-base", a)?;
        let b = self.revision("merge-base", b)?;
        let out = self.git(&["merge-base", "--end-of-options", a, b])?;
        Ok(String::from_utf8_lossy(&out).trim().to_owned())
    }

    /// The files that would conflict if commit `from` were merged into commit `into`, by path.
    /// None too when git cannot tell: before 2.38, or for commits with nothing in common.
    pub fn conflicting(&self, into: &str, from: &str) -> Result<Vec<String>, Error> {
        let merged = self.merged(into, from)?;
        Ok(merged.map(|(_, conflicts)| conflicts).unwrap_or_default())
    }

    /// The tree commit `from` merged into commit `into` makes, touching no file, and the files
    /// that conflict in it, by path. `None` when git cannot tell ([`Repo::conflicting`]).
    pub(crate) fn merged(
        &self,
        into: &str,
        from: &str,
    ) -> Result<Option<(String, Vec<String>)>, Error> {
        let into = self.revision("merge-tree", into)?;
        let from = self.revision("merge-tree", from)?;
        let args = [
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            "-z",
            into,
            from,
        ];
        let out = git_at(&self.root)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| not_run(&self.root, "merge-tree", &e))?;
        // 1 is a merge with conflicts: the tree it made, then the files.
        if !matches!(out.status.code(), Some(0 | 1)) {
            return Ok(None);
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut parts = text.split('\0').filter(|part| !part.trim().is_empty());
        let tree = parts.next().map(|tree| tree.trim().to_owned());
        Ok(tree.map(|tree| (tree, parts.map(str::to_owned).collect())))
    }

    /// Switches the work tree to branch `branch` at commit `oid`, a pull request's head: one made
    /// there when there is none, and one that is behind it moved forward to it. A branch with
    /// commits over it stays where it is, and one that lacks some of its commits too is left
    /// alone and the switch refused. Changes in the work tree carry over, unless that would lose
    /// some.
    pub fn check_out(&self, branch: &str, oid: &str) -> Result<Switched, Error> {
        let (stands, oid) = self.stands(branch, oid)?;
        let on = self.on_branch(&format!("refs/heads/{branch}"));
        if let Some(folder) = self.elsewhere(branch).filter(|_| !on) {
            return Ok(Switched::InFolder(folder));
        }
        let done = match (&stands, on) {
            (Stands::Missing, _) => self.git(&["switch", "--create", branch, &oid]),
            (Stands::Has(_), true) => Ok(Vec::new()),
            (Stands::Has(_), false) => self.git(&["switch", "--no-guess", branch]),
            // The branch and the work tree move together, or neither does.
            (Stands::Behind(..), true) => {
                self.git(&["merge", "--quiet", "--ff-only", "--no-autostash", &oid])
            }
            (Stands::Behind(..), false) => self.git(&["switch", "--force-create", branch, &oid]),
        };
        match done {
            Err(error) if error.message.contains("would be overwritten") => {
                return Ok(Switched::WouldLose);
            }
            done => done?,
        };
        let to = short(&oid);
        Ok(Switched::Done(match stands {
            Stands::Missing => format!("made branch {branch} at {to} and switched to it"),
            Stands::Has(0) if on => format!("already on branch {branch}"),
            Stands::Has(0) => format!("switched to branch {branch}"),
            Stands::Has(over) => {
                let at = if on { "on" } else { "switched to" };
                let over = commits(over);
                format!("{at} branch {branch}, which has {over} the pull request does not")
            }
            Stands::Behind(by, was) => {
                let (by, was) = (commits(by), short(&was));
                let moved = match on {
                    true => format!("moved {branch}"),
                    false => format!("switched to branch {branch} and moved it"),
                };
                format!("{moved} forward {by} to {to}: it was at {was}")
            }
        }))
    }

    /// Where `branch` stands beside commit `oid`, and that commit's full id. An error when each has
    /// commits the other does not, and for what git does not take as a branch's name.
    pub(crate) fn stands(&self, branch: &str, oid: &str) -> Result<(Stands, String), Error> {
        let branch = self.revision("switch", branch)?;
        let oid = self.revision("switch", oid)?;
        self.git(&["check-ref-format", "--branch", branch])?;
        let full = format!("refs/heads/{branch}");
        let text = |out: Vec<u8>| String::from_utf8_lossy(&out).trim().to_owned();
        let at = ["rev-parse", "--verify", "-q", "--end-of-options", &full];
        let at = self.git(&at).ok().map(text);
        let wanted = text(self.git(&["rev-parse", "--verify", "--end-of-options", oid])?);
        let Some(at) = at else {
            return Ok((Stands::Missing, wanted));
        };
        let range = format!("{at}...{wanted}");
        let out = text(self.git(&["rev-list", "--left-right", "--count", &range, "--"])?);
        let mut counts = out.split_whitespace().map(|n| n.parse().unwrap_or(0));
        let (own, lacks) = (counts.next().unwrap_or(0), counts.next().unwrap_or(0));
        match (own, lacks) {
            (own, 0) => Ok((Stands::Has(own), wanted)),
            (0, lacks) => Ok((Stands::Behind(lacks, at), wanted)),
            (own, lacks) => Err(Error {
                command: String::new(),
                message: format!(
                    "branch {branch} has {} the pull request does not, yours or ones its author \
                     replaced since, and lacks {} of it. It is left at {}: rename or delete it to \
                     check the pull request out anew",
                    commits(own),
                    commits(lacks),
                    short(&at)
                ),
            }),
        }
    }

    /// Whether `rev` names a commit.
    pub fn has_commit(&self, rev: &str) -> bool {
        let spec = format!("{rev}^{{commit}}");
        let args = ["rev-parse", "--verify", "-q", "--end-of-options", &spec];
        self.git_with(&args, &[no_lazy_fetch()], &[]).is_ok()
    }

    /// The files of the work tree (tracked, and untracked but not ignored), or of the commit
    /// `rev`, sorted, relative to the root.
    pub fn files(&self, rev: Option<&str>) -> Result<Vec<PathBuf>, Error> {
        let Some(rev) = rev else {
            return Ok(self.files_and_repositories()?.files);
        };
        let rev = self.revision("ls-tree", rev)?;
        let args = ["ls-tree", "-r", "-z", "--name-only", "--full-tree", rev];
        let files: BTreeSet<PathBuf> = paths_in(&self.git(&args)?).collect();
        Ok(files.into_iter().collect())
    }

    /// The files of the work tree, as [`Self::files`], and the repositories in it.
    pub fn files_and_repositories(&self) -> Result<WorkTreeFiles, Error> {
        let args = [
            "ls-files",
            "-z",
            "-t",
            "--stage",
            "--cached",
            "--others",
            "--exclude-standard",
        ];
        let out = self.git(&args)?;
        let (mut files, mut repositories) = (BTreeSet::new(), BTreeSet::new());
        // Each entry tagged: `? path` when it is not tracked, else `H mode blob stage<TAB>path`.
        // `S` ones are outside a sparse checkout, not in the work tree.
        for entry in out.split(|b| *b == 0) {
            let (tag, entry) = entry.split_at_checked(2).unwrap_or_default();
            let path = match tag {
                b"" | b"S " => continue,
                b"? " => entry,
                _ => entry.splitn(2, |b| *b == b'\t').nth(1).unwrap_or_default(),
            };
            // One not added is listed as its directory (`sub/`), and is no file of this one.
            let nested = tag == b"? " && path.ends_with(b"/");
            let path = path_of(path.strip_suffix(b"/").unwrap_or(path));
            if nested || entry.starts_with(b"160000 ") && tag != b"? " {
                repositories.insert(path.clone());
            }
            if !nested {
                files.insert(path);
            }
        }
        // Tracked files removed from the work tree are not there to open.
        for gone in paths_in(&self.git(&["ls-files", "-z", "--deleted"])?) {
            files.remove(&gone);
            repositories.remove(&gone);
        }
        Ok(WorkTreeFiles {
            files: files.into_iter().collect(),
            repositories: repositories.into_iter().collect(),
        })
    }

    /// The work tree's changed files, from the root, each with a mark: `M` modified, `A` added,
    /// `D` deleted, `R` renamed (the new path), `?` untracked, `U` unmerged. Staged and
    /// unstaged changes are not told apart.
    pub fn status(&self) -> Result<std::collections::BTreeMap<PathBuf, char>, Error> {
        self.status_and_head().map(|(marks, _)| marks)
    }

    /// [`Self::status`], with the branch checked out, read by the same `git status`.
    pub fn status_and_head(
        &self,
    ) -> Result<(std::collections::BTreeMap<PathBuf, char>, Head), Error> {
        let out = self.git(&[
            "status",
            "--porcelain=v1",
            "--branch",
            "-z",
            "--untracked-files=all",
        ])?;
        let mut marks = std::collections::BTreeMap::new();
        let mut head = Head::default();
        let mut entries = out.split(|b| *b == 0).filter(|e| !e.is_empty());
        while let Some(entry) = entries.next() {
            if let Some(line) = entry.strip_prefix(b"## ") {
                head = Head::parse(&String::from_utf8_lossy(line));
                if head.branch.is_none() {
                    head.commit = self
                        .git(&["rev-parse", "--short", "HEAD"])
                        .ok()
                        .map(|out| String::from_utf8_lossy(&out).trim().to_owned());
                }
                continue;
            }
            let (Some(&x), Some(&y), Some(path)) = (entry.first(), entry.get(1), entry.get(3..))
            else {
                continue;
            };
            let (x, y) = (x as char, y as char);
            if matches!(x, 'R' | 'C') || matches!(y, 'R' | 'C') {
                // The source path follows: a rename staged, or one in the work tree of a file
                // added with `git add -N`.
                entries.next();
            }
            let mark = match (x, y) {
                ('?', '?') => '?',
                ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D') => 'U',
                ('R', _) | (_, 'R') => 'R',
                ('A', _) | ('C', _) => 'A',
                ('D', _) | (_, 'D') => 'D',
                _ => 'M',
            };
            marks.insert(
                PathBuf::from(String::from_utf8_lossy(path).into_owned()),
                mark,
            );
        }
        self.add_pull_upstream(&mut head);
        head.replaced = head.ahead > 0 && head.behind > 0 && self.replaces_its_own(&head);
        Ok((marks, head))
    }

    /// Paths with unmerged index entries, relative to the root.
    pub fn unmerged(&self) -> Result<Vec<PathBuf>, Error> {
        let out = self.git(&["diff", "--name-only", "--diff-filter=U", "-z"])?;
        Ok(out
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| PathBuf::from(String::from_utf8_lossy(p).into_owned()))
            .collect())
    }

    /// Whether `path`, relative to the root, is unmerged.
    pub fn is_unmerged(&self, path: &Path) -> bool {
        (self.entries(&path.to_string_lossy()))
            .is_ok_and(|entries| entries.iter().any(|(_, _, stage)| *stage > 0))
    }

    /// The index entries of `path`: mode, object, and stage of each.
    fn entries(&self, path: &str) -> Result<Vec<(String, String, u8)>, Error> {
        let args = ["--literal-pathspecs", "ls-files", "-s", "-z", "--", path];
        let out = self.git(&args)?;
        Ok(String::from_utf8_lossy(&out)
            .split_terminator('\0')
            .filter_map(|entry| {
                let (meta, _) = entry.split_once('\t')?;
                let mut fields = meta.split(' ');
                let (mode, object) = (fields.next()?, fields.next()?);
                let stage = fields.next()?.parse().ok()?;
                Some((mode.to_owned(), object.to_owned(), stage))
            })
            .collect())
    }

    /// The object staged for `path`, `None` when nothing is or it is unmerged.
    pub fn staged_object(&self, path: &Path) -> Option<String> {
        let entries = self.entries(&path.to_string_lossy()).ok()?;
        let staged = entries.into_iter().find(|(_, _, stage)| *stage == 0);
        staged.map(|(_, object, _)| object)
    }

    /// The base, ours, and theirs versions of an unmerged file. Fails for a file one side
    /// deleted, that is not UTF-8 text, or that is a symbolic link or submodule in any version.
    pub fn stages(&self, path: &Path) -> Result<Stages, Error> {
        let path = path.to_string_lossy();
        let entries = self.entries(&path)?;
        let has = |stage: u8| entries.iter().any(|(_, _, s)| *s == stage);
        // Writing a resolution to a link would go through it to the file it points to.
        let special = entries.iter().find_map(|(mode, _, _)| match mode.as_str() {
            "120000" => Some("a symbolic link"),
            "160000" => Some("a submodule"),
            _ => None,
        });
        let missing = match (has(1), has(2), has(3)) {
            (_, true, true) => None,
            (true, false, true) => Some("deleted on our side and changed on theirs"),
            (true, true, false) => Some("changed on our side and deleted on theirs"),
            (_, false, true) => Some("only on their side"),
            (_, true, false) => Some("only on our side"),
            (_, false, false) => Some("deleted on both sides"),
        };
        if let Some(reason) = special.or(missing) {
            return Err(Error {
                command: format!("ls-files {path}"),
                message: reason.into(),
            });
        }
        let stage = |n: u8, required: bool| -> Result<String, Error> {
            let spec = format!(":{n}:{path}");
            match self.git(&["show", &spec]) {
                // A NUL in the first 8000 bytes is binary to git too, even when it is UTF-8.
                Ok(bytes) if bytes.iter().take(8000).any(|b| *b == 0) => Err(Error {
                    command: format!("show {spec}"),
                    message: "a binary file".into(),
                }),
                Ok(bytes) => String::from_utf8(bytes).map_err(|_| Error {
                    command: format!("show {spec}"),
                    message: NOT_TEXT.into(),
                }),
                Err(_) if !required => Ok(String::new()),
                Err(e) => Err(e),
            }
        };
        Ok(Stages {
            base: stage(1, false)?,
            ours: stage(2, true)?,
            theirs: stage(3, true)?,
        })
    }

    /// What `.gitattributes` says of `name` for `path`: `unspecified` when it says nothing.
    fn attribute(&self, name: &str, path: &Path) -> Result<Vec<u8>, Error> {
        let out = self.git(&["check-attr", "-z", name, "--", &path.to_string_lossy()])?;
        // `PATH NUL NAME NUL VALUE NUL`
        let value = out.split(|b| *b == 0).nth(2).unwrap_or_default();
        Ok(value.to_vec())
    }

    /// How many characters the conflict markers git writes into `path` have
    /// (`conflict-marker-size`).
    pub fn marker_size(&self, path: &Path) -> usize {
        (self.attribute("conflict-marker-size", path).ok())
            .and_then(|value| std::str::from_utf8(&value).ok()?.parse().ok())
            .filter(|size| *size > 0)
            .unwrap_or(crate::conflict::MARKER_SIZE)
    }

    /// What git itself has in the work tree for unmerged `path`, a text file with all three
    /// versions, as each of its ways to compare lines gives it. One it is told not to merge
    /// (`-merge`, `binary`, or `merge=binary` in `.gitattributes`) is left as ours. None from a
    /// git before 2.44, whose `merge-file` takes no objects.
    pub(crate) fn merged_by_git(&self, path: &Path) -> Result<Vec<String>, Error> {
        let shown = path.to_string_lossy();
        let stage = |n: u8| format!(":{n}:{shown}");
        let (base, ours, theirs) = (stage(1), stage(2), stage(3));
        if matches!(&self.attribute("merge", path)?[..], b"unset" | b"binary") {
            let ours = self.git(&["show", &ours])?;
            return Ok(String::from_utf8(ours).into_iter().collect());
        }
        // A merge takes `histogram`, or what `diff.algorithm` says.
        let merges = ["histogram", "myers", "patience"].map(|algorithm| {
            let algorithm = format!("--diff-algorithm={algorithm}");
            let merge = ["merge-file", "-p", "--object-id", &algorithm];
            let args: Vec<&str> = (merge.into_iter())
                .chain([&*ours, &base, &theirs])
                .collect();
            let out = quiet(&self.root, &args, None).ok()?;
            // It exits with the number of conflicts, up to 127.
            let merged = out.status.code().is_some_and(|code| code < 128);
            String::from_utf8(out.stdout).ok().filter(|_| merged)
        });
        Ok(merges.into_iter().flatten().collect())
    }

    /// Resolves unmerged `path` with one side's version as it is (CONFLI-7): its file, link,
    /// or submodule commit, written to the work tree and staged; or, when that side has none,
    /// no file. Returns whether the side had one.
    pub fn keep(&self, path: &Path, side: Keep) -> Result<bool, Error> {
        let path = path.to_string_lossy();
        let entries = self.entries(&path)?;
        if !entries.iter().any(|(_, _, stage)| *stage > 0) {
            return Err(Error {
                command: format!("ls-files {path}"),
                message: "not an unmerged file".into(),
            });
        }
        let stage = match side {
            Keep::Ours => 2,
            Keep::Theirs => 3,
        };
        match entries.iter().find(|(_, _, s)| *s == stage) {
            Some((mode, object, _)) => {
                let object = &self.without_markers(&path, object, side)?;
                // Taking the place of every stage of the path.
                self.git(&["update-index", "--cacheinfo", mode, object, &path])?;
                self.git(&["--literal-pathspecs", "checkout", "--", &path])?;
                Ok(true)
            }
            None => {
                self.git(&["--literal-pathspecs", "rm", "-q", "-f", "--", &path])?;
                Ok(false)
            }
        }
    }

    /// `object`, the version of `path` that `side` has in the index; or, when git merged a file both
    /// sides renamed into it and left conflict markers there, the one its commit has.
    fn without_markers(&self, path: &str, object: &str, side: Keep) -> Result<String, Error> {
        let text = self.git(&["cat-file", "blob", object]).unwrap_or_default();
        let marked = std::str::from_utf8(&text).is_ok_and(crate::resolution::has_conflicts);
        if !marked {
            return Ok(object.to_owned());
        }
        let head = match side {
            Keep::Ours => Some("HEAD"),
            Keep::Theirs => self.their_head(),
        };
        let own = head.and_then(|head| {
            let args = ["rev-parse", "--verify", "-q", &format!("{head}:{path}")];
            self.git(&args).ok()
        });
        match own {
            Some(own) => Ok(String::from_utf8_lossy(&own).trim().to_owned()),
            None => Err(Error {
                command: format!("ls-files {path}"),
                message: "git left conflict markers in this version, as both sides renamed the \
                          file: settle them in the file, then mark it resolved"
                    .into(),
            }),
        }
    }

    /// Reads `path` as it is, its index entries and its file in the work tree or that it has none,
    /// for [`Self::restore_unmerged`] to put back after [`Self::keep`].
    pub fn read_unmerged(&self, path: &Path) -> Result<Unmerged, Error> {
        let entries = self.entries(&path.to_string_lossy())?;
        let at = self.root.join(path);
        let failed = |e: std::io::Error| Error {
            command: format!("read {}", path.display()),
            message: e.to_string(),
        };
        let tree = match std::fs::symlink_metadata(&at) {
            Err(_) => Tree::Absent,
            Ok(meta) if meta.is_dir() => Tree::Directory,
            Ok(meta) if meta.is_symlink() => Tree::Link(std::fs::read_link(&at).map_err(failed)?),
            Ok(meta) => Tree::File {
                bytes: std::fs::read(&at).map_err(failed)?,
                executable: is_executable(&meta),
            },
        };
        Ok(Unmerged {
            path: path.to_owned(),
            entries,
            tree,
        })
    }

    /// Puts `was` back: every stage it had in the index in place of what is there, and its file
    /// in the work tree, or no file when it had none.
    pub fn restore_unmerged(&self, was: &Unmerged) -> Result<(), Error> {
        let path = was.path.to_string_lossy();
        // A mode of 0 takes the path out first, as an entry of a stage above 0 needs.
        let width = was
            .entries
            .first()
            .map_or(40, |(_, object, _)| object.len());
        let mut info = format!("0 {}\t{path}\0", "0".repeat(width));
        for (mode, object, stage) in &was.entries {
            info.push_str(&format!("{mode} {object} {stage}\t{path}\0"));
        }
        self.git_with(
            &["update-index", "-z", "--index-info"],
            &[],
            info.as_bytes(),
        )?;
        let at = self.root.join(&was.path);
        let failed = |e: std::io::Error| Error {
            command: format!("restore {path}"),
            message: e.to_string(),
        };
        if was.tree == Tree::Directory {
            return Ok(());
        }
        if at.symlink_metadata().is_ok_and(|meta| !meta.is_dir()) {
            std::fs::remove_file(&at).map_err(failed)?;
        }
        if let Some(dir) = at.parent() {
            std::fs::create_dir_all(dir).map_err(failed)?;
        }
        match &was.tree {
            Tree::Absent | Tree::Directory => Ok(()),
            Tree::File { bytes, executable } => {
                std::fs::write(&at, bytes).map_err(failed)?;
                set_executable(&at, *executable).map_err(failed)
            }
            Tree::Link(target) => make_link(target, &at).map_err(failed),
        }
    }

    /// Records a review snapshot (WORKSP-9): a commit of the work tree, untracked files that
    /// are not ignored included, built in a copy of the index so that neither the index nor
    /// the work tree changes (`HEAD` when the work tree matches it), kept as [`REVIEWED_REF`]
    /// with a reflog of the earlier ones. Returns the commit.
    pub fn mark_reviewed(&self) -> Result<String, Error> {
        let text = |out: Vec<u8>| String::from_utf8_lossy(&out).trim().to_owned();
        // A repository inside the work tree with no commit cannot be added; it is left out.
        // Listed by file, untracked directories are not taken for one: a repository is the
        // only entry ending in `/`.
        let others = self.git(&["ls-files", "-z", "--others", "--exclude-standard"])?;
        let nested: Vec<String> = (others.split(|b| *b == 0))
            .filter(|p| {
                p.ends_with(b"/")
                    && self
                        .root
                        .join(String::from_utf8_lossy(p).as_ref())
                        .join(".git")
                        .exists()
            })
            .map(|p| format!(":(exclude,literal){}", String::from_utf8_lossy(p)))
            .collect();
        let mut add = vec!["add", "-A", "--", ":/"];
        add.extend(nested.iter().map(String::as_str));
        let tree = self.with_index_copy(|env| {
            self.git_with(&add, env, b"")?;
            Ok(text(self.git_with(&["write-tree"], env, b"")?))
        })?;
        let rev = |spec: &str| self.git(&["rev-parse", "--verify", "-q", spec]).map(text);
        let head = rev("HEAD^{commit}").ok();
        let commit = match &head {
            Some(head) if rev("HEAD^{tree}").ok().as_ref() == Some(&tree) => head.clone(),
            _ => {
                let mut args = vec!["commit-tree", tree.as_str(), "-m", "detente: reviewed"];
                if let Some(head) = &head {
                    args.extend(["-p", head.as_str()]);
                }
                text(self.git_with(&args, &own_identity(), b"")?)
            }
        };
        self.git(&[
            "update-ref",
            "--create-reflog",
            "-m",
            "detente: reviewed",
            REVIEWED_REF,
            &commit,
        ])?;
        Ok(commit)
    }

    /// The last review snapshot's commit, when the work tree was marked reviewed.
    pub fn last_reviewed(&self) -> Option<String> {
        let spec = format!("{REVIEWED_REF}^{{commit}}");
        let out = self.git(&["rev-parse", "--verify", "-q", &spec]).ok()?;
        Some(String::from_utf8_lossy(&out).trim().to_owned())
    }

    /// When the work tree was last marked reviewed, in seconds since the epoch: a snapshot that
    /// is an older commit was made later than it.
    pub fn last_reviewed_at(&self) -> Option<i64> {
        let shown = ["reflog", "show", "-1", "--date=unix", "--format=%gd"];
        let out = self.git(&[&shown[..], &[REVIEWED_REF]].concat()).ok()?;
        let out = String::from_utf8_lossy(&out);
        let (_, at) = out.trim().rsplit_once("@{")?;
        at.strip_suffix('}')?.parse().ok()
    }

    /// The absolute path of the repository's index file (of this work tree's, in a linked
    /// work tree).
    pub fn index_path(&self) -> Result<PathBuf, Error> {
        let out = self.git(&["rev-parse", "--path-format=absolute", "--git-path", "index"])?;
        Ok(PathBuf::from(String::from_utf8_lossy(&out).trim()))
    }

    /// The absolute path of the log of where `HEAD` has been (this work tree's), which grows
    /// each time it moves.
    pub fn head_log_path(&self) -> Result<PathBuf, Error> {
        let out = self.git(&[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "logs/HEAD",
        ])?;
        Ok(PathBuf::from(String::from_utf8_lossy(&out).trim_end()))
    }

    /// Marks `path` resolved by staging its work tree contents.
    pub fn add(&self, path: &Path) -> Result<(), Error> {
        // The path as it is, not a pattern: `[id].tsx` is not `i.tsx` or `d.tsx`.
        let path = path.to_string_lossy();
        let add = ["-c", NOT_SPARSE, "--literal-pathspecs", "add", "--", &path];
        self.git(&add).map(drop)
    }
}

impl Repo {
    /// Runs `run` with the environment that makes git use a copy of the index, removed after,
    /// so that what `run` stages leaves the index as it was. It can stage files outside a sparse
    /// checkout too ([`NOT_SPARSE`]).
    pub(crate) fn with_index_copy<T>(
        &self,
        run: impl FnOnce(&[(&str, &Path)]) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let text = |out: Vec<u8>| String::from_utf8_lossy(&out).trim().to_owned();
        let path = |args: &[&str]| Ok::<_, Error>(PathBuf::from(text(self.git(args)?)));
        let index = self.index_path()?;
        static COPIES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let copy = COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("detente-{}-{copy}.index", std::process::id());
        let scratch = path(&["rev-parse", "--absolute-git-dir"])?.join(name);
        // With the time of the index, by which git tells the files that may have changed in the
        // second they were added: it reads those, and takes the rest to be as they were.
        let copy = || {
            let written = index.metadata()?.modified()?;
            std::fs::copy(&index, &scratch)?;
            let scratch = std::fs::File::options().write(true).open(&scratch)?;
            scratch.set_modified(written)
        };
        let copied = match index.exists() {
            true => copy().map_err(|e: std::io::Error| Error {
                command: "copy the index".into(),
                message: e.to_string(),
            }),
            false => Ok(()),
        };
        // A setting after those the environment has.
        let set = std::env::var("GIT_CONFIG_COUNT").ok();
        let set: usize = set.and_then(|set| set.parse().ok()).unwrap_or(0);
        let (key, value) = NOT_SPARSE.split_once('=').unwrap_or_default();
        let count = (set + 1).to_string();
        let [key_name, value_name] =
            ["KEY", "VALUE"].map(|part| format!("GIT_CONFIG_{part}_{set}"));
        let env = [
            ("GIT_INDEX_FILE", scratch.as_path()),
            ("GIT_CONFIG_COUNT", Path::new(&count)),
            (key_name.as_str(), Path::new(key)),
            (value_name.as_str(), Path::new(value)),
        ];
        let out = copied.and_then(|()| run(&env));
        let _ = std::fs::remove_file(&scratch);
        out
    }

    /// Whether work tree file `path` goes through a filter driver (`filter` in
    /// `.gitattributes`), whose clean and smudge commands change its text between the work tree
    /// and the repository.
    pub fn filtered(&self, path: &Path) -> Result<bool, Error> {
        let value = self.attribute("filter", path)?;
        Ok(!matches!(&value[..], b"unspecified" | b"unset" | b""))
    }

    /// Work tree file `path` as the repository would store it: through its clean filter and
    /// line end conversion, as `git add` takes it. The cleaned blob is written to the object
    /// database (unreferenced, for `git gc` to drop) to be read back.
    pub fn cleaned(&self, path: &Path) -> Result<Vec<u8>, Error> {
        let shown = path.to_string_lossy();
        let id = self.git(&["hash-object", "-w", "--", &shown])?;
        let id = String::from_utf8_lossy(&id).trim().to_owned();
        self.git(&["cat-file", "blob", &id])
    }

    /// `text`, as the repository stores file `path`, as a checkout writes it: through its
    /// smudge filter and line end conversion. The blob is written to the object database
    /// (unreferenced) to be read back through the filters.
    pub fn smudged(&self, path: &Path, text: &[u8]) -> Result<Vec<u8>, Error> {
        let shown = path.to_string_lossy();
        let id = self.git_with(&["hash-object", "-w", "--no-filters", "--stdin"], &[], text)?;
        let id = String::from_utf8_lossy(&id).trim().to_owned();
        self.git(&["cat-file", "--filters", &format!("--path={shown}"), &id])
    }

    /// Runs `git args`, a `--quiet` `fetch` or `push`, as [`transfer`] does.
    pub(crate) fn git_transfer(&self, args: &[&str]) -> Result<(), Error> {
        transfer(&self.root, args, None)
    }

    /// [`Self::git_transfer`] for a `pull`, which is left to finish once it merges or rebases what
    /// it fetched: ended then, it could leave files half changed. With an error, says whether it
    /// did.
    pub(crate) fn git_pull(&self, args: &[&str]) -> Result<(), (Error, bool)> {
        // One for each: another window may pull too.
        static PULLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let name = format!(
            "{}-{}",
            std::process::id(),
            PULLS.fetch_add(1, Ordering::Relaxed)
        );
        let steps = self.git_path("detente/pulls").ok().and_then(|dir| {
            std::fs::create_dir_all(&dir).ok()?;
            forget_old(&dir);
            Some(dir.join(name))
        });
        let done = transfer(&self.root, args, steps.as_deref())
            .map_err(|error| (error, steps.as_deref().is_some_and(joins)));
        if let Some(steps) = steps {
            let _ = std::fs::remove_file(steps);
        }
        done
    }

    /// Runs `git args` with `env` set and `input` on its standard input.
    pub(crate) fn git_with(
        &self,
        args: &[&str],
        env: &[(&str, &Path)],
        input: &[u8],
    ) -> Result<Vec<u8>, Error> {
        let command = args.join(" ");
        let mut git = git_at(&self.root);
        let git = git.args(args).envs(env.iter().copied());
        let out = output(git, Some(input)).map_err(|e| not_run(&self.root, &command, &e))?;
        finish(&self.root, command, out)
    }

    /// The id of what each of `names` is now, a revision (`main^{commit}`) or a file of one
    /// (`main:a.rs`); `None` for one that is not there.
    pub fn ids(&self, names: &[String]) -> Result<Vec<Option<String>>, Error> {
        let mut asked = String::new();
        for name in names {
            // One a line, so a name with a line break is asked for as one that is not there.
            asked.push_str(&name.replace('\n', "//"));
            asked.push('\n');
        }
        let args = ["cat-file", "--batch-check=%(objectname)"];
        let out = self.git_with(&args, &[], asked.as_bytes())?;
        let out = String::from_utf8_lossy(&out);
        // `NAME missing`, or `NAME ambiguous`.
        let id = |line: &str| (!line.contains(' ')).then(|| line.to_owned());
        let mut ids: Vec<_> = out.lines().map(id).collect();
        ids.resize(names.len(), None);
        Ok(ids)
    }

    /// The text of each of `paths` in revision `rev`, or in the work tree when `None`; `None`
    /// for one that is not there or not text.
    pub fn read_all(
        &self,
        rev: Option<&str>,
        paths: &[PathBuf],
    ) -> Result<Vec<Option<String>>, Error> {
        let Some(rev) = rev.map(|rev| self.revision("cat-file", rev)).transpose()? else {
            let read = |path: &PathBuf| std::fs::read_to_string(self.root().join(path)).ok();
            return Ok(paths.iter().map(read).collect());
        };
        let mut asked = String::new();
        for path in paths {
            // One a line, so a path with a line break is asked for as one that is not there.
            let path = path.to_string_lossy().replace('\n', "//");
            asked.push_str(&format!("{rev}:{path}\n"));
        }
        let out = self.git_with(&["cat-file", "--batch"], &[], asked.as_bytes())?;
        // `ID blob SIZE`, a line break, the bytes, and a line break; one line when missing.
        let mut rest = out.as_slice();
        let mut texts = Vec::with_capacity(paths.len());
        while let Some(end) = rest.iter().position(|b| *b == b'\n') {
            let head = String::from_utf8_lossy(&rest[..end]).into_owned();
            rest = &rest[end + 1..];
            let mut fields = head.rsplit(' ');
            let size = fields.next().and_then(|size| size.parse::<usize>().ok());
            let size = size
                .zip(fields.next())
                .filter(|(size, _)| *size < rest.len());
            let Some((size, kind)) = size else {
                texts.push(None);
                continue;
            };
            let text = std::str::from_utf8(&rest[..size]).ok();
            texts.push(text.filter(|_| kind == "blob").map(str::to_owned));
            rest = &rest[size + 1..];
        }
        texts.resize(paths.len(), None);
        Ok(texts)
    }
}

/// Who a commit of detente's own is by, for `git commit-tree`: it needs no identity of the user's.
pub(crate) fn own_identity() -> [(&'static str, &'static Path); 4] {
    let me = Path::new("detente");
    [
        ("GIT_AUTHOR_NAME", me),
        ("GIT_AUTHOR_EMAIL", me),
        ("GIT_COMMITTER_NAME", me),
        ("GIT_COMMITTER_EMAIL", me),
    ]
}

/// The environment git runs in: commands that would open an editor (a merge or rebase
/// continuing) keep the message git prepared; nothing prompts on the terminal (a fetch that
/// needs credentials fails instead of waiting); reads such as `status` take no optional
/// locks, so polling them never holds `index.lock` against the user's own git commands; and
/// messages are in English, as some are looked for in what git says.
const QUIET: [(&str, &str); 4] = [
    ("LANGUAGE", "en"),
    ("GIT_EDITOR", "true"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_OPTIONAL_LOCKS", "0"),
];

/// The setting for `git add` to take files outside a sparse checkout, which are in the work tree
/// when a merge conflicts in them or they were made there: it refuses all it is given for one, and
/// has an option for it only since 2.34. With a sparse index, 2.53 crashes on any new file (`add
/// -N`). What is not in the work tree stays known as that.
const NOT_SPARSE: &str = "core.sparseCheckout=false";

/// Variables naming a repository that a parent process (a git hook, say) may have set: git
/// would use them over the directory it runs in.
const REPOSITORY_ENV: [&str; 6] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_NAMESPACE",
];

/// A `git` command that cannot prompt, and finds its repository from its directory alone.
fn git_command() -> Command {
    let mut command = Command::new("git");
    command.envs(QUIET);
    for name in REPOSITORY_ENV {
        command.env_remove(name);
    }
    command
}

/// A `git` command in `dir`, a repository's folder, or one to make a repository in. git does not
/// look for a repository above it: when the one there is gone (`git worktree remove`), what is
/// asked of it is not done to one it was in.
fn git_at(dir: &Path) -> Command {
    let mut command = git_command();
    command.current_dir(dir);
    if let Some(above) = dir.parent().filter(|above| above.is_absolute()) {
        command.env("GIT_CEILING_DIRECTORIES", above);
    }
    command
}

/// Runs `git args`, a `--quiet` `clone`, `fetch`, or `push`, in `dir`. Its error has what a hook
/// printed too, on its output or not. As part of a [`Wait`] its progress is said there, and it is
/// ended when that is cancelled. A `pull` writes its `steps` to that file, and is only ended
/// before it [`joins`].
fn transfer(dir: &Path, args: &[&str], steps: Option<&Path>) -> Result<(), Error> {
    let command = args.join(" ");
    let Some(wait) = Wait::current() else {
        let out = quiet(dir, args, steps).map_err(|e| not_run(dir, &command, &e))?;
        let message = said_in_all(&out.stdout, &String::from_utf8_lossy(&out.stderr));
        return finish(dir, command, out).map(drop).map_err(|e| {
            match e.message.contains(NO_REPOSITORY) {
                true => e,
                false => Error { message, ..e },
            }
        });
    };
    let failed = |message: String| Error {
        command: command.clone(),
        message,
    };
    if wait.is_cancelled() {
        return Err(failed(CANCELLED.into()));
    }
    // `--quiet` leaves out how much was received, `--progress` or not.
    let args = args.iter().map(|arg| match *arg {
        "--quiet" => "--progress",
        arg => arg,
    });
    let mut git = git_in_group(dir);
    git.envs(steps.map(|steps| (STEPS, steps)));
    let mut child = (git.args(args).stdin(Stdio::null()))
        .spawn()
        .map_err(|e| failed(e.to_string()))?;
    let said = wait.clone();
    let printed = Printed::of(&mut child, move |errors| {
        read_progress(errors, &said).into()
    });
    let status = ended(&mut child, &wait, || {
        steps.is_none_or(|steps| !joins(steps))
    });
    let (printed, errors) = printed.once_ended();
    let said = said_in_all(&printed, &String::from_utf8_lossy(&errors));
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(_) => Err(failed(said)),
        Err(why) => Err(failed(said_after(why, &said))),
    }
}

/// Where git writes its steps.
const STEPS: &str = "GIT_TRACE2_EVENT";

/// Removes the steps in `dir` of pulls the app did not live to see the end of, a day old.
fn forget_old(dir: &Path) {
    let day = std::time::Duration::from_secs(24 * 60 * 60);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let written = entry.metadata().and_then(|meta| meta.modified());
        if written.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > day)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Whether a `git pull` that writes its `steps` there ([`STEPS`]) merges or rebases what it
/// fetched, or did.
fn joins(steps: &Path) -> bool {
    let steps = std::fs::read(steps).unwrap_or_default();
    let steps = String::from_utf8_lossy(&steps);
    let begins = |line: &str| {
        let argv = |command| line.contains(&format!(r#""argv":["git","{command}""#));
        line.contains(r#""event":"child_start""#) && (argv("merge") || argv("rebase"))
    };
    steps.lines().any(begins)
}

/// What a command `printed` on its output, then its `errors`.
fn said_in_all(printed: &[u8], errors: &str) -> String {
    let printed = String::from_utf8_lossy(printed);
    let all = format!("{}\n{}", printed.trim_end(), errors.trim());
    all.trim().to_owned()
}

/// `why` a command was ended, with what it `said` by then on the lines after it.
fn said_after(why: String, said: &str) -> String {
    format!("{why}\n{said}").trim_end().to_owned()
}

/// Clones the repository at `url` to `to`, whose parent is there, as a blobless partial clone.
pub(crate) fn clone(url: &str, to: &Path) -> Result<(), Error> {
    crate::ui_thread::waits("a git command to a remote");
    let dir = to.parent().unwrap_or(to);
    let mut args = match own_ssh() || run(dir, &["config", "core.sshCommand"]).is_ok() {
        true => Vec::new(),
        false => BATCH_SSH.to_vec(),
    };
    let to = to.to_string_lossy();
    args.extend(["clone", "--quiet", "--filter=blob:none", "--", url, &to]);
    transfer(dir, &args, None)
}

/// Whether the environment picks the command git runs as ssh.
pub(crate) fn own_ssh() -> bool {
    (["GIT_SSH_COMMAND", "GIT_SSH"].iter()).any(|name| std::env::var_os(name).is_some())
}

/// The options that make ssh fail instead of asking on the terminal.
pub(crate) const BATCH_SSH: [&str; 2] = ["-c", "core.sshCommand=ssh -o BatchMode=yes"];

/// What keeps git from asking the remote of a partial clone for an object that is not here, for
/// a command that asks whether it is.
pub(crate) fn no_lazy_fetch() -> (&'static str, &'static Path) {
    ("GIT_NO_LAZY_FETCH", Path::new("1"))
}

/// Says in `wait` how far the transfer `stderr` reports is, until it ends. Returns the rest of
/// what it said: the errors.
fn read_progress(stderr: impl Read, wait: &Wait) -> String {
    let (mut rest, mut line) = (String::new(), Vec::new());
    let mut said = |line: &mut Vec<u8>| {
        let text = String::from_utf8_lossy(line);
        let text = text.trim_end_matches("\u{1b}[K").trim_end();
        if let Some(progress) = transferred(text) {
            wait.say(progress);
        }
        if sends(text) {
            wait.sending();
        }
        if !text.is_empty() && !is_progress(text) {
            rest.push_str(text);
            rest.push('\n');
        }
        line.clear();
    };
    for byte in std::io::BufReader::new(stderr)
        .bytes()
        .map_while(Result::ok)
    {
        match byte {
            // A line of progress is written over with `\r`.
            b'\r' | b'\n' => said(&mut line),
            byte => line.push(byte),
        }
    }
    said(&mut line);
    rest
}

/// Runs `git` in `dir`. Commands that would open an editor (a merge or rebase continuing)
/// keep the message git prepared instead.
fn run(dir: &Path, args: &[&str]) -> Result<Vec<u8>, Error> {
    let command = args.join(" ");
    let out = quiet(dir, args, None).map_err(|e| not_run(dir, &command, &e))?;
    finish(dir, command, out)
}

/// What `git args` in `dir` came to, which writes its `steps` there ([`STEPS`]).
fn quiet(dir: &Path, args: &[&str], steps: Option<&Path>) -> std::io::Result<Output> {
    let mut git = git_at(dir);
    let git = git.args(args).envs(steps.map(|steps| (STEPS, steps)));
    output(git, None)
}

/// What `git` came to, with `input` on its standard input, up to when it has ended itself.
fn output(git: &mut Command, input: Option<&[u8]>) -> std::io::Result<Output> {
    let mut child = git
        .stdin(input.map_or_else(Stdio::null, |_| Stdio::piped()))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    write_to(&mut child, input.unwrap_or_default());
    let printed = Printed::of(&mut child, read_all);
    let status = child.wait()?;
    let (stdout, stderr) = printed.once_ended();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// Writes `input` on the standard input of `child`, when that is a pipe, while its output is read: it
/// may write before it has read it all, or exit then, and its status says why.
fn write_to(child: &mut Child, input: &[u8]) {
    if let Some(mut stdin) = child.stdin.take() {
        let input = input.to_vec();
        std::thread::spawn(move || std::io::Write::write_all(&mut stdin, &input));
    }
}

fn read_all(from: &mut dyn Read) -> Vec<u8> {
    let mut all = Vec::new();
    let _ = from.read_to_end(&mut all);
    all
}

/// What a command prints, read as it comes on threads of their own, so that it never waits for it
/// to be, and one that is stuck can be ended.
struct Printed {
    out: Receiver<Vec<u8>>,
    errors: Receiver<Vec<u8>>,
    ended: Arc<AtomicBool>,
}

impl Printed {
    /// Of `child`, whose output and errors are pipes. `read` makes of its errors what is kept.
    fn of(
        child: &mut Child,
        read: impl FnOnce(&mut dyn Read) -> Vec<u8> + Send + 'static,
    ) -> Printed {
        let ended = Arc::<AtomicBool>::default();
        Printed {
            out: UntilEnded::kept(child.stdout.take(), &ended, read_all),
            errors: UntilEnded::kept(child.stderr.take(), &ended, read),
            ended,
        }
    }

    /// Its output and its errors, once it has ended.
    fn once_ended(self) -> (Vec<u8>, Vec<u8>) {
        self.ended.store(true, Ordering::Release);
        let all = |of: Receiver<_>| of.recv().unwrap_or_default();
        (all(self.out), all(self.errors))
    }
}

/// A pipe a command prints to, read up to what is in it once the command `ended`: what that
/// started, as a hook does in the background, can keep it open for as long as it runs.
pub(crate) struct UntilEnded<R> {
    from: R,
    ended: Arc<AtomicBool>,
    /// How much is still read then: more than a pipe holds, should what is left go on printing.
    rest: usize,
}

impl<R: Read> UntilEnded<R> {
    pub(crate) fn new(from: R, ended: Arc<AtomicBool>) -> Self {
        let rest = 1 << 20;
        UntilEnded { from, ended, rest }
    }

    /// Reads the rest away: what is left running would be killed for printing to a pipe that
    /// nothing reads.
    pub(crate) fn drain(mut self) {
        let _ = std::io::copy(&mut self.from, &mut std::io::sink());
    }
}

impl<R: Send + 'static> UntilEnded<R>
where
    Self: Read,
    R: Read,
{
    /// What `read` makes of `from`, on a thread of its own.
    fn kept(
        from: Option<R>,
        ended: &Arc<AtomicBool>,
        read: impl FnOnce(&mut dyn Read) -> Vec<u8> + Send + 'static,
    ) -> Receiver<Vec<u8>> {
        let (send, kept) = std::sync::mpsc::channel();
        let from = from.map(|from| UntilEnded::new(from, ended.clone()));
        std::thread::spawn(move || {
            if let Some(mut from) = from {
                let _ = send.send(read(&mut from));
                from.drain();
            }
        });
        kept
    }
}

#[cfg(unix)]
impl<R: Read + std::os::fd::AsFd> Read for UntilEnded<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        loop {
            // Looked at first: what it printed is in the pipe by the time it has.
            let ended = self.ended.load(Ordering::Acquire);
            let wait = Timespec {
                tv_sec: 0,
                tv_nsec: if ended { 0 } else { 20_000_000 },
            };
            match poll(&mut [PollFd::new(&self.from, PollFlags::IN)], Some(&wait)) {
                Ok(0) if ended => return Ok(0),
                Ok(0) | Err(rustix::io::Errno::INTR) => {}
                Err(error) => return Err(error.into()),
                Ok(_) if !ended => return self.from.read(buf),
                Ok(_) => {
                    let most = buf.len().min(self.rest);
                    let read = self.from.read(&mut buf[..most])?;
                    self.rest -= read;
                    return Ok(read);
                }
            }
        }
    }
}

#[cfg(not(unix))]
impl<R: Read> Read for UntilEnded<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.from.read(buf)
    }
}

/// A `git` command in `dir` with a process group of its own, for [`end`] to end what it starts
/// with it: the `fetch` of a pull, `ssh`, a hook.
fn git_in_group(dir: &Path) -> Command {
    let mut command = git_at(dir);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    // ssh would ask for a passphrase on the terminal the app was started in, if any, which stops
    // a group that is not in its foreground.
    let asks = "SSH_ASKPASS_REQUIRE";
    if std::env::var_os(asks).is_none() {
        command.env(asks, "force");
    }
    command
}

/// Ends `child`, a [`git_in_group`], and what it started. All of it is told to as by ctrl-c first:
/// git removes its locks and what it received in part, and a hook puts back the changes it set
/// aside. How it ended, when it had done what it was to by then.
fn end(child: &mut Child) -> Option<ExitStatus> {
    #[cfg(unix)]
    if let Some(group) = (i32::try_from(child.id()).ok()).and_then(rustix::process::Pid::from_raw) {
        use rustix::process::{Signal, kill_process_group, test_kill_process_group};
        use std::time::{Duration, Instant};
        for (signal, given) in [(Signal::INT, 5), (Signal::TERM, 2)] {
            let _ = kill_process_group(group, signal);
            // One that is stopped takes it once it goes on.
            let _ = kill_process_group(group, Signal::CONT);
            let told = Instant::now();
            while told.elapsed() < Duration::from_secs(given) {
                // git ends before a hook does.
                let ended = child.try_wait();
                if let Ok(Some(status)) = &ended
                    && status.success()
                {
                    return Some(*status);
                }
                if !matches!(ended, Ok(None)) && test_kill_process_group(group).is_err() {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let _ = kill_process_group(group, Signal::KILL);
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

/// How `child` ended, or that it was made to as `wait` was cancelled when it `can_end`.
fn ended(child: &mut Child, wait: &Wait, can_end: impl Fn() -> bool) -> Result<ExitStatus, String> {
    let mut asked = false;
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return Ok(status);
        }
        if wait.is_cancelled() && !asked {
            asked = true;
            if can_end() {
                return end(child).ok_or_else(|| CANCELLED.into());
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// [`run`] for a command that may take long, with `input` on its standard input: it is ended when
/// `wait` is cancelled ([`Error::cancelled`]).
fn run_long(dir: &Path, args: &[&str], input: &[u8], wait: &Wait) -> Result<Vec<u8>, Error> {
    let command = args.join(" ");
    let mut child = (git_in_group(dir).args(args))
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| not_run(dir, &command, &e))?;
    write_to(&mut child, input);
    let printed = Printed::of(&mut child, read_all);
    let status = ended(&mut child, wait, || true);
    let (stdout, stderr) = printed.once_ended();
    let status = status.map_err(|why| Error {
        command: command.clone(),
        message: said_after(why, &String::from_utf8_lossy(&stderr)),
    })?;
    let out = Output {
        status,
        stdout,
        stderr,
    };
    finish(dir, command, out)
}

/// The error for `git command`, which could not be started in `dir`: the folder may be gone, or
/// git not installed.
fn not_run(dir: &Path, command: &str, error: &std::io::Error) -> Error {
    let plain = |message: String| Error {
        command: String::new(),
        message,
    };
    match error.kind() {
        std::io::ErrorKind::NotFound if !dir.is_dir() => {
            plain(format!("{}: no such folder", dir.display()))
        }
        std::io::ErrorKind::NotFound => plain("git is not installed, or not on the `PATH`".into()),
        _ => Error {
            command: command.to_owned(),
            message: crate::files::said(error),
        },
    }
}

/// What git says where there is no repository.
const NO_REPOSITORY: &str = "not a git repository";

/// The output of `git command` in `dir`, or its error when it failed.
fn finish(dir: &Path, command: String, out: Output) -> Result<Vec<u8>, Error> {
    if out.status.success() {
        return Ok(out.stdout);
    }
    let message = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    // Only for one that is gone since: it was one when it was opened.
    if message.contains(NO_REPOSITORY) && !dir.join(".git").exists() {
        return Err(Error {
            command: String::new(),
            message: format!("{} is {NO_REPOSITORY} any more", dir.display()),
        });
    }
    if let Some(lock) = locked_by(&message) {
        return Err(Error {
            command: String::new(),
            message: format!(
                "another git command is at work here. When none is, one that was ended left {lock} \
                 behind: delete it"
            ),
        });
    }
    Err(Error { command, message })
}

/// The file git says is there already, which keeps two commands from writing at once.
fn locked_by(message: &str) -> Option<&str> {
    let (_, after) = message.split_once("Unable to create '")?;
    let (lock, _) = after.split_once("': File exists")?;
    lock.ends_with(".lock").then_some(lock)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_left_behind_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().canonicalize().unwrap();
        run(&d, &["init", "-q"]).unwrap();
        std::fs::write(d.join("a"), "1\n").unwrap();
        let lock = d.join(".git/index.lock");
        std::fs::write(&lock, "").unwrap();
        let said = run(&d, &["add", "a"]).unwrap_err().to_string();
        let left = format!(
            "one that was ended left {} behind: delete it",
            lock.display()
        );
        assert!(said.ends_with(&left), "{said}");
        std::fs::remove_file(&lock).unwrap();
        run(&d, &["add", "a"]).unwrap();
    }

    #[test]
    fn a_repository_that_is_gone_is_not_the_one_around_it() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().canonicalize().unwrap();
        let git = |dir: &Path, args: &[&str]| {
            let me = ["-c", "user.name=Me", "-c", "user.email=me@example.com"];
            run(dir, &[&me[..], args].concat()).unwrap()
        };
        git(&d, &["init", "-q", "-b", "main"]);
        std::fs::write(d.join(".gitignore"), "in\n").unwrap();
        std::fs::write(d.join("a"), "1\n").unwrap();
        git(&d, &["add", "."]);
        git(&d, &["commit", "-qm", "one"]);
        git(&d, &["worktree", "add", "-q", "-b", "fix", "in/fix"]);
        let (outer, fix) = (Repo::at(&d), Repo::discover(&d.join("in/fix")).unwrap());
        assert_eq!(fix.checked_out().unwrap(), "fix");
        std::fs::write(d.join("a"), "2\n").unwrap();
        // An editor that saves makes the folder again.
        git(&d, &["worktree", "remove", "--force", "in/fix"]);
        std::fs::create_dir_all(fix.root()).unwrap();
        std::fs::write(fix.root().join("a"), "3\n").unwrap();
        let gone = format!("{} is not a git repository any more", fix.root().display());
        assert_eq!(fix.changed_files().unwrap_err().to_string(), gone);
        let file = crate::staging::ChangedPath {
            path: "a".into(),
            old: None,
        };
        assert_eq!(fix.stage(&[file]).unwrap_err().to_string(), gone);
        assert!(fix.stash("mine").unwrap_err().ends_with(&gone));
        assert!(fix.fetch().is_err());
        assert_eq!(outer.changed_files().unwrap(), [("a".into(), false)]);
        // It is found from there still by one that asks which repository this is in.
        assert_eq!(Repo::discover(fix.root()).unwrap().root(), d);
        // A folder of one is not cut off from it.
        assert_eq!(git(&d.join("in"), &["init", "-q", "sub"]), b"");
    }

    #[test]
    fn what_is_missing_is_said_once_and_plainly() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let said = |e: Error| e.to_string();
        let none = Repo::discover(d).map(drop).map_err(said);
        assert_eq!(none, Err("not in a git repository".into()));
        let gone = d.join("gone");
        let none = Repo::discover(&gone).map(drop).map_err(said);
        assert_eq!(none, Err(format!("{}: no such folder", gone.display())));

        run(d, &["init", "-q", "--bare", "bare"]).unwrap();
        let none = Repo::discover(&d.join("bare")).unwrap_err().to_string();
        assert!(none.starts_with("a bare repository, or a `.git` folder, has no files"));
        std::fs::remove_dir_all(d.join("bare")).unwrap();

        run(d, &["init", "-q", "-b", "main"]).unwrap();
        std::fs::create_dir(d.join("src")).unwrap();
        std::fs::write(d.join("new"), "one\n").unwrap();
        let repo = Repo::discover(d).unwrap();
        let me = ["-c", "user.name=t", "-c", "user.email=t@t"];
        let commit = ["commit", "-q", "--allow-empty", "-m", "one"];
        repo.git(&[&me[..], &commit].concat()).unwrap();
        let read = |rev, path: &str| repo.read(rev, Path::new(path)).map(drop).map_err(said);
        assert_eq!(read(None, "none.rs"), Err("none.rs: no such file".into()));
        assert_eq!(read(None, "src"), Err("src: a folder, not a file".into()));
        for file in ["none.rs", "new"] {
            let error = format!("{file}: no such file in HEAD");
            assert_eq!(read(Some("HEAD"), file), Err(error));
        }
        let error = "new: no revision nope";
        assert_eq!(read(Some("nope"), "new"), Err(error.into()));
        // What git says of anything else stays, with the command.
        let error = said(repo.git(&["switch", "nope"]).unwrap_err());
        assert!(error.starts_with("git switch nope: fatal: "), "{error}");
    }

    #[test]
    fn a_long_command_reads_as_any_other_and_ends_when_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), &["init", "-q"]).unwrap();
        let repo = Repo::discover(dir.path()).unwrap();
        let wait = Wait::default();
        for args in [["rev-parse", "--git-dir"], ["rev-parse", "HEAD"]] {
            assert_eq!(wait.during(|| repo.git_long(&args)), repo.git(&args));
            assert_eq!(repo.git_long(&args), repo.git(&args));
        }

        let ends = wait.clone();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            ends.cancel();
        });
        let started = std::time::Instant::now();
        let slow = ["-c", "alias.slow=!sleep 60", "slow"];
        let error = wait.during(|| repo.git_long(&slow)).unwrap_err();
        canceller.join().unwrap();
        assert_eq!(error.message, "cancelled");
        assert!(started.elapsed().as_secs() < 30);
    }

    #[cfg(unix)]
    #[test]
    fn a_command_ends_before_what_it_leaves_running() {
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), &["init", "-q"]).unwrap();
        let repo = Repo::discover(dir.path()).unwrap();
        let started = std::time::Instant::now();
        // More than a pipe holds, and then something that goes on printing.
        let after = dir.path().join("after");
        let print = format!(
            "alias.print=!yes all | head -c 300000; \
             (sleep 1; echo more; touch '{0}'; sleep 60) & (yes & sleep 1; kill $!) &",
            after.display()
        );
        let args = ["-c", &print, "print"];
        let long = || Wait::default().during(|| repo.git_long(&args));
        // More than a pipe holds on its input too, which it does not read.
        let with = || repo.git_with(&args, &[], &[b'x'; 300_000]);
        let ways: [&dyn Fn() -> Result<Vec<u8>, Error>; 3] = [&|| repo.git(&args), &long, &with];
        for way in ways {
            let _ = std::fs::remove_file(&after);
            let out = way();
            let out = out.unwrap();
            let all = "all\n".repeat(75_000);
            assert!(out.starts_with(all.as_bytes()), "{}", out.len());
            // What it left is not killed for printing to no one.
            while !after.exists() && started.elapsed().as_secs() < 30 {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert!(after.exists());
        }
        assert!(started.elapsed().as_secs() < 30);
    }

    #[test]
    fn a_transfer_says_how_far_it_is_and_ends_when_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let (there, here) = (dir.path().join("there"), dir.path().join("here"));
        let git = |dir: &Path, args: &[&str]| run(dir, args).unwrap();
        for d in [&there, &here] {
            std::fs::create_dir(d).unwrap();
            git(d, &["init", "-q", "-b", "main"]);
        }
        std::fs::write(there.join("a"), "one\n").unwrap();
        git(&there, &["add", "."]);
        let me = ["-c", "user.name=t", "-c", "user.email=t@t"];
        git(&there, &[&me[..], &["commit", "-qm", "one"]].concat());
        let repo = Repo::discover(&here).unwrap();
        let there = there.to_str().unwrap();
        // git says nothing of a few objects, unless it keeps them as a pack.
        let pack = "fetch.unpackLimit=1";
        let fetch = ["-c", pack, "fetch", "--quiet", "--", there, "main"];

        let wait = Wait::default();
        wait.during(|| repo.git_transfer(&fetch)).unwrap();
        let progress = wait.progress().unwrap();
        assert!(progress.starts_with("100%"), "{progress}");
        // An error is without the progress.
        let none = ["fetch", "--quiet", "--", there, "none"];
        let error = wait.during(|| repo.git_transfer(&none)).unwrap_err();
        assert_eq!(error.message, "fatal: couldn't find remote ref none");
        assert_eq!(repo.git_transfer(&none).unwrap_err().message, error.message);

        // A remote that never answers.
        let stuck = "core.sshCommand=sleep 60 #";
        let fetch = [
            "-c",
            stuck,
            "fetch",
            "--quiet",
            "--",
            "git@none:o/n",
            "main",
        ];
        let ends = wait.clone();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            ends.cancel();
        });
        let started = std::time::Instant::now();
        let error = wait.during(|| repo.git_transfer(&fetch)).unwrap_err();
        canceller.join().unwrap();
        assert_eq!(error.message, "cancelled");
        assert!(started.elapsed().as_secs() < 30);
        // Nothing more is asked of the remote.
        let error = wait.during(|| repo.git_transfer(&none)).unwrap_err();
        assert_eq!(error.message, "cancelled");
    }

    #[test]
    fn outside_is_a_directory_with_no_repository_above() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::create_dir_all(d.join("repo/src")).unwrap();
        assert!(Repo::is_outside(&d.join("repo/src")));
        assert!(!Repo::is_outside(&d.join("none")), "nothing there");
        // A linked work tree's `.git` is a file.
        std::fs::write(d.join("repo/.git"), "gitdir: elsewhere\n").unwrap();
        assert!(!Repo::is_outside(&d.join("repo/src")));
        assert!(Repo::is_outside(d));
    }

    #[test]
    fn add_takes_paths_as_they_are() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let ok = Command::new("git")
            .args(["init", "-q"])
            .current_dir(d)
            .status()
            .unwrap();
        assert!(ok.success());
        for name in ["[id].tsx", "d.tsx", ":x", "x"] {
            std::fs::write(d.join(name), "a\n").unwrap();
        }
        let repo = Repo::at(d);
        repo.add(Path::new("[id].tsx")).unwrap();
        repo.add(Path::new(":x")).unwrap();
        let staged = repo.git(&["diff", "--cached", "--name-only"]).unwrap();
        assert_eq!(String::from_utf8_lossy(&staged), ":x\n[id].tsx\n");
    }

    #[test]
    fn a_file_renamed_on_both_sides_is_kept_without_conflict_markers() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let git = |args: &[&str]| {
            Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .current_dir(d)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap()
        };
        let text = |line: &str| format!("1\n2\n3\n4\n{line}\n6\n7\n8\n9\n");
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(d.join("a"), text("base")).unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "base"]);
        for (branch, name, line) in [("topic", "theirs", "topic"), ("main", "ours", "main")] {
            git(&["checkout", "-qB", branch, "main"]);
            git(&["mv", "a", name]);
            std::fs::write(d.join(name), text(line)).unwrap();
            git(&["commit", "-qam", branch]);
            if branch == "topic" {
                git(&["checkout", "-q", "main"]);
            }
        }
        git(&["merge", "-q", "topic"]);
        let repo = Repo::at(d);
        let marked = String::from_utf8(git(&["show", ":2:ours"]).stdout).unwrap();
        assert!(marked.contains("<<<<<<<"), "{marked}");
        assert_eq!(repo.keep(Path::new("ours"), Keep::Ours), Ok(true));
        assert_eq!(repo.keep(Path::new("theirs"), Keep::Theirs), Ok(true));
        let read = |name: &str| std::fs::read_to_string(d.join(name)).unwrap();
        assert_eq!(
            (read("ours"), read("theirs")),
            (text("main"), text("topic"))
        );
    }

    #[test]
    fn non_text_conflicts_are_resolved_by_keeping_a_side() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let git = |args: &[&str]| {
            Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .current_dir(d)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap()
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(d.join("gone"), "base\n").unwrap();
        std::fs::write(d.join("kept"), "base\n").unwrap();
        std::fs::write(d.join("bin"), "x\0base\n").unwrap();
        std::fs::write(d.join("text"), "base\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "base"]);
        git(&["checkout", "-qb", "topic"]);
        std::fs::write(d.join("gone"), "topic\n").unwrap();
        std::fs::remove_file(d.join("kept")).unwrap();
        std::fs::write(d.join("bin"), "x\0topic\n").unwrap();
        std::fs::write(d.join("text"), "topic\n").unwrap();
        git(&["commit", "-qam", "topic"]);
        git(&["checkout", "-q", "main"]);
        std::fs::remove_file(d.join("gone")).unwrap();
        std::fs::write(d.join("kept"), "main\n").unwrap();
        std::fs::write(d.join("bin"), "x\0main\n").unwrap();
        std::fs::write(d.join("text"), "main\n").unwrap();
        git(&["commit", "-qam", "main"]);
        git(&["merge", "-q", "topic"]);
        let repo = Repo::at(d);
        let reason = |path: &str| repo.stages(Path::new(path)).unwrap_err().message;
        assert_eq!(reason("gone"), "deleted on our side and changed on theirs");
        assert_eq!(reason("kept"), "changed on our side and deleted on theirs");
        assert_eq!(reason("bin"), "a binary file");

        // Their file, and our deletion.
        assert_eq!(repo.keep(Path::new("gone"), Keep::Theirs), Ok(true));
        assert_eq!(std::fs::read_to_string(d.join("gone")).unwrap(), "topic\n");
        assert_eq!(repo.keep(Path::new("kept"), Keep::Theirs), Ok(false));
        assert!(!d.join("kept").exists());
        assert_eq!(repo.keep(Path::new("bin"), Keep::Ours), Ok(true));
        assert_eq!(std::fs::read(d.join("bin")).unwrap(), b"x\0main\n");
        assert_eq!(repo.unmerged().unwrap(), [PathBuf::from("text")]);
        let staged = git(&["diff", "--cached", "--name-status"]).stdout;
        assert_eq!(
            String::from_utf8_lossy(&staged),
            "A\tgone\nD\tkept\nU\ttext\n"
        );
        let refused = repo.keep(Path::new("gone"), Keep::Ours).unwrap_err();
        assert_eq!(refused.message, "not an unmerged file");
    }

    #[test]
    fn a_side_kept_of_a_non_text_conflict_is_put_back_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .current_dir(d)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::create_dir(d.join("dir")).unwrap();
        std::fs::write(d.join("dir/gone"), "base\n").unwrap();
        std::fs::write(d.join("kept"), "base\n").unwrap();
        std::fs::write(d.join("bin"), "x\0base\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "base"]);
        git(&["checkout", "-qb", "topic"]);
        std::fs::write(d.join("dir/gone"), "topic\n").unwrap();
        std::fs::remove_file(d.join("kept")).unwrap();
        std::fs::write(d.join("bin"), "x\0topic\n").unwrap();
        git(&["commit", "-qam", "topic"]);
        git(&["checkout", "-q", "main"]);
        std::fs::remove_file(d.join("dir/gone")).unwrap();
        std::fs::write(d.join("kept"), "main\n").unwrap();
        std::fs::write(d.join("bin"), "x\0main\n").unwrap();
        git(&["commit", "-qam", "main"]);
        git(&["merge", "-q", "topic"]);
        let repo = Repo::at(d);

        let unmerged = git(&["ls-files", "-u"]);
        let status = git(&["status", "--porcelain"]);
        for (path, side) in [
            ("dir/gone", Keep::Theirs),
            ("kept", Keep::Theirs),
            ("bin", Keep::Ours),
        ] {
            let path = Path::new(path);
            let work_tree = std::fs::read(d.join(path)).ok();
            let was = repo.read_unmerged(path).unwrap();
            repo.keep(path, side).unwrap();
            assert!(!repo.unmerged().unwrap().contains(&path.to_path_buf()));

            repo.restore_unmerged(&was).unwrap();
            assert_eq!(std::fs::read(d.join(path)).ok(), work_tree, "{path:?}");
            assert_eq!(repo.read_unmerged(path).unwrap(), was, "{path:?}");
        }
        assert_eq!(git(&["ls-files", "-u"]), unmerged);
        assert_eq!(git(&["status", "--porcelain"]), status);
        assert_eq!(repo.unmerged().unwrap().len(), 3);
    }

    #[test]
    fn reads_a_commit_and_its_parent() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .args(args)
                .current_dir(d)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "t"]);
        git(&["config", "user.email", "t@example.com"]);
        std::fs::write(d.join("a"), "a\n").unwrap();
        git(&["add", "."]);
        git(&[
            "commit",
            "-q",
            "-m",
            "fix the parser\n\nIt skipped blank lines.\n\n",
        ]);
        let repo = Repo::discover(d).unwrap();
        let commit = repo.commit("HEAD").unwrap();
        assert!(commit.hash.len() >= 7, "{commit:?}");
        assert_eq!(commit.message, "fix the parser\n\nIt skipped blank lines.");
        assert_eq!(commit.subject(), "fix the parser");
        assert_eq!(commit.id.len(), 40);
        assert!(commit.id.starts_with(&commit.hash), "{commit:?}");
        assert_eq!(commit.author, "t");
        assert!(commit.time > 1_700_000_000, "{commit:?}");
        assert_eq!(repo.commit("nope"), None);

        // A signed commit, with its signature shown by `git log` and `git show`.
        let key = d.join(".key");
        let ok = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "t", "-f"])
            .arg(&key)
            .status()
            .unwrap()
            .success();
        assert!(ok, "ssh-keygen");
        git(&["config", "gpg.format", "ssh"]);
        git(&["config", "user.signingKey", key.to_str().unwrap()]);
        git(&["config", "log.showSignature", "true"]);
        git(&["commit", "-q", "-S", "--allow-empty", "-m", "signed"]);
        let commit = repo.commit("HEAD").unwrap();
        assert!(
            commit.hash.chars().all(|c| c.is_ascii_hexdigit()),
            "{commit:?}"
        );
        assert_eq!(commit.message, "signed");
        assert_eq!(repo.last_message().as_deref(), Some("signed"));

        assert!(is_parent_of("HEAD~1^", "HEAD~1"));
        assert!(is_parent_of("abc~", "abc"));
        assert!(!is_parent_of("HEAD~2", "HEAD"));
        assert!(!is_parent_of("main", "HEAD"));
    }

    #[test]
    fn status_marks_each_changed_file() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .args(args)
                .current_dir(d)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "t"]);
        git(&["config", "user.email", "t@example.com"]);
        for name in ["same.rs", "edit.rs", "gone.rs", "old.rs", "staged.rs"] {
            std::fs::write(d.join(name), format!("{name}\n")).unwrap();
        }
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "one"]);
        std::fs::write(d.join("edit.rs"), "two\n").unwrap();
        std::fs::write(d.join("staged.rs"), "two\n").unwrap();
        git(&["add", "staged.rs"]);
        std::fs::remove_file(d.join("gone.rs")).unwrap();
        git(&["mv", "old.rs", "moved.rs"]);
        std::fs::create_dir(d.join("new")).unwrap();
        std::fs::write(d.join("new/a.rs"), "a\n").unwrap();
        std::fs::write(d.join("added.rs"), "a\n").unwrap();
        git(&["add", "added.rs"]);
        let marks: Vec<(String, char)> = Repo::discover(d)
            .unwrap()
            .status()
            .unwrap()
            .into_iter()
            .map(|(p, m)| (p.display().to_string(), m))
            .collect();
        let want = [
            ("added.rs", 'A'),
            ("edit.rs", 'M'),
            ("gone.rs", 'D'),
            ("moved.rs", 'R'),
            ("new/a.rs", '?'),
            ("staged.rs", 'M'),
        ];
        assert_eq!(
            marks,
            want.map(|(p, m)| (p.to_string(), m)),
            "untracked directories are listed by file, renames by their new path"
        );

        // A rename in the work tree to a file added with `git add -N` (` R new\0old`): its
        // source is not an entry of its own.
        git(&["commit", "-q", "-am", "two"]);
        std::fs::write(
            d.join("intent.rs"),
            "a long enough line to be found renamed\n",
        )
        .unwrap();
        git(&["add", "intent.rs"]);
        git(&["commit", "-q", "-m", "three"]);
        std::fs::rename(d.join("intent.rs"), d.join("renamed.rs")).unwrap();
        git(&["add", "-N", "renamed.rs"]);
        let marks = Repo::discover(d).unwrap().status().unwrap();
        let paths: Vec<String> = marks.keys().map(|p| p.display().to_string()).collect();
        assert_eq!(paths, ["new/a.rs", "renamed.rs"]);
        assert_eq!(marks[Path::new("renamed.rs")], 'R');
    }

    #[test]
    fn branch_lines_name_the_branch_its_upstream_and_counts() {
        let head = Head::parse("main...origin/main [ahead 1, behind 22]");
        assert_eq!(head.branch.as_deref(), Some("main"));
        assert_eq!(head.upstream.as_deref(), Some("origin/main"));
        assert_eq!((head.ahead, head.behind), (1, 22));
        let head = Head::parse("fix/a.b...up/fix/a.b [behind 3]");
        assert_eq!(head.branch.as_deref(), Some("fix/a.b"));
        assert_eq!((head.ahead, head.behind), (0, 3));
        assert!(!head.gone);
        let head = Head::parse("topic...origin/topic [gone]");
        assert_eq!(head.upstream.as_deref(), Some("origin/topic"));
        assert_eq!((head.gone, head.ahead, head.behind), (true, 0, 0));
        assert_eq!(Head::parse("main").branch.as_deref(), Some("main"));
        let unborn = Head::parse("No commits yet on trunk");
        assert_eq!(unborn.branch.as_deref(), Some("trunk"));
        assert_eq!(Head::parse("HEAD (no branch)"), Head::default());
    }

    #[test]
    fn the_head_is_read_with_the_status() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .args(args)
                .current_dir(d)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "work"]);
        let repo = Repo::discover(d).unwrap();
        let (_, head) = repo.status_and_head().unwrap();
        assert_eq!(head.branch.as_deref(), Some("work"), "before any commit");
        std::fs::write(d.join("a"), "a\n").unwrap();
        git(&["add", "a"]);
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "-m",
            "a",
        ]);
        git(&["checkout", "-q", "--detach"]);
        let (marks, head) = repo.status_and_head().unwrap();
        assert!(marks.is_empty());
        assert_eq!(head.branch, None);
        assert_eq!(head.commit.as_ref().map(|c| c.len() >= 7), Some(true));
    }

    #[test]
    fn check_out_makes_or_switches_to_a_branch_at_the_commit() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .current_dir(d)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}");
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(d.join("a"), "a\n").unwrap();
        git(&["add", "a"]);
        git(&["commit", "-qm", "a"]);
        let first = git(&["rev-parse", "HEAD"]);
        std::fs::write(d.join("a"), "b\n").unwrap();
        git(&["commit", "-qam", "b"]);
        let second = git(&["rev-parse", "HEAD"]);
        let repo = Repo::at(d);
        let branch = || git(&["branch", "--show-current"]);

        let said = |oid: &str| match repo.check_out("fix", oid).unwrap() {
            Switched::Done(said) => said,
            other => format!("{other:?}"),
        };
        let (one, two) = (&first[..7], &second[..7]);
        assert_eq!(
            said(&first),
            format!("made branch fix at {one} and switched to it")
        );
        assert_eq!(
            (branch(), git(&["rev-parse", "HEAD"])),
            ("fix".into(), first.clone())
        );
        assert_eq!(said(&first), "already on branch fix");
        git(&["switch", "-q", "main"]);
        assert_eq!(said(&first), "switched to branch fix");
        assert_eq!(branch(), "fix");

        // One behind moves forward, unless that would lose changes, then neither moves.
        let forward = format!("forward 1 commit to {two}: it was at {one}");
        std::fs::write(d.join("a"), "mine\n").unwrap();
        assert_eq!(said(&second), "WouldLose");
        assert_eq!(git(&["rev-parse", "fix"]), first);
        git(&["checkout", "-q", "a"]);
        std::fs::write(d.join("new"), "mine\n").unwrap();
        assert_eq!(said(&second), format!("moved fix {forward}"));
        assert_eq!(git(&["rev-parse", "HEAD"]), second);
        assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "b\n");
        for from in ["main", "one"] {
            git(&["switch", "-q", "-C", from, &second]);
            git(&["branch", "-f", "fix", &first]);
            if from == "one" {
                git(&["reset", "-q", "--hard", &first]);
                git(&["commit", "-q", "--allow-empty", "-m", "c"]);
                std::fs::write(d.join("a"), "mine\n").unwrap();
                assert_eq!(said(&second), "WouldLose");
                assert_eq!(
                    (branch(), git(&["rev-parse", "fix"])),
                    (from.into(), first.clone())
                );
                git(&["checkout", "-q", "a"]);
            }
            let moved = format!("switched to branch fix and moved it {forward}");
            assert_eq!(said(&second), moved);
            assert_eq!(branch(), "fix");
        }
        assert!(d.join("new").exists());

        // One with commits over it stays. One that has some of its own is left alone.
        git(&["switch", "-q", "main"]);
        let over = "switched to branch fix, which has 1 commit the pull request does not";
        assert_eq!(said(&first), over);
        assert_eq!(git(&["rev-parse", "HEAD"]), second);
        git(&["switch", "-q", "main"]);
        let refused = repo.check_out("one", &second).unwrap_err().to_string();
        assert!(refused.starts_with("branch one has 1 commit the pull request does not"));
        assert!(refused.contains("lacks 1 commit of it"), "{refused}");
        assert_eq!(branch(), "main");
        git(&["switch", "-q", "fix"]);
        git(&["reset", "-q", "--keep", &first]);
        assert!(repo.check_out("-f", &second).is_err());
        assert!(
            repo.check_out("a..b", &second).is_err(),
            "not a branch name"
        );

        // Changes that would be lost refuse the switch.
        std::fs::write(d.join("a"), "mine\n").unwrap();
        assert_eq!(repo.check_out("other", &second), Ok(Switched::WouldLose));
        assert_eq!(branch(), "fix");
        assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "mine\n");
    }

    #[test]
    fn branches_and_commits_are_listed_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let git = |args: &[&str], date: &str| {
            let ok = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .current_dir(d)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_COMMITTER_DATE", date)
                .env("GIT_AUTHOR_DATE", date)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"], "");
        let repo = Repo::discover(d).unwrap();
        assert_eq!(repo.log(5).unwrap(), [], "before any commit");
        let commit = |message: &str, date: &str| {
            git(&["commit", "-q", "--allow-empty", "-m", message], date)
        };
        commit("one", "2026-01-01T00:00:00Z");
        git(&["branch", "old"], "");
        commit("two", "2026-01-02T00:00:00Z");
        git(&["checkout", "-q", "-b", "topic"], "");
        commit("three", "2026-01-03T00:00:00Z");
        // A remote's HEAD is a symbolic ref, left out.
        git(&["update-ref", "refs/remotes/origin/main", "main"], "");
        git(
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/main",
            ],
            "",
        );

        let names = |revs: Vec<Revision>| -> Vec<(String, String)> {
            revs.into_iter().map(|r| (r.name, r.subject)).collect()
        };
        let pair = |name: &str, subject: &str| (name.to_owned(), subject.to_owned());
        let branches = names(repo.branches().unwrap());
        assert_eq!(branches[0], pair("topic", "three"));
        assert_eq!(branches[3], pair("old", "one"));
        assert!(branches.contains(&pair("origin/main", "two")));
        assert_eq!(branches.len(), 4, "{branches:?}");
        let log = repo.log(2).unwrap();
        assert_eq!(
            log.iter().map(|r| r.subject.as_str()).collect::<Vec<_>>(),
            ["three", "two"]
        );
        assert!(log[0].name.len() >= 7);
        let base = repo.merge_base("old", "topic").unwrap();
        assert_eq!(
            Some(base[..7].to_owned()),
            repo.commit("old").map(|c| c.hash[..7].to_owned())
        );
        assert!(repo.merge_base("-x", "topic").is_err());
    }

    #[test]
    fn a_repository_inside_the_work_tree_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let git = |args: &[&str], at: &Path| {
            let ok = Command::new("git")
                .args(args)
                .current_dir(at)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"], d);
        git(&["config", "user.name", "t"], d);
        git(&["config", "user.email", "t@example.com"], d);
        std::fs::write(d.join("a.rs"), "a\n").unwrap();
        git(&["add", "."], d);
        git(&["commit", "-q", "-m", "one"], d);
        std::fs::create_dir(d.join("scratch")).unwrap();
        git(&["init", "-q"], &d.join("scratch"));
        std::fs::write(d.join("scratch/x"), "x\n").unwrap();
        std::fs::write(d.join("a.rs"), "a longer line\n").unwrap();
        std::fs::write(d.join("new.rs"), "n\n").unwrap();
        let repo = Repo::discover(d).unwrap();
        let files = repo.files(None).unwrap();
        assert_eq!(files, [PathBuf::from("a.rs"), PathBuf::from("new.rs")]);
        let changed: Vec<PathBuf> = (repo.changed("HEAD", None, None).unwrap())
            .into_iter()
            .map(|c| c.path)
            .collect();
        assert_eq!(changed, [PathBuf::from("a.rs"), PathBuf::from("new.rs")]);
        repo.mark_reviewed().unwrap();

        // One in an untracked directory, which git lists as a whole.
        std::fs::create_dir_all(d.join("tools/scratch")).unwrap();
        git(&["init", "-q"], &d.join("tools/scratch"));
        std::fs::write(d.join("tools/t.rs"), "t\n").unwrap();
        let marked = repo.mark_reviewed().unwrap();
        let tree = repo
            .git(&["ls-tree", "-r", "--name-only", &marked])
            .unwrap();
        assert_eq!(
            String::from_utf8(tree).unwrap(),
            "a.rs\nnew.rs\ntools/t.rs\n"
        );
    }

    #[test]
    fn a_review_snapshot_needs_no_identity() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .current_dir(d)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(d.join("a.rs"), "one\n").unwrap();
        git(&["add", "a.rs"]);
        git(&["commit", "-q", "-m", "one"]);
        // No name git takes, whatever the user's own config has.
        git(&["config", "user.name", ""]);
        git(&["config", "user.useConfigOnly", "true"]);
        std::fs::write(d.join("a.rs"), "two\n").unwrap();
        let repo = Repo::discover(d).unwrap();
        let marked = repo.mark_reviewed().unwrap();
        assert_eq!(repo.last_reviewed(), Some(marked));
    }

    #[test]
    fn git_runs_without_prompts_stdin_or_optional_locks() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .current_dir(d)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        std::fs::write(d.join("a"), "a\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "one"]);
        let repo = Repo::discover(d).unwrap();
        let env = repo.git(&["-c", "alias.e=!env", "e"]).unwrap();
        let env = String::from_utf8(env).unwrap();
        for var in ["GIT_TERMINAL_PROMPT=0", "GIT_OPTIONAL_LOCKS=0"] {
            assert!(env.lines().any(|l| l == var), "{var}");
        }
        // Nothing is read from this process's standard input (an MCP client's messages).
        let hashed = repo.git(&["hash-object", "--stdin"]).unwrap();
        assert_eq!(
            String::from_utf8(hashed).unwrap().trim(),
            "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"
        );
        // Reading the status leaves the index alone, so it never holds `index.lock` against
        // the user's own git commands.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(d.join("a"), "a\n").unwrap();
        let index = std::fs::read(d.join(".git/index")).unwrap();
        repo.status().unwrap();
        assert_eq!(std::fs::read(d.join(".git/index")).unwrap(), index);
    }

    #[test]
    fn revisions_starting_with_a_dash_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let ok = Command::new("git")
            .args(["init", "-q"])
            .current_dir(d)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        std::fs::write(d.join("a"), "a\n").unwrap();
        let repo = Repo::discover(d).unwrap();
        let out = d.join("written");
        let output = format!("--output={}", out.display());
        let pager = format!("--open-files-in-pager=touch {}", out.display());
        let refused = |e: Error| assert_eq!(e.message, "not a revision", "{}", e.command);
        refused(repo.changed(&output, None, None).unwrap_err());
        refused(repo.changed("HEAD", Some(&output), None).unwrap_err());
        refused(repo.read(Some(&output), Path::new("a")).unwrap_err());
        refused(repo.references(Some(&pager), "a").unwrap_err());
        refused(
            repo.find(
                Some(&pager),
                "aa",
                Default::default(),
                &Default::default(),
                5,
            )
            .unwrap_err(),
        );
        refused(repo.files(Some("-x")).unwrap_err());
        assert!(!out.exists(), "git took a revision for an option");
    }

    #[test]
    fn many_files_are_read_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let git = |args: &[&str]| {
            let me = ["-c", "user.name=t", "-c", "user.email=t@t"];
            run(d, &[&me[..], args].concat()).unwrap()
        };
        git(&["init", "-q"]);
        std::fs::create_dir(d.join("sub")).unwrap();
        // More than a pipe holds, in names and in text.
        let long = "x".repeat(150);
        let mut paths: Vec<PathBuf> = (0..600).map(|n| format!("sub/{long}{n}").into()).collect();
        for (n, path) in paths.iter().enumerate() {
            std::fs::write(d.join(path), format!("{n}\n{long}")).unwrap();
        }
        std::fs::write(d.join("binary"), b"\xff\0").unwrap();
        std::fs::write(d.join("empty"), "").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "one"]);
        paths.extend(["gone", "sub", "binary", "empty", "a\nb"].map(PathBuf::from));
        let repo = Repo::discover(d).unwrap();
        for rev in [Some("HEAD"), None] {
            let texts = repo.read_all(rev, &paths).unwrap();
            assert_eq!(texts.len(), 605);
            for (n, text) in texts[..600].iter().enumerate() {
                assert_eq!(text.as_deref(), Some(&*format!("{n}\n{long}")));
            }
            assert_eq!(texts[600..], [None, None, None, Some(String::new()), None]);
        }
    }

    #[test]
    fn files_are_the_work_trees_or_a_commits() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .args(args)
                .current_dir(d)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "t"]);
        git(&["config", "user.email", "t@example.com"]);
        std::fs::create_dir(d.join("src")).unwrap();
        std::fs::write(d.join("src/lib.rs"), "one\n").unwrap();
        std::fs::write(d.join("gone.rs"), "one\n").unwrap();
        std::fs::write(d.join(".gitignore"), "ignored.log\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "one"]);
        std::fs::remove_file(d.join("gone.rs")).unwrap();
        std::fs::write(d.join("new.rs"), "two\n").unwrap();
        std::fs::write(d.join("ignored.log"), "x\n").unwrap();
        let repo = Repo::discover(d).unwrap();
        let names = |files: Vec<PathBuf>| -> Vec<String> {
            files.iter().map(|f| f.display().to_string()).collect()
        };
        assert_eq!(
            names(repo.files(None).unwrap()),
            [".gitignore", "new.rs", "src/lib.rs"],
            "tracked and untracked, without ignored or removed files"
        );
        assert_eq!(
            names(repo.files(Some("HEAD")).unwrap()),
            [".gitignore", "gone.rs", "src/lib.rs"]
        );
        assert!(repo.files(Some("--all")).is_err());

        // Repositories in it: one not added is listed beside the files, a submodule as one too.
        git(&["init", "-q", "src/own"]);
        std::fs::write(d.join("src/own/x.rs"), "x\n").unwrap();
        std::fs::write(d.join("a\tb"), "x\n").unwrap();
        let named = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
        git(&["init", "-q", "added"]);
        let first = ["commit", "-q", "--allow-empty", "-m", "one"];
        git(&[&["-C", "added"][..], &named, &first].concat());
        git(&["-c", "advice.addEmbeddedRepo=false", "add", "added", "a\tb"]);
        let found = repo.files_and_repositories().unwrap();
        let files = [".gitignore", "a\tb", "added", "new.rs", "src/lib.rs"];
        assert_eq!(names(found.files), files);
        assert_eq!(names(found.repositories), ["added", "src/own"]);
        git(&["rm", "-qf", "--cached", "added", "a\tb"]);
        for path in ["added", "src/own"] {
            std::fs::remove_dir_all(d.join(path)).unwrap();
        }
        std::fs::remove_file(d.join("a\tb")).unwrap();

        // Outside a sparse checkout's directories: not in the work tree.
        std::fs::create_dir(d.join("docs")).unwrap();
        std::fs::write(d.join("docs/x.md"), "x\n").unwrap();
        git(&["add", "docs"]);
        git(&["commit", "-q", "-m", "docs"]);
        git(&["sparse-checkout", "set", "src"]);
        assert!(!d.join("docs/x.md").exists());
        assert_eq!(
            names(repo.files(None).unwrap()),
            [".gitignore", "new.rs", "src/lib.rs"],
            "docs/x.md is outside it"
        );
        // One made there is listed, diffed, and in what is marked reviewed, as git's status has it,
        // whichever way git keeps the index.
        for sparse_index in ["--no-sparse-index", "--sparse-index"] {
            git(&["sparse-checkout", "set", "--cone", sparse_index, "src"]);
            std::fs::create_dir_all(d.join("docs")).unwrap();
            std::fs::write(d.join("docs/new.md"), "n\n").unwrap();
            let changed = repo.changed("HEAD", None, None).unwrap();
            let paths: Vec<String> =
                (changed.iter().map(|f| f.path.display().to_string())).collect();
            assert_eq!(
                paths,
                ["docs/new.md", "gone.rs", "new.rs"],
                "{sparse_index}"
            );
            let marked = repo.mark_reviewed().unwrap();
            let held = Command::new("git")
                .args(["ls-tree", "-r", "--name-only", &marked])
                .current_dir(d)
                .output()
                .unwrap();
            let held = String::from_utf8(held.stdout).unwrap();
            let all = [
                ".gitignore",
                "docs/new.md",
                "docs/x.md",
                "new.rs",
                "src/lib.rs",
            ];
            assert_eq!(held.lines().collect::<Vec<_>>(), all, "{sparse_index}");
        }
        // As is one that conflicts there resolved.
        std::fs::remove_file(d.join("docs/new.md")).unwrap();
        git(&["add", "new.rs"]);
        git(&["commit", "-q", "-m", "new"]);
        git(&["sparse-checkout", "disable"]);
        let main = repo.checked_out().unwrap();
        for (branch, text) in [("other", "other\n"), (main.as_str(), "main\n")] {
            if branch == "other" {
                git(&["switch", "-q", "-c", branch]);
            } else {
                git(&["switch", "-q", branch]);
            }
            std::fs::write(d.join("docs/x.md"), text).unwrap();
            git(&["commit", "-q", "-am", branch]);
        }
        git(&["sparse-checkout", "set", "src"]);
        assert_eq!(
            repo.start_operation(crate::operation::Operation::Merge, "other"),
            Ok(crate::operation::Started::Conflicts)
        );
        std::fs::write(d.join("docs/x.md"), "both\n").unwrap();
        repo.add(Path::new("docs/x.md")).unwrap();
        let left = repo.git(&["ls-files", "--unmerged"]).unwrap();
        assert_eq!(String::from_utf8_lossy(&left), "");
    }

    #[test]
    fn review_snapshots_hold_the_work_tree_and_change_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .args(args)
                .current_dir(d)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "t"]);
        git(&["config", "user.email", "t@example.com"]);
        std::fs::write(d.join("a.rs"), "one\n").unwrap();
        git(&["add", "a.rs"]);
        git(&["commit", "-q", "-m", "one"]);
        let repo = Repo::discover(d).unwrap();
        let text = |out: Vec<u8>| String::from_utf8(out).unwrap();
        let head = text(repo.git(&["rev-parse", "HEAD"]).unwrap());
        assert_eq!(repo.last_reviewed(), None);
        assert_eq!(repo.last_reviewed_at(), None);

        // A clean work tree's snapshot is HEAD.
        let clean = repo.mark_reviewed().unwrap();
        let since = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() as i64;
        let at = repo.last_reviewed_at().unwrap();
        assert!((since - 60..=since).contains(&at), "{at} is not now");
        assert_eq!(clean, head.trim());
        assert_eq!(repo.last_reviewed(), Some(clean.clone()));

        std::fs::write(d.join("a.rs"), "one\ntwo\n").unwrap();
        let status = text(repo.git(&["status", "--porcelain"]).unwrap());
        let changed = repo.mark_reviewed().unwrap();
        assert_ne!(changed, clean);
        assert_eq!(repo.last_reviewed(), Some(changed.clone()));
        let spec = format!("{changed}:a.rs");
        assert_eq!(text(repo.git(&["show", &spec]).unwrap()), "one\ntwo\n");
        assert_eq!(
            text(repo.git(&["status", "--porcelain"]).unwrap()),
            status,
            "the work tree and index are as they were"
        );
        assert_eq!(text(repo.git(&["stash", "list"]).unwrap()), "");
        let log = text(repo.git(&["reflog", "show", REVIEWED_REF]).unwrap());
        assert_eq!(
            log.lines().count(),
            2,
            "earlier snapshots stay in the reflog"
        );

        // What changed since is the diff from the snapshot to the work tree.
        std::fs::write(d.join("a.rs"), "one\ntwo\nthree\n").unwrap();
        let since = text(repo.git(&["diff", "--numstat", &changed]).unwrap());
        assert_eq!(since, "1\t0\ta.rs\n");

        // Untracked files are in it unless ignored, and stay untracked.
        std::fs::write(d.join(".gitignore"), "*.log\n").unwrap();
        std::fs::write(d.join("new.rs"), "new\n").unwrap();
        std::fs::write(d.join("out.log"), "noise\n").unwrap();
        let status = text(repo.git(&["status", "--porcelain"]).unwrap());
        let with_new = repo.mark_reviewed().unwrap();
        let files = text(
            repo.git(&["ls-tree", "-r", "--name-only", &with_new])
                .unwrap(),
        );
        assert_eq!(files, ".gitignore\na.rs\nnew.rs\n");
        assert_eq!(text(repo.git(&["status", "--porcelain"]).unwrap()), status);
        assert!(status.contains("?? new.rs"), "{status}");
        let scratch: Vec<_> = std::fs::read_dir(d.join(".git"))
            .unwrap()
            .filter_map(|e| e.unwrap().file_name().into_string().ok())
            .filter(|name| name.starts_with("detente-"))
            .collect();
        assert_eq!(scratch, Vec::<String>::new(), "the index copy is removed");
    }

    #[test]
    fn each_work_tree_has_its_own_review_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("main");
        std::fs::create_dir(&d).unwrap();
        let git = |at: &Path, args: &[&str]| {
            let ok = Command::new("git")
                .args(args)
                .current_dir(at)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&d, &["init", "-q", "-b", "main"]);
        git(&d, &["config", "user.name", "t"]);
        git(&d, &["config", "user.email", "t@example.com"]);
        std::fs::write(d.join("a.rs"), "one\n").unwrap();
        git(&d, &["add", "a.rs"]);
        git(&d, &["commit", "-q", "-m", "one"]);
        let linked = dir.path().join("linked");
        git(
            &d,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "other",
                linked.to_str().unwrap(),
            ],
        );
        let (main, other) = (
            Repo::discover(&d).unwrap(),
            Repo::discover(&linked).unwrap(),
        );

        std::fs::write(d.join("a.rs"), "main\n").unwrap();
        let marked = main.mark_reviewed().unwrap();
        assert_eq!(other.last_reviewed(), None, "not the other work tree's");
        std::fs::write(linked.join("a.rs"), "linked\n").unwrap();
        let theirs = other.mark_reviewed().unwrap();
        assert_eq!(main.last_reviewed(), Some(marked));
        assert_eq!(other.last_reviewed(), Some(theirs));
    }
}
