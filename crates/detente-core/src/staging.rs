//! Staging, discarding, and committing changes (GITOPS-1, GITOPS-2). A change is one of the work
//! tree from `HEAD`, as a work tree diff shows it: the index has all of a file's, some of its
//! lines', or none.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::diff::{Diff, Row};
use crate::git::{Error, LOST_NAME, Repo, has_lost_name};
use crate::wait::CANCELLED;

/// How much of a changed file is staged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Staged {
    No,
    /// Some of its changes, or it was edited after it was staged.
    Part,
    All,
    /// It has a conflict to resolve, so it cannot be.
    Conflict,
}

/// Changed lines of a file, from 1: those of `HEAD`'s version removed, and those of the work
/// tree's added.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangedLines {
    pub removed: BTreeSet<usize>,
    pub added: BTreeSet<usize>,
}

impl ChangedLines {
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.added.is_empty()
    }

    /// The changed lines among `rows`.
    pub fn of(rows: &[Row]) -> Self {
        let mut lines = Self::default();
        for row in rows {
            match row {
                Row::Removed { old } => lines.removed.insert(*old),
                Row::Added { new } => lines.added.insert(*new),
                Row::Same { .. } => false,
            };
        }
        lines
    }

    pub fn has(&self, row: &Row) -> bool {
        match row {
            Row::Removed { old } => self.removed.contains(old),
            Row::Added { new } => self.added.contains(new),
            Row::Same { .. } => false,
        }
    }

    fn with(&self, other: &Self) -> Self {
        ChangedLines {
            removed: &self.removed | &other.removed,
            added: &self.added | &other.added,
        }
    }

    fn without(&self, other: &Self) -> Self {
        ChangedLines {
            removed: &self.removed - &other.removed,
            added: &self.added - &other.added,
        }
    }
}

/// How many places [`staged_rows`] looks at before it gives up on a file.
const PLACES: usize = 2_000_000;

/// Whose line a line both texts have is: they can end it differently.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shared {
    Head,
    Work,
}

/// The text between `head` and `work`, whose diff is `rows`, that has the changes `taken`.
fn compose(rows: &[Row], head: &str, work: &str, taken: &ChangedLines, shared: Shared) -> String {
    let head: Vec<&str> = head.split_inclusive('\n').collect();
    let work: Vec<&str> = work.split_inclusive('\n').collect();
    let mut text = String::new();
    for row in rows {
        let line = match row {
            Row::Same { new, .. } if shared == Shared::Work => work.get(new - 1),
            Row::Same { old, .. } => head.get(old - 1),
            Row::Removed { old } if !taken.has(row) => head.get(old - 1),
            Row::Added { new } if taken.has(row) => work.get(new - 1),
            _ => None,
        };
        // A last line without a line break can come before others.
        if line.is_some() && !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(line.unwrap_or(&""));
    }
    text
}

/// Which of the changes `rows` from `head` to `work` are in `index`, a text between them;
/// `None` when it is not one: it has lines neither has, as when a file staged is edited again.
fn staged_rows(rows: &[Row], head: &str, work: &str, index: &str) -> Option<ChangedLines> {
    let head: Vec<&str> = head.lines().collect();
    let work: Vec<&str> = work.lines().collect();
    let index: Vec<&str> = index.lines().collect();
    // For each row, the places in `index` that can come after it, with whether the row's line
    // is the one before the place.
    let mut after: Vec<HashMap<usize, bool>> = Vec::with_capacity(rows.len());
    let mut places: Vec<usize> = vec![0];
    let mut seen = 0;
    for row in rows {
        let (line, may_skip) = match row {
            Row::Same { old, .. } => (head.get(old - 1)?, false),
            Row::Removed { old } => (head.get(old - 1)?, true),
            Row::Added { new } => (work.get(new - 1)?, true),
        };
        let mut next = HashMap::new();
        for &at in &places {
            if index.get(at) == Some(line) {
                next.insert(at + 1, true);
            }
            if may_skip {
                next.entry(at).or_insert(false);
            }
        }
        places = next.keys().copied().collect();
        seen += places.len();
        if places.is_empty() || seen > PLACES {
            return None;
        }
        after.push(next);
    }
    let mut at = index.len();
    let mut staged = ChangedLines::default();
    for (row, places) in rows.iter().zip(&after).rev() {
        let there = *places.get(&at)?;
        match row {
            Row::Removed { old } if !there => {
                staged.removed.insert(*old);
            }
            Row::Added { new } if there => {
                staged.added.insert(*new);
            }
            _ => {}
        }
        at -= usize::from(there);
    }
    (at == 0).then_some(staged)
}

/// A file's versions, as the repository stores them; one that is missing is empty.
struct Versions {
    head: String,
    index: String,
    work: String,
}

/// A change of a work tree diff: a file, with its path in `HEAD` when it was renamed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedPath {
    pub path: PathBuf,
    pub old: Option<PathBuf>,
}

impl ChangedPath {
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        std::iter::once(self.path.as_path()).chain(self.old.as_deref())
    }
}

/// What is checked out and changed in a work tree, as the agent tool `get_status` reads it
/// (AGENT-8).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct WorkStatus {
    pub repo: PathBuf,
    /// The branch checked out, or the commit when there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detached_at: Option<String>,
    /// The branch's upstream, and how many commits each has that the other does not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    /// Whether the upstream was deleted.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub upstream_gone: bool,
    pub ahead: usize,
    pub behind: usize,
    /// The operation in progress: `merge`, `rebase`, ...
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    pub files: Vec<FileStatus>,
}

/// One changed file of a [`WorkStatus`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FileStatus {
    /// Its path from the repository's root.
    pub path: PathBuf,
    /// `added`, `modified`, `deleted`, `untracked`, or `unmerged`; `unchanged` for one listed
    /// only for its unsaved edits.
    pub change: &'static str,
    pub staged: Staged,
    /// What a view of it has that the work tree does not.
    #[serde(flatten)]
    pub edits: crate::command::Unsaved,
}

impl WorkStatus {
    /// Notes the unsaved edits of `file`, listing it when nothing else is changed in it.
    pub fn note_unsaved(&mut self, file: crate::command::UnsavedFile) {
        match self.files.iter_mut().find(|f| f.path == file.path) {
            Some(changed) => changed.edits = file.edits,
            None => self.files.push(FileStatus {
                path: file.path,
                change: "unchanged",
                staged: Staged::No,
                edits: file.edits,
            }),
        }
    }
}

impl Repo {
    /// What is checked out and which files are changed. A renamed file is two, one deleted and
    /// one added.
    pub fn work_status(&self) -> Result<WorkStatus, Error> {
        let (marks, head) = self.status_and_head()?;
        let files = (self.staged()?.into_iter())
            .map(|(path, staged)| {
                let change = match marks.get(&path) {
                    _ if staged == Staged::Conflict => "unmerged",
                    Some('?') => "untracked",
                    Some('A' | 'R') => "added",
                    Some('M') => "modified",
                    // Not marked itself, as the old path of a rename.
                    Some('D') | None => "deleted",
                    Some(_) => "modified",
                };
                FileStatus {
                    path,
                    change,
                    staged,
                    edits: Default::default(),
                }
            })
            .collect();
        Ok(WorkStatus {
            repo: self.root().to_path_buf(),
            branch: head.branch,
            detached_at: head.commit,
            upstream: head.upstream,
            upstream_gone: head.gone,
            ahead: head.ahead,
            behind: head.behind,
            operation: self.operation().map(|op| op.to_string()),
            files,
        })
    }

    /// Stages the changed files at `paths` or in the directories there, or with `stage` false
    /// takes them out of the index. A path with nothing changed is refused, before any is
    /// staged. A submodule at an older commit than the one recorded is only staged by its own
    /// path. One with only changes of its own, and a repository not added, cannot be staged.
    pub fn stage_paths(&self, paths: &[PathBuf], stage: bool) -> Result<(), String> {
        let (changed, submodules) = self.staged_and_submodules().map_err(|e| e.to_string())?;
        // A repository not added is listed as its directory (`sub/`).
        let not_added = |path: &Path| path.as_os_str().as_encoded_bytes().ends_with(b"/");
        let left_out = |path: &PathBuf| {
            let moved = submodules.get(path);
            stage && (matches!(moved, Some(Moved::Behind | Moved::Within)) || not_added(path))
        };
        let mut files = BTreeSet::new();
        for path in paths {
            let before = files.len();
            // The root is the empty path, which every one starts with.
            let under = changed.iter().filter(|(file, _)| file.starts_with(path));
            for (file, staged) in under {
                if *staged == Staged::Conflict {
                    let file = file.display();
                    return Err(format!("{file} has a conflict to resolve first"));
                }
                if file != path && left_out(file) {
                    continue;
                }
                if stage && submodules.get(file) == Some(&Moved::Within) {
                    let file = file.display();
                    return Err(format!(
                        "{file} only has changes of its own: commit them in it first"
                    ));
                }
                if stage && not_added(file) {
                    return Err(format!("{} is a repository of its own", path.display()));
                }
                files.insert(file.clone());
            }
            if files.len() == before && !changed.keys().any(|file| file.starts_with(path)) {
                return Err(match path.as_os_str().is_empty() {
                    true => "nothing is changed".into(),
                    false => format!("nothing is changed in {}", path.display()),
                });
            }
        }
        let files: Vec<ChangedPath> = (files.into_iter())
            .map(|path| ChangedPath { path, old: None })
            .collect();
        match stage {
            true => self.stage(&files),
            false => self.unstage(&files),
        }
        .map_err(|e| e.to_string())
    }

    /// The changes of the file at `path` that touch lines `first` to `last` of it as the work
    /// tree has it, each whole. Lines removed touch those they were between.
    pub fn changes_at(
        &self,
        path: &Path,
        first: usize,
        last: usize,
    ) -> Result<ChangedLines, String> {
        let file = ChangedPath {
            path: path.to_path_buf(),
            old: None,
        };
        let versions = self.versions(&file)?;
        let rows = Diff::lines(&versions.head, &versions.work).rows;
        let (mut found, mut line) = (ChangedLines::default(), 0);
        for run in
            rows.chunk_by(|a, b| matches!(a, Row::Same { .. }) == matches!(b, Row::Same { .. }))
        {
            let before = line;
            let of = ChangedLines::of(run);
            line = match run.last() {
                Some(Row::Same { new, .. }) => *new,
                _ => before + of.added.len(),
            };
            let (from, to) = match of.added.is_empty() {
                true => (before, before + 1),
                false => (before + 1, line),
            };
            if !of.is_empty() && from <= last && to >= first {
                found = found.with(&of);
            }
        }
        match found.is_empty() {
            true => Err(format!(
                "nothing is changed at lines {first}-{last} of {}",
                path.display()
            )),
            false => Ok(found),
        }
    }

    /// How much of each changed file is staged. A renamed file git finds only by comparing is
    /// here as two, its old path and its new one ([`staged_of`]).
    pub fn staged(&self) -> Result<BTreeMap<PathBuf, Staged>, Error> {
        let entries = self.index_entries()?.into_iter();
        Ok(entries.map(|entry| (entry.path, entry.staged)).collect())
    }

    /// [`Self::staged`], and the submodules that changed.
    pub fn staged_and_submodules(&self) -> Result<StagedAndSubmodules, Error> {
        let entries = self.index_entries()?;
        let submodules = (entries.iter())
            .filter_map(|entry| {
                let sub = entry.submodule.as_ref()?;
                let moved = match sub.gone {
                    true => Moved::Gone,
                    false if sub.differs && self.goes_back(&entry.path, &sub.recorded) => {
                        Moved::Behind
                    }
                    false if sub.moved => Moved::Away,
                    false => Moved::Within,
                };
                Some((entry.path.clone(), moved))
            })
            .collect();
        let staged = entries.into_iter().map(|e| (e.path, e.staged)).collect();
        Ok((staged, submodules))
    }

    fn index_entries(&self) -> Result<Vec<IndexEntry>, Error> {
        let status = ["status", "--porcelain=v2", "--no-renames", "-z"];
        let out = self.git(&[&status[..], &["--untracked-files=all"]].concat())?;
        let out = String::from_utf8_lossy(&out);
        Ok(out.split_terminator('\0').filter_map(index_entry).collect())
    }

    /// Whether submodule `path` is at a commit before `recorded`, or does not have that yet.
    fn goes_back(&self, path: &Path, recorded: &str) -> bool {
        let at = self.root().join(path);
        let at = at.to_string_lossy();
        let before = ["merge-base", "--is-ancestor", "HEAD", recorded];
        self.git(&[&["-C", &at], &before[..]].concat()).is_ok()
            || (self.git(&["-C", &at, "cat-file", "-e", recorded])).is_err()
    }

    /// Checks out in submodule `path` the commit `HEAD` has for it, fetched from where the
    /// submodule is when it is not here, and its files again when its folder is gone. git refuses
    /// when changes in the submodule are in the way.
    pub fn update_submodule(&self, path: &Path) -> Result<String, String> {
        let shown = path.display().to_string();
        let failed = |e: Error| format!("could not update {shown}: {}", e.message.trim());
        let root = self.root().join(path).to_string_lossy().into_owned();
        let at = || {
            let at = self.git(&["-C", &root, "rev-parse", "HEAD"])?;
            Ok(String::from_utf8_lossy(at.get(..7).unwrap_or(&at)).into_owned())
        };
        let was = match self.root().join(path).join(".git").exists() {
            true => Some(at().map_err(failed)?),
            // The one that would be found is this one.
            false => None,
        };
        let file = ChangedPath {
            path: path.to_path_buf(),
            old: None,
        };
        // It is the commit of the index that is checked out.
        self.unstage(&[file]).map_err(failed)?;
        let update = ["submodule", "update", "--quiet", "--init", "--", &shown];
        self.git_transfer(&update).map_err(failed)?;
        let now = at().map_err(failed)?;
        Ok(match was {
            Some(was) => format!("updated {shown} to {now}, it was at {was}"),
            None => format!("checked out {shown} at {now} again"),
        })
    }

    /// Stages all that changed in `files`.
    pub fn stage(&self, files: &[ChangedPath]) -> Result<(), Error> {
        let (files, left) = named(files);
        if !files.is_empty() {
            self.index_as_work_tree(&files, &[])?;
        }
        left
    }

    /// Makes the index have `files` as the work tree does, with `env` set for git.
    fn index_as_work_tree(
        &self,
        files: &[ChangedPath],
        env: &[(&str, &Path)],
    ) -> Result<(), Error> {
        // A directory in the place of a file: the file is gone, and git refuses to be told of
        // the directory once the index has a file in it. So it does of a file behind a link.
        let (gone, rest): (Vec<&Path>, Vec<&Path>) = (files.iter().flat_map(ChangedPath::paths))
            .partition(|path| self.is_plain_dir(path) || self.is_behind_link(path));
        if !gone.is_empty() {
            let remove = ["update-index", "--force-remove", "-z", "--stdin"];
            self.git_with(&remove, env, &ended_by_nul(gone))?;
        }
        // Not `add` alone: a path that is in neither the work tree nor the index any more, as
        // the old one of a rename already staged, is an error to it. The index has no file and
        // directory of one name: staging one takes the other out.
        let update = ["update-index", "--add", "--remove", "--replace"];
        let update = [&update[..], &["-z", "--stdin"]].concat();
        self.git_with(&update, env, &ended_by_nul(rest)).map(drop)
    }

    /// Whether the work tree has a directory at `path` that is not a repository of its own.
    fn is_plain_dir(&self, path: &Path) -> bool {
        let at = self.root().join(path);
        let is_dir = std::fs::symlink_metadata(&at).is_ok_and(|meta| meta.is_dir());
        is_dir && !at.join(".git").exists()
    }

    /// Takes all that is staged of `files` out of the index, leaving the work tree.
    pub fn unstage(&self, files: &[ChangedPath]) -> Result<(), Error> {
        let (files, left) = named(files);
        if !files.is_empty() {
            let reset = ["reset", "--quiet", "--pathspec-from-file=-"];
            self.on_index(&[&reset[..], &["--pathspec-file-nul"]].concat(), &files)?;
        }
        left
    }

    /// Runs `git args`, which reads paths ended by NUL, on the paths of `files`.
    fn on_index(&self, args: &[&str], files: &[ChangedPath]) -> Result<(), Error> {
        let args = [&["--literal-pathspecs"], args].concat();
        let paths = ended_by_nul(files.iter().flat_map(ChangedPath::paths));
        self.git_with(&args, &[], &paths).map(drop)
    }

    /// Which of the lines `file` changed are staged; `None` when the index has another text of
    /// it than some of them make, as when it was edited after it was staged.
    pub fn staged_lines(&self, file: &ChangedPath) -> Result<Option<ChangedLines>, String> {
        let versions = self.versions(file)?;
        let rows = Diff::lines(&versions.head, &versions.work).rows;
        let Versions { head, index, work } = &versions;
        Ok(staged_rows(&rows, head, work, index))
    }

    fn versions(&self, file: &ChangedPath) -> Result<Versions, String> {
        named(std::slice::from_ref(file)).1.map_err(|e| e.message)?;
        let text = |bytes: Vec<u8>| {
            String::from_utf8(bytes).map_err(|_| "the file is not text: stage all of it")
        };
        let blob = |of: &str| self.git(&["cat-file", "blob", of]).unwrap_or_default();
        let (path, old) = (&file.path, file.old.as_ref().unwrap_or(&file.path));
        let index = text(blob(&format!(":0:{}", path.display())))?;
        let at = self.root().join(path);
        let work = match std::fs::symlink_metadata(&at) {
            Ok(_) if self.is_behind_link(path) => Vec::new(),
            Ok(meta) if !meta.is_file() => return Err("not a regular file: stage all of it".into()),
            Ok(_) if index.contains("\r\n") => self.added(path).map_err(|e| e.to_string())?,
            Ok(_) => self.cleaned(path).map_err(|e| e.to_string())?,
            Err(_) => Vec::new(),
        };
        let versions = Versions {
            head: text(blob(&format!("HEAD:{}", old.display())))?,
            index,
            work: text(work)?,
        };
        // The lines shown are those of the file on disk.
        match self.read_work_tree(path) {
            Ok(shown) if shown.lines().count() != versions.work.lines().count() => Err(
                "a filter in `.gitattributes` changes which lines it has: stage all of it".into(),
            ),
            _ => Ok(versions),
        }
    }

    /// Work tree file `path` as `git add` makes it. [`Self::cleaned`] does not look at the index:
    /// a file that has CRLF there keeps it, unless its attributes say that it is text.
    fn added(&self, path: &Path) -> Result<Vec<u8>, Error> {
        let shown = path.to_string_lossy();
        self.with_index_copy(|env| {
            self.git_with(&["update-index", "--", &shown], env, b"")?;
            self.git_with(&["cat-file", "blob", &format!(":0:{shown}")], env, b"")
        })
    }

    /// Stages the lines `lines` of `file`'s changes, or with `stage` false takes them out of
    /// the index.
    pub fn stage_lines(
        &self,
        file: &ChangedPath,
        lines: &ChangedLines,
        stage: bool,
    ) -> Result<(), String> {
        let versions = self.versions(file)?;
        let rows = Diff::lines(&versions.head, &versions.work).rows;
        let all = ChangedLines::of(&rows);
        if lines.is_empty() || !lines.without(&all).is_empty() {
            return Err("the file changed: select its lines again".into());
        }
        let files = std::slice::from_ref(file);
        // The index may have it under its old name only.
        if file.old.is_some() {
            let whole = match (*lines == all, stage) {
                (true, true) => self.stage(files),
                (true, false) => self.unstage(files),
                (false, _) => return Err("a renamed file is staged as a whole".into()),
            };
            return whole.map_err(|e| e.to_string());
        }
        let Versions { head, index, work } = &versions;
        let staged = staged_rows(&rows, head, work, index).ok_or_else(|| {
            let path = file.path.display();
            format!("{path} was edited after it was staged: stage or unstage all of it")
        })?;
        let wanted = match stage {
            true => staged.with(lines),
            false => staged.without(lines),
        };
        if wanted == all {
            return self.stage(files).map_err(|e| e.to_string());
        }
        if wanted.is_empty() {
            return self.unstage(files).map_err(|e| e.to_string());
        }
        let text = compose(&rows, head, work, &wanted, Shared::Head);
        self.put_in_index(&file.path, &text)
            .map_err(|e| e.to_string())
    }

    /// Makes `text` the index's version of the file at `path`, of the mode it has there, in
    /// `HEAD`, or in the work tree.
    fn put_in_index(&self, path: &Path, text: &str) -> Result<(), Error> {
        let id = self.git_with(&["hash-object", "-w", "--stdin"], &[], text.as_bytes())?;
        let id = String::from_utf8_lossy(&id).trim().to_owned();
        let shown = path.to_string_lossy();
        let mode_in = |args: &[&str]| {
            let out = self.git(&[args, &["--", &shown]].concat()).ok()?;
            let line = String::from_utf8_lossy(&out).into_owned();
            Some(line.split_whitespace().next()?.to_owned())
        };
        let mode = mode_in(&["--literal-pathspecs", "ls-files", "--stage"])
            .or_else(|| mode_in(&["--literal-pathspecs", "ls-tree", "--full-tree", "HEAD"]))
            .unwrap_or_else(|| new_file_mode(&self.root().join(path)).into());
        let entry = format!("{mode},{id},{shown}");
        self.git(&["update-index", "--add", "--replace", "--cacheinfo", &entry])
            .map(drop)
    }

    /// Puts `files` back as `HEAD` has them, in the index and the work tree; one it does not
    /// have is deleted. Returns where what was discarded is kept, for [`Self::undiscard`].
    /// Refuses when that would take a file with it that is not one of them.
    pub fn discard(&self, files: &[ChangedPath]) -> Result<PathBuf, String> {
        // Another file can have the name it is known by here.
        named(files).1.map_err(|e| e.message)?;
        let paths: Vec<&Path> = files.iter().flat_map(ChangedPath::paths).collect();
        if let Some(path) = paths
            .iter()
            .find(|p| self.root().join(p).join(".git").exists())
        {
            let path = path.display();
            return Err(format!("{path} is a repository of its own: discard in it"));
        }
        let (kept, added): (Vec<&Path>, Vec<&Path>) = paths.iter().partition(|path| {
            let object = format!("HEAD:{}", path.display());
            // Not a directory: that is of other files.
            let kind = self.git(&["cat-file", "-t", &object]);
            kind.is_ok_and(|kind| kind.trim_ascii() != b"tree")
        });
        let of: HashSet<&Path> = paths.iter().copied().collect();
        for path in &kept {
            self.is_free(path, &of)?;
        }
        self.keeping(files, || {
            self.unstage(files).map_err(|e| e.to_string())?;
            // Before the others: one of them can be in the place of one of these.
            for path in added {
                match std::fs::remove_file(self.root().join(path)) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                        return Err(format!("could not delete {}: {e}", path.display()));
                    }
                    _ => {}
                }
            }
            for path in kept {
                let shown = path.to_string_lossy();
                self.git(&["--literal-pathspecs", "checkout", "HEAD", "--", &shown])
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        })
    }

    /// Refuses to put the file at `path` back where another is [`Self::in_the_way`].
    fn is_free(&self, path: &Path, files: &HashSet<&Path>) -> Result<(), String> {
        self.in_the_way(path, files).map_or(Ok(()), |other| {
            let (path, other) = (path.display(), other.display());
            Err(format!(
                "{other} is in the place of {path}: discard or move it first"
            ))
        })
    }

    /// A file of the work tree, not one of `files`, that git deletes to write a file at `path`:
    /// one in a directory there, or one where a directory of the path is to be.
    fn in_the_way(&self, path: &Path, files: &HashSet<&Path>) -> Option<PathBuf> {
        let is_dir = |path: &Path| {
            let meta = std::fs::symlink_metadata(self.root().join(path));
            meta.ok().map(|meta| meta.is_dir())
        };
        let above = path.ancestors().skip(1);
        let above = above.filter(|path| !path.as_os_str().is_empty());
        if let Some(at) = above.into_iter().find(|at| is_dir(at) == Some(false)) {
            return (!files.contains(at)).then(|| at.to_owned());
        }
        let mut dirs = match is_dir(path) {
            Some(true) => vec![path.to_owned()],
            _ => Vec::new(),
        };
        while let Some(dir) = dirs.pop() {
            let Ok(entries) = std::fs::read_dir(self.root().join(&dir)) else {
                return Some(dir);
            };
            for entry in entries.flatten() {
                let at = dir.join(entry.file_name());
                match is_dir(&at) {
                    Some(true) => dirs.push(at),
                    _ if files.contains(at.as_path()) => {}
                    _ => return Some(at),
                }
            }
        }
        None
    }

    /// Puts the lines `lines` of `file`'s changes back as `HEAD` has them, as
    /// [`Self::discard`] does a file.
    pub fn discard_lines(
        &self,
        file: &ChangedPath,
        lines: &ChangedLines,
    ) -> Result<PathBuf, String> {
        let versions = self.versions(file)?;
        let Versions { head, index, work } = &versions;
        let rows = Diff::lines(head, work).rows;
        let all = ChangedLines::of(&rows);
        if lines.is_empty() || !lines.without(&all).is_empty() {
            return Err("the file changed: select its lines again".into());
        }
        let files = std::slice::from_ref(file);
        let kept = all.without(lines);
        // A new name or mode is a change too, which stays.
        if kept.is_empty() && file.old.is_none() && !self.mode_changed(&file.path) {
            return self.discard(files);
        }
        // With a link where its folder was, what is written would be of another file.
        self.is_free(&file.path, &HashSet::new())?;
        let staged = staged_rows(&rows, head, work, index);
        self.keeping(files, || {
            let text = compose(&rows, head, work, &kept, Shared::Work);
            let text = (self.smudged(&file.path, text.as_bytes())).map_err(|e| e.to_string())?;
            let at = self.root().join(&file.path);
            // Its directory can be gone with it.
            (at.parent().map_or(Ok(()), std::fs::create_dir_all))
                .and_then(|()| std::fs::write(&at, text))
                .map_err(|e| format!("could not write {}: {e}", file.path.display()))?;
            // Those staged leave the index too, when it is known which are.
            match staged.map(|staged| (staged.without(lines), staged)) {
                Some((left, was)) if left != was && (file.old.is_none() || !index.is_empty()) => {
                    let text = compose(&rows, head, work, &left, Shared::Head);
                    self.put_in_index(&file.path, &text)
                        .map_err(|e| e.to_string())
                }
                _ => Ok(()),
            }
        })
    }

    /// Whether the file at `path` has another mode than in `HEAD`, which has it too.
    fn mode_changed(&self, path: &Path) -> bool {
        let shown = path.to_string_lossy();
        let mut args = vec![
            "--literal-pathspecs",
            "diff",
            "--raw",
            "--no-renames",
            "HEAD",
        ];
        args.extend(["--", &shown]);
        let raw = self.git(&args).unwrap_or_default();
        let raw = String::from_utf8_lossy(&raw);
        let mut modes = raw.trim_start_matches(':').split(' ');
        match (modes.next(), modes.next()) {
            (Some(was), Some(is)) => was != is && ![was, is].contains(&"000000"),
            _ => false,
        }
    }

    /// Does `work`, which changes `files` in the work tree, and keeps a patch that takes that
    /// back in the repository's directory. When `work` fails partway, what it changed is put
    /// back.
    fn keeping(
        &self,
        files: &[ChangedPath],
        work: impl FnOnce() -> Result<(), String>,
    ) -> Result<PathBuf, String> {
        static KEPT: AtomicU64 = AtomicU64::new(0);
        let before = self.tree_with(files)?;
        let unlike = self.unlike_stored(files);
        let done = work();
        let after = self.tree_with(files)?;
        let after = self.without_replaced(&after, &before, files)?;
        // As `git apply` reads it, whatever the user's settings make of a diff.
        let mut args = vec!["diff", "-U3", "--binary", "--no-renames", "--no-color"];
        args.extend(["--no-ext-diff", "--no-textconv"]);
        args.extend(["--src-prefix=a/", "--dst-prefix=b/", &after, &before, "--"]);
        let patch = self.git(&args).map_err(|e| e.to_string())?;
        if patch.is_empty()
            && let Err(why) = done
        {
            return Err(why);
        }
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let name = format!(
            "detente/discarded/{}-{}.patch",
            since.unwrap_or_default().as_millis(),
            KEPT.fetch_add(1, Ordering::Relaxed)
        );
        let at = self.git_file(&name)?;
        let dir = at.parent().unwrap_or(self.root());
        std::fs::create_dir_all(dir)
            .and_then(|()| std::fs::write(&at, patch))
            .and_then(|()| self.keep_whole(&at.with_extension(WHOLE), &unlike))
            .map_err(|e| format!("could not keep what was discarded: {e}"))?;
        forget_old(dir);
        match done {
            Ok(()) => Ok(at),
            Err(why) => Err(match self.undiscard(&at) {
                Ok(()) => why,
                Err(_) => format!("{why}. What was discarded is in {}", at.display()),
            }),
        }
    }

    /// Those of `files` that git does not give back as they are on disk, each with its content: a
    /// filter took something out of them (`filter` in `.gitattributes`).
    fn unlike_stored(&self, files: &[ChangedPath]) -> Vec<(PathBuf, Vec<u8>)> {
        let unlike = |path: &Path| {
            let at = self.root().join(path);
            if !std::fs::symlink_metadata(&at).is_ok_and(|meta| meta.is_file())
                || !self.filtered(path).unwrap_or_default()
            {
                return None;
            }
            let on_disk = std::fs::read(at).ok()?;
            let back = self
                .cleaned(path)
                .and_then(|text| self.smudged(path, &text));
            (back.ok().as_ref() != Some(&on_disk)).then(|| (path.to_owned(), on_disk))
        };
        files.iter().filter_map(|file| unlike(&file.path)).collect()
    }

    /// Keeps `files`, as they were before a discard, in directory `whole`, with what they are now:
    /// a patch of what git stores does not have all of them.
    fn keep_whole(&self, whole: &Path, files: &[(PathBuf, Vec<u8>)]) -> std::io::Result<()> {
        for (nth, (path, was)) in files.iter().enumerate() {
            let dir = whole.join(nth.to_string());
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join("path"), path.as_os_str().as_encoded_bytes())?;
            std::fs::write(dir.join("was"), was)?;
            if let Ok(now) = std::fs::read(self.root().join(path)) {
                std::fs::write(dir.join("now"), now)?;
            }
        }
        Ok(())
    }

    /// Where git keeps file `name` of the repository's own.
    fn git_file(&self, name: &str) -> Result<PathBuf, String> {
        let path = self.git(&["rev-parse", "--git-path", name]);
        let path = path.map_err(|e| e.to_string())?;
        Ok(self.root().join(String::from_utf8_lossy(&path).trim_end()))
    }

    /// The tree `after` without the files that are not in `before` because one of `files` is in
    /// their place: a file where `HEAD` has a directory, or in a directory where it has a file.
    /// The work tree did not have them either, so a patch of the two trees is not to delete them.
    fn without_replaced(
        &self,
        after: &str,
        before: &str,
        files: &[ChangedPath],
    ) -> Result<String, String> {
        let args = ["diff-tree", "-r", "-z", "--name-only", "--no-renames"];
        let changed = self.git(&[&args[..], &[after, before]].concat());
        let changed = changed.map_err(|e| e.to_string())?;
        let of: HashSet<&[u8]> = (files.iter().flat_map(ChangedPath::paths))
            .map(|path| path.as_os_str().as_encoded_bytes())
            .collect();
        let replaced: Vec<u8> = (changed.split_inclusive(|byte| *byte == 0))
            .filter(|path| !of.contains(path.strip_suffix(&[0]).unwrap_or(path)))
            .flatten()
            .copied()
            .collect();
        if replaced.is_empty() {
            return Ok(after.to_owned());
        }
        self.tree_from(after, |env| {
            let remove = ["update-index", "--force-remove", "-z", "--stdin"];
            self.git_with(&remove, env, &replaced).map(drop)
        })
    }

    /// Two trees of `HEAD`, one with the file at `path` as it is on disk and one with `edited` as
    /// its text, for a diff to show how they differ.
    pub fn trees_beside(&self, path: &Path, edited: &str) -> Result<(String, String), String> {
        let from = match self.has_commit("HEAD") {
            true => "HEAD",
            false => "--empty",
        };
        let disk = self.read(None, path).map_err(|e| e.to_string())?;
        let with = |text: &str| {
            self.tree_from(from, |env| {
                let write = ["hash-object", "-w", "--no-filters", "--stdin"];
                let id = self.git_with(&write, &[], text.as_bytes())?;
                let id = String::from_utf8_lossy(&id).trim().to_owned();
                let entry = format!("100644,{id},{}", path.to_string_lossy());
                let put = ["update-index", "--add", "--replace", "--cacheinfo", &entry];
                self.git_with(&put, env, b"").map(drop)
            })
        };
        Ok((with(&disk)?, with(edited)?))
    }

    /// A tree of `HEAD` with `files` as the work tree has them.
    fn tree_with(&self, files: &[ChangedPath]) -> Result<String, String> {
        let from = match self.has_commit("HEAD") {
            true => "HEAD",
            false => "--empty",
        };
        self.tree_from(from, |env| self.index_as_work_tree(files, env))
    }

    /// The tree `from` as `change` makes it, in an index of its own that is set in the
    /// environment `change` is given for git.
    fn tree_from(
        &self,
        from: &str,
        change: impl FnOnce(&[(&str, &Path)]) -> Result<(), Error>,
    ) -> Result<String, String> {
        static INDEXES: AtomicU64 = AtomicU64::new(0);
        let count = INDEXES.fetch_add(1, Ordering::Relaxed);
        let index = self.git_file(&format!("detente-index-{}-{count}", std::process::id()))?;
        let tree = (|| {
            let env = [("GIT_INDEX_FILE", index.as_path())];
            self.git_with(&["read-tree", from], &env, b"")?;
            change(&env)?;
            self.git_with(&["write-tree"], &env, b"")
        })();
        let _ = std::fs::remove_file(&index);
        let tree = tree.map_err(|e: Error| e.to_string())?;
        Ok(String::from_utf8_lossy(&tree).trim().to_owned())
    }

    /// Puts what a discard kept at `patch` back in the work tree; fails, changing nothing, when
    /// the files were edited there since.
    pub fn undiscard(&self, patch: &Path) -> Result<(), String> {
        let failed = |why: String| format!("could not put it back: {why}");
        let whole = patch.with_extension(WHOLE);
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&whole).into_iter().flatten().flatten() {
            let read = |name: &str| std::fs::read(entry.path().join(name));
            let path = read("path").map_err(|e| failed(e.to_string()))?;
            let path = String::from_utf8_lossy(&path).into_owned();
            let at = self.root().join(&path);
            if std::fs::read(&at).ok() != read("now").ok() {
                return Err(failed(format!("{path} was changed since")));
            }
            files.push((at, read("was").map_err(|e| failed(e.to_string()))?));
        }
        // One that changed nothing git keeps is no patch to it.
        if std::fs::metadata(patch).is_ok_and(|meta| meta.len() > 0) {
            let name = patch.to_string_lossy();
            self.git(&["apply", "--whitespace=nowarn", "--", &name])
                .map_err(|e| failed(e.message))?;
        }
        for (at, was) in files {
            std::fs::write(&at, was).map_err(|e| failed(e.to_string()))?;
        }
        let _ = std::fs::remove_file(patch);
        let _ = std::fs::remove_dir_all(whole);
        Ok(())
    }

    /// Commits what is staged with `message`, in place of the last commit with `amend`, and
    /// returns the commit. Signed as git is configured. A hook that refuses it fails with what
    /// the hook said. It can be cancelled, as when a hook does not end, which says what it had
    /// said too.
    pub fn commit_staged(&self, message: &str, how: CommitAs) -> Result<String, String> {
        let CommitAs {
            amend,
            signoff,
            skip_hooks,
        } = how;
        if message.trim().is_empty() {
            return Err("the commit needs a message".into());
        }
        let nothing = self.git(&["diff", "--cached", "--quiet"]).is_ok();
        let ends = |op| !self.between_commits(op);
        if nothing && !amend && !self.operation().is_some_and(ends) {
            return Err("nothing is staged".into());
        }
        if self
            .message_template()
            .is_some_and(|template| template == message.trim())
        {
            return Err("the message is only the template: write what the commit does".into());
        }
        let mut args = vec!["commit", "--quiet", "--file=-", "--cleanup=whitespace"];
        args.extend(amend.then_some("--amend"));
        args.extend(signoff.then_some("--signoff"));
        args.extend(skip_hooks.then_some("--no-verify"));
        let before = self.head_id();
        let done = self.git_long_with(&args, message.as_bytes());
        let now = self.head_id();
        match done {
            Ok(_) => now.ok_or_else(|| "git said it committed, and HEAD has no commit".into()),
            Err(e) if e.cancelled() => match now {
                // It was made: a hook that runs after it was ended.
                Some(now) if before.as_ref() != Some(&now) => Ok(now),
                _ => Err(e.message.replacen(CANCELLED, "the commit was cancelled", 1)),
            },
            Err(e) if e.message.is_empty() => Err("git did not commit, and did not say why".into()),
            Err(e) => Err(e.message),
        }
    }

    /// Whether what a commit failed with, `error`, is from a hook that [`CommitAs::skip_hooks`]
    /// leaves out: there is one, and git says nothing of its own after it.
    pub fn refused_by_hook(&self, error: &str) -> bool {
        let last = error.lines().next_back().unwrap_or_default();
        let hook = |name: &str| {
            let path = self.git_path(&format!("hooks/{name}"));
            path.is_ok_and(|path| path.is_file())
        };
        !last.starts_with("fatal: ") && ["pre-commit", "commit-msg"].into_iter().any(hook)
    }

    /// The last commit's message, which amending it starts from.
    pub fn last_message(&self) -> Option<String> {
        self.last_commit().map(|(_, message)| message)
    }

    /// The commit checked out, and its message.
    pub fn last_commit(&self) -> Option<(String, String)> {
        let log = ["log", "-1", "--no-show-signature", "--format=%H%n%B"];
        let out = self.git(&log).ok()?;
        let out = String::from_utf8_lossy(&out);
        let (oid, message) = out.split_once('\n')?;
        Some((oid.to_owned(), message.trim_end().to_owned()))
    }
}

/// How long what was discarded is kept.
const KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Removes the patches in `dir` that were kept longer than [`KEEP`] ago.
fn forget_old(dir: &Path) {
    let old = |path: &Path| {
        let written = path.metadata().and_then(|meta| meta.modified());
        path.extension().is_some_and(|e| e == "patch")
            && written.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > KEEP))
    };
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    for path in entries.map(|entry| entry.path()).filter(|path| old(path)) {
        let _ = std::fs::remove_dir_all(path.with_extension(WHOLE));
        let _ = std::fs::remove_file(path);
    }
}

/// What the directory of files kept whole beside a patch ends in.
const WHOLE: &str = "whole";

/// Those of `files` whose names are known, and the error for the others: git gave names that are
/// not UTF-8, and another file can have what they are read as.
fn named(files: &[ChangedPath]) -> (Vec<ChangedPath>, Result<(), Error>) {
    let (left, named): (Vec<_>, Vec<_>) =
        (files.iter().cloned()).partition(|file| file.paths().any(has_lost_name));
    let more = match left.len() {
        0 => return (named, Ok(())),
        1 => String::new(),
        n => format!(" and {} more", n - 1),
    };
    let message = format!("{}{more}: {LOST_NAME}", left[0].path.display());
    let command = String::new();
    (named, Err(Error { command, message }))
}

/// How much of `file` is staged, by what [`Repo::staged`] read.
pub fn staged_of(staged: &BTreeMap<PathBuf, Staged>, file: &ChangedPath) -> Staged {
    let mut of = file.paths().filter_map(|path| staged.get(path).copied());
    let Some(first) = of.next() else {
        return Staged::No;
    };
    of.fold(first, |all, one| match (all, one) {
        (Staged::Conflict, _) | (_, Staged::Conflict) => Staged::Conflict,
        (all, one) if all == one => all,
        _ => Staged::Part,
    })
}

/// How [`Repo::commit_staged`] commits.
#[derive(Debug, Clone, Copy, Default)]
pub struct CommitAs {
    /// In place of the last commit.
    pub amend: bool,
    pub signoff: bool,
    /// Without the hooks that can refuse it (`--no-verify`).
    pub skip_hooks: bool,
}

/// What [`Repo::staged_and_submodules`] reads.
pub type StagedAndSubmodules = (BTreeMap<PathBuf, Staged>, BTreeMap<PathBuf, Moved>);

/// How a submodule changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
    /// The index has a later one, as after a pull: staging it takes that back.
    Behind,
    /// It is at one of its own.
    Away,
    /// Its folder was deleted.
    Gone,
    /// It is at the commit `HEAD` has for it, with uncommitted changes: they are staged in it.
    Within,
}

/// A line of `git status --porcelain=v2`.
struct IndexEntry {
    path: PathBuf,
    staged: Staged,
    submodule: Option<ChangedSubmodule>,
}

struct ChangedSubmodule {
    /// The commit the index has.
    recorded: String,
    /// Whether another one is checked out.
    differs: bool,
    /// Whether it is not at the commit `HEAD` has for it.
    moved: bool,
    /// Whether it has no folder.
    gone: bool,
}

fn index_entry(line: &str) -> Option<IndexEntry> {
    // The path is the last, and can have spaces.
    let (kind, rest) = line.split_once(' ')?;
    let fields = match kind {
        "1" => 7,
        "u" => 9,
        _ => 0,
    };
    let mut parts = rest.splitn(fields + 1, ' ');
    let of: Vec<&str> = parts.by_ref().take(fields).collect();
    let path = PathBuf::from(parts.next()?);
    let staged = match (kind, of.first().map(|xy| xy.as_bytes())) {
        ("1", Some([b'.', _])) | ("?", _) => Staged::No,
        ("1", Some([_, b'.'])) => Staged::All,
        // Changes in a submodule are staged in it: `S`, whether its commit is another, and those.
        ("1", _) if of.get(1).is_some_and(|sub| sub.starts_with("S.")) => Staged::All,
        ("1", _) => Staged::Part,
        ("u", _) => Staged::Conflict,
        _ => return None,
    };
    // `XY SUB MODE_HEAD MODE_INDEX MODE_WORK_TREE HEAD INDEX`
    let submodule = match of[..] {
        [_, sub, SUBMODULE, _, now, head, index] if sub.starts_with('S') => {
            let differs = sub.as_bytes().get(1) == Some(&b'C');
            Some(ChangedSubmodule {
                recorded: index.to_owned(),
                differs,
                moved: differs || head != index,
                gone: now == "000000",
            })
        }
        _ => None,
    };
    Some(IndexEntry {
        path,
        staged,
        submodule,
    })
}

/// The mode git has for a submodule.
const SUBMODULE: &str = "160000";

/// `paths` as git reads a list of them.
pub(crate) fn ended_by_nul<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Vec<u8> {
    let mut list = Vec::new();
    for path in paths {
        list.extend_from_slice(path.as_os_str().as_encoded_bytes());
        list.push(0);
    }
    list
}

#[cfg(unix)]
fn new_file_mode(path: &Path) -> &'static str {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path).map_or(0, |meta| meta.permissions().mode());
    match mode & 0o100 != 0 {
        true => "100755",
        false => "100644",
    }
}

#[cfg(not(unix))]
fn new_file_mode(_: &Path) -> &'static str {
    "100644"
}

#[cfg(test)]
mod tests {
    use super::*;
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
        String::from_utf8(out.stdout).unwrap()
    }

    fn repo(files: &[(&str, &str)]) -> (tempfile::TempDir, Repo) {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q", "-b", "main"]);
        for (name, value) in [("user.name", "Me"), ("user.email", "me@example.com")] {
            git(d, &["config", name, value]);
        }
        for (path, text) in files {
            std::fs::write(d.join(path), text).unwrap();
        }
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        let repo = Repo::discover(d).unwrap();
        (dir, repo)
    }

    fn at(path: &str) -> ChangedPath {
        ChangedPath {
            path: path.into(),
            old: None,
        }
    }

    fn lines(removed: &[usize], added: &[usize]) -> ChangedLines {
        ChangedLines {
            removed: removed.iter().copied().collect(),
            added: added.iter().copied().collect(),
        }
    }

    /// The next of the numbers under `n` that `seed` leads to.
    fn next(seed: &mut u64, n: u64) -> u64 {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (*seed >> 33) % n
    }

    /// A text of up to `max` lines, few of them different, that end in either way.
    fn random_text(seed: &mut u64, max: u64) -> String {
        let end = ["\n", "\n", "\r\n"][next(seed, 3) as usize];
        let count = next(seed, max + 1);
        let mut text: String = (0..count)
            .map(|_| ["a", "b", "", "}"][next(seed, 4) as usize].to_owned() + end)
            .collect();
        if next(seed, 4) == 0 {
            text.truncate(text.trim_end().len());
        }
        text
    }

    /// Some of `all`.
    fn some(seed: &mut u64, all: &ChangedLines) -> ChangedLines {
        let mut of = |lines: &BTreeSet<usize>| -> BTreeSet<usize> {
            let taken = lines.iter().filter(|_| next(seed, 2) == 0);
            taken.copied().collect()
        };
        ChangedLines {
            removed: of(&all.removed),
            added: of(&all.added),
        }
    }

    #[test]
    fn lines_staged_are_found_in_what_staging_them_made() {
        let mut seed = 11;
        for _ in 0..5000 {
            let (head, work) = (random_text(&mut seed, 8), random_text(&mut seed, 8));
            let rows = Diff::lines(&head, &work).rows;
            let all = ChangedLines::of(&rows);
            let none = ChangedLines::default();
            assert_eq!(compose(&rows, &head, &work, &none, Shared::Head), head);
            assert_eq!(compose(&rows, &head, &work, &all, Shared::Work), work);
            let wanted = some(&mut seed, &all);
            let index = compose(&rows, &head, &work, &wanted, Shared::Head);
            let case = format!("{head:?} to {work:?}, {wanted:?}: {index:?}");
            // Of lines that are the same it may be others, which make the same text.
            let found = staged_rows(&rows, &head, &work, &index).expect(&case);
            let again = compose(&rows, &head, &work, &found, Shared::Head);
            let texts = [&again, &index].map(|text| text.lines().collect::<Vec<_>>());
            assert_eq!(texts[0], texts[1], "{case}");
        }
    }

    #[test]
    fn staging_and_discarding_any_lines_keeps_the_rest() {
        let mut seed = 3;
        for _ in 0..8 {
            let (head, work) = (random_text(&mut seed, 6), random_text(&mut seed, 6));
            let (dir, repo) = repo(&[("a", &head), ("b", "b\n")]);
            let at_a = dir.path().join("a");
            let read = || std::fs::read_to_string(&at_a).unwrap_or_default();
            std::fs::write(&at_a, &work).unwrap();
            let rows = Diff::lines(&head, &work).rows;
            let all = ChangedLines::of(&rows);
            let file = at("a");
            let index = || git(dir.path(), &["cat-file", "blob", ":0:a"]);
            for _ in 0..3 {
                let lines = some(&mut seed, &all);
                if lines.is_empty() {
                    continue;
                }
                let case = format!("{head:?} to {work:?}, {lines:?}");
                repo.stage_lines(&file, &lines, true).expect(&case);
                assert_eq!(read(), work, "{case}");
                let staged = repo.staged_lines(&file).unwrap().expect(&case);
                assert!(staged.removed.len() + staged.added.len() > 0, "{case}");
                // What is discarded leaves the index, and all of it comes back.
                let before = index();
                let kept = repo.discard_lines(&file, &lines).expect(&case);
                let left = all.without(&lines);
                let expected = compose(&rows, &head, &work, &left, Shared::Work);
                assert_eq!(read(), expected, "{case}");
                repo.undiscard(&kept).expect(&case);
                assert_eq!(read(), work, "{case}");
                repo.stage_lines(&file, &all, true).expect(&case);
                assert_eq!(index(), work, "{case}: was {before:?}");
                repo.stage_lines(&file, &all, false).expect(&case);
                assert_eq!(index(), head, "{case}");
            }
        }
    }

    #[test]
    fn discarding_the_lines_of_a_moved_file_leaves_it_moved() {
        let (dir, repo) = repo(&[("a", "1\n2\n3\n4\n"), ("b", "b\n")]);
        let d = dir.path();
        git(d, &["mv", "a", "c"]);
        std::fs::write(d.join("c"), "1\n2\n3\n5\n").unwrap();
        let moved = ChangedPath {
            path: "c".into(),
            old: Some("a".into()),
        };
        for stage in [false, true] {
            if stage {
                std::fs::write(d.join("c"), "1\n2\n3\n5\n").unwrap();
                git(d, &["add", "c"]);
            }
            repo.discard_lines(&moved, &lines(&[4], &[4])).unwrap();
            let left = std::fs::read_to_string(d.join("c")).unwrap();
            assert_eq!(
                (left.as_str(), d.join("a").exists()),
                ("1\n2\n3\n4\n", false)
            );
            assert_eq!(git(d, &["cat-file", "blob", ":0:c"]), "1\n2\n3\n4\n");
        }

        let at_b = d.join("b");
        std::fs::write(&at_b, "b\nc\n").unwrap();
        let run = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&at_b, run).unwrap();
        repo.discard_lines(&at("b"), &lines(&[], &[2])).unwrap();
        assert_eq!(std::fs::read_to_string(&at_b).unwrap(), "b\n");
        let mode = std::os::unix::fs::PermissionsExt::mode(&at_b.metadata().unwrap().permissions());
        assert_eq!(mode & 0o111, 0o111);
    }

    #[test]
    fn crlf_is_kept_where_git_keeps_it() {
        let crlf = |lines: &str| lines.replace(' ', "\r\n");
        for by_attribute in [true, false] {
            let (dir, repo) = repo(&[("a", &crlf("1 2 3 4 "))]);
            let d = dir.path();
            // Both make LF of the CRLF of a new file, and not of one committed with it.
            if by_attribute {
                std::fs::write(d.join(".gitattributes"), "* text=auto\n").unwrap();
                git(d, &["add", ".gitattributes"]);
                git(d, &["commit", "-qm", "attributes"]);
            } else {
                git(d, &["config", "core.autocrlf", "input"]);
            }
            let work = crlf("1 two 3 four ");
            std::fs::write(d.join("a"), &work).unwrap();
            let read = || std::fs::read_to_string(d.join("a")).unwrap();
            let index = || git(d, &["cat-file", "blob", ":0:a"]);
            let (file, second, fourth) = (at("a"), lines(&[2], &[2]), lines(&[4], &[4]));

            repo.stage_lines(&file, &second, true).unwrap();
            assert_eq!(index(), crlf("1 two 3 4 "));
            assert_eq!(repo.staged_lines(&file), Ok(Some(second)));
            let kept = repo.discard_lines(&file, &fourth).unwrap();
            assert_eq!(read(), crlf("1 two 3 4 "));
            repo.undiscard(&kept).unwrap();
            assert_eq!(read(), work);
            repo.stage_lines(&file, &fourth, true).unwrap();
            assert_eq!(index(), work);
        }
    }

    #[test]
    fn status_says_what_is_changed_and_staged() {
        let (dir, repo) = repo(&[("a", "1\n"), ("gone", "1\n"), ("old", "a\nb\nc\n")]);
        let d = dir.path();
        std::fs::create_dir(d.join("dir")).unwrap();
        for name in ["dir/x", "dir/y", "dirt"] {
            std::fs::write(d.join(name), "n\n").unwrap();
        }
        std::fs::write(d.join("a"), "2\n").unwrap();
        std::fs::remove_file(d.join("gone")).unwrap();
        git(d, &["mv", "old", "moved"]);
        let path = |p: &str| [PathBuf::from(p)];
        repo.stage_paths(&path("dir"), true).unwrap();
        let status = repo.work_status().unwrap();
        assert_eq!(status.branch.as_deref(), Some("main"));
        let files: Vec<_> = (status.files.iter())
            .map(|f| (f.path.to_str().unwrap(), f.change, f.staged))
            .collect();
        let expected = [
            ("a", "modified", Staged::No),
            ("dir/x", "added", Staged::All),
            ("dir/y", "added", Staged::All),
            ("dirt", "untracked", Staged::No),
            ("gone", "deleted", Staged::No),
            ("moved", "added", Staged::All),
            ("old", "deleted", Staged::All),
        ];
        assert_eq!(files, expected);

        let refused = repo.stage_paths(&["a".into(), "no".into()], true);
        assert_eq!(refused, Err("nothing is changed in no".into()));
        assert_eq!(repo.staged().unwrap()[Path::new("a")], Staged::No);
        repo.stage_paths(&path(""), true).unwrap();
        assert!(repo.staged().unwrap().values().all(|s| *s == Staged::All));
        repo.stage_paths(&path("dir/x"), false).unwrap();
        assert_eq!(repo.staged().unwrap()[Path::new("dir/x")], Staged::No);
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "two"]);
        assert_eq!(
            repo.stage_paths(&path(""), true),
            Err("nothing is changed".into())
        );
    }

    #[test]
    fn the_status_notes_unsaved_edits() {
        use crate::command::{Unsaved, UnsavedFile};
        let (dir, repo) = repo(&[("a", "1\n"), ("b", "1\n")]);
        std::fs::write(dir.path().join("a"), "2\n").unwrap();
        let mut status = repo.work_status().unwrap();
        for (path, changed_on_disk) in [("a", true), ("b", false)] {
            status.note_unsaved(UnsavedFile {
                path: path.into(),
                edits: Unsaved {
                    unsaved: true,
                    changed_on_disk,
                },
            });
        }
        assert_eq!(
            serde_json::to_value(&status.files).unwrap(),
            serde_json::json!([
                {
                    "path": "a", "change": "modified", "staged": "no",
                    "unsaved": true, "changed_on_disk": true,
                },
                {"path": "b", "change": "unchanged", "staged": "no", "unsaved": true},
            ])
        );
    }

    #[test]
    fn the_trees_of_an_edited_file_differ_only_in_it() {
        let (dir, repo) = repo(&[("a", "1\n"), ("b", "1\r\n")]);
        let d = dir.path();
        std::fs::write(d.join("a"), "changed\n").unwrap();
        std::fs::write(d.join("b"), "disk\r\n").unwrap();
        let path = Path::new("b");
        let (disk, edited) = repo.trees_beside(path, "edited\r\n").unwrap();
        assert_eq!(repo.read(Some(&disk), path).unwrap(), "disk\r\n");
        assert_eq!(repo.read(Some(&edited), path).unwrap(), "edited\r\n");
        let changed = repo.changed(&disk, Some(&edited), None).unwrap();
        let changed: Vec<_> = changed.iter().map(|file| file.path.as_path()).collect();
        assert_eq!(changed, [path]);
        // Neither the index nor the work tree is touched.
        let status = git(d, &["status", "--porcelain"]);
        assert_eq!(status, " M a\n M b\n");
    }

    #[test]
    fn changes_are_found_by_the_lines_they_touch() {
        let head: String = (1..=12).map(|n| format!("{n}\n")).collect();
        let (dir, repo) = repo(&[("a", &head)]);
        // Line 2 is changed into two, 6 and 7 are removed, and one is added at the end.
        let work = (head.replace("2\n3\n", "two\n2b\n3\n"))
            .replace("6\n7\n", "")
            .replace("12\n", "12\n13\n");
        let work = work.replacen("1two", "12", 1);
        std::fs::write(dir.path().join("a"), &work).unwrap();
        let at = |first, last| repo.changes_at(Path::new("a"), first, last);
        assert_eq!(at(3, 3), Ok(lines(&[2], &[2, 3])));
        assert_eq!(at(1, 1), Err("nothing is changed at lines 1-1 of a".into()));
        for line in [6, 7] {
            assert_eq!(at(line, line), Ok(lines(&[6, 7], &[])), "{line}");
        }
        assert_eq!(at(1, 20), Ok(lines(&[2, 6, 7], &[2, 3, 12])));
    }

    #[test]
    fn files_are_staged_and_unstaged() {
        let (dir, repo) = repo(&[("a", "1\n"), ("gone", "1\n"), ("old", "a\nb\nc\n")]);
        let d = dir.path();
        std::fs::write(d.join("a"), "2\n").unwrap();
        std::fs::write(d.join("new [x]*"), "n\n").unwrap();
        std::fs::remove_file(d.join("gone")).unwrap();
        std::fs::rename(d.join("old"), d.join("moved")).unwrap();
        let moved = ChangedPath {
            path: "moved".into(),
            old: Some("old".into()),
        };
        let files = [at("a"), at("new [x]*"), at("gone"), moved.clone()];
        let said = || {
            let staged = repo.staged().unwrap();
            files.each_ref().map(|file| staged_of(&staged, file))
        };
        assert_eq!(said(), [Staged::No; 4]);
        repo.stage(&files).unwrap();
        assert_eq!(said(), [Staged::All; 4]);
        // Again, with the old path of the rename in neither the index nor the work tree.
        repo.stage(&files).unwrap();
        std::fs::write(d.join("a"), "3\n").unwrap();
        std::fs::write(d.join("moved"), "a\nb\nc\nd\n").unwrap();
        let (part, all) = (Staged::Part, Staged::All);
        assert_eq!(said(), [part, all, all, part]);
        repo.unstage(&files[..2]).unwrap();
        assert_eq!(said(), [Staged::No, Staged::No, all, part]);
        repo.unstage(&files).unwrap();
        assert_eq!(said(), [Staged::No; 4]);
        repo.stage(&[]).unwrap();
        repo.unstage(&[]).unwrap();
        assert_eq!(staged_of(&BTreeMap::new(), &moved), Staged::No);
    }

    #[test]
    fn a_file_that_became_a_directory_is_staged() {
        let (dir, repo) = repo(&[("d", "1\n")]);
        let d = dir.path();
        std::fs::remove_file(d.join("d")).unwrap();
        std::fs::create_dir(d.join("d")).unwrap();
        std::fs::write(d.join("d/f"), "2\n").unwrap();
        let staged = || {
            let staged = repo.staged().unwrap();
            [at("d"), at("d/f")].map(|file| staged_of(&staged, &file))
        };
        // The index cannot have both, so the file goes with the one in the directory.
        repo.stage(&[at("d/f")]).unwrap();
        assert_eq!(staged(), [Staged::All; 2]);
        repo.unstage(&[at("d"), at("d/f")]).unwrap();
        assert_eq!(staged(), [Staged::No; 2]);
        repo.stage(&[at("d"), at("d/f")]).unwrap();
        assert_eq!(staged(), [Staged::All; 2]);
        // As the file is in the index again.
        repo.unstage(&[at("d")]).unwrap();
        assert_eq!(staged(), [Staged::No; 2]);
    }

    #[test]
    fn a_file_moved_into_a_directory_of_its_name_is_staged_and_discarded() {
        let (dir, repo) = repo(&[("d", "1\n")]);
        let d = dir.path();
        std::fs::remove_file(d.join("d")).unwrap();
        std::fs::create_dir(d.join("d")).unwrap();
        std::fs::write(d.join("d/f"), "1\n").unwrap();
        let moved = [ChangedPath {
            path: "d/f".into(),
            old: Some("d".into()),
        }];
        repo.stage(&moved).unwrap();
        repo.stage(&moved).unwrap();
        assert_eq!(git(d, &["status", "--porcelain"]), "R  d -> d/f\n");
        let kept = repo.discard(&moved).unwrap();
        assert_eq!(git(d, &["status", "--porcelain"]), "");
        repo.undiscard(&kept).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("d/f")).unwrap(), "1\n");
        repo.unstage(&moved).unwrap();
        let status = git(d, &["status", "--porcelain", "-uall"]);
        assert_eq!(status, " D d\n?? d/f\n");
    }

    #[test]
    fn a_discard_takes_no_other_file_with_it() {
        let (dir, repo) = repo(&[("d", "1\n")]);
        let d = dir.path();
        let read = |name: &str| std::fs::read_to_string(d.join(name)).ok();
        let status = || git(d, &["status", "--porcelain", "-uall"]);
        std::fs::create_dir(d.join("e")).unwrap();
        std::fs::write(d.join("e/f"), "a\nb\n").unwrap();
        std::fs::write(d.join(".gitignore"), "*.log\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "two"]);
        // A directory in the place of a file, and a file in the place of a directory.
        std::fs::remove_file(d.join("d")).unwrap();
        std::fs::create_dir_all(d.join("d/in")).unwrap();
        std::fs::write(d.join("d/in/new"), "2\n").unwrap();
        std::fs::remove_dir_all(d.join("e")).unwrap();
        std::fs::write(d.join("e"), "3\n").unwrap();
        let was = status();
        for (file, other) in [("d", "d/in/new"), ("e/f", "e")] {
            let refused = repo.discard(&[at(file)]).unwrap_err();
            let why = format!("{other} is in the place of {file}: discard or move it first");
            assert_eq!(refused, why);
            assert_eq!(status(), was);
        }
        // Those in the place of the others, without them.
        for (file, text) in [("d/in/new", "2\n"), ("e", "3\n")] {
            let kept = repo.discard(&[at(file)]).unwrap();
            assert_eq!(read(file), None);
            repo.undiscard(&kept).unwrap();
            assert_eq!(read(file).as_deref(), Some(text));
            assert_eq!(status(), was);
        }
        // Together, in any order, all of it is kept.
        let all = ["d", "d/in/new", "e", "e/f"].map(at);
        let mut back = all.clone();
        back.reverse();
        for files in [all, back] {
            let kept = repo.discard(&files).unwrap();
            assert_eq!(status(), "");
            assert_eq!(read("e/f").unwrap(), "a\nb\n");
            repo.undiscard(&kept).unwrap();
            assert_eq!(status(), was);
            assert_eq!(
                (read("d/in/new"), read("e")),
                (Some("2\n".into()), Some("3\n".into()))
            );
        }
        // One git ignores is not listed, and not lost.
        std::fs::write(d.join("d/x.log"), "4\n").unwrap();
        let refused = repo.discard(&[at("d"), at("d/in/new")]).unwrap_err();
        assert!(
            refused.starts_with("d/x.log is in the place of d"),
            "{refused}"
        );
        assert_eq!(read("d/in/new").unwrap(), "2\n");
        // A line of a file whose directory is gone comes back.
        std::fs::remove_file(d.join("e")).unwrap();
        repo.discard_lines(&at("e/f"), &lines(&[1], &[])).unwrap();
        assert_eq!(read("e/f").unwrap(), "a\n");
        // Not into the file a link leads to in the place of its directory.
        #[cfg(unix)]
        {
            std::fs::remove_dir_all(d.join("e")).unwrap();
            std::fs::create_dir(d.join("other")).unwrap();
            std::fs::write(d.join("other/f"), "own\n").unwrap();
            std::os::unix::fs::symlink("other", d.join("e")).unwrap();
            assert_eq!(
                repo.discard_lines(&at("e/f"), &lines(&[1], &[])),
                Err("e is in the place of e/f: discard or move it first".into())
            );
            assert_eq!(read("other/f").unwrap(), "own\n");
        }
    }

    #[test]
    fn a_submodule_left_behind_is_updated_and_not_staged_with_the_rest() {
        let (dir, repo) = repo(&[("a", "1\n")]);
        let d = dir.path();
        // Two, one with a space in its name.
        let sub = |name: &str| d.join(name);
        for name in ["sub", "a sub"] {
            std::fs::create_dir(sub(name)).unwrap();
            git(&sub(name), &["init", "-q", "-b", "main"]);
            git(&sub(name), &["config", "user.name", "t"]);
            git(&sub(name), &["config", "user.email", "t@example.com"]);
            let url = format!("submodule.{name}.url");
            let path = format!("submodule.{name}.path");
            for (key, value) in [(&url, "./gone"), (&path, name)] {
                git(d, &["config", "-f", ".gitmodules", key, value]);
            }
        }
        let commit = |name: &str, text: &str| {
            std::fs::write(sub(name).join("s"), text).unwrap();
            git(&sub(name), &["add", "."]);
            git(&sub(name), &["commit", "-qm", text]);
            git(&sub(name), &["rev-parse", "HEAD"]).trim().to_owned()
        };
        let (old, first) = (commit("sub", "one"), commit("a sub", "one"));
        git(d, &["-c", "advice.addEmbeddedRepo=false", "add", "."]);
        git(d, &["commit", "-qm", "one"]);
        let new = commit("sub", "two");
        git(d, &["commit", "-qam", "two"]);
        assert_eq!(repo.staged_and_submodules().unwrap(), Default::default());

        // As after a pull, and one with a commit of its own.
        git(&sub("sub"), &["checkout", "-q", &old]);
        commit("a sub", "mine");
        std::fs::write(d.join("a"), "2\n").unwrap();
        let (sub_at, own) = (PathBuf::from("sub"), PathBuf::from("a sub"));
        let read = || repo.staged_and_submodules().unwrap();
        let moved = [(own.clone(), Moved::Away), (sub_at.clone(), Moved::Behind)];
        assert_eq!(read().1, BTreeMap::from(moved));
        repo.stage_paths(&[PathBuf::new()], true).unwrap();
        let staged = read().0;
        assert_eq!(staged[&sub_at], Staged::No);
        assert_eq!(
            (staged[&own], staged[Path::new("a")]),
            (Staged::All, Staged::All)
        );

        // Asked for by name it is staged, and updating takes it out again.
        repo.stage_paths(std::slice::from_ref(&sub_at), true)
            .unwrap();
        assert_eq!(read().0[&sub_at], Staged::All);
        assert_eq!(read().1[&sub_at], Moved::Away);
        let said = format!("updated sub to {}, it was at {}", &new[..7], &old[..7]);
        assert_eq!(repo.update_submodule(&sub_at), Ok(said));
        assert!(!read().0.contains_key(&sub_at));

        // A change in it that is in the way stays.
        git(&sub("sub"), &["checkout", "-q", &old]);
        std::fs::write(sub("sub").join("s"), "mine").unwrap();
        assert!(repo.update_submodule(&sub_at).is_err());
        assert_eq!(std::fs::read(sub("sub").join("s")).unwrap(), b"mine");

        // Its folder deleted, it is not taken for a file that is new.
        git(d, &["submodule", "--quiet", "absorbgitdirs", "a sub"]);
        std::fs::remove_dir_all(sub("a sub")).unwrap();
        assert_eq!(read().1[&own], Moved::Gone);
        let again = format!("checked out a sub at {} again", &first[..7]);
        assert_eq!(repo.update_submodule(&own), Ok(again));
        assert_eq!(std::fs::read(sub("a sub").join("s")).unwrap(), b"one");

        // Changes in it are not of what is staged here.
        std::fs::write(sub("a sub").join("s"), "mine").unwrap();
        assert_eq!(read().0[&own], Staged::No);
        assert_eq!(read().1[&own], Moved::Within);
        let why = "a sub only has changes of its own: commit them in it first";
        let by_name = repo.stage_paths(std::slice::from_ref(&own), true);
        assert_eq!(by_name, Err(why.into()));
        git(d, &["init", "-q", "other"]);
        std::fs::write(sub("other").join("s"), "s").unwrap();
        let other = repo.stage_paths(&["other".into()], true);
        assert_eq!(other, Err("other is a repository of its own".into()));
        std::fs::remove_dir_all(sub("other")).unwrap();
        git(&sub("a sub"), &["commit", "-qam", "mine"]);
        repo.stage_paths(std::slice::from_ref(&own), true).unwrap();
        std::fs::write(sub("a sub").join("s"), "more").unwrap();
        assert_eq!(read().0[&own], Staged::All);

        // One that is new has no commit to go back to.
        std::fs::create_dir(sub("new")).unwrap();
        git(&sub("new"), &["init", "-q"]);
        git(&sub("new"), &["config", "user.name", "t"]);
        git(&sub("new"), &["config", "user.email", "t@example.com"]);
        commit("new", "one");
        git(d, &["-c", "advice.addEmbeddedRepo=false", "add", "new"]);
        assert_eq!(read().0[Path::new("new")], Staged::All);
        assert!(!read().1.contains_key(Path::new("new")));
    }

    #[test]
    fn a_repository_within_is_not_discarded() {
        let (dir, repo) = repo(&[("a", "1\n")]);
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        git(&sub, &["init", "-q"]);
        std::fs::write(sub.join("x"), "2\n").unwrap();
        let refused = repo.discard(&[at("sub/")]).unwrap_err();
        assert!(
            refused.ends_with("is a repository of its own: discard in it"),
            "{refused}"
        );
        assert!(sub.join("x").exists());
    }

    #[test]
    fn before_the_first_commit() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q", "-b", "main"]);
        std::fs::write(d.join("a"), "1\n2\n").unwrap();
        let repo = Repo::discover(d).unwrap();
        repo.stage_lines(&at("a"), &lines(&[], &[2]), true).unwrap();
        assert_eq!(git(d, &["show", ":a"]), "2\n");
        repo.unstage(&[at("a")]).unwrap();
        assert_eq!(repo.staged().unwrap()[Path::new("a")], Staged::No);
        let kept = repo.discard(&[at("a")]).unwrap();
        assert!(!d.join("a").exists());
        repo.undiscard(&kept).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "1\n2\n");
    }

    #[test]
    fn lines_are_staged_and_unstaged() {
        let (dir, repo) = repo(&[("a", "1\n\n3\n\n5\n6\n")]);
        let d = dir.path();
        std::fs::write(d.join("a"), "one\n\n3\n\n\n5\nx\n6\n").unwrap();
        let file = at("a");
        assert_eq!(repo.staged_lines(&file), Ok(Some(lines(&[], &[]))));
        let index = || git(d, &["show", ":a"]);

        repo.stage_lines(&file, &lines(&[], &[7]), true).unwrap();
        assert_eq!(index(), "1\n\n3\n\n5\nx\n6\n");
        assert_eq!(repo.staged_lines(&file), Ok(Some(lines(&[], &[7]))));
        // Both sides of a changed line, then only the new one.
        repo.stage_lines(&file, &lines(&[1], &[1]), true).unwrap();
        assert_eq!(index(), "one\n\n3\n\n5\nx\n6\n");
        repo.stage_lines(&file, &lines(&[1], &[]), false).unwrap();
        assert_eq!(index(), "1\none\n\n3\n\n5\nx\n6\n");
        assert_eq!(repo.staged_lines(&file), Ok(Some(lines(&[], &[1, 7]))));

        // All of them is the file, and none is none of it.
        let diff = Diff::lines("1\n\n3\n\n5\n6\n", "one\n\n3\n\n\n5\nx\n6\n");
        let all = ChangedLines::of(&diff.rows);
        repo.stage_lines(&file, &all, true).unwrap();
        assert_eq!(repo.staged().unwrap()[Path::new("a")], Staged::All);
        assert_eq!(repo.staged_lines(&file), Ok(Some(all.clone())));
        repo.stage_lines(&file, &all, false).unwrap();
        assert_eq!(repo.staged().unwrap()[Path::new("a")], Staged::No);

        // Lines that did not change, or none.
        for wrong in [lines(&[3], &[]), lines(&[], &[])] {
            let error = repo.stage_lines(&file, &wrong, true).unwrap_err();
            assert_eq!(error, "the file changed: select its lines again");
        }
        // Staged, then edited.
        repo.stage(std::slice::from_ref(&file)).unwrap();
        std::fs::write(d.join("a"), "uno\n\n3\n\n5\n6\n").unwrap();
        assert_eq!(repo.staged_lines(&file), Ok(None));
        let error = (repo.stage_lines(&file, &lines(&[1], &[1]), true)).unwrap_err();
        assert!(error.contains("edited after it was staged"), "{error}");
    }

    #[test]
    fn a_renamed_file_is_staged_as_a_whole() {
        let (dir, repo) = repo(&[("a", "1\n2\n3\n4\n5\n")]);
        let d = dir.path();
        std::fs::rename(d.join("a"), d.join("b")).unwrap();
        std::fs::write(d.join("b"), "1\n2\n3\n4\nx\ny\n").unwrap();
        let file = ChangedPath {
            path: "b".into(),
            old: Some("a".into()),
        };
        let some = repo.stage_lines(&file, &lines(&[], &[6]), true);
        let whole = Err("a renamed file is staged as a whole".to_owned());
        assert_eq!(some, whole);
        let diff = Diff::lines("1\n2\n3\n4\n5\n", "1\n2\n3\n4\nx\ny\n");
        let all = ChangedLines::of(&diff.rows);
        repo.stage_lines(&file, &all, true).unwrap();
        assert_eq!(git(d, &["status", "--porcelain"]).trim(), "R  a -> b");
        repo.stage_lines(&file, &all, false).unwrap();
        let left = git(d, &["status", "--porcelain"]);
        assert_eq!(left.lines().collect::<Vec<_>>(), [" D a", "?? b"]);
    }

    #[test]
    fn the_last_line_without_a_break_and_what_is_not_text() {
        let (dir, repo) = repo(&[("a", "1\n2"), ("b", "1\n")]);
        let d = dir.path();
        std::fs::write(d.join("a"), "1\n2\n3").unwrap();
        repo.stage_lines(&at("a"), &lines(&[], &[3]), true).unwrap();
        assert_eq!(git(d, &["show", ":a"]), "1\n2\n3");
        std::fs::write(d.join("a"), "1\nx\ny").unwrap();
        repo.unstage(&[at("a")]).unwrap();
        repo.stage_lines(&at("a"), &lines(&[], &[3]), true).unwrap();
        assert_eq!(git(d, &["show", ":a"]), "1\n2\ny");
        std::fs::write(d.join("b"), b"1\n\xff\n").unwrap();
        let error = repo.staged_lines(&at("b")).unwrap_err();
        assert_eq!(error, "the file is not text: stage all of it");
    }

    #[cfg(unix)]
    #[test]
    fn a_files_mode_stays_and_a_new_one_has_its_own() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, repo) = repo(&[("a", "1\n")]);
        let d = dir.path();
        std::fs::write(d.join("a"), "1\n2\n3\n").unwrap();
        std::fs::write(d.join("run"), "1\n2\n").unwrap();
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(d.join("run"), mode).unwrap();
        for (path, line) in [("a", 2), ("run", 1)] {
            let one = lines(&[], &[line]);
            repo.stage_lines(&at(path), &one, true).unwrap();
        }
        let modes = git(d, &["ls-files", "--format=%(objectmode) %(path)"]);
        assert_eq!(modes, "100644 a\n100755 run\n");
    }

    #[test]
    fn a_folder_replaced_by_a_link_is_deleted_and_the_link_added() {
        let (dir, repo) = repo(&[("z", "1\n")]);
        let d = dir.path();
        for (path, text) in [("d/a", "1\n"), ("d/b", "2\n"), ("e/a", "other\n")] {
            std::fs::create_dir_all(d.join(path).parent().unwrap()).unwrap();
            std::fs::write(d.join(path), text).unwrap();
        }
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "two"]);
        std::fs::remove_dir_all(d.join("d")).unwrap();
        std::os::unix::fs::symlink("e", d.join("d")).unwrap();
        // The file behind the link is not the one that was there.
        assert!(repo.read_work_tree(Path::new("d/a")).is_err());
        let kind = repo.read_checked_out("HEAD", Path::new("d")).unwrap_err();
        assert_eq!(kind.to_string(), "d: not a file");
        let folder = repo.read(Some("HEAD"), Path::new("d")).unwrap_err();
        assert_eq!(folder.to_string(), "d: not a file in HEAD");
        repo.stage_lines(&at("d/a"), &lines(&[1], &[]), true)
            .unwrap();
        assert_eq!(git(d, &["diff", "--cached", "--name-status"]), "D\td/a\n");
        repo.stage(&[at("d/a"), at("d/b"), at("d")]).unwrap();
        let staged = git(d, &["diff", "--cached", "--name-status", "--no-renames"]);
        assert_eq!(staged, "A\td\nD\td/a\nD\td/b\n");
        let refused = repo.discard(&[at("d/a")]).unwrap_err();
        assert_eq!(
            refused,
            "d is in the place of d/a: discard or move it first"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_name_that_is_not_utf_8_is_left_alone() {
        use std::os::unix::ffi::OsStrExt as _;
        let (dir, repo) = repo(&[("a", "1\n")]);
        let d = dir.path();
        let named = |name: &[u8]| d.join(std::ffi::OsStr::from_bytes(name));
        std::fs::write(named(b"caf\xe9"), "1\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "two"]);
        std::fs::write(named(b"caf\xe9"), "2\n").unwrap();
        std::fs::write(d.join("a"), "2\n").unwrap();
        // Another has the name that one is read as.
        std::fs::write(d.join("caf\u{fffd}"), "mine\n").unwrap();
        let why = "caf\u{fffd}: its name is not UTF-8, for git in a shell only";
        let changed = repo.changed_files().unwrap();
        let files: Vec<ChangedPath> = (changed.into_iter())
            .map(|(path, _)| ChangedPath { path, old: None })
            .collect();
        assert_eq!(files.len(), 3);
        let left = repo.stage(&files).unwrap_err().to_string();
        assert_eq!(left, why.replacen(':', " and 1 more:", 1));
        assert_eq!(git(d, &["diff", "--cached", "--name-only"]), "a\n");
        let lost = &files[1];
        assert_eq!(repo.discard(&files).unwrap_err(), left);
        assert_eq!(repo.discard(std::slice::from_ref(lost)).unwrap_err(), why);
        assert_eq!(repo.staged_lines(lost).unwrap_err(), why);
        assert_eq!(repo.unstage(&files).unwrap_err().to_string(), left);
        assert_eq!(git(d, &["diff", "--cached", "--name-only"]), "");
        assert_eq!(std::fs::read(named(b"caf\xe9")).unwrap(), b"2\n");
        std::fs::remove_file(d.join("caf\u{fffd}")).unwrap();
        assert_eq!(repo.read(None, &lost.path).unwrap_err().to_string(), why);
    }

    #[test]
    fn what_a_filter_leaves_out_is_not_lost() {
        let (dir, repo) = repo(&[
            (".gitattributes", "*.nb filter=strip\n"),
            ("a.nb", "1\n2\n3\n"),
        ]);
        let d = dir.path();
        git(d, &["config", "filter.strip.clean", "grep -v LOCAL"]);
        let text = "LOCAL a\nLOCAL b\n1\ntwo\nthree\n";
        std::fs::write(d.join("a.nb"), text).unwrap();
        // The lines shown are not those git has.
        let refused = "a filter in `.gitattributes` changes which lines it has: stage all of it";
        let second = lines(&[2], &[4]);
        let file = at("a.nb");
        assert_eq!(repo.stage_lines(&file, &second, true).unwrap_err(), refused);
        assert_eq!(repo.discard_lines(&file, &second).unwrap_err(), refused);
        assert_eq!(std::fs::read_to_string(d.join("a.nb")).unwrap(), text);

        let files = [file];
        let kept = repo.discard(&files).unwrap();
        let read = || std::fs::read_to_string(d.join("a.nb")).unwrap();
        assert_eq!(read(), "1\n2\n3\n");
        // A line of the kind it leaves out, written since.
        std::fs::write(d.join("a.nb"), "LOCAL c\n1\n2\n3\n").unwrap();
        let why = repo.undiscard(&kept).unwrap_err();
        assert_eq!(why, "could not put it back: a.nb was changed since");
        std::fs::write(d.join("a.nb"), "1\n2\n3\n").unwrap();
        repo.undiscard(&kept).unwrap();
        assert_eq!(read(), text);
        assert!(!kept.with_extension(WHOLE).exists());
        // One that gives the file back as it was is kept as a patch alone.
        git(d, &["config", "filter.strip.clean", "tr a-z A-Z"]);
        git(d, &["config", "filter.strip.smudge", "tr A-Z a-z"]);
        std::fs::write(d.join("a.nb"), "one\n2\n3\n").unwrap();
        let kept = repo.discard(&files).unwrap();
        assert!(!kept.with_extension(WHOLE).exists());
        repo.undiscard(&kept).unwrap();
        assert_eq!(read(), "one\n2\n3\n");
    }

    #[test]
    fn what_is_discarded_can_be_put_back() {
        let (dir, repo) = repo(&[("a", "1\n2\n3\n"), ("gone", "g\n"), ("old", "a\nb\n")]);
        let d = dir.path();
        let read = |name: &str| std::fs::read(d.join(name)).ok();
        std::fs::write(d.join("a"), "one\n2\nthree\n").unwrap();
        std::fs::write(d.join("new"), b"\0\xff").unwrap();
        std::fs::remove_file(d.join("gone")).unwrap();
        std::fs::rename(d.join("old"), d.join("moved")).unwrap();
        let moved = ChangedPath {
            path: "moved".into(),
            old: Some("old".into()),
        };
        let files = [at("a"), at("new"), at("gone"), moved];
        repo.stage(&files[..3]).unwrap();
        let kept = repo.discard(&files).unwrap();
        assert_eq!(git(d, &["status", "--porcelain"]), "");
        repo.undiscard(&kept).unwrap();
        assert!(!kept.exists());
        assert_eq!(read("a").unwrap(), b"one\n2\nthree\n");
        assert_eq!(read("new").unwrap(), b"\0\xff");
        assert_eq!((read("gone"), read("old")), (None, None));
        assert_eq!(read("moved").unwrap(), b"a\nb\n");

        // A change of one line, staged with the other.
        repo.stage(&files[..1]).unwrap();
        let kept = (repo.discard_lines(&files[0], &lines(&[1], &[1]))).unwrap();
        assert_eq!(read("a").unwrap(), b"1\n2\nthree\n");
        assert_eq!(git(d, &["show", ":a"]), "1\n2\nthree\n");
        // It does not go back over another edit.
        std::fs::write(d.join("a"), "uno\n2\nthree\n").unwrap();
        let error = repo.undiscard(&kept).unwrap_err();
        assert!(error.starts_with("could not put it back"), "{error}");
        std::fs::write(d.join("a"), "1\n2\nthree\n").unwrap();
        repo.undiscard(&kept).unwrap();
        assert_eq!(read("a").unwrap(), b"one\n2\nthree\n");
        // The last change of a file discards the file's.
        let all = lines(&[1, 3], &[1, 3]);
        let kept = repo.discard_lines(&files[0], &all).unwrap();
        assert_eq!(read("a").unwrap(), b"1\n2\n3\n");

        // One discarded long ago is not kept for ever.
        let old = kept.with_file_name("1-0.patch");
        std::fs::copy(&kept, &old).unwrap();
        let file = std::fs::File::options().write(true).open(&old).unwrap();
        let long_ago = std::time::SystemTime::now() - KEEP - Duration::from_secs(60);
        file.set_modified(long_ago).unwrap();
        std::fs::write(d.join("a"), "one\n").unwrap();
        repo.discard(&files[..1]).unwrap();
        assert!(kept.exists() && !old.exists());
    }

    #[test]
    fn what_is_staged_is_committed() {
        let (dir, repo) = repo(&[("a", "1\n")]);
        let d = dir.path();
        std::fs::write(d.join("a"), "2\n").unwrap();
        let commit = |message: &str, amend, signoff| {
            let skip_hooks = false;
            let how = CommitAs {
                amend,
                signoff,
                skip_hooks,
            };
            repo.commit_staged(message, how)
        };
        assert_eq!(
            commit(" \n", false, false).unwrap_err(),
            "the commit needs a message"
        );
        assert_eq!(
            commit("two", false, false).unwrap_err(),
            "nothing is staged"
        );
        repo.stage(&[at("a")]).unwrap();

        // A hook refuses it, and says why.
        let hook = d.join(".git/hooks/commit-msg");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, "#!/bin/sh\necho 'no ticket'\nexit 1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(commit("two", false, false).unwrap_err(), "no ticket");
            assert!(repo.refused_by_hook("no ticket"));
            assert!(!repo.refused_by_hook("error: gpg failed\nfatal: no commit"));
            // One that never ends can be cancelled, and left out.
            git(d, &["branch", "before"]);
            let cancelled = |script: &str| {
                std::fs::write(&hook, format!("#!/bin/sh\n{script}\n")).unwrap();
                let wait = crate::wait::Wait::default();
                let started = std::time::Instant::now();
                let refused = std::thread::scope(|scope| {
                    scope.spawn(|| {
                        while !d.join("begun").exists() && started.elapsed().as_secs() < 30 {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        wait.cancel();
                    });
                    wait.during(|| commit("two", false, false))
                });
                assert!(started.elapsed().as_secs() < 30);
                std::fs::remove_file(d.join("begun")).unwrap();
                refused.unwrap_err()
            };
            let said = cancelled("touch begun\nexec sleep 60");
            assert_eq!(said, "the commit was cancelled");
            // It puts back what it set aside, as it does on ctrl-c. The shell runs the trap between
            // commands, so no `sleep` is long: one begun just after the signal is waited for.
            let said = cancelled(
                "mv a aside\ntrap 'mv aside a; echo put back; exit 1' INT\ntouch begun\n\
                 while :; do sleep 0.1; done",
            );
            assert_eq!(said, "the commit was cancelled\nput back");
            assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "2\n");
            let skip = CommitAs {
                skip_hooks: true,
                ..CommitAs::default()
            };
            repo.commit_staged("two", skip).unwrap();
            git(d, &["reset", "-q", "--soft", "before"]);
        }
        std::fs::remove_file(&hook).unwrap();

        let made = commit("two\n\nwhy\n", false, true).unwrap();
        assert_eq!(repo.head_id(), Some(made.clone()));
        let message = "two\n\nwhy\n\nSigned-off-by: Me <me@example.com>";
        assert_eq!(repo.last_message().as_deref(), Some(message));
        // Amending takes nothing staged.
        let amended = commit("second\n\n#5 is why", true, false).unwrap();
        assert_eq!(repo.last_message().as_deref(), Some("second\n\n#5 is why"));
        assert_ne!(amended, made);
        assert_eq!(git(d, &["log", "--format=%s"]), "second\none\n");
    }

    #[test]
    fn a_discard_is_put_back_whatever_diffs_are_set_to_look_like() {
        let (dir, repo) = repo(&[("a", "1\n")]);
        let d = dir.path();
        for (name, value) in [
            ("diff.noprefix", "true"),
            ("diff.external", "true"),
            ("color.ui", "always"),
        ] {
            git(d, &["config", name, value]);
            std::fs::write(d.join("a"), "2\n").unwrap();
            let kept = repo.discard(&[at("a")]).unwrap();
            assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "1\n");
            repo.undiscard(&kept).unwrap();
            assert_eq!(
                std::fs::read_to_string(d.join("a")).unwrap(),
                "2\n",
                "{name}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_discard_that_fails_partway_changes_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, repo) = repo(&[("a", "1\n")]);
        let d = dir.path();
        std::fs::write(d.join("a"), "2\n").unwrap();
        std::fs::create_dir(d.join("locked")).unwrap();
        std::fs::write(d.join("locked/x"), "n\n").unwrap();
        let mode = |mode| {
            let to = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(d.join("locked"), to).unwrap();
        };
        mode(0o555);
        let refused = repo.discard(&[at("a"), at("locked/x")]).unwrap_err();
        mode(0o755);
        assert!(
            refused.starts_with("could not delete locked/x"),
            "{refused}"
        );
        assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "2\n");
        assert_eq!(std::fs::read_to_string(d.join("locked/x")).unwrap(), "n\n");
    }

    #[test]
    fn discarding_lines_leaves_how_the_others_end() {
        let (dir, repo) = repo(&[("a", "a\nb\nc\nd\n")]);
        let path = dir.path().join("a");
        std::fs::write(&path, "a\r\nB\r\nc\r\nD\r\n").unwrap();
        repo.discard_lines(&at("a"), &lines(&[2], &[2])).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, "a\r\nb\nc\r\nD\r\n");
    }
}
