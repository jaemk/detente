//! The file tree (WORKSP-13): the shown repository's files as a collapsible tree on the window's
//! left, collapsible to a strip.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use detente_core::command::Direction;
use detente_core::filetree::{self, Dir, Row};
use detente_core::git::{Head, Repo};
use detente_core::navigate::Location;
use detente_core::operation::Operation;
use gpui::assets::IconName;
use gpui::component::Icon;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, Selectable, Sizable, h_flex, v_flex};
use gpui::{
    AnyElement, Context, FocusHandle, ScrollStrategy, SharedString, UniformListScrollHandle,
    Window, div, prelude::*, px, uniform_list,
};

use crate::branches::Pick;
use crate::files::{Change, DraggedFile};
use crate::looks::{self, Settled};
use crate::workspace::{View, Workspace};

/// The most files tried to find one to start a search from.
const TRIED_TO_FIND_FROM: usize = 100;

/// The tree's width until dragged.
pub const TREE_WIDTH: f32 = 240.;

/// The narrowest the tree is dragged to.
pub const MIN_TREE_WIDTH: f32 = 140.;

/// A row's height in rems, and the width each level of nesting indents it by.
const ROW_HEIGHT: f32 = 1.7;
const INDENT: f32 = 14.;

/// The icon a file is listed with, by its name: code, a shell script, text, JSON, configuration,
/// a lock file, an image, or any other file.
pub fn file_icon(name: &str) -> IconName {
    let lower = name.to_ascii_lowercase();
    let extension = lower.rsplit_once('.').map_or("", |(_, e)| e);
    match (lower.as_str(), extension) {
        (_, "lock") | ("package-lock.json", _) => IconName::FileLock,
        (_, "sh" | "bash" | "zsh" | "fish" | "ps1") => IconName::FileTerminal,
        (_, "json" | "jsonc") => IconName::FileBraces,
        (_, "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ico" | "bmp") => IconName::FileImage,
        (_, "md" | "markdown" | "txt" | "rst" | "adoc" | "org")
        | ("license" | "licence" | "copying" | "notice" | "authors", _) => IconName::FileText,
        (_, "toml" | "yaml" | "yml" | "ini" | "cfg" | "conf" | "env" | "xml" | "plist")
        | ("makefile" | "dockerfile" | "justfile" | "cmakelists.txt", _) => IconName::FileCog,
        (name, _) if name.starts_with('.') => IconName::FileCog,
        (name, _) if name.starts_with("license") || name.starts_with("readme") => {
            IconName::FileText
        }
        (
            _,
            "rs" | "go" | "py" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "c" | "h" | "cc"
            | "cpp" | "hpp" | "cxx" | "java" | "kt" | "swift" | "rb" | "php" | "cs" | "scala"
            | "hs" | "ml" | "ex" | "exs" | "erl" | "clj" | "lua" | "zig" | "nim" | "dart" | "vue"
            | "svelte" | "html" | "css" | "scss" | "sql" | "proto" | "nix",
        ) => IconName::FileCode,
        _ => IconName::File,
    }
}

/// The tree's edge, being dragged to resize it.
#[derive(Clone)]
pub struct DraggedTree;

impl Render for DraggedTree {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// What the file tree shows and which of its directories are open.
pub struct FileTree {
    /// Whether the tree is collapsed to a strip.
    pub hidden: bool,
    /// The tree's width in pixels, set by dragging its edge.
    pub width: f32,
    /// The repository root and revision `files` are of; `None` for the work tree.
    shown: Option<(PathBuf, Option<String>)>,
    /// Every file of the repository, from its root.
    files: Vec<PathBuf>,
    /// Those of them that are repositories of their own.
    repositories: HashSet<PathBuf>,
    /// `files` and `made` by directory.
    dir: Dir,
    /// The directories made here, listed though git knows no file in them.
    made: Vec<PathBuf>,
    /// The directories that are open, from the repository root.
    pub expanded: HashSet<PathBuf>,
    /// Those open in the repositories the tree listed before, by root.
    others: HashMap<PathBuf, HashSet<PathBuf>>,
    /// What the tree lists: `files` with the open directories' contents.
    pub(crate) rows: Rc<[Row]>,
    /// The file the tree last opened the directories of, so one the user closed stays closed.
    revealed: Option<PathBuf>,
    /// The work tree's changed files and their marks (`Repo::status`); empty for a revision.
    pub marks: BTreeMap<PathBuf, char>,
    /// The errors and warnings of its files, once a language server runs.
    pub problems: crate::lsp::FileProblems,
    /// What the work tree has checked out, read with the marks; `None` for a revision.
    pub checkout: Option<Checkout>,
    /// The directories holding a changed file.
    changed_dirs: HashSet<PathBuf>,
    /// Why the files could not be listed.
    error: Option<String>,
    scroll: UniformListScrollHandle,
    /// The repository root and revision being listed off the UI thread.
    listing: Option<(PathBuf, Option<String>)>,
    /// Counts the listings, so one begun before a change made here is dropped.
    listings: u64,
    /// The row to put the cursor on once the files are listed again.
    reveal: Option<PathBuf>,
    /// When the marks were last read, how long that took, and whether a read is running.
    marks_read: Option<std::time::Instant>,
    marks_took: std::time::Duration,
    reading_marks: bool,
    /// Whether the marks changed since that read began.
    marks_again: bool,
    /// The work tree the marks were read of, by its root.
    marks_of: Option<Settled<PathBuf>>,
    /// How many times the marks were read again, for tests.
    #[doc(hidden)]
    pub marks_reads: usize,
    /// Reads the marks once they may be read again, after a drawing that came too soon for it.
    marks_due: Option<gpui::Task<()>>,
    /// Whether Refresh asked for the files again; the open directories are kept.
    stale: bool,
    /// The tree's focus, made the first time it is drawn.
    pub(crate) focus: Option<FocusHandle>,
    /// The row the keys move, by path.
    pub cursor: Option<PathBuf>,
    /// Whether the column lists the repository's files while a diff with a file list shows,
    /// in place of the diff's changed files.
    pub all_files: bool,
}

/// How long the marks are kept before the work tree's status is read again, as the window is
/// used: saves, reloads, and staging show within this.
pub const MARKS_EVERY: std::time::Duration = std::time::Duration::from_secs(3);

/// What the repository has checked out, shown in the tree's header (WORKSP-13).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Checkout {
    pub head: Head,
    /// The whole hash of the commit it is at; none before the first.
    pub commit: Option<String>,
    /// A merge, rebase, cherry-pick, revert, or `git am` in progress.
    pub operation: Option<Operation>,
    /// Whether the branch has no upstream, one that is gone, or one it is not known how far it is
    /// from, and there is a remote to push it to.
    pub unpublished: bool,
}

impl Checkout {
    /// The branch, else the commit checked out.
    pub fn label(&self) -> String {
        let head = &self.head;
        head.branch
            .clone()
            .or_else(|| head.commit.clone())
            .unwrap_or_else(|| "HEAD".into())
    }

    /// What the header's tooltip says: the branch and its upstream, the counts, the operation.
    pub fn describe(&self) -> String {
        let head = &self.head;
        let mut text = match (&head.branch, &head.commit) {
            (Some(branch), _) => format!("on branch {branch}"),
            (None, Some(commit)) => format!("detached at {commit}"),
            (None, None) => "detached".into(),
        };
        if let Some(upstream) = &head.upstream {
            text.push_str(&format!(", tracking {upstream}"));
            match (head.ahead, head.behind) {
                _ if head.gone => text.push_str(", which is gone"),
                _ if head.uncounted => {}
                (0, 0) => text.push_str(", up to date"),
                (ahead, 0) => text.push_str(&format!(", {ahead} ahead")),
                (0, behind) => text.push_str(&format!(", {behind} behind")),
                (ahead, behind) => text.push_str(&format!(", {ahead} ahead, {behind} behind")),
            }
        }
        if let Some(op) = self.operation {
            text.push_str(&format!("; {op} in progress"));
        }
        text
    }
}

/// Reads the work tree's marks and what it has checked out.
fn read_status(
    repo: &Repo,
) -> Result<(BTreeMap<PathBuf, char>, Checkout), detente_core::git::Error> {
    let (marks, head) = repo.status_and_head()?;
    let operation = repo.operation();
    let commit = repo.head_id();
    let unpublished = head.branch.is_some()
        && (head.upstream.is_none() || head.gone || head.uncounted)
        && commit.is_some()
        && repo.remotes().is_ok_and(|remotes| !remotes.is_empty());
    let checkout = Checkout {
        head,
        commit,
        operation,
        unpublished,
    };
    Ok((marks, checkout))
}

/// What [`list`] reads: the files, the work tree's marks, and what it has checked out.
struct Listed {
    files: Vec<PathBuf>,
    repositories: HashSet<PathBuf>,
    /// They and the directories they are in.
    dir: Dir,
    marks: BTreeMap<PathBuf, char>,
    checkout: Option<Checkout>,
}

/// Lists the files of the repository at `root` (in `rev`, else the work tree), the work tree's
/// marks, and what it has checked out.
fn list(root: &Path, rev: Option<&str>) -> Result<Listed, detente_core::git::Error> {
    let repo = Repo::discover(root)?;
    let (mut files, repositories) = match rev {
        None => {
            let found = repo.files_and_repositories()?;
            (found.files, found.repositories)
        }
        Some(_) => (repo.files(rev)?, Vec::new()),
    };
    // A revision has no changes to mark.
    let (marks, checkout) = match rev {
        None => {
            let (marks, checkout) = read_status(&repo)?;
            (marks, Some(checkout))
        }
        Some(_) => (BTreeMap::new(), None),
    };
    // Deleted files are listed too, with their mark, though the work tree has them no more.
    let listed: HashSet<&PathBuf> = files.iter().collect();
    let deleted: Vec<PathBuf> = (marks.iter())
        .filter(|(path, mark)| **mark == 'D' && !listed.contains(path))
        .map(|(path, _)| path.clone())
        .collect();
    // So are the repositories in it: each opens in a window of its own.
    files.extend(deleted);
    files.extend(repositories.iter().cloned());
    files.sort();
    files.dedup();
    Ok(Listed {
        dir: Dir::new(&files),
        files,
        repositories: repositories.into_iter().collect(),
        marks,
        checkout,
    })
}

impl Default for FileTree {
    fn default() -> Self {
        FileTree {
            hidden: false,
            width: TREE_WIDTH,
            shown: None,
            files: Vec::new(),
            repositories: HashSet::new(),
            made: Vec::new(),
            expanded: HashSet::new(),
            others: HashMap::new(),
            dir: Dir::default(),
            rows: Rc::default(),
            revealed: None,
            marks: BTreeMap::new(),
            problems: Default::default(),
            checkout: None,
            changed_dirs: HashSet::new(),
            error: None,
            scroll: UniformListScrollHandle::new(),
            listing: None,
            listings: 0,
            reveal: None,
            marks_read: None,
            marks_took: std::time::Duration::ZERO,
            reading_marks: false,
            marks_again: false,
            marks_of: None,
            marks_reads: 0,
            marks_due: None,
            stale: false,
            focus: None,
            cursor: None,
            all_files: false,
        }
    }
}

impl FileTree {
    /// The root of the repository it lists.
    pub(crate) fn root(&self) -> Option<&Path> {
        self.shown.as_ref().map(|(root, _)| root.as_path())
    }

    /// What the tree lists now.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The directories open in the repository at `root`, by path.
    pub(crate) fn expanded_in(&self, root: &Path) -> Vec<PathBuf> {
        let expanded = match self.root() == Some(root) {
            true => Some(&self.expanded),
            false => self.others.get(root),
        };
        let mut expanded: Vec<PathBuf> = expanded.into_iter().flatten().cloned().collect();
        expanded.sort();
        expanded
    }

    /// Has `expanded` open in the repository at `root` once it is listed.
    pub(crate) fn expand_in(&mut self, root: &Path, expanded: Vec<PathBuf>) {
        if self.root() != Some(root) {
            let expanded = expanded.into_iter().collect();
            self.others.insert(root.to_path_buf(), expanded);
        }
    }

    fn rebuild(&mut self) {
        self.rows = self.dir.rows(&self.expanded).into();
    }

    /// Whether the files listed may differ from those `marks` were read with: a marked file
    /// that is not listed, or one that was new, deleted, or in conflict before and is no longer
    /// marked.
    fn files_changed(&self, marks: &BTreeMap<PathBuf, char>) -> bool {
        let listed = |path: &PathBuf| self.files.binary_search(path).is_ok();
        marks.keys().any(|path| !listed(path))
            || self.marks.iter().any(|(path, mark)| {
                matches!(mark, '?' | 'A' | 'D' | 'U') && !marks.contains_key(path) && listed(path)
            })
    }

    fn set_marks(&mut self, marks: BTreeMap<PathBuf, char>) {
        self.changed_dirs = marks
            .keys()
            .flat_map(|path| filetree::parents(path))
            .collect();
        self.marks = marks;
    }
}

/// What opening a file of the tree reads from git.
enum Opened {
    /// Its text, `None` when the view is to read it.
    File(Option<String>),
    /// What the diff of a deleted one reads.
    Deleted(Box<crate::diff::Read>),
}

/// Whether the file at `path` is read in no time, so without leaving the UI thread.
fn small(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|file| file.is_file() && file.len() <= 1024 * 1024)
}

impl Workspace {
    /// Sets the tree's width, kept between [`MIN_TREE_WIDTH`] and half of the window.
    pub fn set_tree_width(&mut self, width: f32, window: &Window, cx: &mut Context<Self>) {
        let most = (f32::from(window.viewport_size().width) * 0.5).max(MIN_TREE_WIDTH);
        self.tree.width = width.clamp(MIN_TREE_WIDTH, most);
        crate::layout::tree_width_changed(self.tree.width, window, cx);
        cx.notify();
    }

    /// Collapses the file tree to a strip, or shows it again. Hiding it while it has the keys
    /// gives them to the focused pane.
    pub fn toggle_file_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tree.hidden = !self.tree.hidden;
        crate::layout::tree_hidden_changed(self.tree.hidden, window, cx);
        if self.tree.hidden && self.tree_focus(cx).contains_focused(window, cx) {
            self.focus_pane(0, window, cx);
            if let Some(focus) = self
                .focus
                .clone()
                .filter(|_| self.tree_focus(cx).is_focused(window))
            {
                window.focus(&focus, cx);
            }
        }
        cx.notify();
    }

    /// Shows the shown diff's changed files in the left column and gives the keys to the box that
    /// filters them.
    pub fn filter_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(View::Diff(diff)) = self.active_view() else {
            return;
        };
        let diff = diff.clone();
        if !diff.read(cx).has_file_list() {
            return self.tell("the diff has one file", cx);
        }
        self.tree.hidden = false;
        self.tree.all_files = false;
        diff.update(cx, |diff, cx| diff.focus_filter(window, cx));
        cx.notify();
    }

    /// Lists the repository's files (`all`) or the shown diff's changed files in the left
    /// column, while a diff with a file list shows.
    pub fn list_all_files(&mut self, all: bool, cx: &mut Context<Self>) {
        self.tree.all_files = all;
        cx.notify();
    }

    /// Opens or closes a directory of the tree.
    pub fn toggle_tree_dir(&mut self, dir: &Path, cx: &mut Context<Self>) {
        if !self.tree.expanded.remove(dir) {
            self.tree.expanded.insert(dir.to_path_buf());
        }
        self.tree.rebuild();
        cx.notify();
    }

    /// Closes every directory of the tree.
    pub fn collapse_file_tree(&mut self, cx: &mut Context<Self>) {
        self.tree.expanded.clear();
        self.tree.rebuild();
        cx.notify();
    }

    /// Opens every directory of the tree.
    pub fn expand_file_tree(&mut self, cx: &mut Context<Self>) {
        self.tree.expanded = filetree::directories(&self.tree.files);
        self.tree.rebuild();
        cx.notify();
    }

    /// Lists the files again.
    pub fn refresh_file_tree(&mut self, cx: &mut Context<Self>) {
        self.tree.stale = true;
        cx.notify();
    }

    /// The repository, revision, and path of the view shown in the focused pane, else in another
    /// pane; with none shown, the repository listed last and no path.
    fn tree_subject(&self, cx: &gpui::App) -> Option<(PathBuf, Option<String>, PathBuf)> {
        let panes = self.panes();
        let shown = |p: &crate::workspace::Pane| p.tabs.get(p.active).is_some();
        let pane = panes
            .iter()
            .find(|p| p.id == self.focused && shown(p))
            .or_else(|| panes.iter().find(|p| shown(p)));
        let Some(tab) = pane.and_then(|p| p.tabs.get(p.active)) else {
            let (root, rev) = self.tree.shown.clone()?;
            return Some((root, rev, PathBuf::new()));
        };
        let info = self.info(tab, cx);
        // Conflicts of no repository list nothing new, nor what is of one not on disk.
        let none = info.repo.as_os_str().is_empty();
        if none || detente_core::stand_in::is(&Repo::at(&info.repo)) {
            let (root, rev) = self.tree.shown.clone()?;
            return Some((root, rev, PathBuf::new()));
        }
        // A diff or a pull request is of the work tree here; only a code view of a revision
        // lists that revision's files.
        let rev = match (&tab.view, info.rev) {
            (crate::workspace::View::Code(_), rev) => rev,
            _ => None,
        };
        Some((info.repo, rev, info.path))
    }

    /// Searches everywhere, or the declarations when `symbols`, with no code view shown: in one
    /// opened on the shown repository's `README.md`, else the tree's cursor file, else its first
    /// file that is text, found off the UI thread.
    pub(crate) fn find_in_repository(
        &mut self,
        search: crate::code::Search,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((root, rev, _)) = self.tree_subject(cx) else {
            self.tell("no repository is shown", cx);
            return;
        };
        let cursor = self.tree.cursor.clone();
        let asked = self.active_tab();
        let reading = cx.background_spawn(async move {
            let repo = Repo::discover(&root).map_err(|e| e.to_string())?;
            let files = repo.files(rev.as_deref()).map_err(|e| e.to_string())?;
            let readme = Some(PathBuf::from("README.md")).filter(|path| files.contains(path));
            let cursor = cursor.filter(|path| files.contains(path));
            let found = (readme.into_iter().chain(cursor).chain(files))
                .take(TRIED_TO_FIND_FROM)
                .find_map(|path| {
                    let text = repo.read(rev.as_deref(), &path).ok()?;
                    Some((path, text))
                });
            let (path, text) = found.ok_or("no file to search from")?;
            Ok::<_, String>((repo, rev, path, text))
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Something else was shown meanwhile.
                if this.active_tab() != asked {
                    return;
                }
                let first_new = this.next_view();
                let opened = read.and_then(|(repo, rev, path, text)| {
                    let location = Location {
                        path,
                        line: 0,
                        column: 0,
                    };
                    this.show_text(repo, rev, location, Some(text), None, window, cx)
                });
                match opened {
                    Ok(id) => {
                        this.search_from(id, asked, id >= first_new, search, window, cx);
                    }
                    Err(error) => this.tell(error, cx),
                }
            });
        })
        .detach();
    }

    /// The tree's heading: the listed repository's directory name (`Files` before one is
    /// listed), and `@ REV` when it lists a revision, a hash shortened.
    pub fn tree_heading(&self) -> (String, Option<String>) {
        let Some((root, rev)) = &self.tree.shown else {
            return ("Files".into(), None);
        };
        let name = root.file_name().map_or_else(
            || root.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let rev = rev.as_ref().map(|rev| {
            let hash = rev.len() >= 12 && rev.chars().all(|c| c.is_ascii_hexdigit());
            format!("@ {}", if hash { &rev[..7] } else { rev })
        });
        (name, rev)
    }

    /// The repository the tree lists: the shown view's, else the one listed last.
    pub fn tree_repository(&self, cx: &gpui::App) -> Option<PathBuf> {
        self.tree_subject(cx).map(|(root, _, _)| root)
    }

    /// Lists the files of the shown view's repository when that changed, and opens the
    /// directories of its file once, so the tree shows where it is.
    pub(crate) fn sync_file_tree(&mut self, cx: &mut Context<Self>) {
        let read = (self.tree.shown.as_ref())
            .and_then(|(root, rev)| crate::hidden::root_at(root, rev.as_deref(), cx));
        self.tree.problems.follow(read.as_deref(), cx);
        let Some((root, rev, path)) = self.tree_subject(cx) else {
            return;
        };
        let key = (root.clone(), rev);
        if self.tree.stale || self.tree.shown.as_ref() != Some(&key) {
            // Listed off the UI thread; the tree keeps its rows until the list arrives.
            if self.tree.listing.as_ref() != Some(&key) {
                self.tree.listing = Some(key.clone());
                self.tree.listings += 1;
                let nth = self.tree.listings;
                let (wanted_root, wanted_rev) = key.clone();
                let listed =
                    cx.background_spawn(async move { list(&wanted_root, wanted_rev.as_deref()) });
                cx.spawn(async move |this, cx| {
                    let listed = listed.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.tree.listing.as_ref() != Some(&key) || this.tree.listings != nth {
                            return;
                        }
                        this.tree.listing = None;
                        this.show_listed(key, listed, cx);
                    });
                })
                .detach();
            }
            return;
        }
        // Back on the listed repository before another's list arrived: that list is dropped.
        self.tree.listing = None;
        self.refresh_marks(cx);
        if self.tree.revealed.as_deref() != Some(path.as_path()) {
            self.tree.expanded.extend(filetree::parents(&path));
            self.tree.revealed = Some(path.clone());
            self.tree.rebuild();
            if let Some(at) = self.tree.rows.iter().position(|r| r.path == path) {
                self.tree.scroll.scroll_to_item(at, ScrollStrategy::Center);
            }
        }
    }

    /// Lists the files of the repository the agent's session works in, `dir` or one above it,
    /// until the window shows something of one.
    pub(crate) fn list_session_files(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if self.tree.shown.is_some() || self.tabs().next().is_some() {
            return;
        }
        let listed = cx.background_spawn(async move {
            let root = Repo::discover(&dir).ok()?.root().to_path_buf();
            let listed = list(&root, None);
            Some((root, listed))
        });
        cx.spawn(async move |this, cx| {
            let Some((root, listed)) = listed.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.tree.shown.is_none() && this.tree_subject(cx).is_none() {
                    this.show_listed((root, None), listed, cx);
                }
            });
        })
        .detach();
    }

    /// Shows what was listed for `key` (repository root and revision).
    fn show_listed(
        &mut self,
        key: (PathBuf, Option<String>),
        listed: Result<Listed, detente_core::git::Error>,
        cx: &mut Context<Self>,
    ) {
        let same_repo = self.tree.shown.as_ref().is_some_and(|(r, _)| *r == key.0);
        if listed.is_ok() {
            crate::start::record_recent(&key.0, cx);
        }
        match listed {
            Ok(listed) => {
                self.tree.files = listed.files;
                self.tree.repositories = listed.repositories;
                self.tree.dir = listed.dir;
                self.tree.set_marks(listed.marks);
                self.tree.checkout = listed.checkout;
                self.tree.error = None;
            }
            Err(error) => {
                self.tree.files.clear();
                self.tree.repositories.clear();
                self.tree.dir = Dir::default();
                self.tree.checkout = None;
                self.tree.set_marks(BTreeMap::new());
                self.tree.error = Some(error.to_string());
            }
        }
        if !same_repo {
            let expanded = self.tree.others.remove(&key.0).unwrap_or_default();
            let before = std::mem::replace(&mut self.tree.expanded, expanded);
            if let Some((root, _)) = &self.tree.shown {
                self.tree.others.insert(root.clone(), before);
            }
            self.tree.made.clear();
            self.tree.revealed = None;
        }
        self.tree.made.retain(|dir| key.0.join(dir).is_dir());
        for dir in &self.tree.made {
            self.tree.dir.add(dir);
        }
        self.tree.stale = false;
        self.tree.shown = Some(key);
        self.tree.marks_read = Some(cx.background_executor().now());
        self.tree.rebuild();
        self.tell_graphs(cx);
        if (self.tree.reveal.take()).is_some_and(|path| self.tree.cursor == Some(path)) {
            self.scroll_tree_to_cursor();
        }
        cx.notify();
    }

    /// Lists the files again after `change` was made to those of the work tree at `root`, with
    /// the cursor on what it made and the directories open that were.
    pub(crate) fn tree_changed(&mut self, root: &Path, change: &Change, cx: &mut Context<Self>) {
        let tree = &mut self.tree;
        if tree.root() != Some(root) {
            // Another's are listed now.
            if let Some(expanded) = tree.others.get_mut(root) {
                *expanded = change.applied(expanded.drain()).into_iter().collect();
            }
            return;
        }
        tree.expanded = change.applied(tree.expanded.drain()).into_iter().collect();
        tree.made = change.applied(tree.made.drain(..));
        if let Some((path, folder)) = change.row() {
            tree.expanded.extend(filetree::parents(path));
            if folder {
                tree.made.push(path.to_path_buf());
            }
            tree.cursor = Some(path.to_path_buf());
            tree.reveal = tree.cursor.clone();
        }
        // One being read may be from before.
        tree.listing = None;
        tree.stale = true;
        cx.notify();
    }

    /// What a change to the files is asked for: the row at the cursor (and whether it is a
    /// directory) when the tree has the keys, else the shown file.
    pub(crate) fn file_at(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<(PathBuf, bool)> {
        if self.tree_focus(cx).contains_focused(window, cx) {
            let row = &self.tree.rows[self.tree_cursor_at()?];
            return Some((row.path.clone(), row.dir));
        }
        let (root, rev, path) = self.tree_subject(cx)?;
        let listed = self.tree.shown.as_ref() == Some(&(root, rev));
        (listed && !path.as_os_str().is_empty()).then_some((path, false))
    }

    /// The repository whose work tree is listed.
    pub(crate) fn tree_repo(&self) -> Option<Repo> {
        let (root, rev) = self.tree.shown.as_ref()?;
        rev.is_none().then(|| Repo::at(root.clone()))
    }

    /// What the work tree at `root` has checked out, and whether changes to tracked files are not
    /// committed, as last read; `None` when another is listed.
    pub(crate) fn standing(&self, root: &Path) -> Option<(Checkout, bool)> {
        let listed = matches!(&self.tree.shown, Some((shown, None)) if shown == root);
        let checkout = self.tree.checkout.clone().filter(|_| listed)?;
        let changed = self.tree.marks.values().any(|mark| *mark != '?');
        Some((checkout, changed))
    }

    /// Lists the commits that changed what the file tree has at `of.path`: a file's in the palette,
    /// a directory's in the commit graph.
    pub(crate) fn path_history(
        &mut self,
        of: &crate::PathHistory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if of.dir {
            if let Some(graph) = self.show_graph(window, cx) {
                let text = format!("path:\"{}/\"", of.path.display());
                graph.update(cx, |graph, cx| graph.search_for(&text, window, cx));
            }
        } else if let Some((root, rev)) = self.tree.shown.clone() {
            self.history_of(Repo::at(root), rev, of.path.clone(), 0, window, cx);
        }
    }

    /// Opens what the file tree has at `of.path` on GitHub, at the commit listed.
    pub(crate) fn path_in_github(&mut self, of: &crate::PathInGitHub, cx: &mut Context<Self>) {
        let Some((root, rev)) = self.tree.shown.clone() else {
            return;
        };
        let (repo, rev) = (Repo::at(root), rev.as_deref());
        let link = match of.dir {
            true => repo.folder_permalink(rev, &of.path),
            false => repo.permalink(rev, &of.path, None),
        };
        self.follow_permalink(link, cx);
    }

    /// Reads the marks and what is checked out again, however lately they were.
    pub(crate) fn read_marks_now(&mut self, cx: &mut Context<Self>) {
        self.tree.marks_read = None;
        self.tree.marks_of = None;
        self.tree.marks_again = self.tree.reading_marks;
        self.refresh_marks(cx);
        for tab in self.panes().iter().flat_map(|pane| &pane.tabs) {
            if let Some(graph) = tab.view.graph().cloned() {
                graph.update(cx, |graph, cx| graph.check(cx));
            }
        }
        cx.notify();
    }

    /// Reads the work tree's marks again off the UI thread once they are older than
    /// [`MARKS_EVERY`] and the work tree is another, so they follow saves and staging as the window
    /// is used. While they are not, what the window is drawn for may have changed them: they are
    /// read when they are.
    fn refresh_marks(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some((root, None)) = self.tree.shown.clone() else {
            return;
        };
        if self.tree.reading_marks {
            return;
        }
        let every = looks::rest(self.tree.marks_took, MARKS_EVERY);
        let read = self.tree.marks_read;
        let since = read.map_or(every, |read| now.saturating_duration_since(read));
        if since < every {
            if self.tree.marks_due.is_none() {
                self.tree.marks_due = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(every - since).await;
                    let _ = this.update(cx, |this, cx| {
                        this.tree.marks_due = None;
                        this.refresh_marks(cx);
                    });
                }));
            }
            return;
        }
        self.tree.reading_marks = true;
        let read_root = root.clone();
        let settled = self.tree.marks_of.as_ref();
        let settled = settled.and_then(|settled| settled.pulse_for(&root, now));
        let read = cx.background_spawn(async move {
            // Before the marks: what changes while they are read differs from it.
            let pulse = Repo::at(read_root.clone()).pulse(&[]).ok();
            let same = settled.is_some() && pulse == settled;
            (!same).then(|| {
                (
                    pulse,
                    Repo::discover(&read_root).and_then(|at| read_status(&at)),
                )
            })
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                let done = cx.background_executor().now();
                this.tree.marks_took = done.saturating_duration_since(now);
                let Some((pulse, read)) = read else {
                    return this.keep_marks(cx);
                };
                this.tree.marks_reads += 1;
                let (marks, checkout) = match read {
                    Ok((marks, checkout)) => (Ok(marks), Some(checkout)),
                    Err(error) => (Err(error), None),
                };
                let pulse = pulse.filter(|_| marks.is_ok());
                this.tree.marks_of = pulse.map(|pulse| Settled::new(pulse, root.clone(), done));
                // As the marks: only for the work tree still listed.
                if let Some(checkout) = checkout
                    && this.tree.shown.as_ref() == Some(&(root.clone(), None))
                    && this.tree.checkout.as_ref() != Some(&checkout)
                {
                    // Another commit can have other files with no mark to tell.
                    let was = this.tree.checkout.replace(checkout);
                    let commit = |of: &Option<Checkout>| of.as_ref()?.commit.clone();
                    this.tree.stale |= commit(&was) != commit(&this.tree.checkout);
                    cx.notify();
                }
                this.take_marks(root, marks, cx)
            });
        })
        .detach();
    }

    /// Keeps the marks, of a work tree that is as it was when they were read.
    fn keep_marks(&mut self, cx: &mut Context<Self>) {
        self.tree.reading_marks = false;
        if std::mem::take(&mut self.tree.marks_again) {
            return self.refresh_marks(cx);
        }
        self.tree.marks_read = Some(cx.background_executor().now());
    }

    /// Takes the marks read for the work tree at `root` by [`Self::refresh_marks`]. They are
    /// dropped when the read failed, or the tree moved meanwhile to another repository or a
    /// revision, whose marks were read when it moved. Public for tests, which can't order the
    /// read against a move.
    #[doc(hidden)]
    pub fn take_marks(
        &mut self,
        root: PathBuf,
        read: Result<BTreeMap<PathBuf, char>, detente_core::git::Error>,
        cx: &mut Context<Self>,
    ) {
        self.tree.reading_marks = false;
        let again = std::mem::take(&mut self.tree.marks_again);
        if self.tree.shown.as_ref() != Some(&(root, None)) {
            return;
        }
        if again {
            // Not taken: the next read is not to be skipped for them.
            self.tree.marks_of = None;
            return self.refresh_marks(cx);
        }
        self.tree.marks_read = Some(cx.background_executor().now());
        if let Ok(marks) = read
            && marks != self.tree.marks
        {
            // A file made or removed since the listing is listed again. Only changed marks
            // ask, so what `git status` says and the listing leaves out does not loop.
            self.tree.stale |= self.tree.files_changed(&marks);
            self.tree.set_marks(marks);
            self.tell_graphs(cx);
            cx.notify();
        }
    }

    /// Shows `path` (from the repository root; the shown view's file when `None`) in the
    /// tree: shows the tree, opens the directories above it (and it, when `dir`), and puts the
    /// cursor on it, scrolled into the middle, and gives the tree the keys.
    pub fn reveal_in_tree(
        &mut self,
        path: Option<PathBuf>,
        dir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tree.hidden = false;
        self.tree.all_files = true;
        let path = path.or_else(|| self.tree_subject(cx).map(|(_, _, path)| path));
        let Some(path) = path.filter(|p| !p.as_os_str().is_empty()) else {
            return;
        };
        let open = filetree::parents(&path);
        let open = open.into_iter().chain(dir.then(|| path.clone()));
        let of = self.tree_subject(cx).map(|(root, _, _)| root);
        match of.filter(|root| self.tree.root() != Some(root)) {
            // Its files are still being listed.
            Some(root) => {
                self.tree.others.entry(root).or_default().extend(open);
                self.tree.cursor = Some(path);
                self.tree.reveal = self.tree.cursor.clone();
            }
            None => {
                self.tree.expanded.extend(open);
                self.tree.rebuild();
                if let Some(at) = self.tree.rows.iter().position(|r| r.path == path) {
                    self.tree.cursor = Some(path);
                    self.tree.scroll.scroll_to_item(at, ScrollStrategy::Center);
                }
            }
        }
        window.focus(&self.tree_focus(cx), cx);
        cx.notify();
    }

    /// [`Self::reveal_in_tree`] for `reveal.path` of the repository at `reveal.root`. The tree
    /// lists the shown view's: one of that repository's views, the file's when it has one, comes
    /// to the front when another repository's is there.
    pub(crate) fn reveal_path(
        &mut self,
        reveal: &crate::RevealPath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let crate::RevealPath { root, path, dir } = reveal;
        if (self.tree_subject(cx)).is_none_or(|(shown, _, _)| shown != *root) {
            let of = self.tabs().filter_map(|tab| {
                let info = self.info(tab, cx);
                (info.repo == *root).then_some((info.path != *path, tab.id))
            });
            if let Some((_, view)) = of.min() {
                let _ = self.focus_view(Some(view), None, window, cx);
            }
        }
        self.reveal_in_tree(Some(path.clone()), *dir, window, cx);
    }

    /// The tree's focus handle.
    pub fn tree_focus(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        self.tree
            .focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// Shows the tree and gives it the keys, with its cursor on the shown file (else where it
    /// was, else the first row).
    pub fn focus_file_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tree.hidden = false;
        // Over a diff its changed files may be listed instead.
        self.tree.all_files = true;
        let shown = self.tree_subject(cx).map(|(_, _, path)| path);
        let on = |path: &Option<PathBuf>| {
            path.as_ref()
                .filter(|p| self.tree.rows.iter().any(|r| &r.path == *p))
                .cloned()
        };
        self.tree.cursor = on(&shown)
            .or_else(|| on(&self.tree.cursor))
            .or_else(|| self.tree.rows.first().map(|r| r.path.clone()));
        self.scroll_tree_to_cursor();
        window.focus(&self.tree_focus(cx), cx);
        cx.notify();
    }

    /// Where the cursor's row is in the tree.
    fn tree_cursor_at(&self) -> Option<usize> {
        let cursor = self.tree.cursor.as_ref()?;
        self.tree.rows.iter().position(|r| &r.path == cursor)
    }

    fn scroll_tree_to_cursor(&self) {
        if let Some(at) = self.tree_cursor_at() {
            self.tree.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
    }

    /// Moves the tree's cursor `by` rows, stopping at the ends.
    pub fn tree_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let last = self.tree.rows.len().saturating_sub(1) as isize;
        let at = match self.tree_cursor_at() {
            Some(at) => (at as isize + by).clamp(0, last) as usize,
            None => 0,
        };
        self.tree.cursor = self.tree.rows.get(at).map(|r| r.path.clone());
        self.scroll_tree_to_cursor();
        cx.notify();
    }

    /// At a closed directory opens it; at an open one goes to its first entry.
    pub fn tree_right(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.tree_cursor_at() else {
            return self.tree_move(0, cx);
        };
        let row = &self.tree.rows[at];
        if !row.dir {
            return;
        }
        if row.open {
            self.tree_move(1, cx);
        } else {
            let dir = row.path.clone();
            self.toggle_tree_dir(&dir, cx);
        }
    }

    /// At an open directory closes it; elsewhere goes to the directory holding the row.
    pub fn tree_left(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.tree_cursor_at() else {
            return self.tree_move(0, cx);
        };
        let row = &self.tree.rows[at];
        if row.dir && row.open {
            let dir = row.path.clone();
            self.toggle_tree_dir(&dir, cx);
            return;
        }
        let parent = row.path.parent().filter(|p| !p.as_os_str().is_empty());
        if let Some(parent) = parent.map(Path::to_path_buf) {
            self.tree.cursor = Some(parent);
            self.scroll_tree_to_cursor();
            cx.notify();
        }
    }

    /// Opens or closes the directory at the cursor, or shows its file in the focused pane.
    pub fn tree_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::chrome::on_button(&self.tree_focus(cx), window) {
            return cx.propagate();
        }
        let Some(row) = self.tree_cursor_at().map(|at| self.tree.rows[at].clone()) else {
            return;
        };
        if row.dir {
            self.toggle_tree_dir(&row.path, cx);
        } else {
            self.open_from_tree(row.path, window, cx);
        }
    }

    /// Shows the file `path` of the tree, from the repository root, in the focused pane. A
    /// deleted file shows as its diff from `HEAD`, all removed.
    pub fn open_from_tree(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tree_file(path, None, None, None, window, cx);
    }

    /// [`Self::open_from_tree`], in a new pane `beside` the focused one when that says on which
    /// side, at line and column `at`, or the file of the repository and revision it is said to be
    /// `of`. Git reads it off the UI thread; something asked for meanwhile replaces it.
    pub(crate) fn open_tree_file(
        &mut self,
        path: PathBuf,
        of: Option<(PathBuf, Option<String>)>,
        beside: Option<Direction>,
        at: Option<(usize, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The rows are of the repository and revision listed, which another view shown may not
        // be until its list arrives.
        let listed = (self.tree.shown.clone())
            .or_else(|| self.tree_subject(cx).map(|(root, rev, _)| (root, rev)));
        let of_tree = of.is_none() || of == listed;
        let typed = of.is_some();
        let Some((root, rev)) = of.or(listed) else {
            self.tell("no repository is shown", cx);
            return;
        };
        if of_tree {
            self.tree.cursor = Some(path.clone());
        }
        let within = root.join(&path);
        if rev.is_none() && within.join(".git").exists() {
            // A submodule: its files are listed in a window of its own.
            return self.show_in_window(within, cx);
        }
        let deleted = !typed && rev.is_none() && self.tree.marks.get(&path) == Some(&'D');
        let asked = self.next_show();
        // A file of the work tree is there before the next key, which is typed for it: a large one
        // too when its name was typed.
        if !deleted && rev.is_none() && (typed || small(&within)) {
            let repo = Repo::at(root);
            let read = Opened::File(repo.read(None, &path).ok());
            let read = Ok((repo, None, read));
            return self.show_tree_file(path, read, beside, at, window, cx);
        }
        let file = path.clone();
        let reading = cx.background_spawn(async move {
            let repo = Repo::discover(&root).map_err(|e| e.to_string())?;
            let read = match deleted {
                true => Opened::Deleted(Box::new(crate::diff::Read::new(
                    &repo,
                    "HEAD",
                    None,
                    Some(&file),
                )?)),
                // Without the text the view reads it, and says why it cannot.
                false => Opened::File(repo.read(rev.as_deref(), &file).ok()),
            };
            Ok::<_, String>((repo, rev, read))
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.shows_asked == asked {
                    this.show_tree_file(path, read, beside, at, window, cx);
                }
            });
        })
        .detach();
    }

    /// Shows the tree's file `path` once it is `read`, as [`Self::open_tree_file`] says.
    fn show_tree_file(
        &mut self,
        path: PathBuf,
        read: Result<(Repo, Option<String>, Opened), String>,
        beside: Option<Direction>,
        at: Option<(usize, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opened = read.and_then(|(repo, rev, read)| {
            let open = |this: &mut Self, pane, cx: &mut Context<Self>| match read {
                Opened::Deleted(read) => this
                    .open_diff_read(
                        repo,
                        Some(path),
                        "HEAD".into(),
                        None,
                        Some(*read),
                        pane,
                        window,
                        cx,
                    )
                    .map(|_| ()),
                Opened::File(text) => match at {
                    Some((line, column)) => {
                        let at = Location { path, line, column };
                        this.show_text(repo, rev, at, text, pane, window, cx)
                            .map(|_| ())
                    }
                    // One that is open stays where it was left.
                    None if pane.is_none()
                        && this.show_open_file(&repo, rev.as_deref(), &path, window, cx) =>
                    {
                        Ok(())
                    }
                    None => this
                        .open_text(repo, rev, path, text, None, pane, window, cx)
                        .map(|_| ()),
                },
            };
            match beside {
                Some(side) => self.in_new_pane(side, cx, open),
                None => open(self, None, cx),
            }
        });
        if let Err(error) = opened {
            self.tell(error, cx);
        }
    }

    /// The tree, `width` wide, or the strip it is collapsed to: always there, so the tree can be shown (before
    /// any view is, it says what lists files).
    pub(crate) fn file_tree_panel(
        &mut self,
        width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let subject = self.tree_subject(cx);
        let focus = self.tree_focus(cx);
        let focused = focus.is_focused(window);
        let theme = cx.theme();
        let (border, sidebar, muted) = (theme.border, theme.sidebar, theme.muted_foreground);
        let column = v_flex()
            .id("file-tree")
            .debug_selector(|| "file-tree".into())
            .group("file-tree")
            .relative()
            .h_full()
            .flex_none()
            .bg(sidebar)
            .border_r_1()
            .border_color(border);
        if self.tree.hidden {
            return column
                .w(px(width))
                .child(
                    Button::new("show-tree")
                        .ghost()
                        .xsmall()
                        .icon(IconName::PanelLeftOpen)
                        .tooltip("Show the file tree")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.toggle_file_tree(window, cx)),
                        ),
                )
                .into_any_element();
        }
        let resize = div()
            .id("tree-resize")
            .absolute()
            .top_0()
            .right(px(-3.))
            .h_full()
            .w(px(6.))
            .cursor_col_resize()
            .hover(|d| d.bg(muted.opacity(0.3)))
            .on_drag(DraggedTree, |tree, _, _, cx| cx.new(|_| tree.clone()));
        // A diff with a file list lists its changed files here, or the repository's on request.
        let diff = match self.active_view() {
            Some(View::Diff(diff)) if diff.read(cx).has_file_list() => Some(diff.clone()),
            _ => None,
        };
        let switch = diff.as_ref().map(|_| {
            let all = self.tree.all_files;
            h_flex()
                .flex_none()
                .gap_1()
                .px_1()
                .pt_1()
                .child(
                    crate::chrome::group(cx)
                        .child(
                            Button::new("list-changes")
                                .ghost()
                                .xsmall()
                                .label("Changes")
                                .selected(!all)
                                .tooltip("List the diff's changed files")
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.list_all_files(false, cx)),
                                ),
                        )
                        .child(
                            Button::new("list-files")
                                .ghost()
                                .xsmall()
                                .label("Files")
                                .selected(all)
                                .tooltip("List the repository's files")
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.list_all_files(true, cx)),
                                ),
                        ),
                )
                .child(div().flex_1())
                // The header of the files has them too.
                .when(!all, |d| d.children(self.sync_buttons(cx)))
                .child(
                    Button::new("hide-changes")
                        .ghost()
                        .xsmall()
                        .icon(IconName::PanelLeftClose)
                        .tooltip("Hide the file list")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.toggle_file_tree(window, cx)),
                        ),
                )
        });
        let switched = switch.is_some();
        if let Some(diff) = diff.filter(|_| !self.tree.all_files) {
            let files = diff.update(cx, |diff, cx| diff.file_list(cx));
            return column
                .w(px(width))
                .child(resize)
                .children(switch)
                .children(files)
                .into_any_element();
        }
        let shown = self.tree_subject(cx).map(|(_, _, path)| path);
        let root = subject.as_ref().map(|(root, _, _)| root.clone());
        let rows = self.tree.rows.clone();
        let list = if let Some(error) = &self.tree.error {
            div()
                .p_2()
                .text_sm()
                .text_color(muted)
                .child(error.clone())
                .into_any_element()
        } else if subject.is_none() {
            div()
                .p_2()
                .text_sm()
                .text_color(muted)
                .child("Open a file or a diff to list its repository's files.")
                .into_any_element()
        } else {
            uniform_list(
                "tree-rows",
                rows.len(),
                cx.processor(move |this, range: Range<usize>, _window, cx| {
                    range
                        .filter_map(|at| rows.get(at))
                        .map(|row| {
                            this.tree_row(row, shown.as_deref(), focused, root.as_deref(), cx)
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.tree.scroll)
            .flex_1()
            .py_1()
            .px_1()
            .into_any_element()
        };
        column
            .track_focus(&focus)
            .key_context(match crate::settings::settings(cx).vim {
                true => concat!("FileTree", " ", "VimTree"),
                false => crate::TREE_CONTEXT,
            })
            .on_action(cx.listener(|this, _: &crate::vim::FileStart, _, cx| {
                this.tree_move(isize::MIN / 2, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::vim::FileEnd, _, cx| {
                this.tree_move(isize::MAX / 2, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::PageDown, _, cx| {
                this.tree_move(
                    crate::chrome::half_page(&this.tree.scroll, this.tree.rows.len()),
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &crate::PageUp, _, cx| {
                this.tree_move(
                    -crate::chrome::half_page(&this.tree.scroll, this.tree.rows.len()),
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &crate::SelectNext, _, cx| this.tree_move(1, cx)))
            .on_action(cx.listener(|this, _: &crate::SelectPrevious, _, cx| this.tree_move(-1, cx)))
            .on_action(cx.listener(|this, _: &crate::OpenDirectory, _, cx| this.tree_right(cx)))
            .on_action(cx.listener(|this, _: &crate::CloseDirectory, _, cx| this.tree_left(cx)))
            .on_action(
                cx.listener(|this, _: &crate::Confirm, window, cx| this.tree_confirm(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &crate::Cancel, window, cx| this.focus_pane(0, window, cx)),
            )
            // Let go of beside the rows, a file goes to the root.
            .on_drop(cx.listener(|this, file: &DraggedFile, window, cx| {
                this.drop_file(file, Path::new(""), window, cx)
            }))
            .w(px(width))
            .child(resize)
            .children(switch)
            .child(
                h_flex()
                    .px_2()
                    .pt_1()
                    .text_sm()
                    .text_color(muted)
                    .child(
                        h_flex()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .child({
                                let (name, rev) = self.tree_heading();
                                let full = (self.tree.shown.as_ref())
                                    .map(|(root, _)| root.display().to_string());
                                let checkout =
                                    rev.is_none().then(|| self.tree.checkout.clone()).flatten();
                                let tip = match (&full, &checkout) {
                                    (Some(full), Some(checkout)) => {
                                        Some(format!("{full}\n{}", checkout.describe()))
                                    }
                                    (full, _) => full.clone(),
                                };
                                let (busy, foreground) =
                                    (cx.theme().warning, cx.theme().foreground);
                                h_flex()
                                    .id("tree-heading")
                                    .min_w_0()
                                    .gap_1()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .max_w(px(120.))
                                            .truncate()
                                            .child(name),
                                    )
                                    .children(rev.map(|rev| div().flex_none().text_xs().child(rev)))
                                    .children(checkout.map(|checkout| {
                                        h_flex()
                                            .id("tree-branch")
                                            .debug_selector(|| "tree-branch".into())
                                            .min_w_0()
                                            .gap_0p5()
                                            .text_xs()
                                            .cursor_pointer()
                                            .hover(|d| d.text_color(foreground))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.pick_branch(Pick::Switch, window, cx)
                                            }))
                                            .child(Icon::new(IconName::GitBranch).xsmall())
                                            .child(
                                                div().min_w_0().truncate().child(checkout.label()),
                                            )
                                            .children(checkout.operation.map(|op| {
                                                div()
                                                    .id("tree-operation")
                                                    .debug_selector(|| "tree-operation".into())
                                                    .flex_none()
                                                    .pl_0p5()
                                                    .text_color(busy)
                                                    .hover(|d| d.text_color(foreground))
                                                    .child(format!("{op}"))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        cx.stop_propagation();
                                                        if let Some(repo) = this.tree_repo() {
                                                            this.show_conflicts_of(repo, window, cx)
                                                        }
                                                    }))
                                            }))
                                    }))
                                    .when_some(tip, |d, tip| {
                                        d.tooltip(move |window, cx| {
                                            gpui::component::tooltip::Tooltip::new(tip.clone())
                                                .build(window, cx)
                                        })
                                    })
                            })
                            .child(
                                h_flex()
                                    .gap_1()
                                    // Shown while the mouse is over the tree, so the header stays quiet,
                                    // and over it, so the branch has the whole width.
                                    .absolute()
                                    .top_0()
                                    .right_0()
                                    .bg(sidebar)
                                    .opacity(0.)
                                    .group_hover("file-tree", |s| s.opacity(1.))
                                    .child(
                                        Button::new("reveal-in-tree")
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::LocateFixed)
                                            .tooltip("Show the open file")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.reveal_in_tree(None, false, window, cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("expand-tree")
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::ChevronsUpDown)
                                            .tooltip("Open every directory")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.expand_file_tree(cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("collapse-tree")
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::ChevronsDownUp)
                                            .tooltip("Close every directory")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.collapse_file_tree(cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("refresh-tree")
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::RefreshCw)
                                            .tooltip("List the files again")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.refresh_file_tree(cx)
                                            })),
                                    )
                                    // The row over it has one.
                                    .when(!switched, |d| {
                                        d.child(
                                            Button::new("hide-tree")
                                                .ghost()
                                                .xsmall()
                                                .icon(IconName::PanelLeftClose)
                                                .tooltip("Hide the file tree")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.toggle_file_tree(window, cx)
                                                })),
                                        )
                                    }),
                            ),
                    )
                    .children(self.sync_buttons(cx)),
            )
            .child(list)
            .into_any_element()
    }

    fn tree_row(
        &self,
        row: &Row,
        shown: Option<&Path>,
        focused: bool,
        root: Option<&Path>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (muted, active, ring) = (theme.muted_foreground, theme.list_active, theme.ring);
        let hover = theme.list_hover;
        let at_cursor = focused && self.tree.cursor.as_deref() == Some(row.path.as_path());
        // Changed files are colored by their mark, and directories holding one like a change.
        let mark = self.tree.marks.get(&row.path).copied();
        let color = |mark: char| match mark {
            'A' | '?' => theme.success,
            'D' | 'U' => theme.danger,
            'R' => theme.info,
            _ => theme.warning,
        };
        let changed = mark.map(color).or_else(|| {
            (row.dir && self.tree.changed_dirs.contains(&row.path)).then_some(theme.warning)
        });
        // Those in an open directory are at its files.
        let problems = (!row.open).then(|| self.tree.problems.chip(&row.path, cx));
        let problems = problems.flatten().map(|chip| chip.ml_auto().pl_2());
        let mark = mark.map(|m| {
            div()
                .flex_none()
                .map(|d| match problems.is_some() {
                    true => d.pl_1p5(),
                    false => d.ml_auto(),
                })
                .text_xs()
                .text_color(color(m))
                .child(m.to_string())
        });
        let path = row.path.clone();
        let current = !row.dir && shown == Some(row.path.as_path());
        // A guide line down each level the row is nested in, under its parent's icon.
        let guide = theme.border.opacity(0.6);
        let guides = (0..row.depth).map(|_| {
            div().flex_none().w(px(INDENT)).h_full().child(
                div()
                    .ml(px(INDENT / 2.))
                    .h_full()
                    .border_l_1()
                    .border_color(guide),
            )
        });
        let icon = Icon::from(match row.dir {
            true if row.open => IconName::FolderOpen,
            true => IconName::Folder,
            false if self.tree.repositories.contains(&row.path) => IconName::FolderGit2,
            false => file_icon(&row.name),
        })
        .xsmall()
        .text_color(muted);
        let base = h_flex()
            .id(SharedString::from(format!("tree-{}", row.path.display())))
            .debug_selector(|| format!("tree-{}", row.path.display()))
            .h(gpui::rems(ROW_HEIGHT))
            .w_full()
            .pl_1()
            .pr_2()
            .rounded_sm()
            .cursor_pointer()
            .border_1()
            .border_color(gpui::transparent_black())
            .hover(|d| d.bg(hover))
            .when(current, |d| d.bg(active))
            .when(at_cursor, |d| d.border_color(ring))
            .children(guides)
            .child(div().flex_none().w(px(INDENT)).child(icon))
            .child(div().flex_none().w(px(4.)))
            .on_mouse_down(gpui::MouseButton::Right, {
                let (path, dir) = (row.path.clone(), row.dir);
                let absolute = root.map(|root| root.join(&row.path));
                let editable = self.tree_repo().is_some();
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    this.tree.cursor = Some(path.clone());
                    // The menu's changes are to the row at the cursor.
                    window.focus(&this.tree_focus(cx), cx);
                    tree_menu(&path, absolute.as_deref(), dir, editable).show(
                        event.position,
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                    cx.notify();
                })
            })
            .on_drag(
                DraggedFile {
                    root: root.map(Path::to_path_buf).unwrap_or_default(),
                    path: row.path.clone(),
                },
                |file, _, _, cx| cx.new(|_| file.clone()),
            )
            .drag_over::<DraggedFile>(move |style, _, _, _| style.bg(active))
            .on_drop({
                let into = match row.dir {
                    true => row.path.clone(),
                    false => row.path.parent().unwrap_or(Path::new("")).to_path_buf(),
                };
                cx.listener(move |this, file: &DraggedFile, window, cx| {
                    this.drop_file(file, &into, window, cx)
                })
            });
        let name = crate::chrome::file_name(&row.name, cx)
            .when_some(changed, |d, color| d.text_color(color));
        if row.dir {
            base.child(name)
                .children(problems)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.tree.cursor = Some(path.clone());
                    window.focus(&this.tree_focus(cx), cx);
                    this.toggle_tree_dir(&path, cx)
                }))
                .into_any_element()
        } else {
            base.child(name)
                .children(problems)
                .children(mark)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_from_tree(path.clone(), window, cx)
                }))
                .into_any_element()
        }
    }
}

impl Render for DraggedFile {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let name = crate::chrome::name_text(&self.path);
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.list_active)
            .text_sm()
            .text_color(theme.foreground)
            .child(name)
    }
}

/// A tree row's right-click menu: for a file, opening it here or beside; for a folder, searching
/// in it; for both, the commits that changed it, its page on GitHub, copying its path, showing it
/// in the system's file manager, and when the work tree is listed (`editable`), changing its files.
pub fn tree_menu(
    path: &Path,
    absolute: Option<&Path>,
    dir: bool,
    editable: bool,
) -> gpui::component::native_menu::NativeMenu {
    let mut menu = gpui::component::native_menu::NativeMenu::new();
    if !dir {
        let open = |beside| {
            Box::new(crate::OpenFromTree {
                down: false,
                at: None,
                of: None,
                path: path.to_path_buf(),
                beside,
            })
        };
        menu = menu
            .menu("Open", open(false))
            .menu("Open to the Side", open(true))
            .separator();
    }
    let history = crate::PathHistory {
        path: path.to_path_buf(),
        dir,
    };
    let github = crate::PathInGitHub {
        path: path.to_path_buf(),
        dir,
    };
    menu = match dir {
        true => menu
            .menu(
                "Find in Folder...",
                Box::new(crate::FindInFolder {
                    path: path.to_path_buf(),
                }),
            )
            .separator()
            .menu("Folder History", Box::new(history)),
        false => menu.menu("File History...", Box::new(history)),
    };
    menu = menu.menu("Open in GitHub", Box::new(github)).separator();
    let text = |path: &Path| {
        Box::new(crate::CopyText {
            text: path.to_string_lossy().into_owned(),
        })
    };
    if let Some(absolute) = absolute {
        menu = menu.menu("Copy Path", text(absolute));
    }
    menu = menu.menu("Copy Relative Path", text(path));
    if let Some(absolute) = absolute {
        let reveal = crate::RevealInFileManager {
            path: absolute.to_path_buf(),
        };
        menu = menu
            .separator()
            .menu("Reveal in File Manager", Box::new(reveal));
        let path = absolute.to_path_buf();
        menu = match dir {
            true => menu.menu("Open Terminal Here", Box::new(crate::TerminalAt { path })),
            false => menu.menu("Open in Your Editor", Box::new(crate::EditPath { path })),
        };
    }
    if editable {
        menu = menu
            .separator()
            .menu("New File...", Box::new(crate::NewFile))
            .menu("New Folder...", Box::new(crate::NewFolder))
            .separator()
            .menu("Rename...", Box::new(crate::RenameFile));
        if !dir {
            menu = menu.menu("Duplicate...", Box::new(crate::DuplicateFile));
        }
        menu = menu.menu("Move to Trash...", Box::new(crate::TrashFile));
    }
    menu
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_listed_with_the_icon_of_their_kind() {
        let icon = |name| file_icon(name).path();
        let cases = [
            ("lib.rs", IconName::FileCode),
            ("App.TSX", IconName::FileCode),
            ("acceptance.sh", IconName::FileTerminal),
            ("README.md", IconName::FileText),
            ("LICENSE-APACHE", IconName::FileText),
            ("Cargo.toml", IconName::FileCog),
            (".gitignore", IconName::FileCog),
            ("Makefile", IconName::FileCog),
            ("Cargo.lock", IconName::FileLock),
            ("package-lock.json", IconName::FileLock),
            ("tsconfig.json", IconName::FileBraces),
            ("logo.png", IconName::FileImage),
            ("data.bin", IconName::File),
            ("NOTES", IconName::File),
        ];
        for (name, expected) in cases {
            assert_eq!(icon(name), expected.path(), "{name}");
        }
    }
}
