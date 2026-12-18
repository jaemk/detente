//! The diff view (WORKSP-8): the files changed between two revisions, or a revision and the
//! work tree, listed beside a unified diff of the selected one: virtualized rows with old and
//! new line numbers, syntax highlighting, and removed and added lines filled, and a pull
//! request's review threads under the lines they are on (REVIEW-4).

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use detente_core::command::{Columns, Lines, Owner, Style};
use detente_core::diff::{Change, Changed, Diff, Row, Status};
use detente_core::git::{NOT_TEXT, Repo};
use detente_core::github::{
    self, Client, PullRequest, PullState, Repository, ReviewThread, Side, Viewed,
};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::highlighter::SyntaxHighlighter;
use gpui::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui::component::text::TextView;
use gpui::component::{
    ActiveTheme, Disableable, Icon, Selectable, Sizable, StyledExt, h_flex, v_flex,
};
use gpui::{
    AnyElement, App, ClickEvent, ClipboardItem, Context, Entity, FocusHandle, Focusable, Global,
    InteractiveText, ListAlignment, ListOffset, ListState, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, ScrollHandle, SharedString, StyledText, Task, TextLayout,
    UniformListScrollHandle, Window, div, list, prelude::*, px, relative, uniform_list,
};

use crate::activity::{Did, UserDid};
use crate::{
    ClearSelection, CopyRows, ExtendDown, ExtendUp, LineDown, LineUp, NewComment, NextChange,
    NextFile, PageDown, PageUp, PreviousChange, PreviousFile, RefreshPull, ToggleViewed,
};

mod conversation;
mod range;
mod review;
mod tree;

pub use review::{new_thread, shown_body};
pub use tree::ListRow;

/// How often a pull request in a window in use is checked for a change on GitHub.
const PULL_POLL: std::time::Duration = std::time::Duration::from_secs(60);

/// Rows the page keys move.
const PAGE: usize = 20;

/// Items kept above a row scrolled to from out of view.
const CONTEXT_ABOVE: usize = 5;

/// Lines of a changed file's new version highlighted in the diff (AGENT-5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    /// Unique within the window.
    pub id: u64,
    pub path: PathBuf,
    pub lines: Lines,
    /// The characters marked, when not whole lines (WORKSP-4).
    pub columns: Option<Columns>,
    pub style: Style,
    pub owner: Owner,
    /// A Markdown note on the lines, listed with the tour step.
    pub note: Option<String>,
}

/// How much of a pull request was marked viewed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    pub viewed_files: usize,
    pub files: usize,
    pub viewed_lines: usize,
    pub lines: usize,
}

/// Unchanged rows shown on each side of a change; the rest are folded.
const CONTEXT: usize = 3;

/// The fewest rows worth folding.
const FOLD: usize = 4;

/// The notice when another file shows while a new comment has text.
const KEPT_DRAFT: &str = "the new comment is kept: Comment on Lines opens it again";

/// An item of the diff's list: a row, or the review threads under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Row(usize),
    /// Unchanged rows away from any change, shown as one line until it is clicked or the
    /// cursor goes to one of them.
    Fold(Range<usize>),
    /// Threads (indexes into the pull request's) whose last line is the row before.
    Threads(Vec<usize>),
    /// Outdated threads, after the last row.
    Outdated(Vec<usize>),
    /// The box writing a new comment, after the rows it is on and their threads.
    Draft,
    /// Annotations (ids of marks with a note) whose last line is the row before (WORKSP-4).
    Notes(Vec<u64>),
    /// Comments for the agent (indexes into [`DiffView::for_agent`]) whose last line is the
    /// row before.
    ForAgent(Vec<usize>),
    /// Side by side, a removed row beside the added row across from it; either can be absent.
    Pair(Option<usize>, Option<usize>),
}

/// A comment on lines of a diff that is not a pull request's, sent to the agent (AGENT-9) and
/// shown under them until the agent reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentNote {
    pub path: PathBuf,
    /// The lines it is on in the new version, when it has any.
    pub new: Option<Lines>,
    /// The lines it is on in the old version, when it has any.
    pub old: Option<Lines>,
    pub body: String,
    /// The text of the lines.
    pub text: String,
}

/// A comment sent to the agent from a diff's comment box.
pub struct SentToAgent(pub AgentNote);

impl gpui::EventEmitter<SentToAgent> for DiffView {}

/// The GitHub client for a write, and what the write holds until it is done: a view's
/// [`DiffView::writes`].
pub(crate) fn writer(writes: &Rc<std::cell::Cell<u64>>, cx: &mut App) -> (GitHub, Writing) {
    let all = cx.default_global::<Writes>().0.clone();
    for count in [writes, &all] {
        count.set(count.get() + 1);
    }
    let connect = cx.default_global::<GitHub>().clone();
    (connect, Writing(writes.clone(), all))
}

/// Held by a write to GitHub while it runs; counts its end.
pub(crate) struct Writing(Rc<std::cell::Cell<u64>>, Rc<std::cell::Cell<u64>>);

impl Drop for Writing {
    fn drop(&mut self) {
        for count in [&self.0, &self.1] {
            count.set(count.get() + 1);
        }
    }
}

/// Counts the start and end of every write to GitHub, from any view.
#[derive(Default)]
struct Writes(Rc<std::cell::Cell<u64>>);

impl Global for Writes {}

/// The count of writes to GitHub started and ended, from any view: a pull request read when
/// it was another number may be missing one (see [`DiffView::reopen`]).
pub fn writes_counted(cx: &mut App) -> u64 {
    cx.default_global::<Writes>().0.get()
}

/// The pull requests shown last, as their views had them, with the work tree each was shown
/// from and the base its diff started from: shown again at once while they are read (ARCH-5).
#[derive(Default)]
struct Shown(Vec<(PathBuf, PullRequest, String)>);

impl Global for Shown {}

/// How many pull requests [`Shown`] keeps.
const SHOWN: usize = 16;

/// Keeps `pull`, shown from the work tree at `root` diffed from `base`, as the latest shown.
fn remember(root: &Path, pull: &PullRequest, base: &str, cx: &mut App) {
    let shown = &mut cx.default_global::<Shown>().0;
    shown.retain(|(at, p, _)| {
        !(at == root && p.repository == pull.repository && p.number == pull.number)
    });
    shown.push((root.to_path_buf(), pull.clone(), base.to_owned()));
    if shown.len() > SHOWN {
        shown.remove(0);
    }
}

/// Pull request `number` of `repository` as last shown from the work tree at `root`, with
/// the base its diff started from.
pub fn last_shown(
    root: &Path,
    repository: &Repository,
    number: u64,
    cx: &App,
) -> Option<(PullRequest, String)> {
    let shown = &cx.try_global::<Shown>()?.0;
    shown
        .iter()
        .rev()
        .find(|(at, p, _)| at == root && &p.repository == repository && p.number == number)
        .map(|(_, pull, base)| (pull.clone(), base.clone()))
}

/// Makes the client changes to pull requests are sent to GitHub with (REVIEW-3); tests set
/// their own.
#[derive(Clone)]
pub struct GitHub(pub Arc<dyn Fn() -> Result<Client, String> + Send + Sync>);

impl Global for GitHub {}

impl Default for GitHub {
    fn default() -> Self {
        // One connection for the app: its token is read once, its connections reused.
        let connection = github::Connection::new();
        GitHub(Arc::new(move || connection.client()))
    }
}

/// How often a work tree diff reads its language server's diagnostics (NAVIGA-10).
const LSP_POLL: std::time::Duration = std::time::Duration::from_millis(250);

/// How often a work tree diff checks whether the work tree changed under it.
const WORK_TREE_POLL: std::time::Duration = std::time::Duration::from_secs(2);

/// A file's size and modification time, to tell when it changes; `None` when it is gone.
type Stamp = Option<(u64, std::time::SystemTime)>;

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

/// A diagnostic on a row of the diff: the bytes of the row's line it covers.
#[derive(Debug, Clone, PartialEq)]
pub struct RowProblem {
    pub row: usize,
    pub columns: Range<usize>,
    pub severity: Option<lsp_types::DiagnosticSeverity>,
    pub message: String,
    pub source: Option<String>,
}

/// Asks the window to show the definitions of `name`, or with `references` the references to
/// it, in revision `rev` (the work tree when `None`): emitted on secondary-click of an
/// identifier in a row, and by `OpenInCode` and `FindReferences` at the caret (REVIEW-8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenDefinition {
    pub rev: Option<String>,
    pub name: String,
    pub references: bool,
    /// Where the identifier is in the work tree's file, for its language server: the path, the
    /// 0-based line, and the byte in the line; `None` in other revisions.
    pub at: Option<(PathBuf, usize, usize)>,
}

impl gpui::EventEmitter<OpenDefinition> for DiffView {}

/// Asks the window to show line `line` of `path` in revision `rev` (the work tree when `None`)
/// in a code view, emitted by `OpenInCode` on the cursor's row (REVIEW-8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFile {
    pub rev: Option<String>,
    pub path: PathBuf,
    pub line: usize,
}

impl gpui::EventEmitter<OpenFile> for DiffView {}

impl gpui::EventEmitter<UserDid> for DiffView {}

/// The lines thread `thread` is on, in the version of its side.
pub(crate) fn thread_lines(thread: &ReviewThread) -> Option<Lines> {
    let end = thread.line.or(thread.original_line)? as usize;
    let start = thread.start_on_side().map_or(end, |s| s as usize);
    Some(Lines { start, end })
}

pub struct DiffView {
    repo: Repo,
    /// The file or directory the diff is limited to; the whole repository when `None`.
    pub scope: Option<PathBuf>,
    /// The revision compared with `rev`.
    pub base: String,
    /// The revision shown, or the work tree when `None`.
    pub rev: Option<String>,
    /// Names `base..rev` in titles instead, e.g. for a proposed patch.
    pub label: Option<String>,
    /// The commit shown, when `base` is `rev`'s parent: titles name it by its hash and subject.
    pub commit: Option<detente_core::git::Commit>,
    /// What the last definition search found (REVIEW-8), shown in the status bar.
    pub status: Option<String>,
    /// The name being searched for, while a definition or reference search runs.
    pub searching: Option<String>,
    /// Counts the definition and reference searches asked for: an answer to one that a later
    /// one replaced is dropped.
    pub(crate) definitions_asked: u64,
    /// The work tree language server's diagnostics on the shown file's rows (NAVIGA-10).
    pub problems: Vec<RowProblem>,
    /// The file and the server's count of publications `problems` are from.
    problems_from: Option<(PathBuf, u64)>,
    /// The file this view opened in its language server, which it closes there when it shows
    /// another or is gone.
    lsp_opened: Option<PathBuf>,
    /// The files changed, by path.
    pub files: Vec<Changed>,
    /// The index in `files` of the file shown.
    pub selected: usize,
    /// The index in `files` of the file whose diff is being computed to show next.
    pub loading: Option<usize>,
    /// The shown file's diff; empty when it could not be read.
    pub diff: Diff,
    /// The words that differ in each row of `diff`, as byte ranges within its line.
    pub words: Vec<Vec<Range<usize>>>,
    /// Why the shown file's diff could not be read.
    pub error: Option<String>,
    /// The row of the diff the cursor is on.
    cursor: usize,
    /// The list's items: every row, with threads after the rows they end on.
    pub items: Vec<Item>,
    /// The index in `items` of each row, or of the fold it is in.
    item_of_row: Vec<usize>,
    /// Rows of the shown diff that are not folded though away from any change.
    unfolded: Vec<Range<usize>>,
    /// The file `reload` lists again, with the cursor's line in its old and new versions: shown
    /// again, it keeps its place.
    reloading: Option<(PathBuf, Option<usize>, Option<usize>)>,
    /// The shown work tree file's stamp when its diff was computed.
    shown_stamp: Stamp,
    /// Whether a check of the work tree is out.
    checking: bool,
    /// Why the last check of the work tree found nothing to show, so it is said once.
    unfollowed: Option<String>,
    lines: ListState,
    highlighter: SyntaxHighlighter,
    focus: FocusHandle,
    list: UniformListScrollHandle,
    /// The pull request the diff is of (REVIEW-1), from its merge base to its head.
    pub pull: Option<PullRequest>,
    /// Where each of the pull request's files is in its `files`, by path.
    pull_files: HashMap<String, usize>,
    /// Whether the pull request's description is shown.
    pub description: bool,
    /// Why the last change sent to GitHub failed.
    pub sync_error: Option<String>,
    /// The thread (an index into the pull request's) the reply box is open on.
    pub replying: Option<usize>,
    /// Whether the reply box is in the conversation panel rather than under the thread's lines.
    pub reply_in_panel: bool,
    /// Threads open in the conversation panel's list, by node id (REVIEW-5).
    pub panel_threads: HashSet<String>,
    /// Whether the conversation panel lists only unresolved threads.
    pub unresolved_only: bool,
    /// Whether the pull request is being read again.
    pub refreshing: bool,
    /// Counts each write to GitHub's start and end, and is held by each write in flight: a
    /// refresh that read the pull request while one ran may be missing it.
    writes: Rc<std::cell::Cell<u64>>,
    /// When GitHub last said the pull request changed, to tell when it did again.
    pub updated_seen: Option<String>,
    /// Whether a change on GitHub waits for what held it (see [`DiffView::polled`]) to end.
    pub held: bool,
    /// Whether the loop checking for a change on GitHub is going.
    polling: bool,
    /// Whether a check is out.
    asking: bool,
    /// Resolved threads shown in full, by node id; the others show one line (REVIEW-4).
    pub expanded: HashSet<String>,
    /// Whether a reply, comment, or review is being sent.
    pub sending: bool,
    reply: Entity<TextareaState>,
    /// Where a selection of rows started; the rows from it to the cursor are selected.
    anchor: Option<usize>,
    /// When text within lines is selected rather than whole rows: the byte of the anchor
    /// row's line it starts at, and the byte of the cursor row's line it ends at.
    columns: Option<(usize, usize)>,
    /// The byte of the cursor row's line the caret is at, once a click or a key placed it.
    caret: Option<usize>,
    /// The row and byte of its line the mouse button went down on, while it is down.
    press: Option<(usize, usize)>,
    /// Whether the mouse moved to other text since its button went down.
    dragged: bool,
    /// Lines highlighted while a tour step shows them (AGENT-5).
    pub marks: Vec<Mark>,
    /// The rows the new comment box is on.
    pub drafting: Option<Range<usize>>,
    draft: Entity<TextareaState>,
    /// Whether the box submitting the review is open.
    pub finishing: bool,
    summary: Entity<TextareaState>,
    /// What the last change sent to GitHub did, when it is worth saying.
    pub notice: Option<String>,
    /// The comments whose suggestions were committed here (REVIEW-4), by node id, with the
    /// commit; `None` while it is being sent.
    pub committed: HashMap<String, Option<String>>,
    /// Whether the pull request's conversation shows beside the diff.
    pub conversation: bool,
    /// Whether the pull request's list of threads shows beside the diff (instead of the
    /// conversation).
    pub threads_open: bool,
    comment: Entity<TextareaState>,
    timeline_scroll: ScrollHandle,
    /// The box the file list's filter is typed in (REVIEW-3).
    pub filter: Entity<InputState>,
    /// Whether the file list leaves out files marked viewed.
    pub unviewed_only: bool,
    /// Folded files (generated or large) whose diff is shown on request; the others show a
    /// placeholder (REVIEW-3).
    pub shown_folded: HashSet<PathBuf>,
    /// Whether the shown file's diff was folded, not computed.
    pub skipped: bool,
    /// The pull request's full range, while the diff is limited to part of it (REVIEW-7).
    pub full_range: Option<(String, Option<String>)>,
    /// The first commit of the commits the diff is limited to, when it is.
    pub range_start: Option<String>,
    /// Whether the file list is a tree of directories.
    pub tree: bool,
    /// Whether the old and new versions are shown side by side.
    pub split: bool,
    /// Side by side, whether the cursor last stepped in the new version's column: a row in
    /// both columns keeps it.
    on_right: bool,
    /// The tree's directories whose files are hidden.
    pub collapsed_dirs: HashSet<PathBuf>,
    /// Comments sent to the agent that it has not read yet.
    pub for_agent: Vec<AgentNote>,
}

/// Where byte `at` of `line` is in the line as shown, with each tab as 4 spaces.
fn shown_offset(line: &str, at: usize) -> usize {
    let before = line.get(..at).unwrap_or(line);
    before.len() + 3 * before.matches('\t').count()
}

/// The byte of `line` shown at byte `shown` of the line with each tab as 4 spaces: the start of
/// the character there, or the line's end when past it.
pub fn source_offset(line: &str, shown: usize) -> usize {
    let mut seen = 0;
    for (at, c) in line.char_indices() {
        seen += if c == '\t' { 4 } else { c.len_utf8() };
        if seen > shown {
            return at;
        }
    }
    line.len()
}

/// A row of the file list: full width, indented `depth` levels, rounded, filled under the mouse.
fn list_row(id: impl Into<gpui::ElementId>, depth: usize, cx: &App) -> gpui::Stateful<gpui::Div> {
    let hover = cx.theme().list_hover;
    h_flex()
        .id(id)
        .w_full()
        .h(px(24.))
        .gap_1p5()
        .pl(px(8. + 14. * depth as f32))
        .pr_1()
        .rounded_sm()
        .cursor_pointer()
        .hover(move |d| d.bg(hover))
}

/// Whether file list filter `filter` matches `path`, ignoring case. Each word of the filter must
/// match: `*.ext` by the file's extension, anything else as a substring of the path; a word
/// starting with `!` must not match.
pub fn filter_matches(filter: &str, path: &Path) -> bool {
    let path = path.to_string_lossy().to_lowercase();
    filter.to_lowercase().split_whitespace().all(|word| {
        let (negated, word) = match word.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, word),
        };
        if word.is_empty() {
            return true;
        }
        let matched = match word.strip_prefix('*') {
            Some("") => true,
            Some(suffix) if suffix.starts_with('.') => path.ends_with(suffix),
            _ => path.contains(word),
        };
        matched != negated
    })
}

/// Bytes past which a file's diff is folded until asked for: either side that large.
pub const LARGE_BYTES: usize = 1 << 20;

/// The narrowest the diff's rows get while the file list and a side panel shrink to make
/// room.
const DIFF_MIN_WIDTH: f32 = 360.;

/// Changed lines past which a file's diff is folded until asked for.
pub const LARGE_LINES: usize = 5_000;

/// The diff of `path` from `base`, where it was at `from` when renamed, to `rev` (the work tree
/// when `None`). A file missing on one side diffs as empty there. With `limit`, a side over
/// [`LARGE_BYTES`] gives `None` instead, without diffing.
pub fn compute(
    repo: &Repo,
    path: &Path,
    from: Option<&Path>,
    base: &str,
    rev: Option<&str>,
    limit: bool,
) -> Result<Option<Diff>, String> {
    // Against the work tree, both sides as it has them: the base through git's filters (Git
    // LFS content, not pointers) and a symbolic link as its target.
    let (old, new) = match rev {
        None => (
            repo.read_checked_out(base, from.unwrap_or(path)),
            repo.read_work_tree(path),
        ),
        Some(_) => (
            repo.read(Some(base), from.unwrap_or(path)),
            repo.read(rev, path),
        ),
    };
    match (old, new) {
        // Not an empty side: text git does not find binary can still not be UTF-8.
        (Err(error), _) | (_, Err(error)) if error.message == NOT_TEXT => Err(format!(
            "{}: not UTF-8 text, diff not shown",
            path.display()
        )),
        (Err(_), Err(error)) => Err(format!("{}: {error}", path.display())),
        (old, new) => {
            let (old, new) = (old.unwrap_or_default(), new.unwrap_or_default());
            if limit && old.len().max(new.len()) > LARGE_BYTES {
                return Ok(None);
            }
            Ok(Some(Diff::lines(&old, &new)))
        }
    }
}

/// A file's diff ready to show: with its text parsed for highlighting and its changed words
/// found, which take long enough on a large file to do where the diff is computed.
pub struct Prepared {
    diff: Diff,
    highlighter: SyntaxHighlighter,
    words: Vec<Vec<Range<usize>>>,
}

impl Prepared {
    /// Prepares `diff`, of file `path`.
    pub fn new(path: &Path, diff: Diff) -> Self {
        let language = crate::language_for(path).unwrap_or("text");
        let mut highlighter = SyntaxHighlighter::new(language);
        highlighter.update(None, &ropey::Rope::from_str(&diff.text), None);
        let words = diff.words();
        Prepared {
            diff,
            highlighter,
            words,
        }
    }
}

/// [`compute`], prepared to show.
fn compute_prepared(
    repo: &Repo,
    path: &Path,
    from: Option<&Path>,
    base: &str,
    rev: Option<&str>,
    limit: bool,
) -> Result<Option<Prepared>, String> {
    let diff = compute(repo, path, from, base, rev, limit)?;
    Ok(diff.map(|diff| Prepared::new(path, diff)))
}

/// Whether `file`'s diff is folded without computing it: binary, or generated or with more
/// changed lines than [`LARGE_LINES`] and not in `shown`.
fn folds_unseen(file: &Changed, shown: &HashSet<PathBuf>) -> bool {
    file.binary
        || !shown.contains(&file.path)
            && (file.generated || file.additions + file.deletions > LARGE_LINES)
}

/// A diff's changed files and its first file's diff, read before it shows, off the UI thread.
pub struct Read {
    pub files: Vec<Changed>,
    first: Result<Option<Prepared>, String>,
}

impl Read {
    /// Lists the files changed from `base` to `rev` within `scope`, refusing when there are
    /// none, and diffs the first.
    pub fn new(
        repo: &Repo,
        base: &str,
        rev: Option<&str>,
        scope: Option<&Path>,
    ) -> Result<Read, String> {
        let files = changed(repo, base, rev, scope)?;
        let first = match files.first() {
            Some(file) if !folds_unseen(file, &HashSet::new()) => {
                compute_prepared(repo, &file.path, file.from.as_deref(), base, rev, true)
            }
            _ => Ok(None),
        };
        Ok(Read { files, first })
    }
}

/// The files changed from `base` to `rev` within `scope`, refusing when there are none.
pub fn changed(
    repo: &Repo,
    base: &str,
    rev: Option<&str>,
    scope: Option<&Path>,
) -> Result<Vec<Changed>, String> {
    let files = repo.changed(base, rev, scope).map_err(|e| e.to_string())?;
    if files.is_empty() {
        let within = scope
            .map(|s| format!(" in {}", s.display()))
            .unwrap_or_default();
        return Err(format!(
            "nothing changed from {base} to {}{within}",
            rev.unwrap_or("the work tree")
        ));
    }
    Ok(files)
}

impl DiffView {
    /// A view of `files`, changed from `base` to `rev` within `scope` in `repo`, showing the
    /// first file at its first change.
    pub fn new(
        repo: Repo,
        scope: Option<PathBuf>,
        base: String,
        rev: Option<String>,
        files: Vec<Changed>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(repo, scope, base, rev, files, None, window, cx)
    }

    /// A view of what `read` read, changed from `base` to `rev` within `scope` in `repo`.
    pub fn with_read(
        repo: Repo,
        scope: Option<PathBuf>,
        base: String,
        rev: Option<String>,
        read: Read,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let first = Some(read.first);
        Self::build(repo, scope, base, rev, read.files, first, window, cx)
    }

    /// A view of `files`, showing the first file at its first change: `first`, its diff, when
    /// it was computed already.
    #[allow(clippy::too_many_arguments)]
    fn build(
        repo: Repo,
        scope: Option<PathBuf>,
        base: String,
        rev: Option<String>,
        files: Vec<Changed>,
        first: Option<Result<Option<Prepared>, String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let commit = rev
            .as_deref()
            .filter(|rev| detente_core::git::is_parent_of(&base, rev))
            .and_then(|rev| repo.commit(rev));
        let mut view = DiffView {
            commit,
            repo,
            scope,
            base,
            rev,
            files,
            selected: 0,
            loading: None,
            diff: Diff::default(),
            words: Vec::new(),
            unfolded: Vec::new(),
            reloading: None,
            shown_stamp: None,
            checking: false,
            unfollowed: None,
            error: None,
            cursor: 0,
            items: Vec::new(),
            item_of_row: Vec::new(),
            lines: ListState::new(0, ListAlignment::Top, px(400.)),
            highlighter: SyntaxHighlighter::new("text"),
            focus: cx.focus_handle(),
            list: UniformListScrollHandle::new(),
            pull: None,
            pull_files: HashMap::new(),
            label: None,
            status: None,
            definitions_asked: 0,
            searching: None,
            description: false,
            sync_error: None,
            replying: None,
            reply_in_panel: false,
            panel_threads: HashSet::new(),
            unresolved_only: false,
            refreshing: false,
            writes: Rc::default(),
            updated_seen: None,
            held: false,
            polling: false,
            asking: false,
            expanded: HashSet::new(),
            sending: false,
            reply: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(4)
                    .placeholder("Reply to this thread")
            }),
            anchor: None,
            columns: None,
            caret: None,
            press: None,
            dragged: false,
            marks: Vec::new(),
            drafting: None,
            draft: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(4)
                    .placeholder("Comment on these lines")
            }),
            finishing: false,
            summary: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(3)
                    .placeholder("Summary (optional)")
            }),
            notice: None,
            committed: HashMap::new(),
            conversation: false,
            threads_open: false,
            comment: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(3)
                    .placeholder("Comment on the pull request")
            }),
            timeline_scroll: ScrollHandle::new(),
            filter: cx
                .new(|cx| InputState::new(window, cx).placeholder("Filter: path, *.rs, !test")),
            unviewed_only: false,
            shown_folded: HashSet::new(),
            skipped: false,
            full_range: None,
            range_start: None,
            tree: false,
            split: false,
            on_right: false,
            collapsed_dirs: HashSet::new(),
            problems: Vec::new(),
            problems_from: None,
            lsp_opened: None,
            for_agent: Vec::new(),
        };
        cx.observe(&view.filter, |_, _, cx| cx.notify()).detach();
        cx.on_release(|this: &mut Self, cx| {
            if let Some(path) = &this.lsp_opened {
                crate::lsp::close(this.repo.root(), path, cx);
            }
            if let Some(pull) = &this.pull {
                // The whole pull request's base, not that of the commits it was limited to.
                let base = this
                    .full_range
                    .as_ref()
                    .map_or(&this.base, |(base, _)| base);
                remember(this.repo.root(), pull, base, cx);
            }
        })
        .detach();
        // secondary-enter in a box sends it as its leading button does: into the pending
        // review when there is one, else at once.
        let sent = |event: &InputEvent| {
            matches!(
                event,
                InputEvent::PressEnter {
                    secondary: true,
                    ..
                }
            )
        };
        cx.subscribe_in(&view.reply, window, move |this, _, event, window, cx| {
            if sent(event) {
                let result = this.send_reply(this.review_pending(), window, cx);
                this.report(result, cx);
            }
        })
        .detach();
        cx.subscribe_in(&view.draft, window, move |this, _, event, window, cx| {
            if sent(event) {
                let result = this.post_draft(this.review_pending(), window, cx);
                this.report(result, cx);
            }
        })
        .detach();
        cx.subscribe_in(&view.comment, window, move |this, _, event, window, cx| {
            if sent(event) {
                let result = this.post_comment(window, cx);
                this.report(result, cx);
            }
        })
        .detach();
        if view.rev.is_none() {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(LSP_POLL).await;
                    if this
                        .update(cx, |this, cx| this.check_diagnostics(cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(WORK_TREE_POLL).await;
                    let alive =
                        this.update_in(cx, |this, window, cx| this.check_work_tree(window, cx));
                    if alive.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.observe_in(&cx.entity(), window, |this, _, window, cx| {
            this.release_held(window, cx)
        })
        .detach();
        match first {
            Some(computed) => view.show(0, computed, window, cx),
            None => view.select(0, window, cx),
        }
        view
    }

    /// Shows the view as pull request `pull`, with its description open when it has one.
    pub fn set_pull(&mut self, pull: PullRequest, window: &mut Window, cx: &mut Context<Self>) {
        // The reply box stays on its thread, found by id: thread indexes change with the list.
        let replying = self.replying.and_then(|i| self.thread_id(i).ok());
        self.replying = replying.and_then(|id| pull.threads.iter().position(|t| t.id == id));
        if self.replying.is_none() {
            self.reply_in_panel = false;
        }
        self.description = !pull.body.trim().is_empty();
        // Checks compare against when it changed as read: a change before the first check is
        // one too.
        if pull.updated_at.is_some() {
            self.updated_seen = pull.updated_at.clone();
        }
        if self.pull.as_ref().map(|p| &p.head_oid) != Some(&pull.head_oid) {
            self.committed.clear();
        }
        self.pull_files = (pull.files.iter().enumerate())
            .map(|(at, file)| (file.path.clone(), at))
            .collect();
        self.pull = Some(pull);
        self.full_range = None;
        self.range_start = None;
        // Read again (Refresh, a change on GitHub), it stays where it was scrolled to.
        self.lay_out();
        window.set_window_title(&self.title());
        if !self.polling {
            self.polling = true;
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(PULL_POLL).await;
                    let alive = this.update_in(cx, |this, window, cx| this.poll_pull(window, cx));
                    if alive.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.notify();
    }

    /// Asks GitHub when the pull request last changed, unless the window is in the
    /// background or a comment is being sent (a read then could show it twice), and passes the
    /// answer to [`DiffView::polled`]. Failures are ignored: the next check tries again.
    fn poll_pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.pull.as_ref().map(|p| p.id.clone()) else {
            return;
        };
        let busy = self.asking || self.refreshing || self.sending;
        if id.is_empty() || busy || !window.is_window_active() {
            return;
        }
        self.asking = true;
        let connect = cx.default_global::<GitHub>().clone();
        let asked = cx.background_spawn(async move { connect.0()?.pull_updated_at(&id) });
        cx.spawn_in(window, async move |this, cx| {
            let asked = asked.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.asking = false;
                if let Ok(at) = asked {
                    this.polled(at, window, cx);
                }
            });
        })
        .detach();
    }

    /// Takes GitHub's answer for when the pull request last changed. The baseline is when it
    /// changed as read, else the first answer. A later one that differs reads the pull request again, unless that would drop
    /// something the user is in the middle of (a diff limited to some commits, a reply or new
    /// comment box open, a comment being sent): then the header says it changed, and it is
    /// read once that ends, or on Refresh.
    pub fn polled(&mut self, at: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(seen) = self.updated_seen.replace(at.clone()) else {
            return;
        };
        if seen == at {
            return;
        }
        if self.sending {
            // Asked before a comment went out: the next check, after it, sees the change again.
            self.updated_seen = Some(seen);
            return;
        }
        if self.holds_refresh() {
            self.held = true;
            self.notice = Some("the pull request changed on GitHub; Refresh reads it".into());
            cx.notify();
        } else {
            // A read that fails keeps the baseline from before this answer, so the next
            // check tries again.
            self.updated_seen = Some(seen);
            let _ = self.refresh_pull(window, cx);
        }
    }

    /// Whether reading the pull request again now would drop something the user is in the
    /// middle of, or miss a write still running.
    fn holds_refresh(&self) -> bool {
        self.full_range.is_some()
            || self.replying.is_some()
            || self.drafting.is_some()
            || self.sending
            || Rc::strong_count(&self.writes) > 1
    }

    /// Reads the pull request again when a held change (see [`DiffView::polled`]) is no
    /// longer held. Runs whenever the view changes.
    fn release_held(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.held && !self.refreshing && !self.holds_refresh() {
            let _ = self.refresh_pull(window, cx);
        }
    }

    /// Reads the shown pull request from GitHub again, with its commits, off the UI thread,
    /// then shows it with [`DiffView::update_pull`]. When it cannot be read, the error is shown
    /// and the view stays as it was.
    pub fn refresh_pull(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        if self.refreshing {
            return Err("the pull request is being read".into());
        }
        let (root, url) = (self.repo.root().to_path_buf(), pull.url.clone());
        self.refreshing = true;
        self.held = false;
        let writes = self.writes.get();
        // What this reads sets the baseline again (or, without it, the next check); a read
        // that fails keeps the old one, so the next check tries again.
        let seen = self.updated_seen.take();
        self.sync_error = None;
        self.notice = None;
        cx.notify();
        let connect = cx.default_global::<GitHub>().clone();
        let loaded =
            cx.background_spawn(async move { github::load(&root, &url, &mut connect.0()?) });
        cx.spawn_in(window, async move |this, cx| {
            let loaded = loaded.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.refreshing = false;
                // A write ran meanwhile: what was read may be from before it, and would undo
                // what the view shows of it. Read again once no write runs.
                if loaded.is_ok() && this.writes.get() != writes {
                    this.updated_seen = this.updated_seen.take().or(seen);
                    match Rc::strong_count(&this.writes) > 1 {
                        true => this.held = true,
                        false => {
                            let _ = this.refresh_pull(window, cx);
                        }
                    }
                    cx.notify();
                    return;
                }
                let shown = loaded
                    .and_then(|loaded| this.update_pull(loaded.pull, loaded.base, window, cx));
                if let Err(error) = shown {
                    this.updated_seen = this.updated_seen.take().or(seen);
                    this.sync_error = Some(format!("could not refresh: {error}"));
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Shows `pull`, opened again in this view, diffed from `base` to its head. When it was
    /// read while [`writes_counted`] was another number than `read_at`, or a write of this view
    /// still runs, it may be missing a write: the pull request is read again instead, or once
    /// nothing holds that (see [`DiffView::polled`]).
    pub fn reopen(
        &mut self,
        pull: PullRequest,
        base: String,
        read_at: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let missing = read_at.is_some_and(|at| at != writes_counted(cx));
        if missing || Rc::strong_count(&self.writes) > 1 {
            if self.holds_refresh() {
                self.held = true;
                self.notice = Some("the pull request changed on GitHub; Refresh reads it".into());
                cx.notify();
            } else if !self.refreshing {
                self.refresh_pull(window, cx)?;
            }
            return Ok(());
        }
        self.base = base;
        self.rev = Some(pull.head_oid.clone());
        self.set_pull(pull, window, cx);
        self.reload(window, cx)
    }

    /// Shows `pull`, diffed from `base` to its head, in place of the pull request shown,
    /// keeping the shown file, the description's toggle, the reply box (when its thread is
    /// still there), and the threads open in the conversation. A diff limited to some commits
    /// shows all the changes again.
    pub fn update_pull(
        &mut self,
        pull: PullRequest,
        base: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let description = self.description;
        self.base = base;
        self.rev = Some(pull.head_oid.clone());
        self.set_pull(pull, window, cx);
        self.description = description;
        let threads = self.pull.as_ref().map_or(&[][..], |p| &p.threads[..]);
        let ids: HashSet<&String> = threads.iter().map(|t| &t.id).collect();
        self.panel_threads.retain(|id| ids.contains(id));
        self.reload(window, cx)
    }

    /// The pull request's review threads on the shown file (REVIEW-4), as indexes into its
    /// `threads` with the diff rows each is on: in row order, then outdated ones (no rows) by
    /// their original line. None while the diff is limited to part of the pull request.
    pub fn threads(&self) -> Vec<(usize, Option<Range<usize>>)> {
        let Some(pull) = self.pull.as_ref().filter(|_| self.full_range.is_none()) else {
            return Vec::new();
        };
        let path = self.path();
        let mut threads: Vec<_> = pull
            .threads
            .iter()
            .enumerate()
            .filter(|(_, t)| Path::new(&t.path) == path)
            .map(|(i, t)| (i, self.thread_rows(t)))
            .collect();
        threads.sort_by_key(|(i, rows)| {
            let original = pull.threads[*i].original_line;
            (rows.is_none(), rows.as_ref().map(|r| r.start), original)
        });
        threads
    }

    /// The rows of the shown diff thread `thread` is on, unless it is outdated.
    fn thread_rows(&self, thread: &ReviewThread) -> Option<Range<usize>> {
        let row_of = |line: u64, side: Side| {
            let line = line as usize;
            self.diff.rows.iter().position(|row| match (side, row) {
                (Side::Right, Row::Same { new, .. } | Row::Added { new }) => *new == line,
                (Side::Left, Row::Same { old, .. } | Row::Removed { old }) => *old == line,
                _ => false,
            })
        };
        let end = row_of(thread.line?, thread.side)?;
        // The first line is in the old version when the thread starts on a removed line.
        let start_side = thread.start_side.unwrap_or(thread.side);
        let start = (thread.start_line)
            .and_then(|line| row_of(line, start_side))
            .unwrap_or(end)
            .min(end);
        Some(start..end + 1)
    }

    /// Moves the cursor to the first line of thread `index` of the pull request, when it is on
    /// the shown file and not outdated.
    pub fn show_thread(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self
            .threads()
            .into_iter()
            .find(|(i, _)| *i == index)
            .and_then(|(_, rows)| rows);
        if let Some(rows) = rows {
            self.move_to(rows.start, window, cx);
        }
    }

    /// Lists the shown diff's rows with the threads after the rows they end on, scrolled to the
    /// top: for a newly shown diff. [`Self::lay_out`] keeps the scroll position's row.
    fn lay_out_from_top(&mut self) {
        let mut after: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut outdated = Vec::new();
        for (i, rows) in self.threads() {
            match rows {
                Some(rows) => after.entry(rows.end - 1).or_default().push(i),
                None => outdated.push(i),
            }
        }
        self.items.clear();
        self.item_of_row.clear();
        let draft_after = self.drafting.as_ref().map(|rows| rows.end - 1);
        // Each note goes under the row of its last line, or the last row when it has none.
        let mut noted: HashMap<usize, Vec<u64>> = HashMap::new();
        for note in self.notes() {
            let row = self.diff.rows.iter().position(|row| match row {
                Row::Same { new, .. } | Row::Added { new } => *new == note.lines.end,
                Row::Removed { .. } => false,
            });
            if let Some(row) = row.or(self.diff.rows.len().checked_sub(1)) {
                noted.entry(row).or_default().push(note.id);
            }
        }
        // Comments for the agent go under the row of their last line, in its version.
        let mut for_agent: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, note) in self.for_agent.iter().enumerate() {
            if note.path != self.path() {
                continue;
            }
            let row = self
                .diff
                .rows
                .iter()
                .position(|row| match (row, note.new, note.old) {
                    (Row::Same { new, .. } | Row::Added { new }, Some(lines), _) => {
                        *new == lines.end
                    }
                    (Row::Same { old, .. } | Row::Removed { old }, None, Some(lines)) => {
                        *old == lines.end
                    }
                    _ => false,
                });
            if let Some(row) = row.or(self.diff.rows.len().checked_sub(1)) {
                for_agent.entry(row).or_default().push(i);
            }
        }
        // Highlighted rows show too, with or without a note.
        let path = self.path();
        let marked = (self.diff.rows.iter().enumerate()).filter_map(|(row, line)| match line {
            Row::Same { new, .. } | Row::Added { new } => (self.marks.iter())
                .any(|m| m.path == path && (m.lines.start..=m.lines.end).contains(new))
                .then_some(row),
            Row::Removed { .. } => None,
        });
        let marked: Vec<usize> = marked.collect();
        let shown = (after
            .keys()
            .chain(noted.keys())
            .chain(for_agent.keys())
            .copied())
        .chain(draft_after)
        .chain(marked);
        let folds = self.folds(shown.collect::<Vec<_>>().into_iter());
        let mut folds = folds.into_iter().peekable();
        let mut row = 0;
        while row < self.diff.rows.len() {
            if let Some(fold) = folds.next_if(|fold| fold.start == row) {
                self.item_of_row
                    .extend(std::iter::repeat_n(self.items.len(), fold.len()));
                row = fold.end;
                self.items.push(Item::Fold(fold));
                continue;
            }
            // The rows of the next item or, side by side, of the next items: a run of removed
            // rows beside the run of added rows after it.
            let is = |row: usize, removed: bool| match self.diff.rows.get(row) {
                Some(Row::Removed { .. }) => removed,
                Some(Row::Added { .. }) => !removed,
                _ => false,
            };
            let changed = is(row, true) || is(row, false);
            let pairs: Vec<(Option<usize>, Option<usize>)> = if self.split && changed {
                let added = (row..).find(|&r| !is(r, true)).unwrap_or(row);
                let end = (added..).find(|&r| !is(r, false)).unwrap_or(added);
                let count = (added - row).max(end - added);
                let first = row;
                row = end;
                let pairs = (0..count).map(|i| {
                    let (left, right) = (first + i, added + i);
                    (
                        (left < added).then_some(left),
                        (right < end).then_some(right),
                    )
                });
                pairs.collect()
            } else {
                row += 1;
                vec![(Some(row - 1), None)]
            };
            self.item_of_row.resize(row, 0);
            for (left, right) in pairs {
                for row in [left, right].into_iter().flatten() {
                    self.item_of_row[row] = self.items.len();
                }
                self.items.push(match (left, right, self.split && changed) {
                    (Some(row), None, false) => Item::Row(row),
                    _ => Item::Pair(left, right),
                });
                for row in [left, right].into_iter().flatten() {
                    if let Some(notes) = noted.remove(&row) {
                        self.items.push(Item::Notes(notes));
                    }
                    if let Some(threads) = after.remove(&row) {
                        self.items.push(Item::Threads(threads));
                    }
                    if let Some(notes) = for_agent.remove(&row) {
                        self.items.push(Item::ForAgent(notes));
                    }
                    if draft_after == Some(row) {
                        self.items.push(Item::Draft);
                    }
                }
            }
        }
        if !outdated.is_empty() {
            self.items.push(Item::Outdated(outdated));
        }
        self.lines.reset(self.items.len());
    }

    /// The runs of rows to fold: unchanged rows more than [`CONTEXT`] rows from a change and
    /// from each of `shown` (rows with something under them), not unfolded, in runs of at
    /// least [`FOLD`].
    fn folds(&self, shown: impl Iterator<Item = usize>) -> Vec<Range<usize>> {
        let count = self.diff.rows.len();
        let mut keep = vec![false; count];
        let changed = (0..count).filter(|&row| !matches!(self.diff.rows[row], Row::Same { .. }));
        for row in changed.chain(shown) {
            let near = row.saturating_sub(CONTEXT)..(row + CONTEXT + 1).min(count);
            keep[near].fill(true);
        }
        for rows in &self.unfolded {
            keep[rows.start.min(count)..rows.end.min(count)].fill(true);
        }
        let mut folds = Vec::new();
        let mut row = 0;
        while row < count {
            let end = (row..count).find(|&r| keep[r]).unwrap_or(count);
            if end - row >= FOLD {
                folds.push(row..end);
            }
            row = end + 1;
        }
        folds
    }

    /// Shows the folded rows `rows`.
    pub fn unfold(&mut self, rows: Range<usize>, cx: &mut Context<Self>) {
        self.unfolded.push(rows);
        self.lay_out();
        cx.notify();
    }

    /// Adds highlight `mark`.
    pub fn add_mark(&mut self, mark: Mark, cx: &mut Context<Self>) {
        self.marks.push(mark);
        self.lay_out();
        cx.notify();
    }

    /// Removes the highlights `gone` matches, returning how many.
    pub fn remove_marks(&mut self, gone: impl Fn(&Mark) -> bool, cx: &mut Context<Self>) -> usize {
        let before = self.marks.len();
        self.marks.retain(|m| !gone(m));
        self.lay_out();
        cx.notify();
        before - self.marks.len()
    }

    /// Lays the list out again with the row at the top of the view kept there.
    fn lay_out(&mut self) {
        let top = self.lines.logical_scroll_top();
        let row = self.items[..self.items.len().min(top.item_ix + 1)]
            .iter()
            .rev()
            .find_map(|item| match item {
                Item::Row(row) => Some(*row),
                Item::Fold(rows) => Some(rows.start),
                Item::Pair(left, right) => left.or(*right),
                _ => None,
            });
        self.lay_out_from_top();
        if let Some(&item) = row.and_then(|row| self.item_of_row.get(row)) {
            self.lines.scroll_to(ListOffset {
                item_ix: item,
                offset_in_item: top.offset_in_item,
            });
        }
    }

    /// Scrolls to item `item` once the list has measured it, two frames on.
    fn reveal_item_later(&self, item: usize, window: &mut Window) {
        let lines = self.lines.clone();
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, _| {
                lines.scroll_to_reveal_item(item);
                window.refresh();
            });
            window.refresh();
        });
    }

    /// Scrolls row `row` into view. The list places only rows it has measured, so a row it has
    /// not (far below, or above the top) goes to the top with a few rows of context above it.
    fn reveal(&self, row: usize) {
        let Some(&item) = self.item_of_row.get(row) else {
            return;
        };
        if self.lines.bounds_for_item(item).is_some() {
            self.lines.scroll_to_reveal_item(item);
        } else {
            self.lines.scroll_to(ListOffset {
                item_ix: item.saturating_sub(CONTEXT_ABOVE),
                offset_in_item: px(0.),
            });
        }
    }

    /// The shown file's path, after the path it was renamed from when it was: `old -> new`.
    pub fn heading(&self) -> String {
        let path = self.path().display();
        match self.files.get(self.selected).and_then(|f| f.from.as_ref()) {
            Some(from) => format!("{} -> {path}", from.display()),
            None => path.to_string(),
        }
    }

    /// The path of the file shown.
    pub fn path(&self) -> &Path {
        self.files
            .get(self.selected)
            .map_or(Path::new(""), |f| f.path.as_path())
    }

    /// Lists the changed files again, keeping the shown one when it is still changed. Its diff
    /// is computed off the UI thread.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let files = changed(
            &self.repo,
            &self.base,
            self.rev.as_deref(),
            self.scope.as_deref(),
        )?;
        self.reload_with(files, window, cx);
        Ok(())
    }

    /// Checks whether the work tree changed under a work tree diff: the files changed, or the
    /// shown file's size or time. One that did is listed again and the shown file diffed again,
    /// keeping its place. Read off the UI thread.
    pub fn check_work_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Not while a file is being computed to show.
        if self.rev.is_some() || self.checking || self.loading.is_some() {
            return;
        }
        self.checking = true;
        let (repo, base, scope) = (self.repo.clone(), self.base.clone(), self.scope.clone());
        let shown = self.path().to_path_buf();
        let read = cx.background_spawn(async move {
            let files = changed(&repo, &base, None, scope.as_deref());
            (files, stamp(&repo.root().join(&shown)), shown)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (files, stamp, shown) = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.checking = false;
                this.took_work_tree(files, stamp, &shown, window, cx);
            });
        })
        .detach();
    }

    fn took_work_tree(
        &mut self,
        files: Result<Vec<Changed>, String>,
        stamp: Stamp,
        shown: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Another file was chosen while the work tree was read.
        if self.loading.is_some() || self.path() != shown {
            return;
        }
        let files = match files {
            Ok(files) => files,
            Err(error) => {
                // Said once: the diff stays as it was until something changes again.
                if self.unfollowed.as_ref() != Some(&error) {
                    log::info!("{error}");
                    self.notice = Some(error.clone());
                    self.unfollowed = Some(error);
                    cx.notify();
                }
                return;
            }
        };
        if let Some(gone) = self.unfollowed.take() {
            self.notice.take_if(|notice| *notice == gone);
        }
        if files == self.files && stamp == self.shown_stamp {
            return;
        }
        self.status = Some("the work tree changed; reloaded".into());
        self.reload_with(files, window, cx);
    }

    /// Shows `files`, the changed files listed again, keeping the shown one when it is still
    /// changed.
    pub fn reload_with(
        &mut self,
        files: Vec<Changed>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.path().to_path_buf();
        let selected = files.iter().position(|f| f.path == shown).unwrap_or(0);
        let (old, new) = match self.diff.rows.get(self.cursor) {
            Some(Row::Same { old, new }) => (Some(*old), Some(*new)),
            Some(Row::Added { new }) => (None, Some(*new)),
            Some(Row::Removed { old }) => (Some(*old), None),
            None => (None, None),
        };
        // The shown file's place in the new list, until the chosen one shows; none when it is
        // no longer listed, so nothing done meanwhile goes to the file now at its old place.
        let listed = files.iter().position(|f| f.path == shown);
        self.reloading = Some((shown, old, new));
        self.files = files;
        self.selected = listed.unwrap_or(self.files.len());
        self.select_later(selected, false, window, cx);
    }

    /// Whether `file`'s diff is folded without computing it: generated, or with more changed
    /// lines than [`LARGE_LINES`], and not shown on request.
    fn folds_unseen(&self, file: &Changed) -> bool {
        folds_unseen(file, &self.shown_folded)
    }

    /// Shows file `index` at its first change.
    pub fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.files.get(index) else {
            return;
        };
        let computed = match self.folds_unseen(file) {
            true => Ok(None),
            false => compute_prepared(
                &self.repo,
                &file.path,
                file.from.as_deref(),
                &self.base,
                self.rev.as_deref(),
                !self.shown_folded.contains(&file.path),
            ),
        };
        self.show(index, computed, window, cx);
    }

    /// Shows file `index` once its diff is computed, off the UI thread, at its first change or
    /// its last (`at_last`). The shown file stays until then; a later choice replaces this one.
    pub fn select_later(
        &mut self,
        index: usize,
        at_last: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = self.files.get(index) else {
            return;
        };
        if self.folds_unseen(file) {
            self.show(index, Ok(None), window, cx);
            return;
        }
        self.loading = Some(index);
        let limit = !self.shown_folded.contains(&file.path);
        let (repo, path, from) = (self.repo.clone(), file.path.clone(), file.from.clone());
        let (base, rev) = (self.base.clone(), self.rev.clone());
        let wanted = path.clone();
        let computed = cx.background_spawn(async move {
            compute_prepared(&repo, &path, from.as_deref(), &base, rev.as_deref(), limit)
        });
        cx.spawn_in(window, async move |this, cx| {
            let computed = computed.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Not when another file was chosen since, or the list changed under this one.
                let still = this.loading == Some(index)
                    && this.files.get(index).is_some_and(|f| f.path == wanted);
                if !still {
                    return;
                }
                this.show(index, computed, window, cx);
                if at_last && let Some(last) = this.diff.hunks().last().copied() {
                    this.move_to(last, window, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Shows `computed`, the diff of file `index`, at its first change; `None` folds it.
    fn show(
        &mut self,
        index: usize,
        computed: Result<Option<Prepared>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index >= self.files.len() {
            return;
        }
        self.selected = index;
        self.loading = None;
        self.problems.clear();
        self.problems_from = None;
        if let Some(opened) = self.lsp_opened.take_if(|p| *p != self.files[index].path) {
            crate::lsp::close(self.repo.root(), &opened, cx);
        }
        // A work tree file's language server answers its definitions and references (NAVIGA-8).
        if self.rev.is_none() {
            crate::lsp::start(self.repo.root(), &self.files[index].path, cx);
            self.shown_stamp = stamp(&self.repo.root().join(&self.files[index].path));
        }
        self.skipped = matches!(computed, Ok(None));
        let (prepared, error) = match computed {
            Ok(prepared) => (prepared, None),
            Err(error) => (None, Some(error)),
        };
        let prepared = prepared.unwrap_or_else(|| Prepared {
            diff: Diff::default(),
            highlighter: SyntaxHighlighter::new("text"),
            words: Vec::new(),
        });
        let first = prepared.diff.hunks().first().copied().unwrap_or(0);
        // The file listed again keeps its place: the row of the cursor's line, its unfolded
        // rows, and the scroll.
        let again = (self.reloading.take()).filter(|(path, _, _)| {
            *path == self.files[index].path && !prepared.diff.rows.is_empty()
        });
        let place = again.map(|(_, old, new)| {
            let rows = &prepared.diff.rows;
            let at = |row: &Row| match row {
                Row::Same { new: line, .. } | Row::Added { new: line } => Some(*line) == new,
                Row::Removed { old: line } => Some(*line) == old,
            };
            // Else the first row past the line, in its version.
            let past = |row: &Row| match row {
                Row::Same { new: line, .. } | Row::Added { new: line } => {
                    new.is_some_and(|n| *line >= n)
                }
                Row::Removed { old: line } => new.is_none() && old.is_some_and(|o| *line >= o),
            };
            (rows
                .iter()
                .position(at)
                .or_else(|| rows.iter().position(past)))
            .unwrap_or(rows.len() - 1)
        });
        self.highlighter = prepared.highlighter;
        self.words = prepared.words;
        self.diff = prepared.diff;
        if place.is_none() {
            self.unfolded.clear();
        }
        self.error = error;
        if self.drafting.take().is_some() && !self.draft.read(cx).value().trim().is_empty() {
            self.notice = Some(KEPT_DRAFT.into());
        }
        self.caret = None;
        match place {
            Some(row) => {
                self.lay_out();
                self.move_to(row, window, cx);
            }
            None => {
                self.lay_out_from_top();
                self.move_to(first, window, cx);
            }
        }
        self.reveal_selected(cx);
        window.set_window_title(&self.title());
        cx.notify();
    }

    /// Shows the changed file `path` at line `line` of its new version (its first change when
    /// `None`, or when the line is not in the new version). A line asked for in a folded file
    /// shows its diff. A file of a commit already shown is not diffed again.
    pub fn show_file(
        &mut self,
        path: &Path,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let index = self
            .files
            .iter()
            .position(|f| f.path == path)
            .ok_or(format!("{} did not change", path.display()))?;
        if line.is_some() {
            self.shown_folded.insert(path.to_path_buf());
        }
        // The work tree may have changed since; a commit has not.
        let shown = index == self.selected
            && self.loading.is_none()
            && self.rev.is_some()
            && self.error.is_none()
            && !self.skipped;
        if !shown {
            self.select(index, window, cx);
        }
        let row = line.and_then(|line| {
            self.diff.rows.iter().position(|row| match row {
                Row::Same { new, .. } | Row::Added { new } => *new == line,
                Row::Removed { .. } => false,
            })
        });
        let first = || self.diff.hunks().first().copied();
        if let Some(row) = row.or_else(|| shown.then(first).flatten()) {
            self.move_to(row, window, cx);
        }
        Ok(())
    }

    /// The annotations of the shown file (highlights with a note), by line.
    pub fn notes(&self) -> Vec<&Mark> {
        let shown = self.path();
        let mut notes: Vec<&Mark> = self
            .marks
            .iter()
            .filter(|m| m.note.is_some() && m.path == shown)
            .collect();
        notes.sort_by_key(|m| (m.lines.start, m.id));
        notes
    }

    /// The annotations `ids`, drawn below the row of their last line.
    fn notes_card(&self, ids: &[u64], cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let rows: Vec<_> = self
            .notes()
            .into_iter()
            .filter(|m| ids.contains(&m.id))
            .map(|m| {
                let (id, lines) = (m.id as usize, m.lines);
                let at = if lines.start == lines.end {
                    format!("{}", lines.start)
                } else {
                    format!("{}-{}", lines.start, lines.end)
                };
                h_flex()
                    .id(("note", id))
                    .items_start()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .border_l_2()
                    .border_color(crate::code::style_color(m.style, theme))
                    .bg(theme.muted.opacity(0.5))
                    .child(div().flex_none().text_sm().text_color(muted).child(at))
                    .child(div().flex_1().min_w_0().child(crate::chrome::web_links(
                        TextView::markdown(("note-text", id), m.note.clone().unwrap_or_default()),
                        None,
                    )))
            })
            .collect();
        v_flex()
            .w_full()
            .gap_1()
            .py_1()
            .pl(px(96.))
            .pr_4()
            .font_family(theme.font_family.clone())
            .text_size(theme.font_size)
            .children(rows)
            .into_any_element()
    }

    /// The comments for the agent `notes` (indexes into `for_agent`), drawn below the row of
    /// their last line.
    fn agent_notes_card(&self, notes: &[usize], cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let rows = notes
            .iter()
            .filter_map(|&i| Some((i, self.for_agent.get(i)?)))
            .map(|(i, note)| {
                let (side, lines) = match (note.new, note.old) {
                    (Some(lines), _) => ("", lines),
                    (None, Some(lines)) => ("old ", lines),
                    (None, None) => ("", Lines { start: 0, end: 0 }),
                };
                let at = if lines.start == lines.end {
                    format!("{side}line {}", lines.start)
                } else {
                    format!("{side}lines {}-{}", lines.start, lines.end)
                };
                v_flex()
                    .id(("for-agent", i))
                    .gap_1()
                    .px_2()
                    .py_1()
                    .border_l_2()
                    .border_color(theme.info)
                    .bg(theme.muted.opacity(0.5))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("for the agent, on {at}; waiting for it to read")),
                    )
                    .child(crate::chrome::web_links(
                        TextView::markdown(("for-agent-text", i), note.body.clone()),
                        None,
                    ))
            });
        v_flex()
            .w_full()
            .max_w(px(816.))
            .gap_1()
            .py_1()
            .pl(px(96.))
            .pr_4()
            .font_family(theme.font_family.clone())
            .text_size(theme.font_size)
            .children(rows)
            .into_any_element()
    }

    /// Forgets the comments sent to the agent: it read them.
    pub fn agent_read(&mut self, cx: &mut Context<Self>) {
        if self.for_agent.is_empty() {
            return;
        }
        self.for_agent.clear();
        self.lay_out();
        cx.notify();
    }

    /// Whether `lines` are all in the shown file's new version.
    pub fn has_lines(&self, lines: Lines) -> bool {
        let last = self
            .diff
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::Same { new, .. } | Row::Added { new } => Some(*new),
                Row::Removed { .. } => None,
            })
            .max()
            .unwrap_or(0);
        1 <= lines.start && lines.start <= lines.end && lines.end <= last
    }

    /// The text of line `line` of the shown file's new version, when the diff shows it.
    fn new_line(&self, line: usize) -> Option<&str> {
        let row = self.diff.rows.iter().position(|row| match row {
            Row::Same { new, .. } | Row::Added { new } => *new == line,
            Row::Removed { .. } => false,
        })?;
        Some(&self.diff.text[self.diff.spans[row].clone()])
    }

    /// Whether `columns` of `lines` of the shown file's new version are a range of characters.
    pub fn has_columns(&self, lines: Lines, columns: Columns) -> bool {
        let text: Option<Vec<&str>> = (lines.start..=lines.end)
            .map(|line| self.new_line(line))
            .collect();
        text.is_some_and(|text| {
            let within = Lines {
                start: 1,
                end: text.len(),
            };
            columns.byte_range(within, &text.join("\n")).is_some()
        })
    }

    /// The characters of row `row` that highlights with columns mark: byte ranges of the row's
    /// text as shown (each tab as 4 spaces), each with its highlight's style.
    pub fn marked_columns(&self, row: usize) -> Vec<(Range<usize>, Style)> {
        let (Row::Same { new: line, .. } | Row::Added { new: line }) = self.diff.rows[row] else {
            return Vec::new();
        };
        let text = &self.diff.text[self.diff.spans[row].clone()];
        // The byte a 1-based column is at, or the line's end past it.
        let at = |column: usize| {
            text.char_indices()
                .nth(column.saturating_sub(1))
                .map_or(text.len(), |(byte, _)| byte)
        };
        let path = self.path();
        self.marks
            .iter()
            .filter(|m| m.path == path && (m.lines.start..=m.lines.end).contains(&line))
            .filter_map(|m| {
                let columns = m.columns?;
                let start = if line == m.lines.start {
                    at(columns.start)
                } else {
                    0
                };
                let end = if line == m.lines.end {
                    at(columns.end)
                } else {
                    text.len()
                };
                let shown = shown_offset(text, start)..shown_offset(text, end);
                (!shown.is_empty()).then_some((shown, m.style))
            })
            .collect()
    }

    /// Moves the cursor to line `line` of the shown file's new version and scrolls to it.
    pub fn scroll_to_line(
        &mut self,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let row = self
            .diff
            .rows
            .iter()
            .position(
                |row| matches!(row, Row::Same { new, .. } | Row::Added { new } if *new == line),
            )
            .ok_or(format!(
                "line {line} is not in the new version of {}",
                self.path().display()
            ))?;
        self.move_to(row, window, cx);
        Ok(())
    }

    /// Moves the cursor to row `row` (the last when past it) and scrolls to it, clearing the
    /// selection.
    fn move_to(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.anchor = None;
        self.columns = None;
        self.place_cursor(row, window, cx);
    }

    fn place_cursor(&mut self, row: usize, _window: &mut Window, cx: &mut Context<Self>) {
        self.cursor = row.min(self.diff.rows.len().saturating_sub(1));
        // The cursor's row is shown: going to a folded row unfolds its rows.
        let item = self.item_of_row.get(self.cursor);
        if let Some(Item::Fold(rows)) = item.and_then(|&item| self.items.get(item)).cloned() {
            self.unfolded.push(rows);
            self.lay_out();
        }
        self.reveal(self.cursor);
        cx.notify();
    }

    /// Moves the cursor `by` rows.
    pub fn move_by(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.step(by);
        self.move_to(to, window, cx);
    }

    /// Moves the cursor `by` rows, selecting the rows from where it was.
    pub fn extend_by(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.step(by);
        self.extend_to(to, window, cx);
    }

    /// The row `by` rows from the cursor as shown: side by side, the row above or below in
    /// the cursor's column (the other's where that has none), not the next in unified order.
    fn step(&mut self, by: isize) -> usize {
        if !self.split {
            return self.cursor.saturating_add_signed(by);
        }
        let mut row = self.cursor;
        for _ in 0..by.unsigned_abs() {
            let Some(&item) = self.item_of_row.get(row) else {
                break;
            };
            // The new version's column when the row is on the right beside another; else the
            // column the cursor came down or up.
            let right = match self.items.get(item) {
                Some(Item::Pair(Some(left), Some(right))) if left != right => *right == row,
                _ => self.on_right,
            };
            let sides = |item: &Item| match item {
                Item::Row(row) => Some((Some(*row), Some(*row))),
                Item::Pair(left, right) => Some((*left, *right)),
                // Into a fold from above at its first row, from below at its last.
                Item::Fold(rows) if by > 0 => Some((Some(rows.start), Some(rows.start))),
                Item::Fold(rows) => Some((Some(rows.end - 1), Some(rows.end - 1))),
                _ => None,
            };
            let mut others: Box<dyn Iterator<Item = &Item>> = match by > 0 {
                true => Box::new(self.items.iter().skip(item + 1)),
                false => Box::new(self.items[..item].iter().rev()),
            };
            let next = others.find_map(|item| {
                let (left, right_row) = sides(item)?;
                match right {
                    true => right_row.or(left),
                    false => left.or(right_row),
                }
            });
            // The column stays the one stepped in, past a row only the other has.
            self.on_right = right;
            match next {
                Some(next) => row = next,
                None => break,
            }
        }
        row
    }

    /// Moves the cursor to row `row`, selecting the rows from where it was.
    pub fn extend_to(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.anchor = Some(self.anchor.unwrap_or(self.cursor));
        self.columns = None;
        self.place_cursor(row, window, cx);
    }

    /// Selects the text from byte `from.1` of row `from.0`'s line to byte `to.1` of row
    /// `to.0`'s, leaving the cursor on the latter row.
    pub fn select_text(
        &mut self,
        from: (usize, usize),
        to: (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.anchor = Some(from.0);
        self.columns = Some((from.1, to.1));
        self.place_cursor(to.0, window, cx);
    }

    /// The ends of the selected text in order, each a row and a byte of its line. `None` when
    /// whole rows are selected, or nothing is.
    fn text_ends(&self) -> Option<((usize, usize), (usize, usize))> {
        let (from, to) = self.columns?;
        let (anchor, cursor) = ((self.anchor?, from), (self.cursor, to));
        Some((anchor.min(cursor), anchor.max(cursor)))
    }

    /// The bytes of row `row`'s line that are in the selected text.
    fn selected_columns(&self, row: usize) -> Option<Range<usize>> {
        let (start, end) = self.text_ends()?;
        if !(start.0..=end.0).contains(&row) {
            return None;
        }
        let len = self.diff.spans.get(row)?.len();
        let from = if row == start.0 { start.1.min(len) } else { 0 };
        let to = if row == end.0 { end.1.min(len) } else { len };
        Some(from..to.max(from))
    }

    /// The columns the selected text starts and ends at, in the lines of its first and last
    /// rows. `None` when whole rows are selected, or nothing is.
    pub fn columns(&self) -> Option<detente_core::command::Columns> {
        let (start, end) = self.text_ends()?;
        let column = |(row, at): (usize, usize)| {
            let line = &self.diff.text[self.diff.spans.get(row)?.clone()];
            Some(line.get(..at).unwrap_or(line).chars().count() + 1)
        };
        Some(detente_core::command::Columns {
            start: column(start)?,
            end: column(end)?,
        })
    }

    /// The selected text: the text within lines when that is selected, or the selected rows
    /// (the cursor's when none are), a line each.
    pub fn selected_text(&self) -> String {
        let Some((start, end)) = self.text_ends() else {
            return self.rows_text(self.selected_rows());
        };
        let lines: Vec<&str> = (start.0..=end.0)
            .filter_map(|row| {
                let span = self.diff.spans.get(row)?;
                let columns = self.selected_columns(row)?;
                self.diff
                    .text
                    .get(span.start + columns.start..span.start + columns.end)
            })
            .collect();
        lines.join("\n")
    }

    /// The selected rows: from the selection's start to the cursor, or the cursor's row.
    pub fn selected_rows(&self) -> Range<usize> {
        let anchor = self.anchor.unwrap_or(self.cursor);
        anchor.min(self.cursor)..anchor.max(self.cursor) + 1
    }

    /// The text of `rows`, a line each.
    pub fn rows_text(&self, rows: Range<usize>) -> String {
        rows.filter_map(|row| self.diff.spans.get(row))
            .map(|span| format!("{}\n", &self.diff.text[span.clone()]))
            .collect()
    }

    /// The selection: the lines the selected rows (the cursor's when none are) span in the
    /// new and the old version, where they have any, and their text when rows are selected.
    pub fn selection(&self) -> (Option<Lines>, Option<Lines>, String) {
        let rows = self.selected_rows();
        let (new, old) = self.row_lines(rows.clone());
        let text = match self.anchor {
            Some(_) => self.selected_text(),
            None => String::new(),
        };
        (new, old, text)
    }

    /// The lines in view: of the shown file's new version, or its old one when only removed
    /// lines are. `None` before the diff is drawn.
    pub fn visible_lines(&self) -> Option<Lines> {
        let top = self.lines.logical_scroll_top().item_ix;
        let mut rows = Vec::new();
        for (ix, item) in self.items.iter().enumerate().skip(top) {
            if self.lines.item_is_below_viewport(ix) != Some(false) {
                break;
            }
            match item {
                Item::Row(row) => rows.push(*row),
                Item::Pair(left, right) => rows.extend(left.iter().chain(right)),
                _ => {}
            }
        }
        match self.row_lines(rows.into_iter()) {
            (Some(new), _) => Some(new),
            (None, old) => old,
        }
    }

    /// The new and old lines `rows` span.
    fn row_lines(
        &self,
        rows: impl Iterator<Item = usize> + Clone,
    ) -> (Option<Lines>, Option<Lines>) {
        let span = |numbers: Vec<usize>| {
            Some(Lines {
                start: *numbers.iter().min()?,
                end: *numbers.iter().max()?,
            })
        };
        let picked = |new: bool| {
            let numbers = rows
                .clone()
                .filter_map(|row| match (self.diff.rows.get(row)?, new) {
                    (Row::Same { new, .. } | Row::Added { new }, true) => Some(*new),
                    (Row::Same { old, .. } | Row::Removed { old }, false) => Some(*old),
                    _ => None,
                })
                .collect();
            span(numbers)
        };
        (picked(true), picked(false))
    }

    /// Copies the selected rows' text (the cursor's row when none are) to the clipboard.
    pub fn copy(&self, cx: &mut App) {
        let text = self.selected_text();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// Clears the selection and the caret.
    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.caret = None;
        self.anchor = None;
        self.columns = None;
        cx.notify();
    }

    /// Goes to the next hunk, or the next listed file's first.
    pub fn next_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.cursor;
        let hunks = if self.folded().is_some() {
            Vec::new()
        } else {
            self.diff.hunks()
        };
        match hunks.into_iter().find(|&h| h > at) {
            Some(row) => self.move_to(row, window, cx),
            None => self.step_file(1, window, cx),
        }
    }

    /// Goes to the previous hunk, or the previous listed file's last.
    pub fn previous_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.cursor;
        let hunks = if self.folded().is_some() {
            Vec::new()
        } else {
            self.diff.hunks()
        };
        match hunks.into_iter().rfind(|&h| h < at) {
            Some(row) => self.move_to(row, window, cx),
            None => self.step_file_to(-1, true, window, cx),
        }
    }

    /// Shows the listed file `by` files after the shown one (before it when negative), if
    /// there is one. From a file the filters leave out, the next listed one after it is one on.
    pub fn step_file(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.step_file_to(by, false, window, cx);
    }

    /// [`Self::step_file`], counting from the file being loaded when there is one, to the
    /// file's last change when `at_last`.
    fn step_file_to(
        &mut self,
        by: isize,
        at_last: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let listed = self.listed(cx);
        let from = self.loading.unwrap_or(self.selected);
        let to = match listed.iter().position(|i| *i == from) {
            Some(at) => at as isize + by,
            None => {
                let after = listed.iter().filter(|i| **i < from).count() as isize;
                if by > 0 { after + by - 1 } else { after + by }
            }
        };
        if let Some(&index) = usize::try_from(to).ok().and_then(|to| listed.get(to)) {
            self.select_later(index, at_last, window, cx);
        }
    }

    /// Whether the pull request shown has a review pending, which new comments go into.
    fn review_pending(&self) -> bool {
        (self.pull.as_ref()).is_some_and(|p| p.pending_review.is_some())
    }

    /// Whether closing would lose text written for GitHub and not sent: in an open reply or
    /// review summary box, the new comment box (open or not), or the conversation's comment box.
    pub fn has_unsent(&self, cx: &App) -> bool {
        let written = |state: &Entity<TextareaState>| !state.read(cx).value().trim().is_empty();
        (self.replying.is_some() && written(&self.reply))
            || written(&self.draft)
            || (self.finishing && written(&self.summary))
            || written(&self.comment)
    }

    /// Why the shown file's diff is folded, if it is: it is generated, vendored, or a lock
    /// file, or large (over [`LARGE_LINES`] changed lines or [`LARGE_BYTES`] on a side), and
    /// was not shown on request (REVIEW-3).
    pub fn folded(&self) -> Option<&'static str> {
        let file = self.files.get(self.selected)?;
        if file.binary {
            return Some("Binary file, diff not shown");
        }
        if let Some(unseen) = self.diff.unseen {
            return Some(unseen);
        }
        if self.shown_folded.contains(&file.path) {
            return None;
        }
        if file.generated {
            Some("Generated file, diff not shown")
        } else if self.skipped {
            Some("Large file, diff not shown")
        } else {
            None
        }
    }

    /// Shows the diff of the shown folded file, computed off the UI thread.
    pub fn show_folded(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.path().to_path_buf();
        self.shown_folded.insert(path);
        if self.skipped {
            self.select_later(self.selected, false, window, cx);
        }
        cx.notify();
    }

    /// The indexes in `files` of the files the list shows: those the filter's text matches
    /// (see [`filter_matches`]), without the viewed ones when `unviewed_only`.
    pub fn listed(&self, cx: &App) -> Vec<usize> {
        let filter = self.filter.read(cx).value().to_string();
        self.files
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                let unviewed = !self.unviewed_only || self.viewed(&f.path) != Some(Viewed::Viewed);
                unviewed && filter_matches(&filter, &f.path)
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// Sets the file list's filter text.
    pub fn set_filter(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.update(cx, |state, cx| {
            state.set_value(text.to_string(), window, cx)
        });
        cx.notify();
    }

    /// The byte ranges of the diff's text drawn filled: its removed and added runs of rows.
    pub fn filled(&self) -> Vec<Range<usize>> {
        self.diff
            .changes()
            .into_iter()
            .map(|(_, _, bytes)| bytes)
            .collect()
    }

    /// The repository shown.
    pub fn repo(&self) -> &Repo {
        &self.repo
    }

    /// Asks for `name`'s definitions in the revision row `row` is from: `base` for a removed
    /// row, else `rev` (REVIEW-8). `at` is the byte of the row's line the name starts at.
    pub fn open_definition(
        &mut self,
        row: usize,
        name: String,
        at: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.ask_definitions(row, name, at, false, cx);
    }

    fn ask_definitions(
        &mut self,
        row: usize,
        name: String,
        at: Option<usize>,
        references: bool,
        cx: &mut Context<Self>,
    ) {
        let rev = match self.diff.rows.get(row) {
            Some(Row::Removed { .. }) => Some(self.base.clone()),
            _ => self.rev.clone(),
        };
        let at = at.and_then(|at| self.work_tree_place(row, at));
        cx.emit(OpenDefinition {
            rev,
            name,
            references,
            at,
        });
    }

    /// Gives the work tree's language server the shown file when no view opened it there, and
    /// places what it last published for the file on the rows of its lines when that is new
    /// (NAVIGA-10).
    pub fn check_diagnostics(&mut self, cx: &mut Context<Self>) {
        if self.rev.is_some() {
            return;
        }
        let Some(path) = self.files.get(self.selected).map(|f| f.path.clone()) else {
            return;
        };
        let Some(client) = crate::lsp::running(self.repo.root(), &path, cx) else {
            // A server that ran for the file stopped: it starts again. One that stops before
            // it publishes is not started again.
            if self.problems_from.take().is_some() {
                crate::lsp::start(self.repo.root(), &path, cx);
            }
            return;
        };
        let file = self.repo.root().join(&path);
        if !client.is_open(&path)
            && let Ok(text) = std::fs::read_to_string(&file)
        {
            if self.lsp_opened.as_ref() != Some(&path) {
                crate::lsp::showing(self.repo.root(), &path, cx);
            }
            self.lsp_opened = Some(path.clone());
            let (client, path) = (client.clone(), path.clone());
            cx.background_spawn(async move {
                if let Err(error) = client.sync(&path, &text) {
                    log::debug!("language server: {error}");
                }
            })
            .detach();
        }
        let from = Some((path.clone(), client.published()));
        if self.problems_from == from {
            return;
        }
        self.problems_from = from;
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        // Only diagnostics of the file as on disk, which the rows show: a code view may have
        // given the server its unsaved text.
        if !client.holds(&path, &text) {
            self.problems.clear();
            return;
        }
        let lines: Vec<&str> = text.lines().collect();
        let rows: HashMap<usize, usize> = self
            .diff
            .rows
            .iter()
            .enumerate()
            .filter_map(|(row, r)| match r {
                Row::Same { new, .. } | Row::Added { new } => Some((new.checked_sub(1)?, row)),
                Row::Removed { .. } => None,
            })
            .collect();
        self.problems = client
            .diagnostics(&path, &text)
            .into_iter()
            .filter_map(|d| {
                let line = d.range.start.line as usize;
                let row = *rows.get(&line)?;
                let text = lines.get(line)?;
                let byte = |c: u32| {
                    text.char_indices()
                        .nth(c as usize)
                        .map_or(text.len(), |(i, _)| i)
                };
                let start = byte(d.range.start.character);
                let end = match d.range.end.line as usize == line {
                    true => byte(d.range.end.character),
                    false => text.len(),
                };
                Some(RowProblem {
                    row,
                    columns: start..end.max(start),
                    severity: d.severity,
                    message: d.message,
                    source: d.source,
                })
            })
            .collect();
        cx.notify();
    }

    /// The diagnostic on the cursor's row: the one under the caret, else the most severe.
    pub fn problem(&self) -> Option<&RowProblem> {
        let on_row = || self.problems.iter().filter(|p| p.row == self.cursor);
        let caret = self.caret().map(|(_, at)| at);
        caret
            .and_then(|at| on_row().find(|p| p.columns.contains(&at) || p.columns.end == at))
            .or_else(|| on_row().min_by_key(|p| crate::lsp::severity_rank(p.severity)))
    }

    /// Where byte `at` of row `row`'s line is in the work tree's file, when the row is the
    /// work tree's: its path, 0-based line, and the byte.
    fn work_tree_place(&self, row: usize, at: usize) -> Option<(PathBuf, usize, usize)> {
        if self.rev.is_some() {
            return None;
        }
        let new = match self.diff.rows.get(row)? {
            Row::Same { new, .. } | Row::Added { new } => *new,
            Row::Removed { .. } => return None,
        };
        let file = self.files.get(self.selected)?;
        Some((file.path.clone(), new.checked_sub(1)?, at))
    }

    /// Places the caret at byte `at` of row `row`'s line, moving the cursor there.
    pub fn set_caret(
        &mut self,
        row: usize,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_to(row, window, cx);
        self.caret = Some(at);
    }

    /// The cursor row's line and the byte of it the caret is at, when it is placed.
    pub fn caret(&self) -> Option<(&str, usize)> {
        let line = &self.diff.text[self.diff.spans.get(self.cursor)?.clone()];
        let mut at = self.caret?.min(line.len());
        while !line.is_char_boundary(at) {
            at -= 1;
        }
        Some((line, at))
    }

    /// Moves the caret a character right in the cursor's line, or left when `back`, placing it
    /// at the line's start first.
    pub fn move_caret(&mut self, back: bool, cx: &mut Context<Self>) {
        let at = match self.caret() {
            None => 0,
            Some((line, at)) if back => line[..at].char_indices().next_back().map_or(0, |(i, _)| i),
            Some((line, at)) => at + line[at..].chars().next().map_or(0, char::len_utf8),
        };
        self.caret = Some(at);
        cx.notify();
    }

    /// The byte of the cursor's line the identifier at the caret starts at.
    fn caret_start(&self) -> Option<usize> {
        let (line, at) = self.caret()?;
        detente_core::navigate::word_at(line, at).map(|(range, _)| range.start)
    }

    /// The identifier at the caret.
    fn caret_word(&self) -> Option<String> {
        let (line, at) = self.caret()?;
        detente_core::navigate::word_at(line, at).map(|(_, word)| word.to_owned())
    }

    /// Asks for the definitions of the identifier at the caret (REVIEW-8), or, with the caret
    /// on none, for the cursor's line in a code view.
    pub fn go_to_definition(&mut self, cx: &mut Context<Self>) {
        match self.caret_word() {
            Some(name) => {
                let at = self.caret_start();
                self.open_definition(self.cursor, name, at, cx)
            }
            None => self.open_in_code(cx),
        }
    }

    /// Asks for the references to the identifier at the caret, in the revision the cursor's
    /// row is from (REVIEW-8).
    pub fn find_references(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.caret_word() else {
            self.status = Some("no identifier at the caret".into());
            cx.notify();
            return;
        };
        let at = self.caret_start();
        self.ask_definitions(self.cursor, name, at, true, cx);
    }

    /// Asks the window to show the cursor's line in a code view: of the old version, at the
    /// path it had there, for a removed row, else of the new one.
    pub fn open_in_code(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.files.get(self.selected) else {
            return;
        };
        let (rev, path, line) = match self.diff.rows.get(self.cursor) {
            Some(Row::Removed { old }) => {
                let path = file.from.as_ref().unwrap_or(&file.path);
                (Some(self.base.clone()), path.clone(), *old)
            }
            Some(Row::Same { new, .. } | Row::Added { new }) => {
                (self.rev.clone(), file.path.clone(), *new)
            }
            None => return,
        };
        cx.emit(OpenFile { rev, path, line });
    }

    /// `base..rev`, with the work tree named, or the commit's hash and subject when it shows
    /// one.
    pub fn revs(&self) -> String {
        if let Some(label) = &self.label {
            return label.clone();
        }
        if let Some(commit) = &self.commit {
            return format!("{} {}", commit.hash, crate::truncate(commit.subject(), 50));
        }
        format!(
            "{}..{}",
            crate::short_rev(&self.base),
            self.rev
                .as_deref()
                .map_or("work tree".into(), crate::short_rev)
        )
    }

    /// The window title for the view.
    pub fn title(&self) -> String {
        match &self.pull {
            Some(pull) => format!("detente: #{} {}", pull.number, pull.title),
            None => format!("detente: {} {}", self.path().display(), self.revs()),
        }
    }

    /// Whether the user marked file `path` viewed on GitHub, for a pull request.
    pub fn viewed(&self, path: &Path) -> Option<Viewed> {
        let pull = self.pull.as_ref()?;
        let path = path.to_str()?;
        // Asked for every listed file on every frame: by the index, checked, else searched.
        let indexed = (self.pull_files.get(path))
            .and_then(|at| pull.files.get(*at))
            .filter(|f| f.path == path);
        indexed
            .or_else(|| pull.files.iter().find(|f| f.path == path))
            .map(|f| f.viewed)
    }

    /// The pull request's review progress (REVIEW-3): files viewed of the files listed, and
    /// their changed lines of all changed lines.
    pub fn progress(&self) -> Option<Progress> {
        self.pull.as_ref()?;
        let mut progress = Progress::default();
        for file in &self.files {
            let lines = file.additions + file.deletions;
            progress.files += 1;
            progress.lines += lines;
            if self.viewed(&file.path) == Some(Viewed::Viewed) {
                progress.viewed_files += 1;
                progress.viewed_lines += lines;
            }
        }
        Some(progress)
    }

    /// Marks file `path` of the pull request viewed, or not, here and then on GitHub. When
    /// GitHub refuses, the file goes back to how it was and the error is shown.
    pub fn set_viewed(
        &mut self,
        path: &Path,
        viewed: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let shown = path.display().to_string();
        let pull = self.pull.as_mut().ok_or("not a pull request")?;
        let file = pull
            .files
            .iter_mut()
            .find(|f| f.path == shown)
            .ok_or(format!("{shown} is not a file of the pull request"))?;
        let was = file.viewed;
        let now = if viewed {
            Viewed::Viewed
        } else {
            Viewed::Unviewed
        };
        if was == now {
            return Ok(());
        }
        file.viewed = now;
        self.sync_error = None;
        cx.notify();
        let (connect, writing) = writer(&self.writes, cx);
        let id = pull.id.clone();
        let path = shown.clone();
        let sent = cx.background_spawn(async move { connect.0()?.set_viewed(&id, &path, viewed) });
        let number = pull.number;
        cx.spawn(async move |this, cx| {
            let sent = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let Err(error) = sent else {
                let did = Did::Viewed { number, viewed };
                let path = Some(PathBuf::from(&shown));
                let _ = this.update(cx, |_, cx| {
                    cx.emit(UserDid { path, did });
                    // A refresh held for the write runs now.
                    cx.notify();
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let file = this
                    .pull
                    .as_mut()
                    .and_then(|p| p.files.iter_mut().find(|f| f.path == shown));
                if let Some(file) = file.filter(|f| f.viewed == now) {
                    file.viewed = was;
                }
                this.sync_error = Some(format!("{shown}: {error}"));
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Marks the shown file viewed, or unviewed when it is.
    pub fn toggle_viewed(&mut self, cx: &mut Context<Self>) {
        let path = self.path().to_path_buf();
        let viewed = self.viewed(&path) == Some(Viewed::Viewed);
        if let Err(error) = self.set_viewed(&path, !viewed, cx) {
            self.sync_error = Some(error);
            cx.notify();
        }
    }

    /// The node id of thread `index` of the pull request.
    fn thread_id(&self, index: usize) -> Result<String, String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        let thread = pull
            .threads
            .get(index)
            .ok_or(format!("no review thread {index}"))?;
        Ok(thread.id.clone())
    }

    /// Whether thread `index` of the pull request shows one line: resolved, not expanded, and
    /// not being replied to.
    pub fn collapsed(&self, index: usize) -> bool {
        self.pull
            .as_ref()
            .and_then(|p| p.threads.get(index))
            .is_some_and(|t| t.resolved && !self.expanded.contains(&t.id))
            && self.replying != Some(index)
    }

    /// Shows resolved thread `index` in full, or collapses it again.
    pub fn toggle_thread(&mut self, index: usize, cx: &mut Context<Self>) -> Result<(), String> {
        let id = self.thread_id(index)?;
        if !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
        self.lay_out();
        cx.notify();
        Ok(())
    }

    /// Whether a write to GitHub from this view is still running.
    pub fn writing(&self) -> bool {
        Rc::strong_count(&self.writes) > 1
    }

    /// The index of the pull request's thread with node id `id`.
    pub fn thread_index(&self, id: &str) -> Result<usize, String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        pull.threads
            .iter()
            .position(|thread| thread.id == id)
            .ok_or(format!(
                "pull request #{} has no review thread {id}",
                pull.number
            ))
    }

    /// Resolves thread `index` of the pull request, or unresolves it, here and then on GitHub,
    /// as the user. When GitHub refuses, the thread goes back to how it was and the error is
    /// shown.
    pub fn set_resolved(
        &mut self,
        index: usize,
        resolved: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let done = self.resolve(index, resolved, cx)?;
        cx.spawn(async move |this, cx| {
            if let Some(done) = done.await {
                let _ = this.update(cx, |_, cx| cx.emit(done));
            }
        })
        .detach();
        Ok(())
    }

    /// Resolves thread `index` of the pull request, or unresolves it, as
    /// [`Self::set_resolved`] does. The task ends with what was done once GitHub has it, and
    /// with `None` when the thread already was so or GitHub refused.
    pub fn resolve(
        &mut self,
        index: usize,
        resolved: bool,
        cx: &mut Context<Self>,
    ) -> Result<Task<Option<UserDid>>, String> {
        let id = self.thread_id(index)?;
        let pull = self.pull.as_mut().ok_or("not a pull request")?;
        let number = pull.number;
        let thread = &mut pull.threads[index];
        if thread.resolved == resolved {
            return Ok(Task::ready(None));
        }
        thread.resolved = resolved;
        let done = UserDid {
            path: Some(PathBuf::from(&thread.path)),
            did: Did::Resolved {
                number,
                lines: thread_lines(thread),
                resolved,
            },
        };
        // A thread resolved here collapses.
        self.expanded.remove(&id);
        self.lay_out();
        self.sync_error = None;
        cx.notify();
        let (connect, writing) = writer(&self.writes, cx);
        let thread = id.clone();
        let sent = cx.background_spawn(async move { connect.0()?.set_resolved(&thread, resolved) });
        Ok(cx.spawn(async move |this, cx| {
            let sent = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let Err(error) = sent else {
                // A refresh held for the write runs now.
                let _ = this.update(cx, |_, cx| cx.notify());
                return Some(done);
            };
            let _ = this.update(cx, |this, cx| {
                let thread = this
                    .pull
                    .as_mut()
                    .and_then(|p| p.threads.iter_mut().find(|t| t.id == id));
                if let Some(thread) = thread.filter(|t| t.resolved == resolved) {
                    thread.resolved = !resolved;
                }
                this.lay_out();
                let verb = if resolved { "resolve" } else { "unresolve" };
                this.sync_error = Some(format!("could not {verb} the thread: {error}"));
                cx.notify();
            });
            None
        }))
    }

    /// The suggested change in comment `comment` of thread `index`, when it can be committed:
    /// the thread is on the new lines only (not starting on removed ones), current, and not
    /// resolved.
    pub fn suggestion(&self, index: usize, comment: usize) -> Option<String> {
        let pull = self.pull.as_ref().filter(|p| p.state == PullState::Open)?;
        let thread = pull.threads.get(index)?;
        let new_only = thread.side == Side::Right && thread.start_side.is_none();
        if !new_only || thread.outdated || thread.resolved {
            return None;
        }
        thread.line?;
        github::suggestion(&thread.comments.get(comment)?.body)
    }

    /// Commits the suggested change in comment `comment` of thread `index` to the pull
    /// request's head branch on GitHub (REVIEW-4). The file is read at the head shown here and
    /// the commit expects that head, so it fails if the branch has moved since. Once GitHub has
    /// it, the notice names the commit; when GitHub refuses, the error is shown.
    pub fn commit_suggestion(
        &mut self,
        index: usize,
        comment: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        // A commit to a merged or closed one's branch would not reach its base.
        match pull.state {
            PullState::Open => {}
            PullState::Merged => return Err("the pull request is merged".into()),
            PullState::Closed => return Err("the pull request is closed".into()),
        }
        let thread = pull
            .threads
            .get(index)
            .ok_or_else(|| format!("no review thread {index}"))?;
        let id = thread
            .comments
            .get(comment)
            .ok_or_else(|| format!("no comment {comment} in the thread"))?
            .id
            .clone();
        let suggested = self
            .suggestion(index, comment)
            .ok_or("the comment has no suggestion that can be committed")?;
        if !self.committed.is_empty() {
            return Err(
                "a suggestion was committed: open the pull request again to commit another".into(),
            );
        }
        let repository = pull
            .head_repository
            .clone()
            .ok_or("the pull request's head repository is gone")?;
        let end = thread.line.unwrap_or_default();
        let start = thread.start_on_side().unwrap_or(end);
        let path = thread.path.clone();
        let text = self
            .repo
            .read(Some(&pull.head_oid), Path::new(&path))
            .map_err(|e| e.to_string())?;
        let changed = github::apply_suggestion(&text, start, end, &suggested)?;
        if changed == text {
            return Err("the file already has the suggestion".into());
        }
        let (branch, head) = (pull.head_ref.clone(), pull.head_oid.clone());
        self.committed.insert(id.clone(), None);
        self.sync_error = None;
        self.notice = None;
        cx.notify();
        let (connect, writing) = writer(&self.writes, cx);
        let sent = cx.background_spawn(async move {
            connect.0()?.commit_file(
                &repository,
                &branch,
                &head,
                &path,
                changed.as_bytes(),
                "Apply suggestion from code review",
            )
        });
        cx.spawn(async move |this, cx| {
            let result = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(oid) => {
                        let short = oid.get(..7).unwrap_or(&oid).to_owned();
                        this.notice = Some(format!(
                            "committed the suggestion as {short}; open the pull request again to see it"
                        ));
                        this.committed.insert(id, Some(oid));
                    }
                    Err(error) => {
                        this.committed.remove(&id);
                        this.sync_error = Some(format!("could not commit the suggestion: {error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Opens the reply box on thread `index` of the pull request, under its lines, or closes it
    /// with `None`.
    pub fn open_reply(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.open_reply_in(index, false, window, cx)
    }

    /// Opens the reply box on thread `index` of the pull request in the conversation panel's
    /// list of threads, opening the thread there, or closes it with `None` (REVIEW-5).
    pub fn open_panel_reply(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(index) = index {
            let id = self.thread_id(index)?;
            self.panel_threads.insert(id);
        }
        self.open_reply_in(index, true, window, cx)
    }

    fn open_reply_in(
        &mut self,
        index: Option<usize>,
        panel: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(index) = index {
            self.thread_id(index)?;
        }
        if self.replying != index {
            self.reply
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.replying = index;
        self.reply_in_panel = panel && index.is_some();
        self.lay_out();
        match index {
            Some(_) if panel => self.reply.update(cx, |state, cx| state.focus(window, cx)),
            Some(index) => {
                let item = self.items.iter().position(|item| match item {
                    Item::Threads(threads) | Item::Outdated(threads) => threads.contains(&index),
                    Item::Row(_)
                    | Item::Fold(_)
                    | Item::Draft
                    | Item::Notes(_)
                    | Item::ForAgent(_)
                    | Item::Pair(..) => false,
                });
                if let Some(item) = item {
                    self.reveal_item_later(item, window);
                }
                self.reply.update(cx, |state, cx| state.focus(window, cx));
            }
            None => window.focus(&self.focus, cx),
        }
        cx.notify();
        Ok(())
    }

    /// The text written in the reply box.
    pub fn reply_text(&self, cx: &App) -> String {
        self.reply.read(cx).value().to_string()
    }

    /// Sets the text of the reply box.
    pub fn set_reply_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.reply
            .update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
    }

    /// Sends the reply box's text as a reply to its thread: at once, or in the pending review
    /// when `in_review` (starting one when there is none). Once GitHub has it, the comment
    /// shows in the thread and, unless more was typed meanwhile, the box closes and the diff
    /// has the focus again; when GitHub refuses, the box keeps the text and the error is shown.
    pub fn send_reply(
        &mut self,
        in_review: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let index = self.replying.ok_or("no reply is open")?;
        let sent_body = self.reply_text(cx).trim().to_owned();
        let done = self.reply(index, &sent_body, in_review, cx)?;
        cx.spawn_in(window, async move |this, cx| {
            let Some(done) = done.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                cx.emit(done);
                // Closed only while it holds what was posted: text typed while it was sent
                // stays, in the box still open.
                if this.replying == Some(index) && this.reply_text(cx).trim() == sent_body {
                    this.replying = None;
                    this.reply_in_panel = false;
                    this.reply
                        .update(cx, |state, cx| state.set_value("", window, cx));
                    this.refocus(window, cx);
                    this.lay_out();
                    cx.notify();
                }
            });
        })
        .detach();
        Ok(())
    }

    /// Sends `body` as a reply to thread `index`: at once, or in the pending review when
    /// `in_review` (starting one when there is none). Once GitHub has it, the comment shows in
    /// the thread and the task ends with what was done; when GitHub refuses, the error is
    /// shown and the task ends with `None`.
    pub fn reply(
        &mut self,
        index: usize,
        body: &str,
        in_review: bool,
        cx: &mut Context<Self>,
    ) -> Result<Task<Option<UserDid>>, String> {
        let id = self.thread_id(index)?;
        let body = body.trim().to_owned();
        if body.is_empty() {
            return Err("the reply is empty".into());
        }
        let (pull, review) = self.review_target()?;
        self.sending = true;
        self.sync_error = None;
        self.notice = None;
        cx.notify();
        let (connect, writing) = writer(&self.writes, cx);
        let thread = id.clone();
        let sent = cx.background_spawn(async move {
            if in_review {
                review::send_in_review(connect, &pull, review, |client, review| {
                    client.reply(&thread, &body, Some(review))
                })
            } else {
                (
                    None,
                    connect.0().and_then(|mut c| c.reply(&thread, &body, None)),
                )
            }
        });
        Ok(cx.spawn(async move |this, cx| {
            let (review, result) = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            this.update(cx, |this, cx| {
                this.sending = false;
                this.set_pending_review(review);
                let done = match result {
                    Ok(comment) => {
                        let number = this.pull.as_ref().map_or(0, |p| p.number);
                        let thread = this
                            .pull
                            .as_mut()
                            .and_then(|p| p.threads.iter_mut().find(|t| t.id == id));
                        let (path, lines) = match thread {
                            Some(thread) => {
                                thread.comments.push(comment);
                                (Some(PathBuf::from(&thread.path)), thread_lines(thread))
                            }
                            None => (None, None),
                        };
                        this.lay_out();
                        Some(UserDid {
                            path,
                            did: Did::Replied { number, lines },
                        })
                    }
                    Err(error) => {
                        this.sync_error = Some(format!("could not reply: {error}"));
                        None
                    }
                };
                cx.notify();
                done
            })
            .ok()
            .flatten()
        }))
    }

    /// The pull request's title, state, branches, and description.
    fn pull_header(&self, pull: &PullRequest, cx: &mut Context<Self>) -> AnyElement {
        let (review, finish) = (self.review_button(cx), self.finish_panel(cx));
        let conversation = self.conversation_button(pull, cx);
        let threads_button = self.threads_button(pull, cx);
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let (state, color, state_icon) = match (pull.state, pull.draft) {
            (PullState::Open, true) => ("draft", muted, IconName::GitPullRequestDraft),
            (PullState::Open, false) => ("open", theme.success, IconName::GitPullRequest),
            (PullState::Merged, _) => ("merged", theme.info, IconName::GitMerge),
            (PullState::Closed, _) => ("closed", theme.red, IconName::GitPullRequestClosed),
        };
        let author = pull.author.as_deref().unwrap_or("ghost");
        let (success, red, fg) = (theme.success, theme.red, theme.foreground);
        // `author  head -> base  N files +a -d`
        let summary = h_flex()
            .min_w_0()
            .gap_2()
            .overflow_hidden()
            .child(div().flex_none().text_color(fg).child(author.to_owned()))
            .child(crate::chrome::chip(pull.head_ref.clone(), muted))
            .child(Icon::from(IconName::ArrowRight).xsmall().text_color(muted))
            .child(crate::chrome::chip(pull.base_ref.clone(), muted))
            .child(
                div()
                    .flex_none()
                    .child(format!("{} files", pull.files.len())),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(success)
                    .child(format!("+{}", pull.additions)),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(red)
                    .child(format!("-{}", pull.deletions)),
            );
        // While limited: what is shown and All changes; else Since my review, when there is a
        // review of an older head.
        let range = if self.full_range.is_some() {
            Some(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .child(
                        div()
                            .text_color(theme.warning)
                            .child(format!("showing {}", self.revs())),
                    )
                    .child(
                        Button::new("all-changes")
                            .ghost()
                            .xsmall()
                            .label("All changes")
                            .on_click(cx.listener(|this, _, window, cx| {
                                let result = this.limit(None, window, cx);
                                this.report(result, cx);
                            })),
                    ),
            )
        } else {
            pull.reviewed_oid
                .as_ref()
                .filter(|oid| **oid != pull.head_oid)
                .map(|_| {
                    h_flex().child(
                        Button::new("since-review")
                            .ghost()
                            .xsmall()
                            .label("Since my review")
                            .tooltip("Changes from the commit you last reviewed to the head")
                            .on_click(cx.listener(|this, _, window, cx| {
                                let result = this.since_review(window, cx);
                                this.report(result, cx);
                            })),
                    )
                })
        };
        let url = pull.url.clone();
        let github = Button::new("open-on-github")
            .ghost()
            .small()
            .icon(IconName::ExternalLink)
            .tooltip(format!("Open {url}"))
            .on_click(move |_, _, cx| cx.open_url(&url));
        let refresh = Button::new("refresh-pull")
            .ghost()
            .small()
            .icon(IconName::RefreshCw)
            .loading(self.refreshing)
            .disabled(self.refreshing)
            .tooltip("Read the pull request again (F5)")
            .on_click(cx.listener(|this, _, window, cx| {
                let result = this.refresh_pull(window, cx);
                this.report(result, cx);
            }));
        let has_body = !pull.body.trim().is_empty();
        let toggle = has_body.then(|| {
            Button::new("description")
                .ghost()
                .small()
                .icon(IconName::FileText)
                .selected(self.description)
                .tooltip(if self.description {
                    "Hide the description"
                } else {
                    "Description"
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.description = !this.description;
                    cx.notify();
                }))
        });
        let (tint, line) = (theme.sidebar, theme.border);
        let body = (has_body && self.description).then(|| {
            div()
                .id("pull-body")
                .max_h(px(280.))
                .overflow_y_scroll()
                .px_3()
                .py_2()
                .bg(tint)
                .border_t_1()
                .border_color(line)
                .child(crate::chrome::web_links(
                    TextView::markdown(
                        ("pull-description", pull.number as usize),
                        pull.body.clone(),
                    ),
                    Some(pull.url.clone()),
                ))
        });
        v_flex()
            .border_b_1()
            .border_color(border)
            // The title has its own line, so the buttons do not cut it short.
            .child(
                h_flex()
                    .gap_2()
                    .px_3()
                    .pt_2()
                    .pb_1()
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_1()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded_full()
                            .bg(color.opacity(0.15))
                            .text_color(color)
                            .text_xs()
                            .child(Icon::from(state_icon).xsmall())
                            .child(state),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(muted)
                                    .child(format!("#{}", pull.number)),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_semibold()
                                    .child(pull.title.clone()),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_x_2()
                    .px_3()
                    .pb_2()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(200.))
                            .gap_2()
                            .text_xs()
                            .text_color(muted)
                            .child(summary),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_0p5()
                            .children(toggle)
                            .child(threads_button)
                            .child(conversation)
                            .child(refresh)
                            .child(github)
                            .child(review),
                    ),
            )
            // Its own line, so it is not cut short.
            .children(range.map(|range| range.px_3().pb_2().text_sm()))
            .children(self.sync_error.clone().map(|error| {
                div()
                    .px_3()
                    .pb_2()
                    .text_sm()
                    .text_color(theme.red)
                    .child(error)
            }))
            .children(self.notice.clone().map(|notice| {
                div()
                    .px_3()
                    .pb_2()
                    .text_sm()
                    .text_color(muted)
                    .child(notice)
            }))
            .children(finish)
            .children(body)
            .into_any_element()
    }

    /// The runs of removed or added rows, in order: each run's rows and change.
    pub fn marks(&self) -> Vec<(Range<usize>, Change)> {
        let mut marks: Vec<(Range<usize>, Change)> = Vec::new();
        for (i, row) in self.diff.rows.iter().enumerate() {
            let change = match row {
                Row::Same { .. } => continue,
                Row::Removed { .. } => Change::Removed,
                Row::Added { .. } => Change::Added,
            };
            match marks.last_mut() {
                Some((rows, c)) if rows.end == i && *c == change => rows.end = i + 1,
                _ => marks.push((i..i + 1, change)),
            }
        }
        marks
    }

    /// A strip beside the rows marking where the changes and the cursor are, in proportion
    /// to the file; clicking a change goes to it.
    fn ruler(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let total = self.diff.rows.len().max(1) as f32;
        let (red, green, info) = (theme.red, theme.success, theme.info);
        let mark = |rows: &Range<usize>| {
            div()
                .absolute()
                .left_0()
                .w_full()
                .top(relative(rows.start as f32 / total))
                .h(relative(rows.len() as f32 / total))
                .min_h(px(2.))
        };
        let changes: Vec<AnyElement> = self
            .marks()
            .into_iter()
            .map(|(rows, change)| {
                let start = rows.start;
                mark(&rows)
                    .id(("mark", start))
                    .cursor_pointer()
                    .bg(match change {
                        Change::Removed => red,
                        Change::Added => green,
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.move_to(start, window, cx);
                        window.focus(&this.focus, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let cursor = self.cursor;
        div()
            .relative()
            .w(px(8.))
            .h_full()
            .flex_none()
            .border_l_1()
            .border_color(theme.border)
            .children(changes)
            .child(mark(&(cursor..cursor + 1)).h(px(2.)).bg(info))
            .into_any_element()
    }

    /// The old and new line numbers of the cursor's row, where it has them.
    pub fn cursor_row(&self) -> Option<Row> {
        self.diff.rows.get(self.cursor).copied()
    }

    /// Item `i` of the diff's list.
    fn item(&mut self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        match self.items.get(i).cloned() {
            Some(Item::Row(row)) if self.split => self.pair(Some(row), Some(row), cx),
            Some(Item::Row(row)) => self.row(row, cx),
            Some(Item::Pair(left, right)) => self.pair(left, right, cx),
            Some(Item::Fold(rows)) => {
                let theme = cx.theme();
                let label = match rows.len() {
                    1 => "1 unchanged line".to_string(),
                    count => format!("{count} unchanged lines"),
                };
                h_flex()
                    .id(("fold", rows.start))
                    .w_full()
                    // The label lines up with the code; the icon sits before it.
                    .pl(px(83.))
                    .py_0p5()
                    .cursor_pointer()
                    .bg(theme.muted.opacity(0.5))
                    .text_color(theme.muted_foreground)
                    .hover(|d| d.bg(theme.list_active))
                    .gap_1()
                    .child(Icon::from(IconName::ChevronsUpDown).xsmall())
                    .child(label)
                    .tooltip(|window, cx| {
                        gpui::component::tooltip::Tooltip::new("Show these lines").build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.unfold(rows.clone(), cx)))
                    .into_any_element()
            }
            Some(Item::Threads(threads) | Item::Outdated(threads)) => {
                let cards: Vec<AnyElement> = threads
                    .into_iter()
                    .map(|t| self.thread_card(t, cx))
                    .collect();
                v_flex()
                    .w_full()
                    .gap_2()
                    .py_2()
                    .pl(px(96.))
                    .pr_4()
                    .font_family(cx.theme().font_family.clone())
                    .text_size(cx.theme().font_size)
                    .children(cards)
                    .into_any_element()
            }
            Some(Item::Draft) => self.draft_card(cx),
            Some(Item::Notes(ids)) => self.notes_card(&ids, cx),
            Some(Item::ForAgent(notes)) => self.agent_notes_card(&notes, cx),
            None => div().into_any_element(),
        }
    }

    /// Row `row` of the diff: its old and new line numbers, and its line filled when removed
    /// or added.
    fn row(&self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (old, new) = match self.diff.rows[row] {
            Row::Same { old, new } => (Some(old), Some(new)),
            Row::Removed { old } => (Some(old), None),
            Row::Added { new } => (None, Some(new)),
        };
        let color = self.row_color(row, cx);
        let here = row == self.cursor;
        let marked = self.marked(row, cx);
        let selected = self.rows_selected() && self.selected_rows().contains(&row);
        let selection = theme.selection;
        let (text, layout) = self.row_text(row, "row-text", cx);
        let moved = layout.clone();
        h_flex()
            .id(("row", row))
            .w_full()
            .items_start()
            .border_1()
            .border_color(if here {
                theme.info
            } else {
                gpui::transparent_black()
            })
            .when_some(color, |d, c| d.bg(c.opacity(0.15)))
            .when(selected, |d| d.bg(selection.opacity(0.5)))
            .child(self.number(old, cx))
            .child(Self::badge_cell(marked, cx))
            .child(self.number(new, cx))
            .child(
                div()
                    .w(px(3.))
                    .flex_none()
                    .self_stretch()
                    .when_some(color, |d, c| d.bg(c)),
            )
            .child(div().flex_1().min_w_0().pl_2().child(text))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, _| {
                    this.press(row, &layout, event)
                }),
            )
            .on_mouse_move(
                cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                    this.drag(row, &moved, event, window, cx)
                }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.click_row(row, event, window, cx)
            }))
            .into_any_element()
    }

    /// Side by side: row `left` of the old version beside row `right` of the new one, each
    /// with its line number; an absent side is blank.
    fn pair(
        &self,
        left: Option<usize>,
        right: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (selection, info, blank) = (theme.selection, theme.info, theme.muted.opacity(0.3));
        let half = |row: Option<usize>, old: bool| {
            let side = div().w_1_2().min_w_0().border_1();
            let Some(row) = row else {
                return side
                    .self_stretch()
                    .border_color(gpui::transparent_black())
                    .bg(blank)
                    .into_any_element();
            };
            let line = match self.diff.rows[row] {
                Row::Same { old: line, .. } | Row::Removed { old: line } if old => line,
                Row::Same { new, .. } | Row::Added { new } => new,
                Row::Removed { old } => old,
            };
            let color = self.row_color(row, cx);
            let marked = self.marked(row, cx).filter(|_| !old);
            let selected = self.rows_selected() && self.selected_rows().contains(&row);
            let id = if old { "left-text" } else { "right-text" };
            let (text, layout) = self.row_text(row, id, cx);
            let moved = layout.clone();
            let here = row == self.cursor;
            side.id((if old { "left" } else { "right" }, row))
                .flex()
                .items_start()
                .border_color(if here {
                    info
                } else {
                    gpui::transparent_black()
                })
                .when_some(color, |d, c| d.bg(c.opacity(0.15)))
                .when(selected, |d| d.bg(selection.opacity(0.5)))
                .when(!old, |d| d.child(Self::badge_cell(marked.clone(), cx)))
                .child(self.number(Some(line), cx))
                .child(
                    div()
                        .w(px(3.))
                        .flex_none()
                        .self_stretch()
                        .when_some(color, |d, c| d.bg(c)),
                )
                .child(div().flex_1().min_w_0().pl_2().child(text))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, _| {
                        this.press(row, &layout, event)
                    }),
                )
                .on_mouse_move(
                    cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                        this.drag(row, &moved, event, window, cx)
                    }),
                )
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.click_row(row, event, window, cx)
                }))
                .into_any_element()
        };
        let (left, right) = (half(left, true), half(right, false));
        // Without an alignment the halves stretch to the taller one's height.
        div()
            .flex()
            .w_full()
            .child(left)
            .child(right)
            .into_any_element()
    }

    /// Moves the cursor to `row`, or with shift extends the selection to it.
    fn click_row(
        &mut self,
        row: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        let pressed = self.press.take();
        if std::mem::take(&mut self.dragged) {
            // The click ends a drag that selected text.
            return;
        }
        if event.modifiers().shift {
            self.extend_to(row, window, cx)
        } else {
            self.move_to(row, window, cx);
            // The caret goes where the text was clicked.
            if let Some((_, at)) = pressed.filter(|pressed| pressed.0 == row) {
                self.caret = Some(at);
            }
        }
    }

    /// Whether whole rows are selected, rather than text within lines or nothing.
    fn rows_selected(&self) -> bool {
        self.anchor.is_some() && self.columns.is_none()
    }

    /// The byte of row `row`'s line drawn at `position`, given its text's layout: the line's
    /// end when past it.
    fn column_at(&self, row: usize, layout: &TextLayout, position: Point<Pixels>) -> usize {
        let (Ok(shown) | Err(shown)) = layout.index_for_position(position);
        let line = self
            .diff
            .spans
            .get(row)
            .map(|span| &self.diff.text[span.clone()]);
        source_offset(line.unwrap_or_default(), shown)
    }

    /// Notes where the mouse button went down, for a drag from there to select text.
    fn press(&mut self, row: usize, layout: &TextLayout, event: &MouseDownEvent) {
        self.dragged = false;
        self.press =
            (!event.modifiers.shift).then(|| (row, self.column_at(row, layout, event.position)));
    }

    /// Selects the text from where the mouse button went down to where the mouse is.
    fn drag(
        &mut self,
        row: usize,
        layout: &TextLayout,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.pressed_button != Some(MouseButton::Left) {
            self.press = None;
            return;
        }
        let Some(from) = self.press else {
            return;
        };
        let to = (row, self.column_at(row, layout, event.position));
        let selected = (self.anchor, self.cursor, self.columns);
        if (to == from && !self.dragged) || selected == (Some(from.0), to.0, Some((from.1, to.1))) {
            return;
        }
        self.dragged = true;
        self.select_text(from, to, window, cx);
    }

    /// The color of a removed or an added row.
    fn row_color(&self, row: usize, cx: &gpui::App) -> Option<gpui::Hsla> {
        let theme = cx.theme();
        match self.diff.rows[row] {
            Row::Same { .. } => None,
            Row::Removed { .. } => Some(theme.red),
            Row::Added { .. } => Some(theme.success),
        }
    }

    /// The last whole-line highlight on the row's line of the new version: its color, and
    /// its gutter label on its first line.
    fn marked(&self, row: usize, cx: &gpui::App) -> Option<(gpui::Hsla, Option<String>)> {
        let (Row::Same { new: line, .. } | Row::Added { new: line }) = self.diff.rows[row] else {
            return None;
        };
        let path = self.path();
        self.marks
            .iter()
            .rev()
            .filter(|m| m.columns.is_none())
            .find(|m| m.path == path && (m.lines.start..=m.lines.end).contains(&line))
            .map(|m| {
                let label = (m.lines.start == line).then(|| crate::code::badge(m.owner, m.id));
                (crate::code::style_color(m.style, cx.theme()), label)
            })
    }

    /// The gutter labels of the shown file's highlights, by row.
    pub fn badges(&self, cx: &gpui::App) -> Vec<(usize, String)> {
        (0..self.diff.rows.len())
            .filter_map(|row| Some((row, self.marked(row, cx)?.1?)))
            .collect()
    }

    /// The strip beside a row's line number that marks a highlight, labeled on its first line.
    fn badge_cell(marked: Option<(gpui::Hsla, Option<String>)>, cx: &gpui::App) -> gpui::Div {
        let fg = cx.theme().background;
        div()
            .w(px(18.))
            .flex_none()
            .self_stretch()
            .flex()
            .justify_center()
            .text_xs()
            .text_color(fg)
            .when_some(marked, |d, (color, label)| {
                let d = d.bg(color.opacity(if label.is_some() { 1. } else { 0.4 }));
                match label {
                    Some(label) if label == crate::code::USER_BADGE => d
                        .items_center()
                        .child(div().size(px(8.)).flex_none().rounded_full().bg(fg)),
                    label => d.children(label),
                }
            })
    }

    /// A line number's cell.
    fn number(&self, line: Option<usize>, cx: &gpui::App) -> gpui::Div {
        div()
            .w(px(44.))
            .flex_none()
            .pr_2()
            .text_right()
            .text_color(cx.theme().muted_foreground)
            .child(line.map(|n| n.to_string()).unwrap_or_default())
    }

    /// Row `row`'s styles, of its text as shown (each tab as 4 spaces): its syntax, the words
    /// that differ filled, and, when `marks`, its highlights' characters filled.
    pub fn row_styles(
        &self,
        row: usize,
        marks: bool,
        cx: &gpui::App,
    ) -> Vec<(Range<usize>, gpui::HighlightStyle)> {
        let theme = cx.theme();
        let color = self.row_color(row, cx);
        let span = self.diff.spans[row].clone();
        let line = &self.diff.text[span.clone()];
        // Highlights are of the text as it is: their ranges move past each tab's spaces.
        let shown = |r: &Range<usize>| shown_offset(line, r.start)..shown_offset(line, r.end);
        let styles: Vec<_> = if !span.is_empty() {
            let syntax = self
                .highlighter
                .styles(&span, &*theme.highlight_theme)
                .into_iter()
                .map(|(r, style)| (shown(&(r.start - span.start..r.end - span.start)), style))
                .filter(|(r, _)| !r.is_empty());
            // The words that differ from the line's other version are filled more.
            let fill = gpui::HighlightStyle {
                background_color: color.map(|c| c.opacity(0.35)),
                ..Default::default()
            };
            let words = self.words.get(row).into_iter().flatten();
            gpui::combine_highlights(syntax, words.map(|r| (shown(r), fill))).collect()
        } else {
            Vec::new()
        };
        // Highlights of characters fill them, on the new version's side.
        let marks: Vec<_> = match marks {
            false => Vec::new(),
            true => self.marked_columns(row),
        }
        .into_iter()
        .map(|(range, style)| {
            let fill = gpui::HighlightStyle {
                background_color: Some(crate::code::style_color(style, theme).opacity(0.35)),
                ..Default::default()
            };
            // `marked_columns` gives them as shown already.
            (range, fill)
        })
        .collect();
        match marks.is_empty() {
            true => styles,
            false => gpui::combine_highlights(styles, marks).collect(),
        }
    }

    /// The text of row `row`, with its syntax and the words that differ filled; a
    /// secondary-click on an identifier asks for its definitions.
    fn row_text(
        &self,
        row: usize,
        id: &'static str,
        cx: &Context<Self>,
    ) -> (InteractiveText, TextLayout) {
        let theme = cx.theme();
        let span = self.diff.spans[row].clone();
        let line = &self.diff.text[span.clone()];
        let mut text = line.replace('\t', "    ");
        if text.is_empty() {
            // An empty line still takes a line's height.
            text.push(' ');
        }
        let styles = self.row_styles(row, id != "left-text", cx);
        // Selected text is filled, as it is shown: an empty line the selection goes past as
        // its one space.
        let chosen = self.selected_columns(row).map(|columns| {
            let past = self.text_ends().is_some_and(|(_, end)| row < end.0);
            let end = shown_offset(line, columns.end);
            shown_offset(line, columns.start)..end.max(usize::from(line.is_empty() && past))
        });
        // The caret is drawn under the character it is before.
        let caret = self
            .caret()
            .filter(|_| row == self.cursor && chosen.is_none())
            .and_then(|(line, at)| {
                let next = line[at..].chars().next()?;
                let width = if next == '\t' { 4 } else { next.len_utf8() };
                let shown = shown_offset(line, at);
                Some(shown..shown + width)
            });
        // The language server's diagnostics are underlined, on the new version's side.
        let problems: Vec<_> = self
            .problems
            .iter()
            .filter(|p| p.row == row && id != "left-text")
            .filter_map(|p| {
                let start = shown_offset(line, p.columns.start).min(text.len());
                let end = shown_offset(line, p.columns.end).min(text.len());
                // An empty range underlines the character after it, or the one before at the end.
                let range = match (start < end, text.len()) {
                    (true, _) => start..end,
                    (false, 0) => return None,
                    (false, len) if start >= len => text.floor_char_boundary(len - 1)..len,
                    (false, _) => start..text.ceil_char_boundary(start + 1),
                };
                let underline = gpui::UnderlineStyle {
                    thickness: px(1.),
                    color: Some(crate::lsp::severity_color(p.severity, cx)),
                    wavy: true,
                };
                let style = gpui::HighlightStyle {
                    underline: Some(underline),
                    ..Default::default()
                };
                Some((range, style))
            })
            .collect();
        let styles: Vec<_> = match problems.is_empty() {
            true => styles,
            false => gpui::combine_highlights(styles, problems).collect(),
        };
        let styles: Vec<_> = match caret {
            Some(caret) => {
                let under = gpui::HighlightStyle {
                    background_color: Some(theme.info.opacity(0.5)),
                    ..Default::default()
                };
                gpui::combine_highlights(styles, [(caret, under)]).collect()
            }
            None => styles,
        };
        let styles: Vec<_> = match chosen.filter(|chosen| !chosen.is_empty()) {
            Some(chosen) => {
                let fill = gpui::HighlightStyle {
                    background_color: Some(theme.selection),
                    ..Default::default()
                };
                gpui::combine_highlights(styles, [(chosen, fill)]).collect()
            }
            None => styles,
        };
        let ranges = crate::conflicts::identifiers(&text);
        // Where each starts in the line itself: the shown text has tabs as spaces.
        let starts: Vec<usize> = (ranges.iter())
            .map(|r| source_offset(line, r.start))
            .collect();
        let names: Vec<String> = ranges.iter().map(|r| text[r.clone()].to_owned()).collect();
        let view = cx.entity().downgrade();
        let text = StyledText::new(text).with_highlights(styles);
        let layout = text.layout().clone();
        let text = InteractiveText::new((id, row), text).on_click(ranges, move |ix, window, cx| {
            if !window.modifiers().secondary(cx) {
                return;
            }
            if let Some(name) = names.get(ix).cloned() {
                let _ = view.update(cx, |view, cx| {
                    view.open_definition(row, name, starts.get(ix).copied(), cx)
                });
            }
        });
        (text, layout)
    }

    /// Shows the diff side by side, or unified again.
    pub fn toggle_split(&mut self, cx: &mut Context<Self>) {
        self.split = !self.split;
        self.lay_out();
        cx.notify();
    }

    /// A directory of the file list's tree, which collapses or expands it when clicked.
    fn dir_row(
        &self,
        path: &Path,
        depth: usize,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let name = path
            .file_name()
            .map_or(String::new(), |n| n.to_string_lossy().into_owned());
        let dir = path.to_path_buf();
        let muted = theme.muted_foreground;
        list_row(
            SharedString::from(format!("dir-{}", path.display())),
            depth,
            cx,
        )
        .text_color(muted)
        .child(
            Icon::from(if collapsed {
                IconName::Folder
            } else {
                IconName::FolderOpen
            })
            .xsmall()
            .text_color(muted),
        )
        .child(div().min_w_0().truncate().child(name))
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_dir(&dir, cx)))
        .into_any_element()
    }

    fn file_row(&self, i: usize, depth: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let file = &self.files[i];
        let name = file
            .path
            .file_name()
            .map_or(String::new(), |n| n.to_string_lossy().into_owned());
        // In the list, the directory after the name, cut short first.
        let dir = (!self.tree)
            .then(|| file.path.parent())
            .flatten()
            .filter(|dir| !dir.as_os_str().is_empty())
            .map(|dir| dir.display().to_string());
        let (color, change) = match file.status {
            Status::Added => (theme.success, "added"),
            Status::Modified => (theme.warning, "modified"),
            Status::Deleted => (theme.red, "deleted"),
            Status::Renamed => (theme.info, "renamed"),
        };
        let state = self.viewed(&file.path);
        let viewed = state == Some(Viewed::Viewed);
        let path = file.path.clone();
        let muted = theme.muted_foreground;
        let group = SharedString::from(format!("file-row-{i}"));
        // Viewed is a check; not viewed, a faint circle that shows under the mouse.
        let check = state.map(|_| {
            Button::new(("viewed", i))
                .ghost()
                .xsmall()
                .icon(if viewed {
                    Icon::from(IconName::CircleCheck).text_color(theme.success)
                } else {
                    Icon::from(IconName::Circle).text_color(muted)
                })
                .tooltip(if viewed { "Viewed" } else { "Mark viewed" })
                .when(!viewed, |b| b.opacity(0.4))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if let Err(error) = this.set_viewed(&path, !viewed, cx) {
                        this.sync_error = Some(error);
                        cx.notify();
                    }
                }))
        });
        let changed = (state == Some(Viewed::Dismissed)).then(|| {
            div()
                .id(("changed", i))
                .flex_none()
                .size(px(6.))
                .rounded_full()
                .bg(theme.warning)
                .tooltip(|window, cx| {
                    gpui::component::tooltip::Tooltip::new("Changed since viewed").build(window, cx)
                })
        });
        let counts = h_flex()
            .flex_none()
            .gap_1()
            .text_xs()
            .when(file.additions > 0, |d| {
                d.child(
                    div()
                        .text_color(theme.success)
                        .child(format!("+{}", file.additions)),
                )
            })
            .when(file.deletions > 0, |d| {
                d.child(
                    div()
                        .text_color(theme.red)
                        .child(format!("-{}", file.deletions)),
                )
            });
        let icon = div()
            .id(("change", i))
            .flex_none()
            .child(
                Icon::from(crate::tree::file_icon(&name))
                    .xsmall()
                    .text_color(color),
            )
            .tooltip(move |window, cx| {
                gpui::component::tooltip::Tooltip::new(change).build(window, cx)
            });
        list_row(("file", i), depth, cx)
            .group(group.clone())
            .when(i == self.selected, |d| d.bg(theme.list_active))
            .when(self.loading == Some(i), |d| d.bg(theme.list_hover))
            .child(icon)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(
                        div()
                            .flex_none()
                            .max_w_full()
                            .truncate()
                            .when(viewed, |d| d.text_color(muted))
                            .when(file.status == Status::Deleted, |d| d.line_through())
                            .child(name),
                    )
                    .children(dir.map(|dir| {
                        div()
                            .min_w_0()
                            .flex_shrink(1000.)
                            .truncate()
                            .text_xs()
                            .text_color(muted.opacity(0.8))
                            .child(dir)
                    })),
            )
            .children(changed)
            .when(file.generated, |d| {
                d.child(crate::chrome::chip("gen", muted))
            })
            .child(counts)
            .children(check.map(|c| {
                div()
                    .flex_none()
                    .when(!viewed, |d| {
                        d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.))
                    })
                    .child(c)
            }))
            .on_click(
                cx.listener(move |this, _, window, cx| this.select_later(i, false, window, cx)),
            )
            .into_any_element()
    }

    /// Review thread `i` of the pull request: its lines, whether it is resolved or outdated,
    /// and its comments.
    fn thread_card(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(thread) = self.pull.as_ref().and_then(|p| p.threads.get(i)) else {
            return div().into_any_element();
        };
        let rows = self.thread_rows(thread);
        let at = self.cursor;
        let theme = cx.theme();
        let (muted, border, active, info, bg, warning) = (
            theme.muted_foreground,
            theme.border,
            theme.list_active,
            theme.info,
            theme.background,
            theme.warning,
        );
        {
            let line = |l: Option<u64>| l.map_or("?".into(), |l| l.to_string());
            let old = |side: Side| match side {
                Side::Left => "old ",
                Side::Right => "",
            };
            let side = old(thread.side);
            let lines = match (thread.start_line, thread.line) {
                (Some(start), Some(end)) if thread.start_side.is_some() => {
                    let start_side = old(thread.start_side.unwrap_or(thread.side));
                    format!("{start_side}line {start} to {side}line {end}")
                }
                (Some(start), Some(end)) if start != end => format!("{side}lines {start}-{end}"),
                (_, Some(end)) => format!("{side}line {end}"),
                (_, None) => format!("was {side}line {}", line(thread.original_line)),
            };
            let (success, fg) = (theme.success, theme.foreground);
            let tags = || {
                [
                    thread
                        .outdated
                        .then(|| crate::chrome::chip("outdated", warning)),
                    thread
                        .resolved
                        .then(|| crate::chrome::chip("resolved", success)),
                ]
                .into_iter()
                .flatten()
            };
            let here = rows.as_ref().is_some_and(|r| r.contains(&at));
            let toggle = thread.resolved.then(|| {
                let collapsed = self.collapsed(i);
                Button::new(("toggle-thread", i))
                    .ghost()
                    .xsmall()
                    .icon(if collapsed {
                        IconName::ChevronsUpDown
                    } else {
                        IconName::ChevronsDownUp
                    })
                    .tooltip(if collapsed {
                        "Show the thread"
                    } else {
                        "Hide the thread"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        let result = this.toggle_thread(i, cx);
                        this.report(result, cx);
                    }))
            });
            if self.collapsed(i) {
                // One line: where, the tags, the first comment's author, and the comment count.
                let first = thread.comments.first();
                let author = first
                    .and_then(|c| c.author.clone())
                    .unwrap_or("ghost".into());
                let count = match thread.comments.len() {
                    1 => "1 comment".to_string(),
                    n => format!("{n} comments"),
                };
                return h_flex()
                    .id(("thread", i))
                    .w_full()
                    .max_w(px(720.))
                    .gap_2()
                    .px_2()
                    .py_1()
                    .border_1()
                    .rounded_md()
                    .bg(bg)
                    .border_color(if here { info } else { border })
                    .when(here, |d| d.bg(active))
                    .opacity(0.7)
                    .items_center()
                    .text_xs()
                    .text_color(muted)
                    .child(Icon::new(IconName::MessageSquare).xsmall())
                    .child(div().flex_none().child(lines))
                    .children(tags())
                    .child(crate::chrome::avatar(&author))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(format!("{author}   {count}")),
                    )
                    .children(toggle.map(|t| div().flex_none().child(t)))
                    .when(rows.is_some(), |d| {
                        d.cursor_pointer().on_click(
                            cx.listener(move |this, _, window, cx| this.show_thread(i, window, cx)),
                        )
                    })
                    .into_any_element();
            }
            let comments: Vec<_> = thread
                .comments
                .iter()
                .enumerate()
                .map(|(j, comment)| {
                    let commit = self
                        .suggestion(i, j)
                        .map(|_| self.commit_button(i, j, &comment.id, cx));
                    let author = comment.author.clone().unwrap_or("ghost".into());
                    v_flex()
                        .gap_1()
                        .when(j > 0, |d| d.pt_2().border_t_1().border_color(border))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .text_xs()
                                .child(crate::chrome::avatar(&author))
                                .child(div().font_semibold().text_color(fg).child(author))
                                .when(comment.pending, |d| {
                                    d.child(crate::chrome::chip("pending", warning))
                                }),
                        )
                        .child(
                            v_flex()
                                .pl(px(26.))
                                .gap_1()
                                .child(crate::chrome::web_links(
                                    TextView::markdown(
                                        ("thread-comment", i * 1000 + j),
                                        review::shown_body(&comment.body),
                                    ),
                                    self.pull.as_ref().map(|p| p.url.clone()),
                                ))
                                .children(commit),
                        )
                })
                .collect();
            v_flex()
                .id(("thread", i))
                .w_full()
                .max_w(px(720.))
                .gap_2()
                .p_2()
                .border_1()
                .rounded_md()
                .bg(bg)
                .border_color(if here { info } else { border })
                .when(here, |d| d.bg(active))
                .when(rows.is_none() || thread.resolved, |d| d.opacity(0.7))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_xs()
                        .text_color(muted)
                        .child(Icon::new(IconName::MessageSquare).xsmall())
                        .child(lines)
                        .children(tags())
                        .child(div().flex_1())
                        .children(toggle),
                )
                .children(comments)
                .child(self.thread_actions(i, thread.resolved, false, cx))
                .when(rows.is_some(), |d| {
                    d.cursor_pointer().on_click(
                        cx.listener(move |this, _, window, cx| this.show_thread(i, window, cx)),
                    )
                })
                .into_any_element()
        }
    }
}

impl DiffView {
    /// The button committing the suggestion in comment `j` of thread `i`, or what became of it.
    fn commit_button(&self, i: usize, j: usize, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let (label, done) = match self.committed.get(id) {
            Some(Some(_)) => ("Committed", true),
            Some(None) => ("Committing...", true),
            None => ("Commit suggestion", false),
        };
        h_flex()
            .child(
                Button::new(("commit-suggestion", i * 1000 + j))
                    .ghost()
                    .small()
                    .label(label)
                    .disabled(done)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let result = this.commit_suggestion(i, j, cx);
                        this.report(result, cx);
                    })),
            )
            .into_any_element()
    }

    /// Thread `i`'s reply box when it is open here (in the conversation panel when `panel`,
    /// else under the thread's lines), else its Reply button, and its Resolve or Unresolve
    /// button.
    pub(super) fn thread_actions(
        &self,
        i: usize,
        resolved: bool,
        panel: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let resolve = Button::new(("resolve", i))
            .ghost()
            .small()
            .icon(if resolved {
                IconName::Undo2
            } else {
                IconName::Check
            })
            .label(if resolved { "Unresolve" } else { "Resolve" })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if let Err(error) = this.set_resolved(i, !resolved, cx) {
                    this.sync_error = Some(error);
                    cx.notify();
                }
            }));
        if self.replying != Some(i) || self.reply_in_panel != panel {
            let reply = Button::new(("reply", i))
                .ghost()
                .small()
                .icon(IconName::Reply)
                .label("Reply")
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    let result = if panel {
                        this.open_panel_reply(Some(i), window, cx)
                    } else {
                        this.open_reply(Some(i), window, cx)
                    };
                    this.report(result, cx);
                }));
            return h_flex()
                .flex_wrap()
                .gap_1()
                .child(reply)
                .child(resolve)
                .into_any_element();
        }
        let in_review = self
            .pull
            .as_ref()
            .is_some_and(|p| p.pending_review.is_some());
        let sending = self.sending;
        let send =
            |id: &'static str, label: &'static str, in_review: bool, cx: &mut Context<Self>| {
                Button::new((id, i))
                    .small()
                    .label(if sending { "Sending..." } else { label })
                    .disabled(sending)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let result = this.send_reply(in_review, window, cx);
                        this.report(result, cx);
                    }))
            };
        // With a review pending, adding to it leads.
        let (now, review) = (
            send("send-reply", "Reply now", false, cx),
            send("add-reply", "Add to review", true, cx),
        );
        let (now, review) = if in_review {
            (now.ghost(), review.primary())
        } else {
            (now.primary(), review.ghost())
        };
        let cancel = Button::new(("cancel-reply", i))
            .ghost()
            .small()
            .label("Cancel")
            .on_click(cx.listener(move |this, _, window, cx| {
                let result = this.open_reply(None, window, cx);
                this.report(result, cx);
            }));
        let buttons = if in_review {
            h_flex().flex_wrap().gap_2().child(review).child(now)
        } else {
            h_flex().flex_wrap().gap_2().child(now).child(review)
        };
        v_flex()
            .gap_2()
            .child(Textarea::new(&self.reply))
            .child(
                buttons
                    .items_center()
                    .child(cancel)
                    .child(resolve)
                    .child(crate::chrome::send_hint(cx)),
            )
            .into_any_element()
    }
}

impl Focusable for DiffView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DiffView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (bg, fg, border, muted, red, green) = (
            theme.background,
            theme.foreground,
            theme.border,
            theme.muted_foreground,
            theme.red,
            theme.success,
        );
        let (removed, added) = self.diff.counts();
        // Where the cursor is: the line in each version, colored by the change it is in.
        let line = |text: String, color: gpui::Hsla| div().text_color(color).child(text);
        let at = match self.cursor_row() {
            Some(Row::Same { old, new }) if old == new => {
                h_flex().gap_1().child(line(format!("line {new}"), fg))
            }
            Some(Row::Same { old, new }) => h_flex()
                .gap_1()
                .child(line(format!("line {new}"), fg))
                .child(line(format!("(was {old})"), muted)),
            Some(Row::Removed { old }) => h_flex()
                .gap_1()
                .child(line(format!("line {old}"), red))
                .child(line("removed".into(), muted)),
            Some(Row::Added { new }) => h_flex()
                .gap_1()
                .child(line(format!("line {new}"), green))
                .child(line("added".into(), muted)),
            None => h_flex(),
        };
        // The arrows step through the files the list shows, so the place is among those; a
        // file shown that the filter leaves out counts in all of them.
        let listed = self.listed(cx);
        let (place_at, count) = match listed.iter().position(|&i| i == self.selected) {
            Some(i) => (i, listed.len()),
            None => (self.selected, self.files.len()),
        };
        let context = Some(crate::DIFF_CONTEXT);
        let place = (count > 1).then(|| {
            h_flex()
                .gap_1()
                .child(
                    Button::new("previous-file")
                        .ghost()
                        .xsmall()
                        .icon(IconName::ChevronUp)
                        .tooltip_with_action("Previous file", &crate::PreviousFile, context)
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(crate::PreviousFile), cx)
                        }),
                )
                .child(
                    div()
                        .text_color(muted)
                        .child(format!("file {} of {count}", place_at + 1)),
                )
                .child(
                    Button::new("next-file")
                        .ghost()
                        .xsmall()
                        .icon(IconName::ChevronDown)
                        .tooltip_with_action("Next file", &crate::NextFile, context)
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(crate::NextFile), cx)
                        }),
                )
        });
        let error = self
            .error
            .clone()
            .map(|error| div().px_2().py_1().text_color(muted).child(error));
        // A diff that is not a pull request's sends its comments to the agent.
        let comment = (!self.diff.rows.is_empty()).then(|| {
            let tooltip = match self.pull {
                Some(_) => "Comment on the selected lines",
                None => "Comment on the selected lines for the agent",
            };
            Button::new("new-comment")
                .ghost()
                .small()
                .icon(IconName::MessageSquarePlus)
                .label("Comment")
                .tooltip_with_action(tooltip, &crate::NewComment, context)
                .on_click(cx.listener(|this, _, window, cx| {
                    let result = this.open_draft(window, cx);
                    this.report(result, cx);
                }))
        });
        let view = cx.entity().downgrade();
        let rows = list(self.lines.clone(), move |i, _, cx| {
            view.upgrade().map_or_else(
                || div().into_any_element(),
                |view| view.update(cx, |this, cx| this.item(i, cx)),
            )
        })
        .size_full();
        // The list passes no text style on, so the font is set on a wrapper.
        let body = h_flex()
            .flex_1()
            .min_h_0()
            .items_start()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .py_1()
                    .font_family(theme.mono_font_family.clone())
                    .text_size(theme.mono_font_size)
                    .child(rows),
            )
            .child(self.ruler(cx));
        let body = if let Some(why) = self.folded() {
            // A binary file has no text to diff, and a change no line shows has no rows.
            let binary = self.files.get(self.selected).is_some_and(|f| f.binary)
                || self.diff.unseen.is_some();
            v_flex()
                .flex_1()
                .min_h_0()
                .items_center()
                .justify_center()
                .gap_2()
                .text_color(muted)
                .child(why)
                .when(!binary, |d| {
                    d.child(
                        Button::new("show-generated")
                            .small()
                            .label("Show diff")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.show_folded(window, cx)),
                            ),
                    )
                })
                .into_any_element()
        } else {
            body.into_any_element()
        };
        let searching = cx.theme().info;
        // The side panels give way before the diff is too narrow to read.
        let diff = v_flex()
            .flex_1()
            .min_w(px(DIFF_MIN_WIDTH))
            .h_full()
            .child(
                h_flex()
                    .h(px(28.))
                    .gap_2()
                    .px_3()
                    .border_b_1()
                    .border_color(border)
                    .text_color(muted)
                    // A renamed file shows where it came from before its path.
                    .children(
                        (self.files.get(self.selected).and_then(|f| f.from.as_ref())).map(|from| {
                            div()
                                .flex_none()
                                .text_color(muted)
                                .child(format!("{} ->", from.display()))
                        }),
                    )
                    .child(crate::chrome::breadcrumb(self.repo.root(), self.path(), cx))
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(green)
                            .child(format!("+{added}")),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(red)
                            .child(format!("-{removed}")),
                    )
                    .child(div().flex_1())
                    .child({
                        let message = (self.commit.as_ref())
                            .filter(|_| self.label.is_none())
                            .map(|c| SharedString::from(c.message.clone()));
                        div()
                            .id("revs")
                            .flex_none()
                            .child(crate::chrome::chip(self.revs(), muted))
                            .when_some(message, |d, message| {
                                d.tooltip(move |window, cx| {
                                    gpui::component::tooltip::Tooltip::new(message.clone())
                                        .build(window, cx)
                                })
                            })
                    })
                    .child(
                        Button::new("split")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Columns2)
                            .selected(self.split)
                            .tooltip("Side by side")
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_split(cx))),
                    ),
            )
            .children(error)
            .child(body)
            .child(
                h_flex()
                    .h(px(28.))
                    .justify_between()
                    .px_2()
                    .border_t_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap_3()
                            .child(at)
                            .children(comment)
                            .children(
                                self.status
                                    .clone()
                                    .map(|s| div().text_color(muted).child(s)),
                            )
                            .children(self.searching.as_ref().map(|name| {
                                div()
                                    .text_color(searching)
                                    .child(format!("searching for {name}..."))
                            }))
                            .children(self.problem().map(|p| {
                                let source = p
                                    .source
                                    .as_ref()
                                    .map(|s| format!(" ({s})"))
                                    .unwrap_or_default();
                                let message = p.message.lines().next().unwrap_or_default();
                                h_flex()
                                    .min_w_0()
                                    .gap_1()
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_color(crate::lsp::severity_color(p.severity, cx))
                                            .child(crate::lsp::severity_name(p.severity)),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .child(format!("{message}{source}")),
                                    )
                            })),
                    )
                    .children(place),
            );
        let header = self.pull.clone().map(|pull| self.pull_header(&pull, cx));
        let conversation = self
            .conversation_panel(cx)
            .or_else(|| self.threads_panel(cx));
        // Vim's keys only while no box in the view is being typed in (WORKSP-12).
        let vim = crate::settings::settings(cx).vim && self.focus.is_focused(window);
        let context = match vim {
            true => format!("{} {}", crate::DIFF_CONTEXT, crate::vim::DIFF_CONTEXT),
            false => crate::DIFF_CONTEXT.to_owned(),
        };
        v_flex()
            .key_context(context.as_str())
            .track_focus(&self.focus)
            .size_full()
            .bg(bg)
            .text_color(fg)
            .children(header)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(diff)
                    .children(conversation),
            )
            .on_action(cx.listener(|this, _: &LineDown, window, cx| this.move_by(1, window, cx)))
            .on_action(cx.listener(|this, _: &LineUp, window, cx| this.move_by(-1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PageDown, window, cx| {
                    this.move_by(PAGE as isize, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &crate::vim::FileStart, window, cx| {
                this.move_to(0, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::vim::FileEnd, window, cx| {
                this.move_to(usize::MAX, window, cx)
            }))
            .on_action(cx.listener(|this, _: &PageUp, window, cx| {
                this.move_by(-(PAGE as isize), window, cx)
            }))
            .on_action(cx.listener(|this, _: &NextChange, window, cx| this.next_change(window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousChange, window, cx| {
                    this.previous_change(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &NextFile, window, cx| this.step_file(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousFile, window, cx| this.step_file(-1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleViewed, _, cx| this.toggle_viewed(cx)))
            .on_action(cx.listener(|this, _: &RefreshPull, window, cx| {
                let result = this.refresh_pull(window, cx);
                this.report(result, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::OpenInCode, _, cx| this.go_to_definition(cx)))
            .on_action(
                cx.listener(|this, _: &crate::FindReferences, _, cx| this.find_references(cx)),
            )
            .on_action(cx.listener(|this, _: &crate::CaretLeft, _, cx| this.move_caret(true, cx)))
            .on_action(cx.listener(|this, _: &crate::CaretRight, _, cx| this.move_caret(false, cx)))
            .on_action(cx.listener(|this, _: &crate::ToggleSplit, _, cx| this.toggle_split(cx)))
            .on_action(
                cx.listener(|this, _: &ExtendDown, window, cx| this.extend_by(1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &ExtendUp, window, cx| this.extend_by(-1, window, cx)))
            .on_action(cx.listener(|this, _: &NewComment, window, cx| {
                let result = this.open_draft(window, cx);
                this.report(result, cx);
            }))
            .on_action(cx.listener(|this, _: &ClearSelection, _, cx| this.clear_selection(cx)))
            .on_action(cx.listener(|this, _: &CopyRows, _, cx| this.copy(cx)))
    }
}

impl DiffView {
    /// Whether the diff lists its files: it has more than one, or is a pull request's.
    pub fn has_file_list(&self) -> bool {
        self.files.len() > 1 || self.pull.is_some()
    }

    /// The list of changed files, with the viewed progress and the filter: drawn by the window
    /// in its left column while the diff shows (WORKSP-13). `None` when there is no list.
    pub fn file_list(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.has_file_list() {
            return None;
        }
        let muted = cx.theme().muted_foreground;
        let progress = self.progress();
        let summary = match &progress {
            Some(p) => format!("{} / {} viewed", p.viewed_files, p.files),
            None => match self.listed(cx).len() {
                count if count == self.files.len() => format!("{count} files"),
                count => format!("{count} of {} files", self.files.len()),
            },
        };
        let lines = progress
            .as_ref()
            .map(|p| format!("{} of {} lines viewed", p.viewed_lines, p.lines));
        // Lines viewed of the lines changed, as a bar under the header.
        let fraction = progress.as_ref().map(|p| {
            if p.lines == 0 {
                1.
            } else {
                p.viewed_lines as f32 / p.lines as f32
            }
        });
        let (success, track) = (cx.theme().success, cx.theme().border);
        let tree = self.tree;
        let unviewed_only = self.unviewed_only;
        let progress = v_flex()
            .child(
                h_flex()
                    .h(px(28.))
                    .gap_1()
                    .pl_3()
                    .pr_1()
                    .text_xs()
                    .text_color(muted)
                    .child(
                        div()
                            .id("progress")
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(summary)
                            .when_some(lines, |d, lines| {
                                d.tooltip(move |window, cx| {
                                    gpui::component::tooltip::Tooltip::new(lines.clone())
                                        .build(window, cx)
                                })
                            }),
                    )
                    .when(self.pull.is_some(), |d| {
                        d.child(
                            Button::new("unviewed-only")
                                .ghost()
                                .xsmall()
                                .icon(IconName::EyeOff)
                                .selected(unviewed_only)
                                .tooltip("Only files not viewed")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.unviewed_only = !this.unviewed_only;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        Button::new("tree")
                            .ghost()
                            .xsmall()
                            .icon(IconName::ListTree)
                            .selected(tree)
                            .tooltip("Group by directory")
                            .on_click(cx.listener(move |this, _, _, cx| this.set_tree(!tree, cx))),
                    ),
            )
            .child(
                div()
                    .h(px(2.))
                    .w_full()
                    .bg(track.opacity(0.5))
                    .when_some(fraction, |d, fraction| {
                        d.child(div().h_full().w(gpui::relative(fraction)).bg(success))
                    }),
            );
        let listed = self.list_rows(cx);
        let filters = div().px_2().py_1p5().child(
            Input::new(&self.filter)
                .small()
                .cleanable(true)
                .prefix(Icon::from(IconName::Search).xsmall().text_color(muted)),
        );
        let list = uniform_list(
            "files",
            listed.len(),
            cx.processor(move |this, range: Range<usize>, _window, cx| {
                range
                    .filter_map(|at| listed.get(at))
                    .map(|row| match row {
                        ListRow::File { index, depth } => this.file_row(*index, *depth, cx),
                        ListRow::Dir {
                            path,
                            depth,
                            collapsed,
                        } => this.dir_row(path, *depth, *collapsed, cx),
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.list)
        .flex_1()
        .py_1()
        .px_1();
        Some(
            v_flex()
                .size_full()
                .min_h_0()
                .child(progress)
                .child(filters)
                .child(list)
                .into_any_element(),
        )
    }
}
