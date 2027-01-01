//! The diff view (WORKSP-8): the files changed between two revisions, or a revision and the
//! work tree, listed beside a unified diff of the selected one: virtualized rows with old and
//! new line numbers, syntax highlighting, and removed and added lines filled, and a pull
//! request's review threads under the lines they are on (REVIEW-4).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use detente_core::command::{Columns, Lines, Owner, Style};
use detente_core::declarations::InDiff;
use detente_core::diff::{Change, Changed, Diff, Row, Status};
use detente_core::git::{NOT_TEXT, REVIEWED_REF, Repo};
use detente_core::github::{
    self, Client, PullRequest, PullState, Repository, ReviewEvent, ReviewThread, Side, Viewed,
};
use detente_core::line_shift::{Trail, Version};
use detente_core::pulse::Pulse;
use detente_core::unsent::CommentOn;
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::highlighter::SyntaxHighlighter;
use gpui::component::input::{Input, InputEvent, InputState, TextareaState};
use gpui::component::{
    ActiveTheme, Disableable, Icon, Selectable, Sizable, StyledExt, h_flex, v_flex,
};
use gpui::{
    AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    Global, ListAlignment, ListOffset, ListState, MouseButton, MouseDownEvent, MouseMoveEvent,
    Pixels, Point, SharedString, Task, UniformListScrollHandle, Window, div, list, prelude::*, px,
    relative, uniform_list,
};

use crate::activity::{Did, UserDid};
use crate::chrome::{PathText, name_text, path_text};
use crate::code::occurrences;
use crate::looks::{self, Settled};
use crate::lsp::Ask;
use crate::{
    ClearSelection, CopyRows, ExtendDown, ExtendUp, LineDown, LineUp, MarkViewedAndNext,
    NewComment, NextChange, NextFile, PageDown, PageUp, PreviousChange, PreviousFile, RefreshPull,
    ToggleViewed, tab_stops,
};
use again::Place;
use drawn::Drawn;

mod about;
mod actions;
mod again;
mod ahead;
mod all;
mod between;
mod comments;
mod commit_talk;
mod conversation;
mod declarations;
mod drawn;
mod edit;
mod find;
mod flow;
mod glance;
mod images;
mod local_viewed;
mod motions;
mod moved;
mod opening;
mod outbox;
mod own_commit;
mod owners;
mod people;
mod pull;
mod pull_server;
mod range;
mod read_hunks;
mod review;
mod stack;
mod staging;
mod suggestions;
mod tree;
mod unsent;
mod waiting_runs;

pub use crate::picker::{PeopleChange, Pick};
pub use actions::{PullAction, checkout_branch};
pub use commit_talk::CommitTalk;
pub use conversation::ThreadsOf;
pub(crate) use conversation::{GoTo, check_icon, check_rank, counted, fold_heading, state_color};
pub use declarations::{GoToChanged, ListChanged};
pub use edit::SetPullBase;
pub use find::FindState;
pub use flow::Finish;
pub use glance::OpenPeeked;
pub use images::{ImageCompare, ImageMode, ImageSide, Images};
pub(crate) use opening::keep_copy;
pub use opening::{Opening, PullCopies, SinceLeft};
pub use pull::PullViewState;
pub use range::SinceShown;
pub use review::new_thread;
pub use stack::{ListStack, OpenStacked, ShowStacked};
pub use staging::{Discard, StagingState};
pub use tree::ListRow;

/// How often a pull request in a window in use is checked for a change on GitHub.
const PULL_POLL: std::time::Duration = std::time::Duration::from_secs(60);
/// How long after it is read a pull request is checked again when GitHub was still working out
/// whether it can be merged.
const MERGE_POLL: std::time::Duration = std::time::Duration::from_secs(4);
/// How many times it is then, each [`MERGE_POLL`] apart.
const MERGE_POLLS: usize = 5;
/// With its window in the background, a pull request whose checks run is asked about every
/// this many [`PULL_POLL`]s.
const BACKGROUND_TICKS: u64 = 5;

/// Rows the page keys move.
const PAGE: usize = 20;

/// Items kept above a row scrolled to from out of view.
const CONTEXT_ABOVE: usize = 5;

/// With every file in one scroll, rows the header kept at the top can cover.
const UNDER_HEADER: usize = 3;

/// Lines of a changed file's new version highlighted in the diff (AGENT-5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    /// Unique within the app.
    pub id: u64,
    pub path: PathBuf,
    pub lines: Lines,
    /// The characters marked, when not whole lines (WORKSP-4).
    pub columns: Option<Columns>,
    pub style: Style,
    pub owner: Owner,
    /// A Markdown note on the lines, listed with the tour step.
    pub note: Option<String>,
    /// The bookmark it shows, when it is kept between runs (`crate::bookmarks`).
    pub bookmark: Option<u64>,
}

/// How much of a pull request was marked viewed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    pub viewed_files: usize,
    pub files: usize,
    pub viewed_lines: usize,
    pub lines: usize,
}

impl Progress {
    /// How much of it was viewed, from 0 to 1. A file counts as a line more than it changes, as one
    /// may change none: a picture, or a rename.
    pub fn share(&self) -> f32 {
        match self.lines + self.files {
            0 => 1.,
            all => (self.viewed_lines + self.viewed_files) as f32 / all as f32,
        }
    }
}

/// Unchanged rows shown on each side of a change; the rest are folded.
const CONTEXT: usize = 3;

/// How opaque the rows of a change marked read are.
const READ: f32 = 0.4;

/// The fewest rows worth folding.
const FOLD: usize = 4;

/// The rows a fold's arrows show at a time.
pub const UNFOLD_STEP: usize = 20;

/// The notice when another file shows while a new comment has text.
const KEPT_DRAFT: &str = "the new comment is kept: Comment on Lines opens it again";

/// Why another comment is not edited yet.
pub(crate) const OTHER_EDIT: &str =
    "the edit of another comment is not saved: save or cancel that first";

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
    /// The line over a block of code that moved: which of the diff's moves it is, and whether it
    /// is over where the block was.
    Moved(usize, bool),
    /// Side by side, a removed row beside the added row across from it; either can be absent.
    Pair(Option<usize>, Option<usize>),
}

impl Item {
    /// Whether it is a line of rows, or over one, and not what is under the row before.
    fn is_of_rows(&self) -> bool {
        matches!(
            self,
            Item::Row(_) | Item::Fold(_) | Item::Pair(..) | Item::Moved(..)
        )
    }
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
    /// What the diff it was written on compares ([`DiffView::compares`]).
    pub(crate) of: (String, Option<String>),
    /// The lines the agent is told, which the others were before the file changed.
    pub(crate) sent: Option<Lines>,
}

/// A comment sent to the agent from a diff's comment box.
pub struct SentToAgent(pub AgentNote);

impl gpui::EventEmitter<SentToAgent> for DiffView {}

impl DiffView {
    /// The host of the shown pull request, which its writes are sent to.
    fn host(&self) -> String {
        (self.pull.as_ref()).map_or_else(
            || github::GITHUB.into(),
            |pull| pull.repository.host.clone(),
        )
    }
}

/// Makes the client a write is sent with, of its pull request's host.
#[derive(Clone)]
pub(crate) struct Writer {
    github: GitHub,
    host: String,
}

impl Writer {
    pub(crate) fn client(&self) -> Result<Client, String> {
        (self.github.0)(&self.host)
    }
}

/// The GitHub client of `host` for a write, and what the write holds until it is done: a view's
/// [`DiffView::writes`].
pub(crate) fn writer(
    writes: &Rc<std::cell::Cell<u64>>,
    host: String,
    cx: &mut App,
) -> (Writer, Writing) {
    writes.set(writes.get() + 1);
    let github = cx.default_global::<GitHub>().clone();
    (Writer { github, host }, Writing(writes.clone()))
}

/// Held by a write to GitHub while it runs; counts its end.
pub(crate) struct Writing(Rc<std::cell::Cell<u64>>);

impl Drop for Writing {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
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

/// Makes a GitHub client of the host named.
pub type Clients = dyn Fn(&str) -> Result<Client, String> + Send + Sync;

/// Makes the client of a host that changes to pull requests are sent with (REVIEW-3); tests set
/// their own.
#[derive(Clone)]
pub struct GitHub(pub Arc<Clients>);

impl Global for GitHub {}

impl Default for GitHub {
    fn default() -> Self {
        // One connection for the app: each host's token is read once, its connections reused.
        let connection = github::Connection::new();
        GitHub(Arc::new(move |host| connection.client(host)))
    }
}

/// The side by side choice last made in a diff view, with the `diff.side_by_side` setting when
/// it was made: views opened after it take it until the setting changes.
struct LastSplit {
    split: bool,
    setting: bool,
}

impl Global for LastSplit {}

/// Whether a diff view opens side by side.
fn opens_split(cx: &App) -> bool {
    let setting = crate::settings::settings(cx).diff.side_by_side;
    match cx.try_global::<LastSplit>() {
        Some(last) if last.setting == setting => last.split,
        _ => setting,
    }
}

/// How often a work tree diff reads its language server's diagnostics (NAVIGA-10).
const LSP_POLL: std::time::Duration = std::time::Duration::from_millis(250);

/// What a check of the work tree is for: the shown file, what is compared with, and what of the
/// index is asked for ([`DiffView::staging_turn`]).
#[derive(PartialEq)]
struct CheckedFor {
    shown: PathBuf,
    base: String,
    staging: (u64, bool),
}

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

/// Asks the window to show what `ask` finds of `name` (its definitions, references, and so
/// on) in revision `rev` (the work tree when `None`): emitted on secondary-click of an
/// identifier in a row, and by `OpenInCode`, `FindReferences`, `GoToImplementation`,
/// `GoToTypeDefinition`, and `ShowCallers` at the caret (REVIEW-8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenDefinition {
    pub rev: Option<String>,
    pub name: String,
    pub ask: Ask,
    /// Where the identifier is for a language server; `None` in revisions none reads.
    pub at: Option<ServerPlace>,
}

/// A place in a file a language server reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerPlace {
    /// The work tree the server is on: the repository's, or a hidden one (NAVIGA-8).
    pub root: PathBuf,
    pub path: PathBuf,
    /// 0-based.
    pub line: usize,
    /// The byte in the line.
    pub byte: usize,
}

impl ServerPlace {
    /// The file's text, and the byte of it the place is at. Blocks.
    pub(crate) fn read(&self) -> Option<(String, usize)> {
        let text = std::fs::read_to_string(self.root.join(&self.path)).ok()?;
        let before = text.split_inclusive('\n').take(self.line);
        let start: usize = before.map(str::len).sum();
        Some((text, start + self.byte))
    }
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

/// Asks the window to show the conflicts of the view's work tree, emitted once the pull
/// request's base is merged into its branch there (REVIEW-10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShowConflicts;

impl gpui::EventEmitter<ShowConflicts> for DiffView {}

/// Asks the window to offer these branches as the pull request's base ([`SetPullBase`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChooseBase(pub Vec<String>);

impl gpui::EventEmitter<ChooseBase> for DiffView {}

/// Asks the window to list the pull request's commits ([`crate::LimitToCommit`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListCommits;

impl gpui::EventEmitter<ListCommits> for DiffView {}

impl gpui::EventEmitter<UserDid> for DiffView {}

/// A review of the view's pull request was submitted, by the user or an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewSent;

impl gpui::EventEmitter<ReviewSent> for DiffView {}

/// What came of a change of the pull request on GitHub (a merge, say), which the view says too:
/// the window says it when the view's tab was closed meanwhile.
pub struct ChangeSaid(pub String);

impl gpui::EventEmitter<ChangeSaid> for DiffView {}

/// The checks of the view's pull request were seen to finish while its window was not active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecksFinished {
    pub number: u64,
    pub title: String,
    pub passed: bool,
}

impl gpui::EventEmitter<ChecksFinished> for DiffView {}

/// The lines thread `thread` is on, in the version of its side.
pub(crate) fn thread_lines(thread: &ReviewThread) -> Option<Lines> {
    let end = thread.line.or(thread.original_line)? as usize;
    let start = thread.start_on_side().map_or(end, |s| s as usize);
    Some(Lines { start, end })
}

pub struct DiffView {
    repo: Repo,
    /// Whether the view is its pane's shown tab, as the workspace last drew it: the work
    /// tree, the language server, and GitHub are polled only then.
    pub(crate) in_front: std::cell::Cell<bool>,
    /// Whether the window shows what this view has to say, with its own notices.
    window_says: bool,
    /// The file or directory the diff is limited to; the whole repository when `None`.
    pub scope: Option<PathBuf>,
    /// The revision compared with `rev`.
    pub base: String,
    /// The revision shown, or the work tree when `None`.
    pub rev: Option<String>,
    /// Names `base..rev` in titles instead, e.g. for a proposed patch.
    pub label: Option<String>,
    /// The commit shown, when `base` is `rev`'s parent, or nothing for a first commit: titles name it by its hash and subject.
    pub commit: Option<detente_core::git::Commit>,
    /// Whether the commit's message is shown above its diff.
    message_shown: bool,
    /// Whether what is said of the commit on GitHub is shown, and that of each it was read for.
    talk_shown: bool,
    talks: std::collections::HashMap<String, Entity<CommitTalk>>,
    /// The URL of the repository on GitHub, once the message was shown.
    on_github: Option<String>,
    /// Whether the commit beside it is being read, to show in its place.
    stepping: bool,
    /// Whether `base` is the snapshot the work tree was last marked reviewed as, which it then
    /// follows ([`Read::since_reviewed`]).
    pub since_reviewed: bool,
    /// What the last definition search found (REVIEW-8), shown in the status bar.
    pub status: Option<String>,
    /// The name being searched for, while a definition or reference search runs.
    pub searching: Option<String>,
    /// Counts the definition and reference searches asked for: an answer to one that a later
    /// one replaced is dropped.
    pub(crate) definitions_asked: u64,
    /// The work tree language server's diagnostics on the shown file's rows (NAVIGA-10).
    pub problems: Vec<RowProblem>,
    /// The errors and warnings of the changed files, once a language server runs.
    pub file_problems: crate::lsp::FileProblems,
    /// The file and the server's count of publications `problems` are from.
    problems_from: Option<(PathBuf, u64)>,
    /// The file this view opened in its language server, which it closes there when it shows
    /// another or is gone.
    lsp_opened: Option<(PathBuf, PathBuf)>,
    /// Whether [`DiffView::poll_server`] runs.
    polls_server: bool,
    /// The images read.
    pictures: images::Pictures,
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
    /// How many of the first `items` are about the whole file.
    file_items: usize,
    /// The diff computed of the file after the shown one ([`ahead`]).
    ahead: Option<ahead::Ahead>,
    /// Rows of the shown diff that are not folded though away from any change.
    unfolded: Vec<Range<usize>>,
    /// Where a file goes to when it is the one shown next.
    reloading: Option<again::Again>,
    /// The shown work tree file's stamp when its diff was computed.
    shown_stamp: Stamp,
    /// Whether a check of the work tree, or of the revisions, is out.
    checking: bool,
    /// Whether the user asked for one, to say when it is done.
    check_asked: bool,
    /// What the diff is from where the branch left (`main`), when it is.
    fork: Option<String>,
    /// Of a diff between two revisions, what those were and the commits from one to the other.
    between: between::Between,
    /// The last check that left nothing to do, by what it was for.
    settled: Option<Settled<CheckedFor>>,
    /// How long the last check took.
    check_took: std::time::Duration,
    /// How many checks read the work tree in full, for tests.
    #[doc(hidden)]
    pub full_checks: usize,
    /// Why the last check of the work tree failed, so it is said once.
    unfollowed: Option<String>,
    /// The file shown when nothing was changed any more: shown again once it is.
    emptied: Option<PathBuf>,
    lines: ListState,
    /// The items the list drawn was told have an open box for text ([`DiffView::tell_boxes`]).
    told: Vec<(usize, FocusHandle)>,
    highlighter: SyntaxHighlighter,
    focus: FocusHandle,
    list: UniformListScrollHandle,
    /// The pull request the diff is of (REVIEW-1), from its merge base to its head.
    pub pull: Option<PullRequest>,
    /// What is kept for `pull`: its threads, replies, review, and polling.
    pub pr: PullViewState,
    /// Whether a reply, comment, or review is being sent.
    pub sending: bool,
    /// The review whose submitting got no answer, until a read of the pull request has it or
    /// the user sends another.
    sent_review: Option<review::SentReview>,
    /// Whether deleting the head branch of the merged pull request is asked about.
    deleting_branch: bool,
    /// The notice of something done, and what takes it away after a while
    /// ([`DiffView::say_done`]).
    notice_leaves: Option<(String, Task<()>)>,
    /// Where a selection of rows started; the rows from it to the cursor are selected.
    anchor: Option<usize>,
    /// When text within lines is selected rather than whole rows: the byte of the anchor
    /// row's line it starts at, and the byte of the cursor row's line it ends at.
    columns: Option<(usize, usize)>,
    /// The byte of the cursor row's line the caret is at, once a click or a key placed it.
    caret: Option<usize>,
    /// What was typed of a vim command.
    typed: motions::Typed,
    /// Where the mouse button went down, while it is down.
    press: Option<Press>,
    /// Whether the mouse moved to other text since its button went down.
    dragged: bool,
    /// What is shown over the rows of an identifier.
    glance: glance::Glance,
    /// Lines highlighted while a tour step shows them (AGENT-5).
    pub marks: Vec<Mark>,
    /// The text of the new version the lines of each of them are of, and where they were in others,
    /// by its id.
    marked_in: HashMap<u64, (Version, Trail)>,
    /// The texts of the work tree's files that the lines of [`DiffView::for_agent`] are of.
    noted_in: HashMap<PathBuf, Version>,
    /// The bookmarks shown.
    pub(crate) bookmarks: crate::bookmarks::Shown,
    /// The rows the new comment box is on; empty for a comment on the whole file.
    pub drafting: Option<Range<usize>>,
    /// The lines its box was opened on last (`src/a.rs:12`).
    pub(crate) draft_on: String,
    /// The same, to open it on them again.
    draft_at: Option<CommentOn>,
    draft: Entity<TextareaState>,
    /// What the last change sent to GitHub did, when it is worth saying.
    pub notice: Option<String>,
    /// The box the file list's filter is typed in (REVIEW-3).
    pub filter: Entity<InputState>,
    /// Folded files (generated or large) whose diff is shown on request; the others show a
    /// placeholder (REVIEW-3).
    pub shown_folded: HashSet<PathBuf>,
    /// Whether the shown file's diff was folded, not computed.
    pub skipped: bool,
    /// Whether the file list is a tree of directories.
    pub tree: bool,
    /// Whether the old and new versions are shown side by side.
    pub split: bool,
    /// How much of the header and the status bar there is room for.
    room: Room,
    /// Whether lines that differ only in whitespace are left out of the diff.
    pub ignore_whitespace: bool,
    /// Side by side, whether the cursor last stepped in the new version's column: a row in
    /// both columns keeps it.
    on_right: bool,
    /// The tree's directories whose files are hidden.
    pub collapsed_dirs: HashSet<PathBuf>,
    /// The files of a work tree diff marked viewed ([`local_viewed`]).
    viewed_marks: local_viewed::Marks,
    /// The base whose marks, and hunks read, are about to be written to disk.
    keeping_marks: Option<String>,
    /// The hunks marked read ([`read_hunks`]), and the rows of the shown file's.
    read_marks: read_hunks::Marks,
    read_rows: Vec<Range<usize>>,
    /// What the diff moves ([`moved`]), and the shown file's part in it.
    pub moves: Vec<detente_core::moved::Moved>,
    moved: moved::MovedRows,
    finding_moves: Task<()>,
    owned: owners::Owned,
    /// Comments sent to the agent that it has not read yet.
    pub for_agent: Vec<AgentNote>,
    /// The find bar and what it found in the shown file.
    pub find: FindState,
    /// The declarations of the shown diff: a fold names the one the change after it is in.
    pub declarations: InDiff,
    /// Where to go in the file of this index once it shows.
    landing: Option<(usize, declarations::Landing)>,
    /// The shown file's language and line ending, for the status bar.
    pub kind: crate::chrome::FileKind,
    /// Whether the shown file's diff was computed, or was found to fold.
    loaded: bool,
    /// How wide tabs show: the `tab_width` setting when last drawn.
    tab_width: usize,
    /// The name at the caret when last drawn, whose places are filled when there are others.
    occurring: Option<String>,
    /// Set while every file shows in one scroll ([`all`]); the shown file is the one the cursor
    /// is in.
    all: Option<all::AllFiles>,
    /// What a work tree diff knows of the index ([`staging`]).
    pub staging: StagingState,
}

/// Where the mouse button went down on a diff's rows.
#[derive(Clone, Copy)]
struct Press {
    row: usize,
    /// The byte of the row's line it was on.
    at: usize,
    /// Whether it was left of the line's text, on its numbers: whole rows are selected from
    /// there, not text.
    gutter: bool,
}

/// The height of a row of the file list.
const ROW: Pixels = px(24.);

/// The least room a file's folder is shown in, beside its name: with less, only `...` would be.
const LEAST_DIR: Pixels = px(28.);

/// A row of the file list: full width, indented `depth` levels, rounded, filled under the mouse.
fn list_row(id: impl Into<gpui::ElementId>, depth: usize, cx: &App) -> gpui::Stateful<gpui::Div> {
    let hover = cx.theme().list_hover;
    h_flex()
        .id(id)
        .w_full()
        .h(ROW)
        .gap_1p5()
        .pl(px(8. + 14. * depth as f32))
        .pr_1()
        .rounded_sm()
        .cursor_pointer()
        .hover(move |d| d.bg(hover))
}

/// Whether file list filter `filter` matches `path`, whose code owners are `owners`, ignoring case.
/// Each word of the filter must match: `*.ext` by the file's extension, `@name` by an owner too,
/// anything else as a substring of the path; a word starting with `!` must not match.
pub fn filter_matches(filter: &str, path: &Path, owners: &[String]) -> bool {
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
            _ => {
                // `@web` is `@octo/web` too.
                let owned = |name| owners.iter().any(|o| o.to_lowercase().contains(name));
                path.contains(word) || word.strip_prefix('@').is_some_and(owned)
            }
        };
        matched != negated
    })
}

/// Bytes past which a file's diff is folded until asked for: either side that large.
pub const LARGE_BYTES: usize = 1 << 20;

/// The narrowest the diff's rows get while the file list and a side panel shrink to make
/// room.
const DIFF_MIN_WIDTH: f32 = 360.;

/// How much the header and the status bar say, by the width of the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Room {
    /// Everything.
    Wide,
    /// Buttons without their labels.
    Narrow,
    /// Only what the file list and the menus do not have.
    Least,
}

impl Room {
    fn of(width: Pixels) -> Room {
        match f32::from(width) {
            width if width < 500. => Room::Least,
            width if width < 680. => Room::Narrow,
            _ => Room::Wide,
        }
    }
}

/// The space between a row's gutter and its text.
const TEXT_INSET: Pixels = px(8.);

/// Changed lines past which a file's diff is folded until asked for.
pub const LARGE_LINES: usize = 5_000;

/// How a file's diff is computed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Compute {
    /// A side over [`LARGE_BYTES`] gives `None` instead, without diffing.
    pub limit: bool,
    /// Lines that differ only in whitespace are the same (`Diff::lines_ignoring_whitespace`).
    pub ignore_whitespace: bool,
}

/// The diff of `path` from `base`, where it was at `from` when renamed, to `rev` (the work tree
/// when `None`). A file missing on one side diffs as empty there.
pub fn compute(
    repo: &Repo,
    path: &Path,
    from: Option<&Path>,
    base: &str,
    rev: Option<&str>,
    how: Compute,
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
        (Err(error), _) | (_, Err(error)) if error.message == NOT_TEXT => {
            Err("not UTF-8 text, diff not shown".into())
        }
        // No text of a submodule can be read: the commits it was and is at are its change.
        (Err(_), Err(error)) => match repo.submodule_change(base, rev, path) {
            Ok(Some((old, new))) => Ok(Some(Diff::lines(&old, &new))),
            _ => Err(error.to_string()),
        },
        (old, new) => {
            let (old, new) = (old.unwrap_or_default(), new.unwrap_or_default());
            if how.limit && old.len().max(new.len()) > LARGE_BYTES {
                return Ok(None);
            }
            Ok(Some(match how.ignore_whitespace {
                true => Diff::lines_ignoring_whitespace(&old, &new),
                false => Diff::lines(&old, &new),
            }))
        }
    }
}

/// A file's diff ready to show: with its text parsed for highlighting and its changed words
/// found, which take long enough on a large file to do where the diff is computed.
pub struct Prepared {
    diff: Diff,
    highlighter: SyntaxHighlighter,
    words: Vec<Vec<Range<usize>>>,
    kind: crate::chrome::FileKind,
    declarations: InDiff,
}

impl Prepared {
    /// What `computed` has, or an empty diff and the error it has instead.
    fn or_empty(computed: Result<Option<Prepared>, String>) -> (Prepared, Option<String>) {
        let empty = || Prepared {
            diff: Diff::default(),
            highlighter: SyntaxHighlighter::new("text"),
            words: Vec::new(),
            kind: Default::default(),
            declarations: InDiff::default(),
        };
        match computed {
            Ok(prepared) => (prepared.unwrap_or_else(empty), None),
            Err(error) => (empty(), Some(error)),
        }
    }

    /// Prepares `diff`, of file `path`.
    pub fn new(path: &Path, diff: Diff) -> Self {
        let language = crate::language_for(path, &diff.text);
        // The text is parsed for highlighting and each version for its declarations, at once.
        let (highlighter, words, declarations) = std::thread::scope(|scope| {
            let read = scope.spawn(|| {
                (
                    diff.words(),
                    detente_core::declarations::in_diff(path, &diff),
                )
            });
            let mut highlighter = SyntaxHighlighter::new(language.unwrap_or("text"));
            highlighter.update(None, &ropey::Rope::from_str(&diff.text), None);
            let (words, declarations) = read.join().unwrap_or_default();
            (highlighter, words, declarations)
        });
        let kind = crate::chrome::FileKind {
            language: crate::language_name(language),
            crlf: diff.crlf,
        };
        Prepared {
            declarations,
            diff,
            highlighter,
            words,
            kind,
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
    how: Compute,
) -> Computed {
    // The stamp first: a file written while it is read is then one that changed since.
    let folded = Computed::folded(repo, path, rev);
    let diff = compute(repo, path, from, base, rev, how);
    Computed {
        diff: diff.map(|diff| diff.map(|diff| Prepared::new(path, diff))),
        ..folded
    }
}

/// A file's diff, `None` when it is folded, or why there is none.
struct Computed {
    diff: Result<Option<Prepared>, String>,
    /// The work tree file's stamp from before it was read; `None` between revisions.
    stamp: Stamp,
}

impl Computed {
    /// Of a file whose diff is not computed.
    fn folded(repo: &Repo, path: &Path, rev: Option<&str>) -> Computed {
        let work = || stamp(&repo.root().join(path));
        Computed {
            diff: Ok(None),
            stamp: rev.is_none().then(work).flatten(),
        }
    }
}

/// Whether `file`'s diff is folded without computing it: binary, or generated, left out of diffs,
/// or with more changed lines than [`LARGE_LINES`] and not in `shown`.
fn folds_unseen(file: &Changed, shown: &HashSet<PathBuf>) -> bool {
    file.binary
        || !shown.contains(&file.path)
            && (file.generated || file.left_out || file.additions + file.deletions > LARGE_LINES)
}

/// A diff's changed files and its first file's diff, read before it shows, off the UI thread.
pub struct Read {
    pub files: Vec<Changed>,
    /// Whether they are the work tree's changes since it was last marked reviewed.
    pub since_reviewed: bool,
    /// The base they are changed from: where `fork` was left when there is one.
    base: String,
    /// What the base was asked for as with `...` after it.
    fork: Option<String>,
    /// `None` when only the files were listed.
    first: Option<Computed>,
    /// Of a diff between two revisions, what those were when it was read.
    between: between::Between,
}

impl Read {
    /// [`Read::new`], listing the files only: for a view that already shows one of them.
    pub fn listed(
        repo: &Repo,
        base: &str,
        rev: Option<&str>,
        scope: Option<&Path>,
    ) -> Result<Read, String> {
        let since_reviewed = is_last_review(repo, base, rev);
        let files = changed_since(repo, base, rev, scope, since_reviewed)?;
        Ok(Read {
            files,
            since_reviewed,
            base: base.to_owned(),
            fork: None,
            first: None,
            between: Default::default(),
        })
    }

    /// The same without the first file's diff.
    fn list(&self) -> Read {
        Read {
            files: self.files.clone(),
            since_reviewed: self.since_reviewed,
            base: self.base.clone(),
            fork: self.fork.clone(),
            first: None,
            between: self.between.clone(),
        }
    }

    /// Lists the files changed from `base` to `rev` within `scope`, refusing when there are
    /// none, and diffs the first.
    pub fn new(
        repo: &Repo,
        base: &str,
        rev: Option<&str>,
        scope: Option<&Path>,
    ) -> Result<Read, String> {
        let fork = base.strip_suffix("...");
        let left = match fork {
            Some(_) => crate::instance::diff_base(repo, Some(base.to_owned()), rev)?,
            None => base.to_owned(),
        };
        let base = left.as_str();
        let since_reviewed = fork.is_none() && is_last_review(repo, base, rev);
        let between = between::Between::read(repo, base, fork, rev, scope);
        let files = changed_since(repo, base, rev, scope, since_reviewed)?;
        let first = match files.first() {
            Some(file) if !folds_unseen(file, &HashSet::new()) => {
                let how = Compute {
                    limit: true,
                    ignore_whitespace: false,
                };
                compute_prepared(repo, &file.path, file.from.as_deref(), base, rev, how)
            }
            Some(file) => Computed::folded(repo, &file.path, rev),
            None => Computed::folded(repo, Path::new(""), rev),
        };
        Ok(Read {
            files,
            since_reviewed,
            fork: fork.map(str::to_owned),
            base: left,
            first: Some(first),
            between,
        })
    }
}

/// Whether a diff from `base` to `rev` is of the work tree since it was last marked reviewed
/// (WORKSP-9).
fn is_last_review(repo: &Repo, base: &str, rev: Option<&str>) -> bool {
    // Only a whole hash is one, so other diffs do not ask git.
    rev.is_none()
        && base.len() >= 40
        && base.bytes().all(|b| b.is_ascii_hexdigit())
        && repo.last_reviewed().as_deref() == Some(base)
}

/// The files changed from `base` to `rev` within `scope`, refusing when there are none.
pub fn changed(
    repo: &Repo,
    base: &str,
    rev: Option<&str>,
    scope: Option<&Path>,
) -> Result<Vec<Changed>, String> {
    changed_since(repo, base, rev, scope, false)
}

/// [`changed`], saying that `base` is the last review when it is (`reviewed`).
fn changed_since(
    repo: &Repo,
    base: &str,
    rev: Option<&str>,
    scope: Option<&Path>,
    reviewed: bool,
) -> Result<Vec<Changed>, String> {
    let files = repo.changed(base, rev, scope).map_err(|e| e.to_string())?;
    if files.is_empty() {
        let within = scope
            .map(|s| format!(" in {}", s.display()))
            .unwrap_or_default();
        if reviewed {
            return Err(format!("nothing changed{within} since the last review"));
        }
        if let Some(rev) = rev.filter(|rev| detente_core::git::is_parent_of(base, rev)) {
            return Err(format!("{} changed nothing{within}", crate::short_rev(rev)));
        }
        return Err(format!(
            "nothing changed from {} to {}{within}",
            crate::short_rev(base),
            rev.map_or("the work tree".into(), crate::short_rev)
        ));
    }
    Ok(files)
}

/// What a diff of the work tree from `base` is from now, once the branch checked out has its first
/// commit, or has none any more, when git `failed` to read it.
fn head_moved(repo: &Repo, base: &str, failed: bool) -> Option<String> {
    let has_head = || repo.has_commit("HEAD");
    match base {
        "HEAD" => (failed && !has_head()).then(|| repo.empty_tree()),
        base if detente_core::history::is_empty_tree(base) => has_head().then(|| "HEAD".into()),
        _ => None,
    }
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

    /// A view of what `read` read, changed to `rev` within `scope` in `repo`.
    pub fn with_read(
        repo: Repo,
        scope: Option<PathBuf>,
        rev: Option<String>,
        read: Read,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let since_reviewed = read.since_reviewed;
        let (base, files) = (read.base, read.files);
        let mut view = Self::build(repo, scope, base, rev, files, read.first, window, cx);
        view.since_reviewed = since_reviewed;
        view.between = read.between;
        view.take_fork(read.fork, cx);
        view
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
        first: Option<Computed>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let key = between::marks_key(&base, rev.as_deref());
        let viewed_marks = local_viewed::marks(repo.root(), &key, cx);
        let read_marks = read_hunks::of_tree(repo.root(), &key, cx);
        let commit = rev
            .as_deref()
            .filter(|rev| {
                // A first commit has no parent: what it changed is from nothing.
                detente_core::git::is_parent_of(&base, rev)
                    || (detente_core::history::is_empty_tree(&base)
                        && !repo.has_commit(&format!("{rev}^")))
            })
            .and_then(|rev| repo.commit(rev));
        let mut view = DiffView {
            commit,
            message_shown: false,
            talk_shown: false,
            talks: Default::default(),
            on_github: None,
            glance: glance::Glance::new(cx),
            stepping: false,
            since_reviewed: false,
            repo,
            in_front: std::cell::Cell::new(true),
            window_says: false,
            scope,
            base,
            rev,
            files,
            selected: 0,
            loading: None,
            ahead: None,
            diff: Diff::default(),
            words: Vec::new(),
            unfolded: Vec::new(),
            reloading: None,
            fork: None,
            between: Default::default(),
            check_asked: false,
            shown_stamp: None,
            checking: false,
            settled: None,
            check_took: std::time::Duration::ZERO,
            full_checks: 0,
            unfollowed: None,
            emptied: None,
            error: None,
            cursor: 0,
            items: Vec::new(),
            item_of_row: Vec::new(),
            file_items: 0,
            lines: ListState::new(0, ListAlignment::Top, px(400.)),
            told: Vec::new(),
            highlighter: SyntaxHighlighter::new("text"),
            focus: cx.focus_handle(),
            list: UniformListScrollHandle::new(),
            pull: None,
            pr: PullViewState::new(window, cx),
            label: None,
            status: None,
            definitions_asked: 0,
            searching: None,
            sending: false,
            sent_review: None,
            deleting_branch: false,
            notice_leaves: None,
            anchor: None,
            columns: None,
            caret: None,
            typed: Default::default(),
            press: None,
            dragged: false,
            marks: Vec::new(),
            marked_in: HashMap::new(),
            noted_in: HashMap::new(),
            bookmarks: Default::default(),
            drafting: None,
            draft_on: String::new(),
            draft_at: None,
            draft: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(4, 16)
                    .placeholder("Comment on these lines")
            }),
            notice: None,
            filter: cx
                .new(|cx| InputState::new(window, cx).placeholder("Filter: path, *.rs, !test")),
            shown_folded: HashSet::new(),
            skipped: false,
            tree: false,
            split: opens_split(cx),
            room: Room::Wide,
            ignore_whitespace: false,
            on_right: false,
            collapsed_dirs: HashSet::new(),
            problems: Vec::new(),
            file_problems: Default::default(),
            problems_from: None,
            lsp_opened: None,
            polls_server: false,
            pictures: Default::default(),
            viewed_marks,
            keeping_marks: None,
            read_marks,
            read_rows: Vec::new(),
            moves: Vec::new(),
            moved: Default::default(),
            finding_moves: Task::ready(()),
            owned: Default::default(),
            for_agent: Vec::new(),
            find: FindState::new(window, cx),
            declarations: InDiff::default(),
            landing: None,
            kind: Default::default(),
            loaded: false,
            tab_width: crate::settings::tab_width(cx),
            occurring: None,
            all: None,
            staging: StagingState::new(window, cx),
        };
        view.follow_scrolling(cx);
        view.find_moves(cx);
        view.find_owners(cx);
        cx.observe(&view.filter, |_, _, cx| cx.notify()).detach();
        Self::watch_count(cx).detach();
        cx.on_release(|this: &mut Self, cx| {
            this.release_images(|_| false, cx);
            this.stop_pull_server(cx);
            // One closed before its diff showed is not complete.
            if let Some(pull) = this
                .pull
                .as_ref()
                .filter(|_| this.pr.opening.is_none() && !this.pr.partial)
            {
                // The whole pull request's base, not that of the commits it was limited to.
                let base = this
                    .pr
                    .full_range
                    .as_ref()
                    .map_or(&this.base, |(base, _)| base);
                remember(this.repo.root(), pull, base, cx);
                keep_copy(pull, base, cx);
                this.note_left(cx);
            }
        })
        .detach();
        view.watch_unsent(cx);
        view.watch_outbox(cx);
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
        cx.subscribe_in(&view.pr.reply, window, move |this, _, event, window, cx| {
            if sent(event) {
                let result = this.send_reply(this.review_pending(), window, cx);
                this.report(result, cx);
            }
        })
        .detach();
        cx.subscribe_in(
            &view.pr.summary,
            window,
            move |this, _, event, window, cx| {
                if sent(event) {
                    this.submit_from_box(this.pr.finish, window, cx);
                }
            },
        )
        .detach();
        // The panel's buttons follow what is typed in it.
        cx.observe(&view.pr.summary, |_, _, cx| cx.notify())
            .detach();
        cx.subscribe_in(&view.draft, window, move |this, _, event, window, cx| {
            if sent(event) {
                let result = this.post_draft(this.review_pending(), window, cx);
                this.report(result, cx);
            }
        })
        .detach();
        cx.subscribe_in(
            &view.pr.comment,
            window,
            move |this, _, event, window, cx| {
                if sent(event) {
                    let result = this.post_comment(window, cx);
                    this.report(result, cx);
                }
            },
        )
        .detach();
        // As do those that close or reopen the pull request with what is typed there.
        cx.observe(&view.pr.comment, |this, comment, cx| {
            this.pr.closing_with &= !comment.read(cx).value().trim().is_empty();
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&view.pr.edit, window, move |this, _, event, window, cx| {
            if sent(event) {
                let result = this.save_edit(window, cx);
                this.report(result, cx);
            }
        })
        .detach();
        let save_pull = move |this: &mut Self,
                              event: &InputEvent,
                              window: &mut Window,
                              cx: &mut Context<Self>| {
            if sent(event) {
                let result = this.save_pull_edit(window, cx);
                this.report(result, cx);
            }
        };
        cx.subscribe_in(
            &view.pr.pull_title,
            window,
            move |this, _, event, window, cx| save_pull(this, event, window, cx),
        )
        .detach();
        cx.subscribe_in(
            &view.pr.pull_description,
            window,
            move |this, _, event, window, cx| save_pull(this, event, window, cx),
        )
        .detach();
        if view.rev.is_none() {
            view.polls_server = true;
            view.poll_server(cx);
        }
        if view.rev.is_none() || view.between() {
            cx.spawn_in(window, async move |this, cx| {
                let mut wait = WORK_TREE_POLL;
                loop {
                    cx.background_executor().timer(wait).await;
                    let next = this.update_in(cx, |this, window, cx| {
                        let between = this.between();
                        match this.in_front.get() {
                            true if between => this.follow_revisions(window, cx),
                            true => this.follow_work_tree(window, cx),
                            false => {}
                        }
                        // A pull request's, or a patch's, is not followed so.
                        let follows = between || this.rev.is_none();
                        follows.then(|| looks::rest(this.check_took, WORK_TREE_POLL))
                    });
                    let Ok(Some(next)) = next else {
                        break;
                    };
                    wait = next;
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
        if crate::settings::settings(cx).diff.all_files {
            view.toggle_all_files(cx);
        }
        view.read_staging(window, cx);
        view
    }

    /// Lists the shown diff's rows with the threads after the rows they end on, scrolled to the
    /// top: for a newly shown diff. [`Self::lay_out`] keeps the scroll position's row.
    fn lay_out_from_top(&mut self) {
        self.list_items();
        self.tell_list();
    }

    /// Makes `items` of the shown diff, without telling the list drawn.
    fn list_items(&mut self) {
        self.find_moved_rows();
        let mut after: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut outdated = Vec::new();
        let mut on_file = Vec::new();
        self.pr.thread_rows.clear();
        for (i, rows) in self.threads() {
            match rows {
                Some(rows) => {
                    self.pr.thread_rows.push((rows.start, i));
                    after.entry(rows.end - 1).or_default().push(i);
                }
                None if self.pull.as_ref().is_some_and(|p| p.threads[i].file) => on_file.push(i),
                None => outdated.push(i),
            }
        }
        self.items.clear();
        self.item_of_row.clear();
        // What is on the whole file comes first.
        if !on_file.is_empty() {
            self.items.push(Item::Threads(on_file));
        }
        if self.drafting.as_ref().is_some_and(Range::is_empty) {
            self.items.push(Item::Draft);
        }
        self.file_items = self.items.len();
        let draft_after = (self.drafting.as_ref())
            .filter(|rows| !rows.is_empty())
            .map(|rows| rows.end - 1);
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
            let of = note.of == self.compares();
            if !of || note.path != self.path() {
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
                    if let Some((index, was)) = self.block_at(row) {
                        self.items.push(Item::Moved(index, was));
                    }
                }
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
        if let Some(text) = self.new_text(&mark.path) {
            let text = Version::of(text);
            self.marked_in.insert(mark.id, (text, Trail::default()));
        }
        self.marks.push(mark);
        self.lay_out();
        cx.notify();
    }

    /// Removes the highlights `gone` matches, returning how many.
    pub fn remove_marks(&mut self, gone: impl Fn(&Mark) -> bool, cx: &mut Context<Self>) -> usize {
        let before = self.marks.len();
        self.marks.retain(|m| !gone(m));
        (self.marked_in).retain(|id, _| self.marks.iter().any(|m| m.id == *id));
        self.lay_out();
        cx.notify();
        before - self.marks.len()
    }

    /// Lays the list out again with what is at the top of the view kept there.
    pub(crate) fn lay_out(&mut self) {
        self.lay_out_at(self.top());
    }

    /// Scrolls to item `item` once the list has measured it, two frames on.
    fn reveal_item_later(&self, item: usize, window: &mut Window) {
        let lines = self.lines.clone();
        let item = self.first_item().unwrap_or(0) + item;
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
        let (Some(&item), Some(first)) = (self.item_of_row.get(row), self.first_item()) else {
            return;
        };
        let item = first + item;
        // Not under the header kept at the top.
        if self.all.is_some() && item < self.lines.logical_scroll_top().item_ix + UNDER_HEADER {
            self.lines.scroll_to(ListOffset {
                item_ix: item.saturating_sub(UNDER_HEADER).max(first - 1),
                offset_in_item: px(0.),
            });
            return;
        }
        if self.lines.bounds_for_item(item).is_some() {
            self.lines.scroll_to_reveal_item(item);
        } else {
            self.lines.scroll_to(ListOffset {
                item_ix: item.saturating_sub(CONTEXT_ABOVE),
                offset_in_item: px(0.),
            });
        }
    }

    /// The changed rows from `row` to the end of its change, or it alone when it did not change.
    fn change_from(&self, row: usize) -> Range<usize> {
        let changed = |row: &&Row| !matches!(row, Row::Same { .. });
        let rows = self.diff.rows.iter().skip(row).take_while(changed).count();
        row..row + rows.max(1)
    }

    /// The items of the rows `rows` and of what is under their last one: its threads, notes, and
    /// boxes.
    fn items_of(&self, rows: &Range<usize>) -> Option<Range<usize>> {
        let of_rows = self.item_of_row.get(rows.clone())?;
        let (first, last) = (*of_rows.iter().min()?, *of_rows.iter().max()?);
        let under = self.items.iter().skip(last + 1);
        let under = under.take_while(|item| !item.is_of_rows()).count();
        Some(first..last + 1 + under)
    }

    /// Whether the rows `rows` and what is under their last one are all in view.
    fn in_view(&self, rows: &Range<usize>) -> bool {
        let (Some(first), Some(items)) = (self.first_item(), self.items_of(rows)) else {
            return false;
        };
        let bounds = |item| self.lines.bounds_for_item(first + item);
        let (Some(top), Some(bottom)) = (bounds(items.start), bounds(items.end - 1)) else {
            return false;
        };
        let view = self.lines.viewport_bounds();
        top.top() >= view.top() && bottom.bottom() <= view.bottom()
    }

    /// Moves the cursor to the first of the rows `rows`, for a step or a jump there. Unless they
    /// and what is under them are all in view already, it is drawn near the view's top, for them
    /// to be.
    fn jump_to(&mut self, rows: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let in_view = self.in_view(&rows);
        self.move_to(rows.start, window, cx);
        if in_view {
            return;
        }
        let item = self.item_of_row.get(self.cursor).copied();
        let (Some(first), Some(item)) = (self.first_item(), item) else {
            return;
        };
        let covered = if self.all.is_some() { UNDER_HEADER } else { 0 };
        let above = (self.items[..item].iter().rev().enumerate())
            .take(CONTEXT_ABOVE)
            // What is under a row can be higher than the view.
            .take_while(|(i, item)| *i < covered || item.is_of_rows())
            .count();
        self.lines.scroll_to(ListOffset {
            item_ix: (first + item - above).max(first.saturating_sub(1)),
            offset_in_item: px(0.),
        });
    }

    /// Where the cursor's row is drawn, from the view's top, if it is in view.
    fn cursor_bounds(&self) -> Option<Bounds<Pixels>> {
        let item = self.first_item()? + self.item_of_row.get(self.cursor)?;
        let (row, view) = (
            self.lines.bounds_for_item(item)?,
            self.lines.viewport_bounds(),
        );
        let seen = row.bottom() > view.top() && row.top() < view.bottom();
        seen.then(|| row - view.origin)
    }

    /// Scrolls the cursor's row to where it was drawn, at `was` ([`Self::cursor_bounds`]), after the
    /// list was laid out again. The items above it count as rows as high as it, until they are
    /// measured two frames on.
    fn put_cursor_at(&self, was: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(first), Some(&item)) = (self.first_item(), self.item_of_row.get(self.cursor))
        else {
            return;
        };
        let above = (was.top() / was.size.height).max(0.).ceil();
        let (item_ix, offset_in_item) = match (first + item).checked_sub(above as usize) {
            Some(item_ix) => (item_ix, was.size.height * above - was.top().max(px(0.))),
            None => (0, px(0.)),
        };
        self.lines.scroll_to(ListOffset {
            item_ix,
            offset_in_item,
        });
        cx.on_next_frame(window, move |_, window, cx| {
            cx.on_next_frame(window, move |this, _, cx| {
                if let Some(row) = this.cursor_bounds() {
                    this.lines.scroll_by(row.top() - was.top());
                    cx.notify();
                }
            });
            cx.notify();
        });
    }

    /// The shown file's path, after the path it was renamed from when it was: `old -> new`.
    pub fn heading(&self) -> String {
        let path = path_text(self.path());
        match self.files.get(self.selected).and_then(|f| f.from.as_ref()) {
            Some(from) => format!("{} -> {path}", path_text(from)),
            None => path,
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
    /// keeping its place. Read off the UI thread. One between two revisions is checked for
    /// those being other commits.
    pub fn check_work_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.between() {
            true => self.follow_revisions(window, cx),
            false => self.check_unless(None, window, cx),
        }
    }

    /// As [`Self::check_work_tree`], unless the work tree is as the last check left it.
    fn follow_work_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let settled = self.settled.as_ref();
        let pulse = settled.and_then(|settled| settled.pulse_for(&self.checked_for(), now));
        self.check_unless(pulse, window, cx);
    }

    /// What a check now is for.
    fn checked_for(&self) -> CheckedFor {
        CheckedFor {
            shown: self.path().to_path_buf(),
            base: self.base.clone(),
            staging: self.staging_turn(),
        }
    }

    /// [`Self::check_work_tree`], unless the work tree's pulse is `settled`.
    fn check_unless(
        &mut self,
        settled: Option<Pulse>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Not while a file is being computed to show.
        if self.rev.is_some() || self.checking || self.loading.is_some() {
            return;
        }
        self.checking = true;
        let began = cx.background_executor().now();
        let checked_for = self.checked_for();
        let (repo, base, scope) = (self.repo.clone(), self.base.clone(), self.scope.clone());
        let (follows, fork) = (self.since_reviewed, self.fork.clone());
        let shown = self.path().to_path_buf();
        let marked = self.marked_viewed();
        let others = self.other_stamps();
        let staging = self.staging_wanted();
        let read = cx.background_spawn(async move {
            // Before the rest: what changes while that is read differs from it.
            let mut revs = vec![base.as_str()];
            revs.extend(follows.then_some(REVIEWED_REF));
            revs.extend(fork.as_deref());
            let pulse = repo.pulse(&revs).ok();
            if settled.is_some() && pulse == settled {
                return None;
            }
            let staged = staging.map(|wanted| staging::read(&repo, &wanted));
            // Marked reviewed again, here or by an agent: the diff starts over from there.
            let mut again =
                (follows.then(|| repo.last_reviewed()).flatten()).filter(|at| *at != base);
            // Where the branch left the other is elsewhere once it is rebased, or has that.
            if let Some(fork) = &fork {
                let left = repo.merge_base(fork, "HEAD").ok();
                again = left.filter(|left| *left != base);
            }
            let from = |base: &str| repo.changed(base, None, scope.as_deref());
            let mut files = from(again.as_ref().unwrap_or(&base));
            if let Some(now) = head_moved(&repo, &base, files.is_err()) {
                files = from(&now);
                again = Some(now);
            }
            let files = files.map_err(|error| error.to_string());
            let found = local_viewed::compare(&repo, None, marked);
            let edited: Vec<PathBuf> = (others.into_iter())
                .filter(|(path, was)| stamp(&repo.root().join(path)) != *was)
                .map(|(path, _)| path)
                .collect();
            let stamp = stamp(&repo.root().join(&shown));
            Some((pulse, again, files, stamp, shown, found, edited, staged))
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.checking = false;
                let now = cx.background_executor().now();
                this.check_took = now.saturating_duration_since(began);
                this.say_checked(cx);
                let Some((pulse, again, files, stamp, shown, found, edited, staged)) = read else {
                    return;
                };
                this.full_checks += 1;
                this.settled = None;
                let mut still = found.is_empty() && edited.is_empty();
                this.others_edited(&edited, cx);
                this.took_marked(found, cx);
                if let Some(staged) = staged {
                    still &= this.took_staging(staged, window, cx);
                }
                if let Some(base) = again {
                    return this.start_from(base, files, window, cx);
                }
                still &= this.took_work_tree(files, stamp, &shown, window, cx);
                let pulse = pulse.filter(|_| still);
                this.settled = pulse.map(|pulse| Settled::new(pulse, checked_for, now));
            });
        })
        .detach();
    }

    /// Shows `files`, what changed from `base`: the snapshot made when the work tree was marked
    /// reviewed again, or see [`head_moved`].
    pub(crate) fn start_from(
        &mut self,
        base: String,
        files: Result<Vec<Changed>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let files = match files {
            Ok(files) if self.held_open(&files) => return,
            Ok(files) => files,
            Err(error) => return self.fail(error, cx),
        };
        self.base = base;
        self.take_local_marks(cx);
        self.show_files(files, window, cx);
    }

    /// Whether a comment is being written on the shown file and that is not among `files`, those
    /// changed now: it stays until the box is closed, and the check after that sees it again.
    fn held_open(&self, files: &[Changed]) -> bool {
        self.drafting.is_some() && !files.iter().any(|file| file.path == self.path())
    }

    /// Shows `files`, the changed files listed again, or that nothing changed.
    fn show_files(&mut self, files: Vec<Changed>, window: &mut Window, cx: &mut Context<Self>) {
        if !files.is_empty() {
            return self.reload_with(files, window, cx);
        }
        if !self.files.is_empty() {
            self.emptied = Some(self.path().to_path_buf());
        }
        self.loading = None;
        self.files = files;
        self.selected = 0;
        self.files_listed(cx);
        self.take_prepared(Prepared::or_empty(Ok(None)).0, None, false);
        self.lay_out_from_top();
        cx.notify();
    }

    /// Shows the changed `files` when they or the shown file, whose stamp is `stamp`, are others
    /// than before. Returns whether they are the same.
    fn took_work_tree(
        &mut self,
        files: Result<Vec<Changed>, String>,
        stamp: Stamp,
        shown: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // Another file was chosen while the work tree was read.
        if self.loading.is_some() || self.path() != shown {
            return false;
        }
        let files = match files {
            Ok(files) if self.held_open(&files) => return false,
            Ok(files) => files,
            Err(error) => {
                // Said once: the diff stays as it was until something changes again.
                if self.unfollowed.as_ref() != Some(&error) {
                    log::info!("{error}");
                    self.notice = Some(error.clone());
                    self.unfollowed = Some(error);
                    cx.notify();
                }
                return false;
            }
        };
        if let Some(gone) = self.unfollowed.take() {
            self.notice.take_if(|notice| *notice == gone);
        }
        // With no file shown the stamp is of none.
        if files == self.files && (files.is_empty() || stamp == self.shown_stamp) {
            self.follow_owners(cx);
            return true;
        }
        self.status = Some("the work tree changed; reloaded".into());
        self.show_files(files, window, cx);
        false
    }

    /// Shows `files`, the changed files listed again, keeping the shown one when it is still
    /// changed.
    pub fn reload_with(
        &mut self,
        files: Vec<Changed>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = match self.files.is_empty() {
            true => self.emptied.take().unwrap_or_default(),
            false => self.path().to_path_buf(),
        };
        // The shown file's place in the new list, until the chosen one shows; none when it is
        // no longer listed, so nothing done meanwhile goes to the file now at its old place.
        let place = |file: &Changed| files.iter().position(|f| f.path == file.path);
        let listed = files.iter().position(|f| f.path == shown);
        // Else the file listed after it, or the last before it.
        let (before, after) = self.files.split_at(self.selected.min(self.files.len()));
        let selected = (listed.or_else(|| after.iter().find_map(place)))
            .or_else(|| before.iter().rev().find_map(place))
            .unwrap_or(0);
        self.reloading = Some((shown, Place::Here));
        self.ahead = None;
        self.files = files;
        self.selected = listed.unwrap_or(self.files.len());
        self.files_listed(cx);
        self.select_later(selected, false, window, cx);
    }

    /// The cursor's line in the old and the new version of the shown file, those it is in.
    fn cursor_lines(&self) -> (Option<usize>, Option<usize>) {
        self.cursor_row().map_or((None, None), again::lines)
    }

    /// Whether `file`'s diff is folded without computing it: generated, left out of diffs, or with
    /// more changed lines than [`LARGE_LINES`], and not shown on request.
    fn folds_unseen(&self, file: &Changed) -> bool {
        folds_unseen(file, &self.shown_folded)
    }

    /// How `file`'s diff is computed in this view.
    fn compute_for(&self, file: &Changed) -> Compute {
        Compute {
            limit: !self.shown_folded.contains(&file.path),
            ignore_whitespace: self.ignore_whitespace,
        }
    }

    /// Diffs with lines that differ only in whitespace left out, or with them again, keeping
    /// the shown file and the cursor's line.
    pub fn toggle_whitespace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ignore_whitespace = !self.ignore_whitespace;
        self.reload_with(self.files.clone(), window, cx);
        cx.notify();
    }

    /// Shows file `index` at its first change.
    pub fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.files.get(index) else {
            return;
        };
        let computed = match self.folds_unseen(file) {
            true => Computed::folded(&self.repo, &file.path, self.rev.as_deref()),
            false => compute_prepared(
                &self.repo,
                &file.path,
                file.from.as_deref(),
                &self.base,
                self.rev.as_deref(),
                self.compute_for(file),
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
        let folds = self.folds_unseen(file);
        if self.show_kept(index, at_last, window, cx) {
            return;
        }
        if let Some(computed) = self.take_ahead(index).filter(|_| !folds) {
            self.show_at(index, computed, at_last, window, cx);
            return;
        }
        let Some(file) = self.files.get(index) else {
            return;
        };
        if folds {
            let computed = Computed::folded(&self.repo, &file.path, self.rev.as_deref());
            self.show(index, computed, window, cx);
            return;
        }
        self.loading = Some(index);
        let how = self.compute_for(file);
        let (repo, path, from) = (self.repo.clone(), file.path.clone(), file.from.clone());
        let (base, rev) = (self.base.clone(), self.rev.clone());
        let wanted = path.clone();
        let computed = cx.background_spawn(async move {
            compute_prepared(&repo, &path, from.as_deref(), &base, rev.as_deref(), how)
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
                this.show_at(index, computed, at_last, window, cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// [`Self::show`], or at the last change when `at_last`.
    fn show_at(
        &mut self,
        index: usize,
        computed: Computed,
        at_last: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show(index, computed, window, cx);
        if at_last && let Some(last) = self.diff.hunks().last().copied() {
            self.jump_to(self.change_from(last), window, cx);
        }
    }

    /// Shows `computed`, the diff of file `index`, at its first change, or where it was
    /// (`reloading`).
    fn show(
        &mut self,
        index: usize,
        computed: Computed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index >= self.files.len() {
            return;
        }
        self.turn_to(index, cx);
        self.loading = None;
        self.sync_all(cx);
        self.shown_stamp = computed.stamp;
        let path = &self.files[index].path;
        let place = (self.reloading.take()).filter(|(again, _)| again == path);
        // One that had no rows to be at shows as it does the first time.
        let place = place
            .map(|(_, place)| place)
            .filter(|place| *place != Place::Here || (self.loaded && !self.diff.rows.is_empty()));
        let here = place == Some(Place::Here);
        let folded = matches!(computed.diff, Ok(None));
        let (prepared, error) = Prepared::or_empty(computed.diff);
        if here && error.is_none() && self.error.is_none() && prepared.diff == self.diff {
            // What is under its rows may be new.
            self.lay_out();
        } else {
            let top = self.top();
            let first = prepared.diff.hunks().first().copied().unwrap_or(0);
            let was = std::mem::take(&mut self.diff);
            self.take_prepared(prepared, error, folded);
            self.bookmarks.replaced();
            self.follow_marks();
            self.find_matches(cx);
            if here && !self.diff.rows.is_empty() {
                self.stay(&was, top, cx);
            } else {
                self.unfolded.clear();
                self.close_draft_kept(cx);
                // Rows selected were those of the text before.
                self.clear_selection(cx);
                self.lay_out_from_top();
                match place.filter(|_| !self.diff.rows.is_empty()) {
                    Some(Place::Line(old, new)) => {
                        self.move_to(again::row_at(&self.diff.rows, old, new), window, cx)
                    }
                    _ => {
                        self.move_to(first, window, cx);
                        self.scroll_to_header();
                    }
                }
            }
        }
        if !here {
            self.reveal_selected(cx);
        }
        self.open_draft_again(cx);
        self.load_images(cx);
        self.find_arrived(window, cx);
        self.land(window, cx);
        self.compute_ahead(cx);
        window.set_window_title(&self.title());
        cx.notify();
    }

    /// Makes file `index` the shown one: its language server is started and the last one's file
    /// closed there. With every file in one scroll, the last one's diff is kept, and this one's
    /// taken up when it was.
    fn turn_to(&mut self, index: usize, cx: &mut Context<Self>) {
        self.take_up(index, cx);
        self.problems.clear();
        self.problems_from = None;
        let path = &self.files[index].path;
        if self.lsp_opened.as_ref().is_some_and(|(_, p)| p != path) {
            self.close_in_server(cx);
        }
        // The file's language server answers its definitions and references (NAVIGA-8).
        self.start_server(cx);
    }

    /// Takes a file's computed diff, or why there is none, as the shown file's.
    fn take_prepared(&mut self, prepared: Prepared, error: Option<String>, folded: bool) {
        self.skipped = folded;
        self.highlighter = prepared.highlighter;
        self.words = prepared.words;
        self.kind = prepared.kind;
        self.diff = prepared.diff;
        self.declarations = prepared.declarations;
        self.error = error;
        self.loaded = true;
        self.find_read();
    }

    /// Closes the new comment box, keeping its text and saying so. Returns whether one was open.
    fn close_draft_kept(&mut self, cx: &App) -> bool {
        let open = self.drafting.take().is_some();
        if open && !self.draft.read(cx).value().trim().is_empty() {
            self.notice = Some(KEPT_DRAFT.into());
        }
        open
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
        if self.pr.opening.is_some() {
            return Err("the pull request's commits are not here yet".into());
        }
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
        if let Some(row) = row {
            self.jump_to(row..row + 1, window, cx);
        } else if let Some(row) = shown.then(first).flatten() {
            self.jump_to(self.change_from(row), window, cx);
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
                let at = lines.to_string();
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
                    .child(div().flex_1().min_w_0().child(crate::markdown::text(
                        ("note-text", id),
                        m.note.as_deref().unwrap_or_default(),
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
                    .child(crate::markdown::text(("for-agent-text", i), &note.body))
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
        self.noted_in.clear();
        self.lay_out();
        cx.notify();
    }

    /// Forgets the comment `body` sent to the agent on `of`, whose message the user took back.
    /// Whether it was one of this view's.
    pub fn forget_agent_note(
        &mut self,
        body: &str,
        of: &detente_core::command::Selected,
        cx: &mut Context<Self>,
    ) -> bool {
        let at = self.for_agent.iter().position(|note| {
            note.body == body && note.path == of.view.path && note.sent == Some(of.lines)
        });
        let Some(at) = at else {
            return false;
        };
        self.for_agent.remove(at);
        self.lay_out();
        cx.notify();
        true
    }

    /// The text of line `line` of the shown file's new version, when the diff shows it.
    pub(crate) fn new_line(&self, line: usize) -> Option<&str> {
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
                let shown = self.shown_offset(text, start)..self.shown_offset(text, end);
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
        self.jump_to(row..row + 1, window, cx);
        Ok(())
    }

    /// Moves the cursor to row `row` (the last when past it) and scrolls to it, clearing the
    /// selection, or with vim's `V` extending it.
    fn move_to(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting() {
            self.anchor = None;
        }
        self.columns = None;
        self.place_cursor(row, window, cx);
    }

    fn place_cursor(&mut self, row: usize, _window: &mut Window, cx: &mut Context<Self>) {
        self.close_hover(cx);
        self.cursor = row.min(self.diff.rows.len().saturating_sub(1));
        // Coming back to its row later is not the same as staying at a thread.
        self.pr.at_thread = None;
        self.stop_following();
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
        let last = self.diff.rows.len().saturating_sub(1);
        // Past the file's end, on into the next file when they are in one scroll.
        let stays = to.min(last) == self.cursor;
        if self.all.is_some() && by != 0 && stays && !self.selecting() {
            return self.step_file_to(by.signum(), by < 0, window, cx);
        }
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
        let first = self.first_item()?;
        let top = self.lines.logical_scroll_top().item_ix;
        let mut rows = Vec::new();
        for (ix, item) in (self.items.iter().enumerate()).skip(top.saturating_sub(first)) {
            if self.lines.item_is_below_viewport(first + ix) != Some(false) {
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
        self.typed.lines = false;
        self.caret = None;
        self.anchor = None;
        self.columns = None;
        cx.notify();
    }

    /// Which of the shown file's changes the cursor is in, or how many there are when it is in
    /// none. `None` without changes, or when the diff is folded.
    pub fn change_place(&self) -> Option<String> {
        let hunks = match self.folded() {
            Some(_) => Vec::new(),
            None => self.diff.hunks(),
        };
        let in_change = !matches!(self.cursor_row()?, Row::Same { .. });
        match (hunks.len(), in_change) {
            (0, _) => None,
            (count, true) => {
                let at = hunks.partition_point(|&start| start <= self.cursor);
                let read = if self.is_read(self.cursor) {
                    ", read"
                } else {
                    ""
                };
                Some(format!("change {at} of {count}{read}"))
            }
            (1, false) => Some("1 change".into()),
            (count, false) => Some(format!("{count} changes")),
        }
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
            Some(row) => self.jump_to(self.change_from(row), window, cx),
            // The rows selected are of one file.
            None if self.selecting() => {}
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
            Some(row) => self.jump_to(self.change_from(row), window, cx),
            None if self.selecting() => {}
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
        if let Some(index) = self.file_by(by, cx) {
            self.select_later(index, at_last, window, cx);
        }
    }

    /// The listed file `by` files after the one being loaded, else the shown one.
    fn file_by(&self, by: isize, cx: &App) -> Option<usize> {
        let listed = self.listed(cx);
        let from = self.loading.unwrap_or(self.selected);
        let to = match listed.iter().position(|i| *i == from) {
            Some(at) => at as isize + by,
            None => {
                let after = listed.iter().filter(|i| **i < from).count() as isize;
                if by > 0 { after + by - 1 } else { after + by }
            }
        };
        usize::try_from(to)
            .ok()
            .and_then(|to| listed.get(to))
            .copied()
    }

    /// Whether the pull request shown has a review pending, which new comments go into.
    fn review_pending(&self) -> bool {
        (self.pull.as_ref()).is_some_and(|p| p.pending_review.is_some())
            || self.waiting_in_review().next().is_some()
    }

    /// Whether closing would lose text written for GitHub and not sent: in a reply, review
    /// summary, or new comment box (open or not), or the conversation's comment box.
    pub fn has_unsent(&self, cx: &App) -> bool {
        let written = |state: &Entity<TextareaState>| !state.read(cx).value().trim().is_empty();
        (self.pr.replying.is_some() && written(&self.pr.reply))
            || written(&self.draft)
            || written(&self.pr.summary)
            || !self.pr.replies.is_empty()
            || written(&self.pr.comment)
            || self.unsaved_edit(cx)
            || self.merge_edited(cx)
            || self.unsaved_pull_edit(cx)
            || self.message_unsent(cx)
            || self.commit_talk_unsent(cx)
    }

    /// Why the shown file's diff is folded, if it is: it is generated, vendored, or a lock
    /// file, text that `.gitattributes` leaves out of diffs, or large (over [`LARGE_LINES`]
    /// changed lines or [`LARGE_BYTES`] on a side), and was not shown on request (REVIEW-3).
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
        } else if file.left_out {
            Some("Left out of diffs by .gitattributes")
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
                let unviewed =
                    !self.pr.unviewed_only || self.viewed(&f.path) != Some(Viewed::Viewed);
                unviewed && filter_matches(&filter, &f.path, self.owners_of(&f.path))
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

    /// Gives the keys to the box of the file list's filter, what it has selected.
    pub(crate) fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
    }

    /// Goes from the filter's box to the diff, showing the first file listed when the shown one
    /// is not.
    fn leave_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let listed = self.listed(cx);
        let shown = self.loading.unwrap_or(self.selected);
        if let Some(first) = listed.first().filter(|_| !listed.contains(&shown)) {
            self.select_later(*first, false, window, cx);
        }
        window.focus(&self.focus, cx);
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
        self.ask_definitions(row, name, at, Ask::Definitions, cx);
    }

    fn ask_definitions(
        &mut self,
        row: usize,
        name: String,
        at: Option<usize>,
        ask: Ask,
        cx: &mut Context<Self>,
    ) {
        let (rev, at) = self.place_of(row, at, cx);
        cx.emit(OpenDefinition { rev, name, ask, at });
    }

    /// Gives the file's language server the shown file when no view opened it there, and
    /// places what it last published for the file on the rows of its lines when that is new
    /// (NAVIGA-10).
    pub fn check_diagnostics(&mut self, cx: &mut Context<Self>) {
        let root = self.server_root(cx);
        if self.file_problems.follow(root.as_deref(), cx) {
            cx.notify();
        }
        let Some(root) = root else {
            return;
        };
        let Some(path) = self.files.get(self.selected).map(|f| f.path.clone()) else {
            return;
        };
        let Some(client) = crate::lsp::running(&root, &path, cx) else {
            let ran = self.problems_from.take().is_some();
            if let Some((again, said)) = crate::lsp::revive(&root, &path, cx)
                && (again || ran)
            {
                self.status = Some(said);
                cx.notify();
            }
            return;
        };
        let file = root.join(&path);
        if !client.is_open(&path)
            && let Ok(text) = std::fs::read_to_string(&file)
        {
            let opened = Some((root, path.clone()));
            if self.lsp_opened != opened {
                self.close_in_server(cx);
                if let Some((root, path)) = &opened {
                    crate::lsp::showing(root, path, cx);
                }
                self.lsp_opened = opened;
            }
            self.problems_from = None;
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
                let length = text.chars().count() as u32;
                let end = match d.range.end.line as usize == line {
                    true => d.range.end.character,
                    false => length,
                };
                let columns = crate::lsp::underlined(d.range.start.character..end, length);
                Some(RowProblem {
                    row,
                    columns: byte(columns.start)..byte(columns.end),
                    severity: d.severity,
                    message: d.message,
                    source: d.source,
                })
            })
            .collect();
        cx.notify();
    }

    /// The diagnostic on the cursor's row: the most severe under the caret, else of the row.
    pub fn problem(&self) -> Option<&RowProblem> {
        let on_row = || self.problems.iter().filter(|p| p.row == self.cursor);
        let rank = |p: &&RowProblem| crate::lsp::severity_rank(p.severity);
        let caret = self.caret().map(|(_, at)| at);
        caret
            .and_then(|at| {
                let under = |p: &&RowProblem| p.columns.contains(&at) || p.columns.end == at;
                on_row().filter(under).min_by_key(rank)
            })
            .or_else(|| on_row().min_by_key(rank))
    }

    /// Goes to the next row with an error or a warning, or the previous one, going around at the
    /// ends. With neither, to a row with another diagnostic.
    pub fn step_problem(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let rows = |at_least: u8| {
            let severe = |p: &&RowProblem| crate::lsp::severity_rank(p.severity) <= at_least;
            let mut rows: Vec<usize> = (self.problems.iter().filter(severe))
                .map(|p| p.row)
                .collect();
            rows.sort_unstable();
            rows.dedup();
            rows
        };
        let mut found = rows(1);
        if found.is_empty() {
            found = rows(u8::MAX);
        }
        let at = self.cursor;
        let next = match forward {
            true => found.iter().find(|&&row| row > at).or(found.first()),
            false => found.iter().rfind(|&&row| row < at).or(found.last()),
        };
        match next {
            Some(&row) => self.jump_to(row..row + 1, window, cx),
            None => {
                self.status = Some(match self.server_root(cx) {
                    Some(root) => crate::lsp::no_problems(&root, " in this file", cx),
                    None => crate::lsp::NONE_READS.into(),
                });
                cx.notify();
            }
        }
    }

    /// Where byte `at` of row `row`'s line is for a language server, when one reads the diff's
    /// new version and the row is in it.
    fn server_place(&self, row: usize, at: usize, cx: &App) -> Option<ServerPlace> {
        let root = self.server_root(cx)?;
        let new = match self.diff.rows.get(row)? {
            Row::Same { new, .. } | Row::Added { new } => *new,
            Row::Removed { .. } => return None,
        };
        let file = self.files.get(self.selected)?;
        Some(ServerPlace {
            root,
            path: file.path.clone(),
            line: new.checked_sub(1)?,
            byte: at,
        })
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

    /// The name at the caret, when the file's diff has it elsewhere too.
    fn occurring_name(&self) -> Option<String> {
        let (line, at) = self.caret().filter(|_| self.columns.is_none())?;
        let (_, name) = detente_core::navigate::word_at(line, at)?;
        let text = &self.diff.text;
        let looked = occurrences::is_name(name) && text.len() <= occurrences::MOST;
        (looked && crate::code::word_matches(text, name).len() > 1).then(|| name.to_owned())
    }

    /// The places in row `row`, as shown, of the name at the caret.
    pub fn occurrences_in_row(&self, row: usize) -> Vec<Range<usize>> {
        let Some(name) = &self.occurring else {
            return Vec::new();
        };
        let line = &self.diff.text[self.diff.spans[row].clone()];
        (crate::code::word_matches(line, name).into_iter())
            .map(|r| self.shown_offset(line, r.start)..self.shown_offset(line, r.end))
            .collect()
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

    /// The web address at the caret, or that of the ticket there.
    fn caret_address(&self) -> Option<String> {
        let (line, at) = self.caret()?;
        let found = detente_core::links::page_at(line, at, &crate::links::tickets());
        found.map(|(_, page)| page)
    }

    /// Asks for the definitions of the identifier at the caret (REVIEW-8), or, with the caret
    /// on none, for the cursor's line in a code view. Opens a web address there.
    pub fn go_to_definition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(url) = self.caret_address() {
            return window.defer(cx, |window, cx| crate::links::go_to(url, window, cx));
        }
        match self.caret_word() {
            Some(name) => {
                let at = self.caret_start();
                self.open_definition(self.cursor, name, at, cx)
            }
            None => {
                self.open_in_code(cx);
            }
        }
    }

    /// Asks for the references to the identifier at the caret, in the revision the cursor's
    /// row is from (REVIEW-8).
    pub fn find_references(&mut self, cx: &mut Context<Self>) {
        self.find(Ask::References, cx);
    }

    /// Asks for what `ask` finds of the identifier at the caret, in the revision the cursor's
    /// row is from.
    pub fn find(&mut self, ask: Ask, cx: &mut Context<Self>) {
        let Some(name) = self.caret_word() else {
            self.status = Some("no identifier at the caret".into());
            cx.notify();
            return;
        };
        let at = self.caret_start();
        self.ask_definitions(self.cursor, name, at, ask, cx);
    }

    /// The cursor's line of the new version (0-based), and its file. `None` on a removed row.
    pub(crate) fn new_line_at_cursor(&self) -> Option<(PathBuf, usize)> {
        let file = self.files.get(self.selected)?;
        match self.diff.rows.get(self.cursor)? {
            Row::Removed { .. } => None,
            Row::Same { new, .. } | Row::Added { new } => Some((file.path.clone(), new - 1)),
        }
    }

    /// Asks the window to show the cursor's line in a code view: of the old version, at the
    /// path it had there, for a removed row, else of the new one. False when there is no line
    /// to show.
    pub fn open_in_code(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(file) = self.files.get(self.selected) else {
            return false;
        };
        let (rev, path, line) = match self.diff.rows.get(self.cursor) {
            Some(Row::Removed { old }) => {
                let path = file.from.as_ref().unwrap_or(&file.path);
                (Some(self.base.clone()), path.clone(), *old)
            }
            Some(Row::Same { new, .. } | Row::Added { new }) => {
                (self.rev.clone(), file.path.clone(), *new)
            }
            None => return false,
        };
        cx.emit(OpenFile { rev, path, line });
        true
    }

    /// Asks for the shown file as the diff's new side has it, to search from: at the cursor's
    /// line, or at a removed one's the next that is there. False when that side has no line of it.
    pub fn open_to_search(&mut self, cx: &mut Context<Self>) -> bool {
        let new = |row: &Row| match row {
            Row::Same { new, .. } | Row::Added { new } => Some(*new),
            Row::Removed { .. } => None,
        };
        let at = self.cursor.min(self.diff.rows.len());
        let (before, after) = self.diff.rows.split_at(at);
        let line = (after.iter().find_map(new)).or_else(|| before.iter().rev().find_map(new));
        let (Some(file), Some(line)) = (self.files.get(self.selected), line) else {
            return false;
        };
        let (rev, path) = (self.rev.clone(), file.path.clone());
        cx.emit(OpenFile { rev, path, line });
        true
    }

    /// `base..rev`, with the work tree named, `...` when it is from where that left the base, or
    /// the commit's hash and subject when it shows one.
    pub fn revs(&self) -> String {
        if let Some(label) = &self.label {
            return label.clone();
        }
        if let Some(commit) = self.commit.as_ref().filter(|_| self.pull.is_none()) {
            // The bar over it has the rest.
            if self.pr.full_range.is_some() {
                return commit.hash.clone();
            }
            return format!("{} {}", commit.hash, crate::truncate(commit.subject(), 50));
        }
        if self.since_reviewed {
            return "last review..work tree".into();
        }
        if self.fork.is_some() && self.pr.full_range.is_none() {
            return self.asked_revs();
        }
        // One of detente's own is not said: the head it stands for is.
        let since = self.pr.since.as_ref();
        let base = since.map_or(&self.base, |since| &since.earlier);
        crate::range(base, self.rev.as_deref())
    }

    /// Shows the commit's message above its diff, or hides it.
    pub fn toggle_message(&mut self, cx: &mut Context<Self>) {
        self.message_shown = !self.message_shown;
        // What `#N` in it is of, read once: a pull request's page says it.
        if self.on_github.is_none() && self.pull.is_none() {
            let repo = self.repo.clone();
            let reading = cx.background_spawn(async move { repo.github().map(|(_, on)| on.url()) });
            cx.spawn(async move |this, cx| {
                let on = reading.await;
                let _ = this.update(cx, |this, cx| {
                    this.on_github = on.ok();
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// The commit's message with its author, while it is shown.
    fn commit_message(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let commit = self.commit.as_ref().filter(|_| self.message_shown)?;
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let mono = theme.mono_font_family.clone();
        let copy = |id: &'static str, label: &'static str, text: String| {
            Button::new(id)
                .debug_selector(move || id.into())
                .ghost()
                .xsmall()
                .icon(IconName::Copy)
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    this.say_done("copied", cx);
                }))
        };
        // The bar over a commit of its own says who made it, and when.
        let barred = self.own_commit().is_some();
        let copies = h_flex()
            .flex_none()
            .text_xs()
            .text_color(muted)
            .child(copy("copy-message", "Message", commit.message.clone()))
            .child(copy("copy-hash", "Hash", commit.id.clone()));
        let (beside, about) = match barred {
            true => (Some(copies), None),
            false => {
                let about = h_flex()
                    .gap_2()
                    .text_xs()
                    .text_color(muted)
                    .child(div().min_w_0().truncate().child(commit.author.clone()))
                    .child(
                        div()
                            .flex_none()
                            .child(crate::code::history::date(commit.time)),
                    )
                    .child(div().flex_1())
                    .child(copies);
                (None, Some(about))
            }
        };
        let (subject, body) = (commit.message.split_once('\n')).unwrap_or((&commit.message, ""));
        let body = body.trim_start_matches('\n').trim_end();
        let page = self.page_url();
        let on = (page.split_once("/pull/").map(|(on, _)| on)).or(self.on_github.as_deref());
        let linked = |id, text: &str| crate::links::linked(id, text.to_owned(), on, cx);
        let text = v_flex()
            .id("message")
            .max_h(px(240.))
            .overflow_y_scroll()
            .gap_2()
            .child(
                div()
                    .debug_selector(|| "message-subject".into())
                    .font_semibold()
                    .child(linked("message-subject", subject)),
            )
            .when(!body.is_empty(), |d| {
                // Written in columns: lists and code line up in a fixed width.
                d.child(
                    div()
                        .debug_selector(|| "message-body".into())
                        .text_sm()
                        .font_family(mono)
                        .child(linked("message-body", body)),
                )
            });
        Some(
            v_flex()
                .debug_selector(|| "commit-message".into())
                .px_3()
                .py_2()
                .gap_1()
                .border_b_1()
                .border_color(border)
                .children(about)
                .child(
                    h_flex()
                        .items_start()
                        .gap_2()
                        .child(text.flex_1().min_w_0())
                        .children(beside),
                )
                .into_any_element(),
        )
    }

    /// The window title for the view.
    pub fn title(&self) -> String {
        match &self.pull {
            Some(pull) => format!("detente: #{} {}", pull.number, pull.title),
            None => format!("detente: {} {}", path_text(self.path()), self.revs()),
        }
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

    /// The review threads marked beside the shown file's rows, in row order: the first row each
    /// is on, its index in the pull request's `threads`, and whether it is resolved.
    pub fn thread_marks(&self) -> Vec<(usize, usize, bool)> {
        let threads = self.pull.as_ref().map_or(&[][..], |p| &p.threads);
        let marks = self.pr.thread_rows.iter();
        marks
            .filter_map(|&(row, i)| Some((row, i, threads.get(i)?.resolved)))
            .collect()
    }

    /// The rows with an error or a warning, in order, each with its most severe.
    pub fn problem_marks(&self) -> BTreeMap<usize, Option<lsp_types::DiagnosticSeverity>> {
        let rank = crate::lsp::severity_rank;
        let mut marks = BTreeMap::new();
        for problem in self.problems.iter().filter(|p| rank(p.severity) <= 1) {
            let mark = marks.entry(problem.row).or_insert(problem.severity);
            if rank(problem.severity) < rank(*mark) {
                *mark = problem.severity;
            }
        }
        marks
    }

    /// A strip beside the rows marking where the changes, the review threads, the errors and
    /// warnings, and the cursor are, in proportion to the file, or beside them in a file shorter
    /// than the view; clicking a change, a thread, or a problem goes to it.
    fn ruler(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (open, resolved, behind) = (theme.warning, theme.muted_foreground, theme.background);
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
                        // Nothing in it but what moved.
                        _ if rows.clone().all(|row| self.is_moved(row)) => resolved,
                        Change::Removed => red,
                        Change::Added => green,
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.jump_to(this.change_from(start), window, cx);
                        window.focus(&this.focus, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let threads: Vec<AnyElement> = (self.thread_marks().into_iter())
            .map(|(row, index, done)| {
                div()
                    .id(("thread-mark", index))
                    .debug_selector(move || format!("thread-mark-{index}"))
                    .absolute()
                    .left_0()
                    .top(relative(row as f32 / total))
                    .size(px(7.))
                    .rounded_full()
                    .border_1()
                    .border_color(behind)
                    .cursor_pointer()
                    .bg(if done { resolved } else { open })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        // Not also the change under it.
                        cx.stop_propagation();
                        let result = this.go_to_thread(index, window, cx);
                        this.report(result, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let problems: Vec<AnyElement> = (self.problem_marks().into_iter())
            .map(|(row, severity)| {
                // Beside the change on its row, at the strip's right.
                mark(&(row..row + 1))
                    .left_auto()
                    .right_0()
                    .w(px(4.))
                    .h(px(3.))
                    .id(("problem-mark", row))
                    .debug_selector(move || format!("problem-mark-{row}"))
                    .cursor_pointer()
                    .bg(crate::lsp::severity_color(severity, cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.jump_to(row..row + 1, window, cx);
                        window.focus(&this.focus, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let cursor = self.cursor;
        // As tall as the rows are drawn, at most the view.
        let row = (theme.mono_font_size * std::f32::consts::GOLDEN_RATIO).round();
        let marks = div()
            .relative()
            .w_full()
            .h(row * total)
            .max_h_full()
            .children(changes)
            .child(mark(&(cursor..cursor + 1)).h(px(2.)).bg(info))
            .children(problems)
            .children(threads);
        div()
            .w(px(8.))
            .h_full()
            .py_1()
            .flex_none()
            .border_l_1()
            .border_color(theme.border)
            .child(marks)
            .into_any_element()
    }

    /// The old and new line numbers of the cursor's row, where it has them.
    pub fn cursor_row(&self) -> Option<Row> {
        self.diff.rows.get(self.cursor).copied()
    }

    /// Where the cursor is, as a code view's status bar says it (`Ln 12, Col 5`), with the
    /// line in its version (the old one for a removed row), and what the row is when not an
    /// unchanged line in its place: `removed`, `added`, or `was 10`.
    pub fn position(&self) -> Option<(String, Option<String>)> {
        let row = self.cursor_row()?;
        let line = &self.diff.text[self.diff.spans[self.cursor].clone()];
        let before = line.get(..self.caret.unwrap_or(0));
        let column = before.map_or(0, |b| b.chars().count()) + 1;
        let (at, what) = match row {
            Row::Same { old, new } if old == new => (new, None),
            Row::Same { old, new } => (new, Some(format!("was {old}"))),
            Row::Removed { old } => (old, Some("removed".to_string())),
            Row::Added { new } => (new, Some("added".to_string())),
        };
        Some((format!("Ln {at}, Col {column}"), what))
    }

    /// [`Self::position`] as one line, e.g. `Ln 12, Col 1 (removed)`.
    pub fn position_text(&self) -> String {
        match self.position() {
            Some((at, Some(what))) => format!("{at} ({what})"),
            Some((at, None)) => at,
            None => String::new(),
        }
    }

    /// Item `i` of the diff's list.
    fn item(&mut self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        match self.items.get(i).cloned() {
            Some(Item::Row(row)) if self.split => self.pair(Some(row), Some(row), cx),
            Some(Item::Row(row)) => self.row(row, cx),
            Some(Item::Pair(left, right)) => self.pair(left, right, cx),
            Some(Item::Fold(rows)) => self.fold_row(rows, cx),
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
            Some(Item::Moved(index, was)) => self.moved_row(index, was, cx),
            Some(Item::Draft) => self.draft_card(cx),
            Some(Item::Notes(ids)) => self.notes_card(&ids, cx),
            Some(Item::ForAgent(notes)) => self.agent_notes_card(&notes, cx),
            None => div().into_any_element(),
        }
    }

    /// Shows [`UNFOLD_STEP`] rows of fold `rows`: those next to the change below it when `up`,
    /// else those next to the change above it.
    pub fn unfold_step(&mut self, rows: Range<usize>, up: bool, cx: &mut Context<Self>) {
        let shown = match up {
            true => rows.end.saturating_sub(UNFOLD_STEP).max(rows.start)..rows.end,
            false => rows.start..(rows.start + UNFOLD_STEP).min(rows.end),
        };
        self.unfold(shown, cx);
    }

    /// The declaration the change after fold `rows` is in: the text of the row starting the
    /// innermost one that begins above it. After the last change, the one the file ends in.
    pub fn fold_declaration(&self, rows: &Range<usize>) -> Option<String> {
        let after = rows.end.min(self.diff.rows.len().checked_sub(1)?);
        let (declared, _) = (self.declarations.rows.iter())
            .rfind(|(declared, _)| declared.start < rows.end && declared.contains(&after))?;
        let span = self.diff.spans.get(declared.start)?;
        Some(self.diff.text[span.clone()].trim().to_owned())
    }

    /// A fold: how many rows it hides and the declaration they end in, shown whole when
    /// clicked, with arrows showing [`UNFOLD_STEP`] rows of a longer one next to a change.
    fn fold_row(&self, rows: Range<usize>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, hover, fill) = (
            theme.muted_foreground,
            theme.list_active,
            theme.muted.opacity(0.5),
        );
        let label = match rows.len() {
            1 => "1 unchanged line".to_string(),
            count => format!("{count} unchanged lines"),
        };
        let stepped = rows.len() > UNFOLD_STEP;
        let start = rows.start;
        let arrow = |up: bool, cx: &mut Context<Self>| {
            let rows = rows.clone();
            let (name, icon, tooltip) = match up {
                true => ("fold-up", IconName::ArrowUp, "Show 20 lines above"),
                false => ("fold-down", IconName::ArrowDown, "Show 20 lines below"),
            };
            div()
                .debug_selector(move || format!("{name}-{start}"))
                .child(
                    Button::new((name, start))
                        .ghost()
                        .xsmall()
                        .icon(icon)
                        .tooltip(tooltip)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.unfold_step(rows.clone(), up, cx)
                        })),
                )
        };
        // Up shows the rows above the change below; down those below the change above.
        let up = (stepped && rows.end < self.diff.rows.len()).then(|| arrow(true, cx));
        let down = (stepped && rows.start > 0).then(|| arrow(false, cx));
        let declaration = self.fold_declaration(&rows);
        h_flex()
            .w_full()
            .bg(fill)
            .text_color(muted)
            .child(
                h_flex()
                    .w(px(80.))
                    .flex_none()
                    .justify_end()
                    .pr_1()
                    .children(up)
                    .children(down),
            )
            .child(
                h_flex()
                    .id(("fold", start))
                    .debug_selector(move || format!("fold-{start}"))
                    .flex_1()
                    .min_w_0()
                    .py_0p5()
                    .pl(px(3.))
                    .gap_1()
                    .cursor_pointer()
                    .hover(|d| d.bg(hover))
                    .child(Icon::from(IconName::ChevronsUpDown).xsmall())
                    .child(div().flex_none().child(label))
                    .children(declaration.map(|d| div().min_w_0().truncate().pl_4().child(d)))
                    .tooltip(|window, cx| {
                        gpui::component::tooltip::Tooltip::new("Show these lines").build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.unfold(rows.clone(), cx))),
            )
            .into_any_element()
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
        let noted = self.caret_note(row, &layout);
        let (moved, asked) = (layout.clone(), layout.clone());
        let fill = self.mark_fill(row, cx);
        let group = SharedString::from(format!("row-{row}"));
        let of = self.selected;
        h_flex()
            .id(("row", row))
            .debug_selector(move || format!("row-{row}"))
            .group(group.clone())
            .relative()
            .w_full()
            .items_start()
            .border_1()
            .border_color(if here {
                theme.info
            } else {
                gpui::transparent_black()
            })
            .when(self.is_read(row), |d| d.opacity(READ))
            .when_some(color, |d, c| d.bg(crate::chrome::tint(c, 0.15)))
            .when(selected, |d| d.bg(selection.opacity(0.5)))
            .children(fill)
            .child(self.number(row, old, cx))
            .child(self.mark_cell(row, marked, true, group, cx))
            .child(self.number(row, new, cx))
            .child(
                div()
                    .w(px(3.))
                    .flex_none()
                    .self_stretch()
                    .when_some(color, |d, c| d.bg(c)),
            )
            .child(div().flex_1().min_w_0().pl(TEXT_INSET).child(text))
            .children(noted)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, _| {
                    this.press(row, &layout, event)
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(row, &asked, event, window, cx)
                }),
            )
            .on_mouse_move(
                cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                    this.point_at((of, row), &moved, event, cx);
                    this.drag((of, row), &moved, event, window, cx)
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
            let fill = self.mark_fill(row, cx).filter(|_| !old);
            let selected = self.rows_selected() && self.selected_rows().contains(&row);
            let id = if old { "left-text" } else { "right-text" };
            let (text, layout) = self.row_text(row, id, cx);
            let (moved, asked) = (layout.clone(), layout.clone());
            let here = row == self.cursor;
            let same = matches!(self.diff.rows[row], Row::Same { .. });
            let noted = (!old || !same).then(|| self.caret_note(row, &layout));
            let noted = noted.flatten();
            let name = if old { "left" } else { "right" };
            let group = SharedString::from(format!("{name}-{row}"));
            let of = self.selected;
            side.id((name, row))
                .debug_selector(move || format!("{name}-{row}"))
                .group(group.clone())
                .relative()
                .flex()
                .items_start()
                .border_color(if here {
                    info
                } else {
                    gpui::transparent_black()
                })
                .when(self.is_read(row), |d| d.opacity(READ))
                .when_some(color, |d, c| d.bg(crate::chrome::tint(c, 0.15)))
                .when(selected, |d| d.bg(selection.opacity(0.5)))
                .children(fill)
                // An unchanged row is on both sides: its button stays on the new one.
                .child(self.mark_cell(row, marked, !old || !same, group, cx))
                .child(self.number(row, Some(line), cx))
                .child(
                    div()
                        .w(px(3.))
                        .flex_none()
                        .self_stretch()
                        .when_some(color, |d, c| d.bg(c)),
                )
                .child(div().flex_1().min_w_0().pl(TEXT_INSET).child(text))
                .children(noted)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, _| {
                        this.press(row, &layout, event)
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.open_menu(row, &asked, event, window, cx)
                    }),
                )
                .on_mouse_move(
                    cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                        this.point_at((of, row), &moved, event, cx);
                        this.drag((of, row), &moved, event, window, cx)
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
        self.typed.lines = false;
        if event.modifiers().shift {
            self.extend_to(row, window, cx)
        } else {
            self.move_to(row, window, cx);
            match pressed.filter(|pressed| pressed.row == row) {
                // Clicking a row's numbers selects it whole.
                Some(Press { gutter: true, .. }) => {
                    self.caret = None;
                    self.anchor = Some(row);
                }
                // The caret goes where the text was clicked.
                Some(Press { at, .. }) => self.caret = Some(at),
                None => {}
            }
        }
    }

    /// Whether whole rows are selected, rather than text within lines or nothing.
    fn rows_selected(&self) -> bool {
        self.anchor.is_some() && self.columns.is_none()
    }

    /// Where byte `at` of `line` is in the line as shown, its tabs as spaces.
    fn shown_offset(&self, line: &str, at: usize) -> usize {
        tab_stops::shown(line, at, self.tab_width)
    }

    /// The byte of row `row`'s line drawn at `position`, given its text's layout: the line's
    /// end when past it.
    fn column_at(&self, row: usize, layout: &Drawn, position: Point<Pixels>) -> usize {
        let (Ok(shown) | Err(shown)) = layout.index_for_position(position);
        let line = self
            .diff
            .spans
            .get(row)
            .map(|span| &self.diff.text[span.clone()]);
        tab_stops::source(line.unwrap_or_default(), shown, self.tab_width)
    }

    /// Notes where the mouse button went down, for a drag from there to select text, or whole
    /// rows from a row's numbers.
    fn press(&mut self, row: usize, layout: &Drawn, event: &MouseDownEvent) {
        self.dragged = false;
        self.press = (!event.modifiers.shift).then(|| Press {
            row,
            at: self.column_at(row, layout, event.position),
            gutter: event.position.x < layout.bounds().left() - TEXT_INSET,
        });
    }

    /// Opens row `row`'s right-click menu: for the selection when the row is in it, else for the
    /// row, which the cursor goes to. The caret goes where it was clicked.
    fn open_menu(
        &mut self,
        row: usize,
        layout: &Drawn,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        if self.anchor.is_none() || !self.selected_rows().contains(&row) {
            self.move_to(row, window, cx);
        }
        let gutter = event.position.x < layout.bounds().left() - TEXT_INSET;
        self.caret =
            (row == self.cursor && !gutter).then(|| self.column_at(row, layout, event.position));
        crate::chrome::menu_of(self.menu_items(), window, cx).show(event.position, window, cx);
        cx.stop_propagation();
        cx.notify();
    }

    /// The items of a row's right-click menu, in groups: what they say and do. Those for an
    /// identifier are there when the caret is on one.
    pub fn menu_items(&self) -> Vec<Vec<(&'static str, Box<dyn gpui::Action>)>> {
        let comment = match self.pull {
            Some(_) => "Comment",
            None => "Comment for the Agent",
        };
        let mut groups: Vec<Vec<(&'static str, Box<dyn gpui::Action>)>> = vec![vec![
            (comment, Box::new(NewComment)),
            ("Copy", Box::new(CopyRows)),
        ]];
        if self.marks_read() && self.touched_hunks().next().is_some() {
            groups[0].push((
                "Mark Change Read or Unread",
                Box::new(crate::MarkChangeRead),
            ));
        }
        if self.stages() {
            groups.push(vec![
                ("Stage or Unstage Lines", Box::new(crate::ToggleStaged)),
                ("Discard Lines...", Box::new(crate::DiscardLines)),
            ]);
        }
        if self.caret_address().is_some() {
            groups.push(vec![("Open Link", Box::new(crate::OpenInCode))]);
        } else if self.caret_word().is_some() {
            groups.push(vec![
                ("Go to Definition", Box::new(crate::OpenInCode)),
                ("Peek Definition", Box::new(crate::PeekDefinition)),
                ("Find References", Box::new(crate::FindReferences)),
            ]);
        }
        let runs = self.rev.is_none() || self.pull.is_some();
        let tested = (self.new_line_at_cursor())
            .is_some_and(|(path, _)| detente_core::test_here::may_have(&path));
        if runs && tested {
            groups.push(vec![("Run Test Here", Box::new(crate::RunTestHere))]);
        }
        groups.push(vec![
            ("Open in Code View", Box::new(crate::OpenLineInCode)),
            ("Pull Request of Line", Box::new(crate::PullOfLine)),
            ("Open in Your Editor", Box::new(crate::OpenInEditor)),
            ("Open in GitHub", Box::new(crate::OpenInGitHub)),
            ("Copy GitHub Link", Box::new(crate::CopyGitHubLink)),
        ]);
        groups
    }

    /// Selects the text, or the rows, from where the mouse button went down to where the mouse
    /// is: on a row of file `of`, which is the one it went down in, or it is not followed.
    fn drag(
        &mut self,
        (of, row): (usize, usize),
        layout: &Drawn,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.pressed_button != Some(MouseButton::Left) {
            self.press = None;
            return;
        }
        let Some(from) = self.press.filter(|_| of == self.selected) else {
            return;
        };
        if from.gutter {
            if self.rows_selected() && (self.anchor, self.cursor) == (Some(from.row), row)
                || (row == from.row && !self.dragged)
            {
                return;
            }
            self.dragged = true;
            self.anchor = Some(from.row);
            self.columns = None;
            self.caret = None;
            self.place_cursor(row, window, cx);
            return;
        }
        let from = (from.row, from.at);
        let to = (row, self.column_at(row, layout, event.position));
        let selected = (self.anchor, self.cursor, self.columns);
        if (to == from && !self.dragged) || selected == (Some(from.0), to.0, Some((from.1, to.1))) {
            return;
        }
        self.dragged = true;
        self.select_text(from, to, window, cx);
    }

    /// The color of a removed or an added row, and of one that only moved.
    fn row_color(&self, row: usize, cx: &gpui::App) -> Option<gpui::Hsla> {
        let theme = cx.theme();
        match self.diff.rows[row] {
            Row::Same { .. } => None,
            _ if self.is_moved(row) => Some(theme.muted_foreground),
            Row::Removed { .. } => Some(theme.red),
            Row::Added { .. } => Some(theme.success),
        }
    }

    /// The last whole-line highlight on the row's line of the new version, and the line.
    fn row_mark(&self, row: usize) -> Option<(&Mark, usize)> {
        let (Row::Same { new: line, .. } | Row::Added { new: line }) = self.diff.rows[row] else {
            return None;
        };
        let path = self.path();
        self.marks
            .iter()
            .rev()
            .filter(|m| m.columns.is_none())
            .find(|m| m.path == path && (m.lines.start..=m.lines.end).contains(&line))
            .map(|m| (m, line))
    }

    /// The last whole-line highlight on the row's line of the new version: its color, and
    /// its gutter label on its first line.
    fn marked(&self, row: usize, cx: &gpui::App) -> Option<(gpui::Hsla, Option<String>)> {
        self.row_mark(row).map(|(m, line)| {
            let label = (m.lines.start == line).then(|| crate::code::badge(m.owner, m.id));
            (crate::code::style_color(m.style, cx.theme()), label)
        })
    }

    /// The fill over a row in a whole-line highlight, drawn over its removed or added color
    /// as a code view's highlight is over its lines.
    fn mark_fill(&self, row: usize, cx: &gpui::App) -> Option<gpui::Div> {
        let (m, _) = self.row_mark(row)?;
        let color = crate::code::style_color(m.style, cx.theme());
        let fill = crate::chrome::tint(color, 0.18 * crate::code::fill_share(m.style));
        Some(
            div()
                .debug_selector(move || format!("mark-fill-{row}"))
                .absolute()
                .inset_0()
                .bg(fill),
        )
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

    /// Whether a selection touches row `row`: it is a selected row, or some of its text is
    /// selected.
    fn touched(&self, row: usize) -> bool {
        self.anchor.is_some() && self.selected_rows().contains(&row)
    }

    /// Row `row`'s line number cell, filled when a selection touches the row.
    fn number(&self, row: usize, line: Option<usize>, cx: &gpui::App) -> gpui::Div {
        let theme = cx.theme();
        let touched = self.touched(row);
        div()
            .w(px(44.))
            .flex_none()
            .self_stretch()
            .pr_2()
            .text_right()
            .cursor_pointer()
            .text_color(theme.muted_foreground)
            .when(touched, |d| {
                d.bg(crate::chrome::tint(theme.info, 0.25))
                    .text_color(theme.foreground)
            })
            .when(line.is_some() && self.row_staged(row), |d| {
                let tick = Icon::from(IconName::Check).xsmall();
                d.relative().child(
                    tick.absolute()
                        .left(px(2.))
                        .top(px(3.))
                        .text_color(theme.success),
                )
            })
            .child(line.map(|n| n.to_string()).unwrap_or_default())
    }

    /// The cell beside row `row`'s number with its highlight's strip, and a button that opens
    /// the new comment box: shown while the mouse is over the row (hover group `group`), and
    /// when `stays` on a selection's last row.
    fn mark_cell(
        &self,
        row: usize,
        marked: Option<(gpui::Hsla, Option<String>)>,
        stays: bool,
        group: SharedString,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let theme = cx.theme();
        let last = self.anchor.is_some() && self.selected_rows().end == row + 1;
        let shown = stays && last && self.drafting.is_none();
        let tooltip = match (self.touched(row), self.pull.is_some()) {
            (true, true) => "Comment on the selected lines",
            (true, false) => "Comment on the selected lines for the agent",
            (false, true) => "Comment on this line",
            (false, false) => "Comment on this line for the agent",
        };
        let side = group.clone();
        let button = div()
            .id(SharedString::from(format!("comment-{group}")))
            .debug_selector(move || format!("comment-{side}"))
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(px(18.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .cursor_pointer()
            .bg(theme.primary)
            .text_color(theme.primary_foreground)
            .when(!shown, |d| {
                d.opacity(0.).group_hover(group, |s| s.opacity(1.))
            })
            .child(Icon::from(IconName::Plus).xsmall())
            .tooltip(move |window, cx| {
                gpui::component::tooltip::Tooltip::new(tooltip)
                    .action(&crate::NewComment, Some(crate::DIFF_KEYS))
                    .build(window, cx)
            })
            // The row under it takes no press or click from it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.comment_on(row, window, cx);
            }));
        let fill =
            (marked.is_none() && self.touched(row)).then(|| crate::chrome::tint(theme.info, 0.25));
        Self::badge_cell(marked, cx)
            .relative()
            .when_some(fill, |d, fill| d.bg(fill))
            .child(button)
    }

    /// Opens the new comment box on the selection when row `row` is in it, else on that row.
    pub fn comment_on(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.touched(row) {
            self.caret = None;
            self.move_to(row, window, cx);
        }
        let result = self.open_draft(window, cx);
        self.report(result, cx);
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
        let shown =
            |r: &Range<usize>| self.shown_offset(line, r.start)..self.shown_offset(line, r.end);
        let styles: Vec<_> = if !span.is_empty() {
            let syntax = self
                .highlighter
                .styles(&span, &*theme.highlight_theme)
                .into_iter()
                .map(|(r, style)| (shown(&(r.start - span.start..r.end - span.start)), style))
                .filter(|(r, _)| !r.is_empty());
            // The words that differ from the line's other version are filled more.
            let fill = gpui::HighlightStyle {
                background_color: color.map(|c| crate::chrome::tint(c, 0.35)),
                ..Default::default()
            };
            let words = self.words_of(row).iter();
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
            let color = crate::code::style_color(style, theme);
            let fill = gpui::HighlightStyle {
                background_color: Some(crate::chrome::tint(
                    color,
                    0.35 * crate::code::fill_share(style),
                )),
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
    fn row_text(&self, row: usize, id: &'static str, cx: &Context<Self>) -> (AnyElement, Drawn) {
        let theme = cx.theme();
        let span = self.diff.spans[row].clone();
        let line = &self.diff.text[span.clone()];
        let mut text = tab_stops::expand(line, self.tab_width);
        if text.is_empty() {
            // An empty line still takes a line's height.
            text.push(' ');
        }
        let styles = self.row_styles(row, id != "left-text", cx);
        // Selected text is filled, as it is shown: an empty line the selection goes past as
        // its one space.
        let chosen = self.selected_columns(row).map(|columns| {
            let past = self.text_ends().is_some_and(|(_, end)| row < end.0);
            let end = self.shown_offset(line, columns.end);
            self.shown_offset(line, columns.start)..end.max(usize::from(line.is_empty() && past))
        });
        // The caret is drawn under the character it is before.
        let caret = self
            .caret()
            .filter(|_| row == self.cursor && chosen.is_none())
            .and_then(|(line, at)| {
                let next = line[at..].chars().next()?;
                let after = at + next.len_utf8();
                Some(self.shown_offset(line, at)..self.shown_offset(line, after))
            });
        // The language server's diagnostics are underlined, on the new version's side: the most
        // severe last, over the others.
        let mut problems: Vec<&RowProblem> = (self.problems.iter())
            .filter(|p| p.row == row && id != "left-text")
            .collect();
        problems.sort_by_key(|p| std::cmp::Reverse(crate::lsp::severity_rank(p.severity)));
        let problems: Vec<_> = (problems.into_iter())
            .filter_map(|p| {
                let start = self.shown_offset(line, p.columns.start).min(text.len());
                let end = self.shown_offset(line, p.columns.end).min(text.len());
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
        let hidden = (detente_core::invisible::in_line(line).into_iter())
            .map(|r| self.shown_offset(line, r.start)..self.shown_offset(line, r.end))
            .map(|r| (r, crate::chrome::tint(theme.warning, 0.5)))
            .collect();
        let styles = crate::chrome::fill_over(styles, hidden);
        // Matches of the find bar's text are filled as the code view's search fills them: the
        // one gone to in the selection color, which marks the place in place of the caret.
        let found = self.found_in_row(row);
        let caret = caret.filter(|_| !found.iter().any(|(_, current)| *current));
        let found: Vec<_> = (found.into_iter())
            .filter(|(range, _)| range.end <= text.len())
            .map(|(range, current)| (range, crate::find_bar::found_fill(current, theme)))
            .collect();
        // A place among the words that differ still shows as one of them.
        let filled = |range: Range<usize>| {
            let fill = occurrences::fill(cx);
            let under = (styles.iter())
                .filter(|(r, _)| r.start < range.end && range.start < r.end)
                .find_map(|(_, style)| style.background_color);
            (range, under.map_or(fill, |under| under.blend(fill)))
        };
        let occurring = (self.occurrences_in_row(row).into_iter().map(filled)).collect();
        let styles = crate::chrome::fill_over(styles, occurring);
        let styles = crate::chrome::fill_over(styles, found);
        let caret = caret.map(|caret| (caret, theme.info.opacity(0.5)));
        let styles = crate::chrome::fill_over(styles, caret.into_iter().collect());
        let chosen = (chosen.filter(|chosen| !chosen.is_empty())).map(|c| (c, theme.selection));
        let styles = crate::chrome::fill_over(styles, chosen.into_iter().collect());
        let tickets = crate::links::tickets();
        let pages = detente_core::github::plain_links(&text, None, &tickets);
        let (addresses, pages): (Vec<_>, Vec<_>) = pages.into_iter().unzip();
        let mut ranges = crate::conflicts::identifiers(&text);
        ranges.retain(|r| {
            !(addresses.iter()).any(|address| address.start < r.end && r.start < address.end)
        });
        let names_end = ranges.len();
        ranges.extend(addresses);
        // Where each starts in the line itself: the shown text has tabs as spaces.
        let starts: Vec<usize> = (ranges.iter())
            .map(|r| tab_stops::source(line, r.start, self.tab_width))
            .collect();
        let names = ranges[..names_end]
            .iter()
            .map(|r| text[r.clone()].to_owned());
        let names: Vec<String> = names.chain(pages).collect();
        let view = cx.entity().downgrade();
        let deepest = match id {
            "row-text" => drawn::DEEPEST,
            _ => drawn::DEEPEST_HALF,
        };
        Drawn::new(
            (id, row),
            text,
            styles,
            deepest,
            ranges,
            move |ix, window, cx| {
                if !window.modifiers().secondary(cx) {
                    return;
                }
                if let Some(name) = names.get(ix).cloned() {
                    if ix >= names_end {
                        return crate::links::go_to(name, window, cx);
                    }
                    let _ = view.update(cx, |view, cx| {
                        view.open_definition(row, name, starts.get(ix).copied(), cx)
                    });
                }
            },
        )
    }

    /// Shows the diff side by side, or unified again; diff views opened after this one open
    /// the same way. The cursor's row stays where it is in the view.
    pub fn toggle_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.split = !self.split;
        let setting = crate::settings::settings(cx).diff.side_by_side;
        cx.set_global(LastSplit {
            split: self.split,
            setting,
        });
        let was = self.cursor_bounds();
        self.lay_out();
        if let Some(was) = was {
            self.put_cursor_at(was, window, cx);
        }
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
        let (name, dir) = (name_text(path), path.to_path_buf());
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

    /// The button marking file `i` viewed or not: viewed is a check; not viewed, a faint circle.
    /// `None` when the diff's files are not marked.
    fn viewed_button(&self, i: usize, cx: &mut Context<Self>) -> Option<Button> {
        let theme = cx.theme();
        let path = self.files[i].path.clone();
        let viewed = self.viewed(&path)? == Viewed::Viewed;
        let button = Button::new(("viewed", i))
            .ghost()
            .xsmall()
            .icon(if viewed {
                Icon::from(IconName::CircleCheck).text_color(theme.success)
            } else {
                Icon::from(IconName::Circle).text_color(theme.muted_foreground)
            })
            .tooltip(if viewed { "Viewed" } else { "Mark viewed" })
            .when(!viewed, |b| b.opacity(0.4))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                let result = this.check_viewed(&path, !viewed, cx);
                this.report(result, cx);
            }));
        Some(button)
    }

    fn file_row(&self, i: usize, depth: usize, cx: &mut Context<Self>) -> AnyElement {
        let check = self.viewed_button(i, cx);
        let stage = self.stages().then(|| {
            let boxed = self.stage_box(("stage", i), vec![i], cx);
            boxed.debug_selector(move || format!("stage-{i}"))
        });
        let discard = self.stages().then(|| self.discard_button(i, cx));
        let theme = cx.theme();
        let file = &self.files[i];
        let name = name_text(&file.path);
        let mut whole = path_text(&file.path);
        if let Some(from) = &file.from {
            whole.push_str(&format!(", was {}", path_text(from)));
        }
        let owners = self.owners_of(&file.path);
        if !owners.is_empty() {
            whole.push_str(&format!("\nOwned by {}", owners.join(", ")));
        }
        // In the list, the directory after the name, cut short first.
        let dir = (!self.tree)
            .then(|| file.path.parent())
            .flatten()
            .filter(|dir| !dir.as_os_str().is_empty())
            .map(path_text);
        let (color, change) = match file.status {
            Status::Added => (theme.success, "added"),
            Status::Modified => (theme.warning, "modified"),
            Status::Deleted => (theme.red, "deleted"),
            Status::Renamed => (theme.info, "renamed"),
        };
        let state = self.viewed(&file.path);
        let viewed = state == Some(Viewed::Viewed);
        let muted = theme.muted_foreground;
        let group = SharedString::from(format!("file-row-{i}"));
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
        let comments = match self.file_threads(&file.path) {
            (0, 0) => None,
            (open, resolved) => Some(
                h_flex()
                    .id(("comments", i))
                    .debug_selector(move || format!("file-comments-{i}"))
                    .flex_none()
                    .gap_0p5()
                    .text_xs()
                    .text_color(if open > 0 { theme.warning } else { muted })
                    .child(Icon::from(IconName::MessageSquare).xsmall())
                    .child((if open > 0 { open } else { resolved }).to_string())
                    .tooltip(move |window, cx| {
                        let text = match (open, resolved) {
                            (open, 0) => format!("{open} unresolved"),
                            (0, resolved) => format!("{resolved} resolved"),
                            (open, resolved) => format!("{open} unresolved, {resolved} resolved"),
                        };
                        gpui::component::tooltip::Tooltip::new(text).build(window, cx)
                    }),
            ),
        };
        let lines = file.additions + file.deletions;
        let read = self.lines_read(&file.path).min(lines);
        let read = (read > 0 && !viewed).then(|| {
            let of = format!("{read} of {lines} changed lines read");
            div()
                .id(("read", i))
                .text_color(muted)
                .child(format!("{}%", read * 100 / lines))
                .tooltip(move |window, cx| {
                    gpui::component::tooltip::Tooltip::new(of.clone()).build(window, cx)
                })
        });
        let counts = h_flex()
            .flex_none()
            .gap_1()
            .text_xs()
            .children(read)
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
            })
            .when(file.binary, |d| {
                d.child(div().text_color(muted).child("binary"))
            })
            // What there is to say of a file whose lines did not change.
            .when(lines == 0 && !file.binary, |d| {
                let said = file.mode.or(match file.status {
                    Status::Added | Status::Deleted => Some("empty"),
                    Status::Renamed => Some("renamed"),
                    _ => None,
                });
                d.children(said.map(|said| div().text_color(muted).child(said)))
            });
        // Over the counts, so the name and its directory have the room.
        let discard = discard.map(|button| {
            h_flex()
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .min_w_full()
                .bg(theme.sidebar)
                .opacity(0.)
                .group_hover(group.clone(), |s| s.opacity(1.))
                .child(
                    h_flex()
                        .size_full()
                        .justify_end()
                        .bg(theme.list_hover)
                        .child(button),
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
            .debug_selector(move || format!("file-row-{i}"))
            .group(group.clone())
            .when(i == self.selected, |d| d.bg(theme.list_active))
            .when(self.loading == Some(i), |d| d.bg(theme.list_hover))
            .children(stage)
            .child(icon)
            .child(
                h_flex()
                    .id(("file-name", i))
                    .flex_1()
                    .min_w_0()
                    // A folder without the room goes to a line below, which is not in the row.
                    .h_full()
                    .line_height(ROW)
                    .flex_wrap()
                    .content_start()
                    .overflow_hidden()
                    .gap_x_2()
                    .tooltip(move |window, cx| {
                        gpui::component::tooltip::Tooltip::new(whole.clone()).build(window, cx)
                    })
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
                            .debug_selector(move || format!("file-dir-{i}"))
                            .flex_1()
                            .flex_basis(LEAST_DIR)
                            .truncate_path()
                            .text_xs()
                            .text_color(muted.opacity(0.8))
                            .child(dir)
                    })),
            )
            .children(changed)
            .when(file.generated, |d| {
                d.child(crate::chrome::chip("gen", muted))
            })
            .children(self.file_problems.chip(&file.path, cx))
            .children(comments)
            .child(div().relative().flex_none().child(counts).children(discard))
            .children(check.map(|c| {
                div()
                    .flex_none()
                    .when(!viewed, |d| {
                        d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.))
                    })
                    .child(c)
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                // Its keys step through the file.
                window.focus(&this.focus, cx);
                this.select_later(i, false, window, cx)
            }))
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
        if !self.sending && self.pr.acting.is_none() {
            self.pr.pressed = None;
        }
        self.tab_width = crate::settings::tab_width(cx);
        self.occurring = self.occurring_name();
        self.follow_top(window, cx);
        self.sync_all(cx);
        self.tell_boxes(cx);
        let theme = cx.theme();
        let (bg, fg, border, muted, red, green) = (
            theme.background,
            theme.foreground,
            theme.border,
            theme.muted_foreground,
            theme.red,
            theme.success,
        );
        let all = self.all.is_some();
        let (removed, added) = match all {
            true => (self.files.iter()).fold((0, 0), |(removed, added), file| {
                (removed + file.deletions, added + file.additions)
            }),
            // One not shown has nothing to count.
            false => match self
                .files
                .get(self.selected)
                .filter(|_| self.folded().is_some())
            {
                Some(file) => (file.deletions, file.additions),
                None => self.diff.counts(),
            },
        };
        // Where the cursor is, as a code view says it, colored by the change it is in.
        let color = match self.cursor_row() {
            Some(Row::Removed { .. }) => red,
            Some(Row::Added { .. }) => green,
            _ => muted,
        };
        let at = self.position().map(|(place, what)| {
            h_flex()
                .debug_selector(|| "diff-position".into())
                .flex_none()
                .whitespace_nowrap()
                .gap_2()
                .child(div().text_color(color).child(place))
                .children(what.map(|what| div().text_color(muted).child(format!("({what})"))))
        });
        // The arrows step through the files the list shows, so the place is among those; a
        // file shown that the filter leaves out counts in all of them.
        let listed = self.listed(cx);
        let (place_at, count) = match listed.iter().position(|&i| i == self.selected) {
            Some(i) => (i, listed.len()),
            None => (self.selected, self.files.len()),
        };
        let context = Some(crate::DIFF_KEYS);
        let room = self.room;
        let place = (count > 1).then(|| {
            h_flex()
                .flex_none()
                .whitespace_nowrap()
                .gap_1()
                .child(
                    Button::new("previous-file")
                        .ghost()
                        .xsmall()
                        .icon(IconName::ChevronUp)
                        .tooltip_with_action("Previous file", &crate::PreviousFile, context)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.step_file(-1, window, cx)),
                        ),
                )
                .child(div().text_color(muted).child(match room {
                    Room::Wide => format!("file {} of {count}", place_at + 1),
                    _ => format!("{}/{count}", place_at + 1),
                }))
                .child(
                    Button::new("next-file")
                        .ghost()
                        .xsmall()
                        .icon(IconName::ChevronDown)
                        .tooltip_with_action("Next file", &crate::NextFile, context)
                        .on_click(cx.listener(|this, _, window, cx| this.step_file(1, window, cx))),
                )
        });
        let changes = self.change_place().map(|place| {
            crate::chrome::group(cx)
                .gap_1()
                .text_xs()
                .child(
                    Button::new("previous-change")
                        .ghost()
                        .xsmall()
                        .icon(IconName::ArrowUp)
                        .tooltip_with_action("Previous change", &PreviousChange, context)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.previous_change(window, cx)),
                        ),
                )
                .when(room == Room::Wide, |d| d.child(place))
                .child(
                    Button::new("next-change")
                        .ghost()
                        .xsmall()
                        .icon(IconName::ArrowDown)
                        .tooltip_with_action("Next change", &NextChange, context)
                        .on_click(cx.listener(|this, _, window, cx| this.next_change(window, cx))),
                )
        });
        let shown = !all && !self.files.is_empty();
        let viewed = self.viewed(self.path()).filter(|_| shown).map(|state| {
            let button = Button::new("file-viewed")
                .debug_selector(|| "file-viewed".into())
                .outline()
                .xsmall()
                .when(room == Room::Wide, |button| button.label("Viewed"));
            match state {
                Viewed::Viewed => button
                    .icon(Icon::from(IconName::CircleCheck).text_color(green))
                    .tooltip_with_action("Mark not viewed", &ToggleViewed, context)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_viewed(cx))),
                _ => button
                    .icon(Icon::from(IconName::Circle).text_color(muted))
                    .tooltip_with_action(
                        "Mark viewed and go to the next file not viewed",
                        &MarkViewedAndNext,
                        context,
                    )
                    .on_click(
                        cx.listener(|this, _, window, cx| this.mark_viewed_and_next(window, cx)),
                    ),
            }
        });
        let error = (self.error.clone())
            .filter(|_| !all)
            .map(|error| div().px_2().py_1().text_color(muted).child(error));
        // A diff that is not a pull request's sends its comments to the agent.
        let on_lines = !self.diff.rows.is_empty() && self.takes_comments();
        let comment = on_lines.then(|| {
            let tooltip = match self.pull {
                Some(_) => "Comment on the selected lines",
                None => "Comment on the selected lines for the agent",
            };
            Button::new("new-comment")
                .ghost()
                .small()
                .icon(IconName::MessageSquarePlus)
                .when(room != Room::Least, |button| button.label("Comment"))
                .tooltip_with_action(tooltip, &crate::NewComment, context)
                .on_click(cx.listener(|this, _, window, cx| {
                    let result = this.open_draft(window, cx);
                    this.report(result, cx);
                }))
        });
        let on_files = !all && self.pull.is_some() && self.takes_comments();
        let comment_on_file = on_files.then(|| {
            Button::new("comment-file")
                .debug_selector(|| "comment-file".into())
                .outline()
                .xsmall()
                .map(|button| match room {
                    Room::Wide => button.label("Comment on file"),
                    _ => (button.icon(IconName::MessageSquarePlus)).tooltip("Comment on file"),
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    let result = this.open_file_draft(window, cx);
                    this.report(result, cx);
                }))
        });
        let shown = self.files.get(self.selected);
        let lines_counted = all || shown.is_some_and(|f| !f.binary);
        let mode = shown.filter(|_| !all).and_then(|file| file.mode);
        let view = cx.entity().downgrade();
        let rows = list(self.lines.clone(), move |i, window, cx| {
            view.upgrade().map_or_else(
                || div().into_any_element(),
                |view| view.update(cx, |this, cx| this.list_item(i, window, cx)),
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
                    .id("rows")
                    .debug_selector(|| "rows-list".into())
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(!all, |d| d.py_1())
                    .font_family(theme.mono_font_family.clone())
                    .text_size(theme.mono_font_size)
                    .on_hover(cx.listener(|this, over: &bool, window, cx| {
                        if !over {
                            this.leave_hover(window, cx);
                        }
                    }))
                    // What is said of a name is by its place in the window.
                    .on_scroll(cx.listener(|this, _, _, cx| {
                        this.close_hover(cx);
                    }))
                    .child(rows)
                    .children(self.top_header(cx)),
            )
            // It marks one file's places.
            .when(!all, |d| d.child(self.ruler(cx)));
        // With no lines listed, what is about the whole file shows above what is there instead.
        let lines_listed = self.images().is_none() && self.folded().is_none();
        let on_file = (!all && !lines_listed && self.file_items > 0).then(|| {
            let items: Vec<AnyElement> = (0..self.file_items).map(|i| self.item(i, cx)).collect();
            v_flex()
                .id("on-file")
                .max_h(gpui::relative(0.6))
                .overflow_y_scroll()
                .children(items)
        });
        let body = if self.files.is_empty() && self.pull.is_none() {
            v_flex()
                .debug_selector(|| "nothing-changed".into())
                .flex_1()
                .items_center()
                .justify_center()
                .text_color(muted)
                .child(match self.base.as_str() {
                    _ if self.since_reviewed => "Nothing changed since the last review.".to_owned(),
                    "HEAD" => "Nothing changed since the last commit.".to_owned(),
                    base => format!("Nothing changed since {}.", crate::short_rev(base)),
                })
                .into_any_element()
        } else if all {
            body.into_any_element()
        } else if let Some(images) = self.images() {
            self.draw_images(images, window, cx)
        } else if let Some(why) = self.folded() {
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
        let body = match on_file {
            Some(on_file) => v_flex()
                .flex_1()
                .min_h_0()
                .child(on_file)
                .child(body)
                .into_any_element(),
            None => body,
        };
        let searching = cx.theme().info;
        // It says what its header would.
        let commit_bar = self.commit_bar(cx);
        let part_bar = self.part_bar(cx);
        let barred = commit_bar.is_some();
        let message = self.commit_message(cx);
        let (over, under) = match barred {
            true => (message, None),
            false => (None, message),
        };
        // The side panels give way before the diff is too narrow to read.
        let diff = v_flex()
            .flex_1()
            .min_w(px(DIFF_MIN_WIDTH))
            .h_full()
            .children(commit_bar)
            .children(part_bar)
            .children(over)
            .children(self.commit_talk().cloned())
            .child(
                h_flex()
                    .h(px(28.))
                    .gap_2()
                    .px_3()
                    .border_b_1()
                    .border_color(border)
                    .text_color(muted)
                    .when(all, |d| {
                        d.child(crate::activity::counted(self.files.len(), "file"))
                    })
                    // A renamed file shows where it came from before its path.
                    .when(!all, |d| {
                        let from = self.files.get(self.selected).and_then(|f| f.from.as_ref());
                        d.children(from.map(|from| {
                            let old = crate::chrome::moved_from(from, self.path());
                            let whole = SharedString::from(path_text(from));
                            let mut from = div()
                                .id("moved-from")
                                .debug_selector(|| "moved-from".into())
                                .truncate_path()
                                .text_color(muted)
                                .child(format!("{old} ->"))
                                .tooltip(move |window, cx| {
                                    gpui::component::tooltip::Tooltip::new(whole.clone())
                                        .build(window, cx)
                                });
                            // The new path, beside it, keeps its room.
                            from.style().flex_shrink = Some(1000.);
                            from
                        }))
                        .child(crate::chrome::breadcrumb(
                            self.repo.root(),
                            self.path(),
                            cx,
                        ))
                    })
                    // The file list has them too.
                    .when(lines_counted && (all || room != Room::Least), |d| {
                        let count = |color, count: String| {
                            div().flex_none().text_xs().text_color(color).child(count)
                        };
                        d.child(count(green, format!("+{added}")))
                            .child(count(red, format!("-{removed}")))
                    })
                    .children(mode.map(|mode| crate::chrome::chip(mode, muted)))
                    .child(div().flex_1())
                    .children(changes)
                    .children(comment_on_file)
                    .children((!barred && room != Room::Least).then(|| {
                        let message = (self.commit.as_ref())
                            .filter(|_| self.label.is_none())
                            .map(|c| SharedString::from(c.message.clone()));
                        let commits = self.commits().len();
                        let work_tree = self.local();
                        let view = cx.entity().downgrade();
                        let one_by_one = commits > 1 && self.pr.full_range.is_none();
                        div()
                            .id("revs")
                            .debug_selector(|| "revs".into())
                            .flex_none()
                            .child(match message.is_some() || work_tree || one_by_one {
                                true => crate::chrome::pressed_chip(self.revs(), cx),
                                false => crate::chrome::chip(self.revs(), muted),
                            })
                            .when_some(message, |d, message| {
                                d.cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_message(cx)))
                                    .tooltip(move |window, cx| {
                                        // One waiting to open when it is clicked is of before.
                                        let shown = (view.upgrade())
                                            .is_some_and(|view| view.read(cx).message_shown);
                                        let text = match shown {
                                            true => "Hide the message".into(),
                                            false => message.clone(),
                                        };
                                        gpui::component::tooltip::Tooltip::new(text)
                                            .build(window, cx)
                                    })
                            })
                            .when(work_tree, |d| {
                                d.cursor_pointer()
                                    .on_click(|_, window, cx| {
                                        window.dispatch_action(Box::new(crate::CompareWith), cx)
                                    })
                                    .tooltip(|window, cx| {
                                        let said = "Compare the work tree with something else";
                                        gpui::component::tooltip::Tooltip::new(said)
                                            .action(&crate::CompareWith, None)
                                            .build(window, cx)
                                    })
                            })
                            .when(one_by_one, |d| {
                                d.cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let result = this.step_commit(1, window, cx);
                                        this.report(result, cx);
                                    }))
                                    .tooltip(move |window, cx| {
                                        let said =
                                            format!("{commits} commits: review them one by one");
                                        gpui::component::tooltip::Tooltip::new(said)
                                            .action(&crate::NextCommit, Some(crate::DIFF_CONTEXT))
                                            .build(window, cx)
                                    })
                            })
                    }))
                    .child(
                        crate::chrome::group(cx)
                            .when(self.files.len() > 1 || all, |d| {
                                d.child(
                                    Button::new("all-files")
                                        .debug_selector(|| "all-files".into())
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::GalleryVertical)
                                        .selected(all)
                                        .tooltip_with_action(
                                            "All files in one scroll",
                                            &crate::ToggleAllFiles,
                                            context,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.toggle_all_files(cx)),
                                        ),
                                )
                            })
                            .child(
                                Button::new("whitespace")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Pilcrow)
                                    .selected(self.ignore_whitespace)
                                    .tooltip_with_action(
                                        "Ignore whitespace",
                                        &crate::ToggleWhitespace,
                                        context,
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_whitespace(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("split")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Columns2)
                                    .selected(self.split)
                                    .tooltip_with_action(
                                        "Side by side",
                                        &crate::ToggleSplit,
                                        context,
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_split(window, cx)
                                    })),
                            ),
                    )
                    .children(viewed),
            )
            .children(under)
            .children(self.find_bar(cx))
            .children(error)
            .child(body)
            .children(self.peek_panel(cx))
            .children(self.hover_panel(cx))
            .child(
                crate::chrome::status_bar(cx)
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .gap_3()
                            .children(comment)
                            .children(self.status.clone().map(|said| {
                                crate::chrome::status_text(said)
                                    .debug_selector(|| "diff-status".into())
                                    .text_color(muted)
                            }))
                            .children(self.searching.as_ref().map(|name| {
                                crate::chrome::status_text(format!("searching for {name}..."))
                                    .text_color(searching)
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
                    .children(self.pr.server.state().and_then(|(program, state)| {
                        crate::code::server::state_chip(program, state, cx)
                    }))
                    .children(place)
                    .children(at)
                    .child(crate::chrome::status_end(self.kind, cx)),
            );
        let header = match self.pull.clone() {
            Some(pull) => Some(self.pull_header(&pull, cx).into_any_element()),
            None => self.local_header(cx),
        };
        let said = match self.window_says {
            true => None,
            false => crate::chrome::over_foot(self.said(cx), cx),
        };
        let diff = match self.opening_body(cx) {
            Some(opening) => opening,
            None => diff.into_any_element(),
        };
        // Single letters, vim's among them, only while no box in the view is being typed in
        // (WORKSP-12).
        let rows = self.focus.is_focused(window);
        let mut context = crate::DIFF_CONTEXT.to_owned();
        if rows {
            context = format!("{context} {}", crate::DIFF_ROWS_CONTEXT);
        }
        if rows && crate::settings::settings(cx).vim {
            context = format!("{context} {}", crate::vim::DIFF_CONTEXT);
        }
        v_flex()
            .key_context(context.as_str())
            .track_focus(&self.focus)
            .size_full()
            .bg(bg)
            .text_color(fg)
            .relative()
            .child(crate::chrome::measured(cx, |this, width| {
                let was = std::mem::replace(&mut this.room, Room::of(width));
                was != this.room
            }))
            .children(header)
            .child(h_flex().flex_1().min_h_0().w_full().child(diff))
            .children(said)
            .map(|d| Self::with_motions(d, cx))
            .on_action(cx.listener(|this, _: &LineDown, window, cx| {
                let by = this.times() as isize;
                this.move_by(by, window, cx)
            }))
            .on_action(cx.listener(|this, _: &LineUp, window, cx| {
                let by = this.times() as isize;
                this.move_by(-by, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &PageDown, window, cx| {
                    this.move_by(PAGE as isize, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &crate::vim::FileStart, window, cx| {
                this.go_to_end(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::vim::FileEnd, window, cx| {
                this.go_to_end(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &PageUp, window, cx| {
                this.move_by(-(PAGE as isize), window, cx)
            }))
            .on_action(cx.listener(|this, _: &NextChange, window, cx| {
                for _ in 0..this.times() {
                    this.next_change(window, cx);
                    // Its changes are not known yet, to count on through them.
                    if this.loading.is_some_and(|file| file != this.selected) {
                        break;
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &crate::NextProblem, window, cx| {
                this.step_problem(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::PreviousProblem, window, cx| {
                this.step_problem(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousChange, window, cx| {
                for _ in 0..this.times() {
                    this.previous_change(window, cx);
                    // Its changes are not known yet, to count on through them.
                    if this.loading.is_some_and(|file| file != this.selected) {
                        break;
                    }
                }
            }))
            // Off in the menu where there is no commit to go to.
            .when(self.steps_commits(), |d| {
                d.on_action(cx.listener(|this, _: &crate::NextCommit, window, cx| {
                    let result = this.step_commit(1, window, cx);
                    this.report(result, cx);
                }))
                .on_action(cx.listener(
                    |this, _: &crate::PreviousCommit, window, cx| {
                        let result = this.step_commit(-1, window, cx);
                        this.report(result, cx);
                    },
                ))
            })
            // Only a pull request has threads to go to: elsewhere the menu's items are off.
            .when(self.pull.is_some(), |d| {
                d.on_action(cx.listener(|this, _: &crate::NextComment, window, cx| {
                    this.step_comment(1, window, cx)
                }))
                .on_action(cx.listener(|this, _: &crate::PreviousComment, window, cx| {
                    this.step_comment(-1, window, cx)
                }))
                .on_action(cx.listener(|this, _: &crate::FinishReview, window, cx| {
                    this.open_finish(true, window, cx)
                }))
                .on_action(cx.listener(|this, _: &crate::ApprovePull, window, cx| {
                    let result = this.open_finish_as(Finish::Approve, window, cx);
                    this.report(result, cx);
                }))
                .on_action(cx.listener(|this, _: &crate::ApproveAndMerge, window, cx| {
                    let result = this.ask_approve_and_merge(window, cx);
                    this.report(result, cx);
                }))
                .on_action(
                    cx.listener(|this, _: &crate::ResolveOutdatedThreads, _, cx| {
                        let result = this.resolve_outdated(cx);
                        this.report(result, cx);
                    }),
                )
                .on_action(cx.listener(|this, _: &crate::ReplyToThread, window, cx| {
                    let result = this.reply_at_cursor(window, cx);
                    this.report(result, cx);
                }))
                .on_action(cx.listener(|this, _: &crate::ResolveThread, _, cx| {
                    let result = this.resolve_at_cursor(cx);
                    this.report(result, cx);
                }))
                .on_action(cx.listener(|this, _: &crate::CopyCommentLink, _, cx| {
                    let result = this.copy_comment_link(cx);
                    this.report(result, cx);
                }))
                .on_action(
                    cx.listener(|this, _: &crate::NewIssueFromComment, window, cx| {
                        let result = this.new_issue_from_comment(window, cx);
                        this.report(result, cx);
                    }),
                )
                .on_action(
                    cx.listener(|this, _: &crate::ShowConversation, window, cx| {
                        this.show_conversation(true, window, cx)
                    }),
                )
                .on_action(cx.listener(|this, _: &crate::ShowThreads, window, cx| {
                    this.show_threads(true, window, cx)
                }))
                .on_action(
                    cx.listener(|this, _: &crate::ToggleWaitingThreads, window, cx| {
                        this.toggle_waiting_threads(window, cx)
                    }),
                )
                .on_action(cx.listener(|this, _: &crate::CheckOutPull, window, cx| {
                    let result = this.check_out_pull(window, cx);
                    this.report(result, cx);
                }))
                .on_action(cx.listener(|this, _: &crate::CheckOutPullBeside, _, cx| {
                    let result = this.check_out_beside(cx);
                    this.report(result, cx);
                }))
                .on_action(
                    cx.listener(|this, _: &crate::TogglePullServer, window, cx| {
                        let result = this.toggle_pull_server(window, cx);
                        this.report(result, cx);
                    }),
                )
                .on_action(
                    cx.listener(|this, _: &crate::MergePull, _, cx| this.show_actions(true, cx)),
                )
            })
            .when(self.pull.is_some(), |d| {
                d.on_action(cx.listener(|_, _: &crate::PullCommits, _, cx| cx.emit(ListCommits)))
            })
            .when(self.pull.is_some() && self.drafting.is_some(), |d| {
                d.on_action(cx.listener(|this, _: &crate::SuggestChange, window, cx| {
                    let result = this.suggest(window, cx);
                    this.report(result, cx);
                }))
            })
            .when(!self.pr.stack.is_empty(), |d| {
                d.on_action(cx.listener(|this, _: &crate::PullAbove, _, cx| this.step_stack(1, cx)))
                    .on_action(
                        cx.listener(|this, _: &crate::PullBelow, _, cx| this.step_stack(-1, cx)),
                    )
                    .on_action(cx.listener(|this, show: &ShowStacked, _, cx| {
                        this.show_stacked(show.number, cx)
                    }))
            })
            .on_action(
                cx.listener(|this, _: &crate::ChangedDeclarations, window, cx| {
                    this.list_changed(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, go: &GoToChanged, window, cx| {
                    this.go_to_changed(go, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &crate::NextDeclaration, window, cx| {
                this.step_declaration(1, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::PreviousDeclaration, window, cx| {
                    this.step_declaration(-1, window, cx)
                }),
            )
            .when(!self.moves.is_empty(), |d| {
                d.on_action(cx.listener(|this, _: &crate::FollowMove, window, cx| {
                    let result = this.follow_move(window, cx);
                    this.report(result, cx);
                }))
            })
            .on_action(cx.listener(|this, _: &NextFile, window, cx| this.step_file(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousFile, window, cx| this.step_file(-1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleViewed, _, cx| this.toggle_viewed(cx)))
            .on_action(cx.listener(|this, _: &MarkViewedAndNext, window, cx| {
                this.mark_viewed_and_next(window, cx)
            }))
            .when(self.pull.is_some() || self.keeps_marks(), |d| {
                d.on_action(cx.listener(|this, _: &crate::MarkChangeRead, window, cx| {
                    let result = this.mark_hunk_read(window, cx);
                    this.report(result, cx);
                }))
                .on_action(cx.listener(|this, _: &crate::MarkGeneratedViewed, _, cx| {
                    let result = this.view_generated(cx);
                    this.report(result, cx);
                }))
                .on_action(cx.listener(
                    |this, _: &crate::MarkListedViewed, _, cx| {
                        let result = this.view_listed(cx);
                        this.report(result, cx);
                    },
                ))
            })
            .when(self.stages(), |d| {
                d.on_action(cx.listener(|this, _: &crate::ToggleStaged, window, cx| {
                    let result = this.toggle_staged_lines(window, cx);
                    this.report(result, cx);
                }))
                .on_action(
                    cx.listener(|this, _: &crate::ToggleFileStaged, window, cx| {
                        let result = this.toggle_staged(&[this.selected], window, cx);
                        this.report(result, cx);
                    }),
                )
                .on_action(cx.listener(|this, _: &crate::DiscardLines, _, cx| {
                    let result = this.ask_discard_lines(cx);
                    this.report(result, cx);
                }))
                .on_action(cx.listener(|this, _: &crate::DiscardFile, _, cx| {
                    let result = this.ask_discard_file(this.selected, cx);
                    this.report(result, cx);
                }))
                .when(self.staging.asking.is_some(), |d| {
                    d.on_action(cx.listener(|this, _: &crate::Confirm, window, cx| {
                        let result = this.discard(window, cx);
                        this.report(result, cx);
                    }))
                })
                .when(!self.staging.discarded.is_empty(), |d| {
                    d.on_action(
                        cx.listener(|this, _: &crate::PutBackDiscarded, window, cx| {
                            let result = this.undo_discard(window, cx);
                            this.report(result, cx);
                        }),
                    )
                })
            })
            .on_action(cx.listener(|this, _: &RefreshPull, window, cx| {
                let result = this.refresh_asked(window, cx);
                this.report(result, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::OpenInCode, window, cx| {
                this.go_to_definition(window, cx);
            }))
            // As the menu and the palette have it for every view.
            .on_action(cx.listener(|this, _: &crate::GoToDefinition, window, cx| {
                this.go_to_definition(window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::OpenLineInCode, _, cx| {
                this.open_in_code(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::PeekDefinition, window, cx| {
                this.peek_definition(window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &gpui::component::input::ShowHover, window, cx| {
                    this.show_hover(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::FindReferences, _, cx| this.find_references(cx)),
            )
            .on_action(cx.listener(|this, _: &crate::GoToImplementation, _, cx| {
                this.find(Ask::Implementations, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::GoToTypeDefinition, _, cx| {
                this.find(Ask::TypeDefinitions, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::ShowCallers, _, cx| {
                this.find(Ask::Callers, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::CaretLeft, _, cx| this.move_caret(true, cx)))
            .on_action(cx.listener(|this, _: &crate::CaretRight, _, cx| this.move_caret(false, cx)))
            .on_action(
                cx.listener(|this, _: &crate::ToggleSplit, window, cx| {
                    this.toggle_split(window, cx)
                }),
            )
            .on_action(|_: &crate::NextImageMode, _, cx| ImageCompare::next(cx))
            .on_action(
                cx.listener(|this, _: &crate::ToggleAllFiles, _, cx| this.toggle_all_files(cx)),
            )
            .on_action(
                cx.listener(|this, _: &crate::ToggleWhitespace, window, cx| {
                    this.toggle_whitespace(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ExtendDown, window, cx| {
                let by = this.times() as isize;
                this.extend_by(by, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ExtendUp, window, cx| {
                let by = this.times() as isize;
                this.extend_by(-by, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewComment, window, cx| {
                let result = this.open_draft(window, cx);
                this.report(result, cx);
            }))
            .on_action(cx.listener(|this, _: &ClearSelection, window, cx| {
                if this.close_hover(cx) {
                    return;
                }
                // From a button or a box, back to the diff, whose keys work only there.
                let left = !this.focus.is_focused(window);
                if left {
                    window.focus(&this.focus, cx);
                }
                // A question over the diff is answered no first.
                if this.staging.asking.take().is_some() || left {
                    this.close_choices(cx);
                    return cx.notify();
                }
                // With nothing selected, escape closes the find bar's fills, then what is open
                // under the pull request's header.
                match this.anchor.is_none() {
                    true if this.find.open => this.close_find(window, cx),
                    true if this.close_choices(cx) => {}
                    true if this.pr.actions_open => this.show_actions(false, cx),
                    true if this.pr.finishing => this.open_finish(false, window, cx),
                    true => {
                        this.clear_selection(cx);
                        cx.propagate();
                    }
                    false => this.clear_selection(cx),
                }
            }))
            .on_action(cx.listener(|this, _: &CopyRows, _, cx| this.copy(cx)))
            .on_action(
                cx.listener(|this, _: &crate::FindInDiff, window, cx| this.open_find(window, cx)),
            )
            // The Edit menu's Find in File.
            .on_action(
                cx.listener(|this, _: &gpui::component::input::Search, window, cx| {
                    this.open_find(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::FindNext, window, cx| this.find_step(1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &crate::FindPrevious, window, cx| {
                this.find_step(-1, window, cx)
            }))
    }
}

impl DiffView {
    /// Whether the diff lists its files: it has more than one, or is a pull request's.
    pub fn has_file_list(&self) -> bool {
        self.files.len() > 1 || self.pull.is_some() || self.stages()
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
            Some(_) if self.pr.opening.is_some() => "no files yet".into(),
            Some(p) => format!("{} / {} viewed", p.viewed_files, p.files),
            None => match self.listed(cx).len() {
                count if count == self.files.len() => crate::activity::counted(count, "file"),
                count => format!("{count} of {} files", self.files.len()),
            },
        };
        let lines = progress
            .as_ref()
            .map(|p| format!("{} of {} lines viewed", p.viewed_lines, p.lines));
        // Lines viewed of the lines changed, as a bar under the header.
        let opened = progress.as_ref().filter(|_| self.pr.opening.is_none());
        let fraction = opened.map(Progress::share);
        let (success, track) = (cx.theme().success, cx.theme().border);
        let tree = self.tree;
        let unviewed_only = self.pr.unviewed_only;
        let stages = self.stages();
        let stage_all = stages.then(|| {
            let boxed = self.stage_box("stage-all", self.staged_together(self.listed(cx)), cx);
            boxed.debug_selector(|| "stage-all".into())
        });
        let progress = v_flex()
            .child(
                h_flex()
                    .h(px(28.))
                    .gap_1()
                    .map(|d| match stages {
                        true => d.pl_1(),
                        false => d.pl_3(),
                    })
                    .pr_1()
                    .text_xs()
                    .text_color(muted)
                    .children(stage_all)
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
                    .when(self.pull.is_some() || self.keeps_marks(), |d| {
                        d.child(
                            Button::new("unviewed-only")
                                .ghost()
                                .xsmall()
                                .icon(IconName::EyeOff)
                                .selected(unviewed_only)
                                .tooltip("Only files not viewed")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pr.unviewed_only = !this.pr.unviewed_only;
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
        let filters = div()
            .px_2()
            .py_1p5()
            .key_context(crate::PICKER_CONTEXT)
            .on_action(
                cx.listener(|this, _: &crate::SelectNext, window, cx| {
                    this.step_file(1, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &crate::SelectPrevious, window, cx| {
                this.step_file(-1, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::Confirm, window, cx| this.leave_filter(window, cx)),
            )
            .on_action(cx.listener(|this, _: &crate::Cancel, window, cx| {
                this.set_filter("", window, cx);
                window.focus(&this.focus, cx);
            }))
            .child(
                Input::new(&self.filter)
                    .small()
                    .cleanable(true)
                    .prefix(Icon::from(IconName::Search).xsmall().text_color(muted)),
            );
        // Why none is listed, when the diff has files.
        let none = (listed.is_empty() && !self.files.is_empty()).then(|| {
            let filter = self.filter.read(cx).value();
            let owner = filter.split_whitespace().any(|word| word.starts_with('@'));
            let said = match filter.trim().is_empty() {
                true => "Every file is viewed.",
                false if owner && !self.owned.any() => "No file matches, and none has code owners.",
                false => "No file matches.",
            };
            (div().px_3().py_1().text_sm().text_color(muted))
                .debug_selector(|| "no-files-listed".into())
                .child(said)
        });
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
                .children(none)
                .child(list)
                .when(stages, |d| d.child(self.commit_box(cx)))
                .into_any_element(),
        )
    }
}
