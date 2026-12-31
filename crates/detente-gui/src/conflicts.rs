//! The conflict view (CONFLI-1, CONFLI-2, CONFLI-4, GITOPS-6): the unmerged files beside one
//! file's regions in three aligned columns (ours, result, theirs) under a toolbar, which also
//! continues, skips, or aborts the operation in progress.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use detente_core::diff::Diff;
use detente_core::git::{self, Keep, Repo};
use detente_core::operation::{Operation, STASH_CONFLICTS};
use detente_core::resolution::{Choice, Cursor, FileResolution, Region, Session, State};
use detente_core::stash_out::StashApplied;
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::highlighter::{HighlightTheme, SyntaxHighlighter};
use gpui::component::input::{Escape, InputEvent, Textarea, TextareaState};
use gpui::component::{ActiveTheme, Disableable, Icon, Selectable, Sizable, h_flex, v_flex};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, HighlightStyle, Hsla, IntoElement,
    ListAlignment, ListOffset, ListState, Window, div, list, prelude::*, px,
};

mod agent;
mod cell;
mod display;
mod find;
mod navigate;
mod rows;
mod stage;
mod stash;
mod watch;
pub use agent::By;
pub use agent::view_of;
pub(crate) use agent::{overruled, take_overruled, text_shown};
use cell::Cell;
pub use cell::{Gutter, identifiers};
pub use display::{COLLAPSE_LINES, ROW_LINES, Show, display, display_numbers, display_styles};
pub use find::{FindState, Match};
pub use navigate::{ShowDefinitions, Word};

use crate::chrome::Answers as _;
use crate::chrome::{PathText, name_text, path_text};
use crate::{
    AbortOperation, AcceptBase, AcceptOurs, AcceptOursThenTheirs, AcceptTheirs,
    AcceptTheirsThenOurs, ApplyEdit, CancelEdit, CloseTab, ContinueOperation, DiscardEdit,
    EditResult, EditWholeResult, FindInConflicts, FindNext, FindPrevious, FindReferences, GoBack,
    GoForward, GoToDefinition, LineDown, LineUp, MagicWand, MarkResolved, NextAnyConflict,
    NextConflict, PageDown, PageUp, PeekDefinition, PreviousAnyConflict, PreviousConflict, Reopen,
    ShowGraph, SkipOperation, TakeStashOut, ToggleBase, UndoChoice,
};

/// A way to end the step an operation stopped on (GITOPS-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Continue,
    Skip,
    Abort,
}

/// A step of the operation ran: the work tree may have other files, and another commit checked out.
pub struct Stepped;

impl gpui::EventEmitter<Stepped> for ConflictView {}

/// The file list's edge, being dragged to resize it.
#[derive(Clone)]
struct DraggedList;

impl gpui::Render for DraggedList {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The least and most room the file list is given, the most leaving the columns `COLUMNS`.
const LIST_LEAST: f32 = 120.;
const COLUMNS: f32 = 320.;

/// What runs when asked for twice in a row, as resolutions are lost with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Step(Step),
    TakeStashOut,
}

/// What ours and theirs changed from the base in a region, as byte ranges in each side's text
/// (`Diff::changed_from`).
pub type SideChanges = (Vec<Range<usize>>, Vec<Range<usize>>);

/// One side of a file's regions as one text, highlighted as a whole.
struct Column {
    highlighter: SyntaxHighlighter,
    text: String,
    /// Where each region starts in `text`.
    starts: Vec<usize>,
    /// The line each region starts on, from 0.
    first_lines: Vec<usize>,
    /// How many digits its line numbers take.
    digits: usize,
    /// The theme `styles` are in.
    theme: Arc<HighlightTheme>,
    /// Sorted and not overlapping.
    styles: Vec<(Range<usize>, HighlightStyle)>,
}

impl Column {
    fn restyle(&mut self, text: String, starts: Vec<usize>, theme: &Arc<HighlightTheme>) {
        if text != self.text {
            self.highlighter
                .update(None, &ropey::Rope::from_str(&text), None);
        }
        self.styles = self
            .highlighter
            .styles(&(0..text.len()), &**theme)
            .into_iter()
            .filter(|(r, _)| !r.is_empty() && r.end <= text.len())
            .collect();
        let mut line = 0;
        let mut at = 0;
        self.first_lines = (starts.iter())
            .map(|&start| {
                line += text[at..start].matches('\n').count();
                at = start;
                line
            })
            .collect();
        self.digits = (line + text[at..].matches('\n').count() + 1)
            .to_string()
            .len();
        self.text = text;
        self.starts = starts;
        self.theme = theme.clone();
    }
}

/// A column of the conflict view, and so the revision its code comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// `HEAD`.
    Ours,
    /// The work tree.
    Result,
    /// The ref of the operation in progress (`Repo::their_head`).
    Theirs,
    /// The merge base, shown on request ([`base_rev`]).
    Base,
}

/// The revision the merge base of the operation in progress is: the merge base of a merge, the
/// commit a revert undoes, else the parent of the commit replayed.
fn base_rev(repo: &Repo) -> Option<String> {
    match repo.their_head()? {
        "MERGE_HEAD" => repo.merge_base("HEAD", "MERGE_HEAD").ok(),
        "REVERT_HEAD" => Some("REVERT_HEAD".into()),
        head => Some(format!("{head}^")),
    }
}

/// What settled `region`, as its result cell labels it and as that says on hover (CONFLI-3): the merge's rule for text
/// only one side changed or both changed alike, the magic wand, or the choice made. `None` for
/// unchanged text and an open conflict.
pub fn settled_by(region: &Region) -> Option<(&'static str, &'static str)> {
    use detente_core::merge::How;
    Some(match region {
        Region::Unchanged(_) => return None,
        Region::Merged { how, .. } => match how {
            How::Ours => ("ours", "only ours changed"),
            How::Theirs => ("theirs", "only theirs changed"),
            How::Both => ("same", "same on both sides"),
            How::Combined => ("words", "merged by words"),
        },
        Region::Conflict { state, .. } => match state {
            State::Open => return None,
            State::Auto(_) => ("wand", "magic wand: merged by words"),
            State::Chosen(Choice::Ours) => ("ours", "took ours"),
            State::Chosen(Choice::Theirs) => ("theirs", "took theirs"),
            State::Chosen(Choice::OursThenTheirs) => ("ours + theirs", "took ours, then theirs"),
            State::Chosen(Choice::TheirsThenOurs) => ("theirs + ours", "took theirs, then ours"),
            State::Chosen(Choice::Base) => ("base", "took the base"),
            State::Chosen(Choice::Custom(_)) => ("edited", "edited by hand"),
        },
        Region::Edited { .. } => ("edited", "edited by hand"),
    })
}

/// How many line breaks `region` has in the file's result, an open conflict taking our side.
fn result_lines(region: &Region) -> usize {
    match region.result() {
        Some(result) => result.matches('\n').count(),
        None => region.ours().matches('\n').count(),
    }
}

/// Pixels of rows laid out beyond each edge of the viewport: a page in most windows, as the page
/// keys stop at rows that are not.
const OVERDRAW: f32 = 1200.0;
/// Rows shown above a conflict gone to.
const CONTEXT_ABOVE: usize = 3;
/// What a key for the current conflict says where there is none.
const NO_CONFLICT: &str = "no conflict in this file";
/// A view narrower than this leaves its columns some of the files' room.
const NARROW: f32 = 900.;

/// A workspace tab resolving a session's conflicts (WORKSP-3).
pub struct ConflictView {
    pub session: Session,
    repo: Option<Repo>,
    /// The file shown.
    pub file: usize,
    /// The conflict acted on, in `file` when set.
    pub cursor: Option<Cursor>,
    /// Files written and staged by `MarkResolved`.
    pub staged: BTreeSet<usize>,
    pub status: String,
    /// Whether the merge base shows as a column, left of ours.
    pub show_base: bool,
    focus: FocusHandle,
    pub find: FindState,
    nav: navigate::Navigation,
    /// The shown file's rows.
    rows: ListState,
    /// The first row of each of its regions, then how many rows there are (`rows.rs`).
    starts: Vec<usize>,
    /// Rows built since the view opened.
    pub rows_built: usize,
    /// Whether the view was last drawn narrower than [`NARROW`].
    narrow: bool,
    /// The file list's width, once dragged to one.
    pub list_width: Option<f32>,
    /// The open result editor.
    pub editing: Option<ResultEdit>,
    /// What each choice made changed, the latest last.
    undo: Vec<Undo>,
    /// What an agent settled conflicts with, by their file and number in it.
    by_agent: HashMap<(PathBuf, usize), agent::AgentChoice>,
    /// The operation in progress in `repo`.
    pub operation: Option<Operation>,
    /// The stash whose changes are what conflicts, when that is so.
    stash: Option<StashApplied>,
    /// What ours and theirs are: a branch, or a commit's short id and subject.
    pub sides: (Option<String>, Option<String>),
    /// The commits they are.
    commits: (Option<String>, Option<String>),
    /// What runs when it is next asked for.
    confirming: Option<Asked>,
    /// Whether closing the edited result editor was asked about once.
    confirm_cancel: bool,
    /// The file edited by hand that marking resolved again overwrites.
    overwrite: Option<usize>,
    /// The file with a conflict marker left in its result that marking resolved again saves
    /// as it is (CONFLI-8).
    markers: Option<usize>,
    /// What the view last wrote to each file.
    written: BTreeMap<usize, stage::Written>,
    /// Each file's columns highlighted as a whole, by file and side.
    columns: HashMap<(usize, Side), Column>,
    /// What ours and theirs changed from the base in each region, by file and region.
    changes: HashMap<(usize, usize), SideChanges>,
    /// Whether files are being staged or a step is running.
    pub busy: bool,
    /// The message of the commit continuing makes, shown to edit before the step runs.
    pub message: Option<Entity<TextareaState>>,
    /// Whether Continue found nothing left to commit of the commit the step stopped on, which
    /// makes Skip the button to press. Any choice made since drops it.
    pub nothing_left: bool,
    /// What the page says once the operation is over and no file conflicts: how it ended.
    pub ended: Option<String>,
    /// The repository's index file, checked for changes made outside the view (CONFLI-1).
    index: Option<std::path::PathBuf>,
    /// The index file's size and time when last checked.
    index_stamp: Option<watch::Watched>,
}

/// What a choice taken back gives back.
enum Undo {
    /// The states conflicts had.
    States(Vec<(Cursor, State)>),
    /// The regions a file had before its whole result was edited.
    Regions(usize, Vec<Region>),
    /// A side kept of a file that is not a text merge: the row stays in its place, marked
    /// settled, until this is taken back or the list is read again.
    Kept(Box<KeptSide>),
}

/// A file that is not a text merge, resolved with one side's version or deletion.
struct KeptSide {
    path: PathBuf,
    error: git::Error,
    /// Where its row was in the whole list, settled rows included.
    at: usize,
    /// Which side was kept, and whether its file was kept rather than deleted.
    side: Keep,
    kept: bool,
    /// What the index and the work tree held before, and once the side was kept.
    before: git::Unmerged,
    after: git::Unmerged,
}

/// The result editor open on a conflict, or on a whole file.
pub struct ResultEdit {
    /// The conflict being edited; with `whole`, the one current when the editor opened.
    pub at: Cursor,
    /// Whether the whole result of the file is edited.
    pub whole: bool,
    pub editor: Entity<crate::code::CodeView>,
    /// The text edited when the editor opened, and the editor's text then: the same without
    /// `ending`.
    original: String,
    shown: String,
    /// The line break the text ends in, which the editor does not show; empty without one.
    ending: &'static str,
}

impl ConflictView {
    /// A view over `session`; `repo` is where `MarkResolved` writes and stages.
    pub fn new(
        session: Session,
        repo: Option<Repo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        agent::register(cx);
        let cursor = session.next_open(None);
        let file = cursor.map_or(0, |c| c.file);
        let operation = repo.as_ref().and_then(Repo::operation);
        let stash = repo.as_ref().and_then(Repo::stash_applied);
        let sides = repo.as_ref().map(Repo::side_names).unwrap_or_default();
        let commits = repo.as_ref().map(Repo::side_commits).unwrap_or_default();
        let mut view = ConflictView {
            operation,
            stash,
            sides,
            commits,
            confirming: None,
            confirm_cancel: false,
            overwrite: None,
            markers: None,
            written: BTreeMap::new(),
            columns: HashMap::new(),
            changes: HashMap::new(),
            busy: false,
            message: None,
            nothing_left: false,
            ended: None,
            file,
            session,
            repo,
            cursor: None,
            staged: BTreeSet::new(),
            status: String::new(),
            show_base: false,
            focus,
            find: FindState::new(window, cx),
            nav: navigate::Navigation::new(cx),
            rows: ListState::new(0, ListAlignment::Top, px(OVERDRAW)),
            starts: vec![0],
            rows_built: 0,
            narrow: false,
            list_width: crate::layout::conflicts_width(cx),
            editing: None,
            undo: Vec::new(),
            by_agent: HashMap::new(),
            index: None,
            index_stamp: None,
        };
        view.go(cursor);
        view.status = view.summary();
        view.watch_index(cx);
        view
    }

    /// The repository the conflicts are in, when there is one.
    pub fn repo(&self) -> Option<&Repo> {
        self.repo.as_ref()
    }

    /// The shown file's path.
    pub fn path(&self) -> std::path::PathBuf {
        self.session
            .files
            .get(self.file)
            .map(|f| f.path.clone())
            .unwrap_or_default()
    }

    /// What takes the keyboard when the tab is shown: the result editor while one is open.
    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.editing {
            Some(open) => open.editor.read(cx).editor.focus_handle(cx),
            None => self.focus.clone(),
        }
    }

    /// The window title for the view.
    pub fn title(&self) -> String {
        match &self.repo {
            Some(repo) => format!("detente: conflicts in {}", repo_name(repo)),
            None => "detente: conflicts".into(),
        }
    }

    /// The view's tab label: how many conflicts are left, and its repository's name.
    pub fn label(&self) -> String {
        let left = match self.session.left() {
            0 => "no conflicts".to_owned(),
            1 => "1 conflict".to_owned(),
            n => format!("{n} conflicts"),
        };
        match self.repo.as_ref().map(repo_name) {
            Some(name) => format!("{left} in {name}"),
            None => left,
        }
    }

    /// The index of the first row at least partly in view.
    pub fn scroll_top(&self) -> usize {
        self.rows.logical_scroll_top().item_ix
    }

    /// Scrolls the rows by `lines` lines, and `pages` of what is in view less a line. The
    /// current conflict stays. It stops at a row not laid out yet, which the list takes to have no
    /// height: its own `scroll_by` goes past all of those.
    fn scroll(&self, lines: f32, pages: f32, window: &Window, cx: &mut Context<Self>) {
        let line = window.line_height();
        let page = (self.rows.viewport_bounds().size.height - line).max(line);
        let to = |item_ix, offset_in_item| {
            self.rows.scroll_to(ListOffset {
                item_ix,
                offset_in_item,
            });
        };
        // The list tells the bounds of the rows from the one at the top on.
        let height = |row| {
            to(row, px(0.));
            self.rows.bounds_for_item(row).map(|row| row.size.height)
        };
        let top = self.rows.logical_scroll_top();
        let mut row = top.item_ix;
        let mut within = top.offset_in_item + line * lines + page * pages;
        while within < px(0.) {
            let Some(above) = row.checked_sub(1).and_then(height) else {
                within = px(0.);
                break;
            };
            row -= 1;
            within += above;
        }
        while within > px(0.) {
            match height(row) {
                Some(height) if height > within => break,
                Some(height) => {
                    row += 1;
                    within -= height;
                }
                None => within = px(0.),
            }
        }
        to(row, within);
        cx.notify();
    }

    /// Shows `file`, resetting the rows when it is not the one shown.
    fn show(&mut self, file: usize) {
        if file != self.file {
            self.file = file;
            self.find.left_file();
            self.nav.left_file();
            self.reset_rows();
        }
    }

    /// Whether closing would lose work: a conflict settled in a file that is not written and
    /// staged since, or the result editor open.
    pub fn has_unwritten(&self) -> bool {
        self.editing.is_some() || !self.unwritten().is_empty()
    }

    /// The files with conflicts settled and not written and staged since, and how many each
    /// has.
    pub fn unwritten(&self) -> Vec<(PathBuf, usize)> {
        let settled = |region: &&Region| match region {
            Region::Conflict { state, .. } => *state != State::Open,
            Region::Edited { .. } => true,
            Region::Unchanged(_) | Region::Merged { .. } => false,
        };
        let files = self.session.files.iter().enumerate();
        (files.filter(|(i, _)| !self.staged.contains(i)))
            .map(|(_, f)| (f.path.clone(), f.regions.iter().filter(settled).count()))
            .filter(|(_, settled)| *settled > 0)
            .collect()
    }

    /// Conflicts left, across files ([`Session::left`]). With no files, as when git resolved them
    /// as they were before, the operation is only to be continued.
    pub fn summary(&self) -> String {
        match (self.session.left(), self.operation) {
            (0, Some(op)) if self.session.files.is_empty() => {
                format!("no conflicts left: continue the {op}")
            }
            (0, _) => "no conflicts left".into(),
            (1, _) => "1 conflict left".into(),
            (n, _) => format!("{n} conflicts left"),
        }
    }

    /// Makes `to` current, showing its file and scrolling its row into view: without one, the
    /// shown file's first open conflict, else its first settled one.
    fn go(&mut self, to: Option<Cursor>) {
        // Anything done in between drops a pending skip or abort question: it asks again.
        self.confirming = None;
        let to = to.or_else(|| {
            let file = self.session.files.get(self.file)?;
            let region = file.open().next().or_else(|| file.conflicts().next())?;
            Some(Cursor {
                file: self.file,
                region,
            })
        });
        if let Some(c) = to {
            self.show(c.file);
            self.reveal(c.region);
        }
        self.cursor = to;
    }

    /// Goes to `to`, or stays and says what is left when there is none to step to.
    fn step_to(&mut self, to: Option<Cursor>) {
        if to.is_some() {
            return self.go(to);
        }
        self.confirming = None;
        self.status = self.summary();
    }

    /// Scrolls the first row of region `region` to the top, below a few rows of context, unless
    /// all of it is in view. Rows far off screen have no measured height, so this scrolls by row,
    /// not by pixels.
    fn reveal(&mut self, region: usize) {
        self.split_rows();
        let rows = self.rows_of(region);
        let view = self.rows.viewport_bounds();
        let bounds = |ix| self.rows.bounds_for_item(ix);
        let top = bounds(rows.start).is_some_and(|b| b.top() >= view.top());
        let last = rows.end.max(rows.start + 1) - 1;
        let bottom = bounds(last).is_some_and(|b| b.bottom() <= view.bottom());
        if !(top && bottom) {
            self.rows.scroll_to(ListOffset {
                item_ix: rows.start.saturating_sub(CONTEXT_ABOVE),
                offset_in_item: px(0.0),
            });
        }
    }

    /// Shows `file`, at its first open conflict, else its first one.
    pub fn select_file(&mut self, file: usize) {
        if file < self.session.files.len() {
            self.show(file);
            self.go(None);
        }
    }

    /// Makes conflict `region` of the shown file the current one.
    pub fn select_region(&mut self, region: usize) {
        self.confirming = None;
        self.cursor = Some(Cursor {
            file: self.file,
            region,
        });
    }

    /// Shows or hides the merge base's column; the rows' heights change with it.
    pub fn toggle_base(&mut self) {
        self.show_base = !self.show_base;
        self.rows.remeasure();
    }

    pub fn next(&mut self) {
        let to = self.session.next_open(self.cursor);
        self.step_to(to);
    }

    pub fn previous(&mut self) {
        let to = self.session.previous_open(self.cursor);
        self.step_to(to);
    }

    /// Steps to the next conflict, settled ones too.
    pub fn next_any(&mut self) {
        let to = self.session.next_any(self.cursor);
        self.step_to(to);
    }

    /// Steps to the previous conflict, settled ones too.
    pub fn previous_any(&mut self) {
        let to = self.session.previous_any(self.cursor);
        self.step_to(to);
    }

    /// Gives the conflicts of the last choice, or of the magic wand's run, the states they had
    /// before it.
    pub fn undo(&mut self) {
        if self.editing_whole(None) {
            return;
        }
        self.confirming = None;
        // The conflict being edited has no place in regions the file had before.
        if let Some(Undo::Regions(file, _)) = self.undo.last()
            && (self.editing.as_ref()).is_some_and(|open| open.at.file == *file)
        {
            self.status = "finish editing the result first".into();
            return;
        }
        let Some(step) = self.undo.pop() else {
            self.status = "nothing to undo".into();
            return;
        };
        self.overwrite = None;
        self.markers = None;
        self.nothing_left = false;
        match step {
            Undo::States(states) => {
                for (c, state) in &states {
                    self.session.files[c.file].set(c.region, state.clone());
                    self.staged.remove(&c.file);
                    self.given_back(*c, state);
                }
                self.rows.remeasure();
                self.go(states.first().map(|(c, _)| *c));
            }
            Undo::Regions(file, regions) => {
                self.set_regions(file, regions);
                self.show(file);
                self.go(None);
            }
            Undo::Kept(kept) => {
                let Some(repo) = &self.repo else {
                    return;
                };
                // What was made of the file since is not undone with it.
                let refused = match repo.read_unmerged(&kept.path) {
                    Ok(now) if now == kept.after => repo.restore_unmerged(&kept.before).err(),
                    Ok(_) => {
                        self.status =
                            format!("{} changed since: undo that first", kept.path.display());
                        // Behind what else there is to undo.
                        self.undo.insert(0, Undo::Kept(kept));
                        return;
                    }
                    Err(error) => Some(error),
                };
                if let Some(error) = refused {
                    self.status = error.to_string();
                    self.undo.push(Undo::Kept(kept));
                    return;
                }
                let before = self.kept_rows().filter(|k| k.at < kept.at).count();
                let at = kept.at.saturating_sub(before).min(self.session.other.len());
                self.status = format!("put {} back as it was", kept.path.display());
                self.session.other.insert(at, (kept.path, kept.error));
                return;
            }
        }
        self.status = self.summary();
    }

    /// The files kept a side of that are shown settled, by the place of their rows.
    fn kept_rows(&self) -> impl Iterator<Item = &KeptSide> {
        self.undo.iter().filter_map(|u| match u {
            Undo::Kept(kept) => Some(&**kept),
            _ => None,
        })
    }

    /// Whether the whole result of file `file`, or of any, is being edited: its conflicts are
    /// not settled apart from that, and the status says so.
    fn editing_whole(&mut self, file: Option<usize>) -> bool {
        let editing = (self.editing.as_ref())
            .is_some_and(|open| open.whole && file.is_none_or(|file| file == open.at.file));
        if editing {
            self.confirming = None;
            self.status = "finish editing the whole result first".into();
        }
        editing
    }

    /// Gives file `file` other regions, which no choice made before knows the places of.
    fn set_regions(&mut self, file: usize, regions: Vec<Region>) {
        self.session.files[file].regions = regions;
        self.changes.retain(|(f, _), _| *f != file);
        self.staged.remove(&file);
        self.cursor = None;
        if self.file == file {
            self.split_rows();
            self.rows.remeasure();
        }
    }

    pub fn magic_wand(&mut self) {
        if self.editing_whole(None) {
            return;
        }
        self.confirming = None;
        self.nothing_left = false;
        let open: Vec<Cursor> = (self.session.files.iter().enumerate())
            .flat_map(|(file, f)| f.open().map(move |region| Cursor { file, region }))
            .collect();
        let settled = self.session.magic_wand();
        let step: Vec<_> = (open.into_iter())
            .filter(|c| !self.session.files[c.file].open().any(|r| r == c.region))
            .map(|c| (c, State::Open))
            .collect();
        if !step.is_empty() {
            self.undo.push(Undo::States(step));
        }
        self.rows.remeasure();
        self.status = format!("magic wand settled {settled}; {}", self.summary());
        if !self.current_is_open() {
            let to = self.session.next_open(self.cursor);
            self.go(to.or(self.cursor));
        }
    }

    fn current_is_open(&self) -> bool {
        self.cursor.is_some_and(|c| {
            matches!(
                self.session.files[c.file].regions.get(c.region),
                Some(Region::Conflict {
                    state: State::Open,
                    ..
                })
            )
        })
    }

    /// Sets the current conflict's state; settling one moves to the next open conflict.
    pub fn set(&mut self, state: State) {
        let Some(c) = self.cursor else {
            self.status = NO_CONFLICT.into();
            return;
        };
        if self.editing_whole(Some(c.file)) {
            return;
        }
        let settles = state != State::Open;
        if !self.settle(c, state) {
            return;
        }
        if settles && let Some(next) = self.session.next_open(Some(c)) {
            self.go(Some(next));
        }
        self.status = self.summary();
    }

    /// Gives conflict `at` another state, which undo takes back. Returns whether there is one.
    fn settle(&mut self, at: Cursor, state: State) -> bool {
        let regions = &self.session.files[at.file].regions;
        let Some(Region::Conflict { state: was, .. }) = regions.get(at.region) else {
            return false;
        };
        if *was != state {
            let was = was.clone();
            self.undo.push(Undo::States(vec![(at, was)]));
        }
        let file = &mut self.session.files[at.file];
        file.set(at.region, state);
        if let Some(choice) = self.choice_at(at) {
            choice.users = true;
        }
        self.confirming = None;
        self.nothing_left = false;
        self.overwrite = None;
        self.markers = None;
        self.staged.remove(&at.file);
        if at.file == self.file {
            self.rows.remeasure_items(self.rows_of(at.region));
        }
        true
    }

    /// Opens the result editor on the current conflict: its result when settled, else ours.
    /// An open editor gets the focus back instead, keeping its edits.
    pub fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirming = None;
        if let Some(open) = &self.editing {
            let focus = open.editor.read(cx).editor.focus_handle(cx);
            window.focus(&focus, cx);
            self.status = format!("finish editing the result first: {}", self.edit_keys(cx));
            // A whole result's editor is drawn in its own file's place.
            if open.whole {
                self.show(open.at.file);
            }
            return;
        }
        if self.busy {
            return;
        }
        let Some(c) = self.cursor else {
            self.status = NO_CONFLICT.into();
            return;
        };
        let Some(file) = self.session.files.get(c.file) else {
            return;
        };
        let Some(region @ Region::Conflict { .. }) = file.regions.get(c.region) else {
            return;
        };
        let original = region.result().unwrap_or_else(|| region.ours().to_owned());
        // Text put in an empty conflict ends its line as the sides' text does: a line break,
        // unless a side ends the file without one.
        let newline = match original.is_empty() {
            false => original.ends_with('\n'),
            true => [region.ours(), region.theirs(), region.base()]
                .iter()
                .all(|side| side.is_empty() || side.ends_with('\n')),
        };
        let first_line = self.result_line(c);
        self.open_editor(c, false, (original, newline), (first_line, 0), window, cx);
    }

    /// Opens the editor on the shown file's whole result, at the current conflict: open
    /// conflicts are in it with their markers. An open editor gets the focus back instead.
    pub fn edit_whole(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirming = None;
        if self.editing.is_some() {
            return self.edit(window, cx);
        }
        let Some(file) = self.session.files.get(self.file).filter(|_| !self.busy) else {
            return;
        };
        let current = self.cursor.filter(|c| c.file == self.file);
        let line = current.map_or(0, |c| file.editable_line(c.region));
        let at = current.unwrap_or(Cursor {
            file: self.file,
            region: 0,
        });
        let original = file.editable();
        let newline = original.is_empty() || original.ends_with('\n');
        self.open_editor(at, true, (original, newline), (0, line), window, cx);
    }

    /// Opens the editor on `original`, a result that ends in a line break if `newline`, its
    /// first line numbered from `lines`' first and its cursor on `lines`' second.
    fn open_editor(
        &mut self,
        at: Cursor,
        whole: bool,
        (original, newline): (String, bool),
        lines: (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ending = match newline {
            true if original.ends_with("\r\n") => "\r\n",
            true => "\n",
            false => "",
        };
        let shown = original
            .strip_suffix(ending)
            .unwrap_or(&original)
            .to_owned();
        let repo = self.repo.clone().unwrap_or_else(|| Repo::at("."));
        let path = self.session.files[at.file].path.clone();
        let editor = cx
            .new(|cx| crate::code::CodeView::scratch(repo, path, shown.clone(), lines, window, cx));
        let focus = editor.read(cx).editor.focus_handle(cx);
        window.focus(&focus, cx);
        self.confirm_cancel = false;
        self.editing = Some(ResultEdit {
            at,
            whole,
            editor,
            original,
            shown,
            ending,
        });
        self.status = format!("editing the result: {}", self.edit_keys(cx));
    }

    /// The result's line (from 0) conflict `at` starts on: an open conflict's result is ours,
    /// as the result column shows it.
    fn result_line(&self, at: Cursor) -> usize {
        let Some(file) = self.session.files.get(at.file) else {
            return 0;
        };
        (file.regions[..at.region.min(file.regions.len())].iter())
            .map(result_lines)
            .sum()
    }

    /// Resolves the edited conflict with the editor's text and closes the editor. The text
    /// ends in a newline when the conflict's did, and unchanged text keeps the original.
    pub fn apply_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.editing.take() else {
            return;
        };
        let mut text = open.editor.read(cx).editor.read(cx).value().to_string();
        if text == open.shown {
            text.clone_from(&open.original);
        } else if !text.is_empty() {
            text.push_str(open.ending);
        }
        self.show(open.at.file);
        if open.whole {
            match self.session.files[open.at.file].edited(&text) {
                Ok(file) => self.take_whole(open.at.file, file),
                // The editor stays, at the line that stands in the way.
                Err((line, why)) => {
                    self.status = format!("line {}: {why}", line + 1);
                    open.editor
                        .update(cx, |code, cx| code.go_to_text_line(line, window, cx));
                    self.editing = Some(open);
                    return;
                }
            }
        } else {
            self.cursor = Some(open.at);
            self.set(State::Chosen(Choice::Custom(text)));
        }
        window.focus(&self.focus, cx);
    }

    /// Takes `edited`, what editing the whole result of file `file` made of it, and goes to its
    /// first open conflict, or the next one there is.
    fn take_whole(&mut self, file: usize, edited: FileResolution) {
        self.confirming = None;
        if edited != self.session.files[file] {
            self.overwrite = None;
            self.markers = None;
            let was = self.session.files[file].regions.clone();
            self.undo.push(Undo::Regions(file, was));
            self.set_regions(file, edited.regions);
            let last = Cursor {
                file,
                region: usize::MAX,
            };
            let first = self.session.files[file].open().next();
            let to = (first.map(|region| Cursor { file, region }))
                .or_else(|| self.session.next_open(Some(last)));
            self.go(to);
        }
        self.status = self.summary();
    }

    /// Closes the editor without changing the conflict. With `force` unset, an editor whose
    /// text changed stays open the first time and says how to drop the edits.
    pub fn cancel_edit(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.editing else {
            window.focus(&self.focus, cx);
            return;
        };
        let changed = *open.editor.read(cx).editor.read(cx).value() != *open.shown;
        if changed && !force && !self.confirm_cancel {
            self.confirm_cancel = true;
            self.status = match crate::settings::settings(cx).vim {
                true => "the result was edited: :w applies, :q! drops the edits".into(),
                false => {
                    "the result was edited: alt-enter applies, escape again drops the edits".into()
                }
            };
            return;
        }
        self.editing = None;
        self.status = self.summary();
        window.focus(&self.focus, cx);
    }

    /// The keys that end the result editor.
    fn edit_keys(&self, cx: &App) -> &'static str {
        match crate::settings::settings(cx).vim {
            true => ":w applies, :q cancels",
            false => "alt-enter applies, escape cancels",
        }
    }

    /// The open editor when it is on the `whole` result of the shown file, or on a conflict's.
    fn editor_panel(&self, whole: bool, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let open = (self.editing.as_ref())
            .filter(|open| open.whole == whole && (!whole || open.at.file == self.file))?;
        let editor = &open.editor;
        let keys = self.edit_keys(cx);
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        Some(
            v_flex()
                .key_context(crate::RESULT_EDITOR_CONTEXT)
                // In vim mode escape leaves insert mode; `:q` closes the editor.
                .on_action(cx.listener(|this, _: &Escape, window, cx| {
                    if !crate::settings::settings(cx).vim {
                        this.cancel_edit(false, window, cx);
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|this, _: &CancelEdit, window, cx| {
                    this.cancel_edit(false, window, cx);
                    cx.notify();
                }))
                .on_action(cx.listener(|this, _: &DiscardEdit, window, cx| {
                    this.cancel_edit(true, window, cx);
                    cx.notify();
                }))
                // The editor has no other places to go to.
                .on_action(|_: &GoBack, _, _| {})
                .on_action(|_: &GoForward, _, _| {})
                .border_color(border)
                .map(|d| match whole {
                    true => d.flex_1().min_w_0().h_full(),
                    false => d.border_t_1(),
                })
                .child(div().px_2().text_color(muted).child(match whole {
                    true => format!("Whole result ({keys})"),
                    false => format!("Result ({keys})"),
                }))
                .child(
                    div()
                        .map(|d| match whole {
                            true => d.flex_1().min_h_0(),
                            false => d.h(px(280.0)),
                        })
                        .child(editor.clone()),
                )
                .into_any_element(),
        )
    }

    /// Asks `question` before what `asked` says is done, in place of another not answered.
    fn ask(&mut self, asked: Asked, question: String) {
        self.not_yet();
        self.confirming = Some(asked);
        self.status = question;
    }

    /// Drops a question asked and not answered: skipping, aborting, taking a stash
    /// out, or writing the shown file.
    pub fn not_yet(&mut self) {
        self.confirming = None;
        self.overwrite = None;
        self.markers = None;
        self.status = self.summary();
    }

    /// `ask`, shown selected while the view asks before running its action. The question is
    /// under the toolbar ([`Self::question`]), so that no button moves.
    fn asking(&self, ask: Button, asked: bool) -> gpui::AnyElement {
        ask.selected(asked).into_any_element()
    }

    /// What the view asks to be confirmed, by the button that confirms it, what it does, and
    /// the action it runs.
    fn asked(&self) -> Option<(&'static str, &'static str, Box<dyn gpui::Action>)> {
        if self.overwrite == Some(self.file) {
            return Some((
                "confirm-overwrite",
                "overwrite the edits",
                Box::new(MarkResolved),
            ));
        }
        if self.markers == Some(self.file) {
            return Some((
                "confirm-marker",
                "save with the marker",
                Box::new(MarkResolved),
            ));
        }
        match self.confirming? {
            Asked::TakeStashOut => Some((
                "confirm-stash-out",
                "take the stash out",
                Box::new(TakeStashOut),
            )),
            Asked::Step(Step::Skip) => {
                Some(("confirm-skip", "skip the commit", Box::new(SkipOperation)))
            }
            Asked::Step(Step::Abort) => Some(("confirm-abort", "abort", Box::new(AbortOperation))),
            Asked::Step(Step::Continue) => None,
        }
    }

    /// The question under the toolbar, as the status asks it: "Confirm: `what`" and Not yet.
    fn question(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        let (id, what, action) = self.asked()?;
        let border = cx.theme().border;
        Some(
            h_flex()
                .gap_1()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(border)
                .child(div().min_w_0().px_1().child(self.status.clone()))
                .child(
                    Button::new(id)
                        .danger()
                        .small()
                        .label(format!("Confirm: {what}"))
                        .debug_selector(move || id.into())
                        .on_answer(move |_, window, cx| {
                            window.dispatch_action(action.boxed_clone(), cx);
                        }),
                )
                .child(
                    Button::new((id, 1usize))
                        .ghost()
                        .small()
                        .label("Not yet")
                        .debug_selector(|| "not-yet".into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.not_yet();
                            cx.notify();
                        })),
                ),
        )
    }

    /// Resolves non-text conflict `i` (of the session's `other`) with one side's version as it
    /// is, or that side's deletion, and stages it (CONFLI-7); the status says which, or why it
    /// failed.
    pub fn keep_side(&mut self, i: usize, side: Keep) -> Result<(), String> {
        self.confirming = None;
        if self.busy {
            return Err("a step is still running".into());
        }
        let (Some(repo), Some((path, _))) = (&self.repo, self.session.other.get(i)) else {
            return Ok(());
        };
        let shown = path.display().to_string();
        let (whose, as_it) = match side {
            Keep::Ours => ("our", "our side"),
            Keep::Theirs => ("their", "their side"),
        };
        let result = repo.read_unmerged(path).and_then(|before| {
            let kept = repo.keep(path, side)?;
            Ok((before, kept, repo.read_unmerged(path)?))
        });
        match result {
            Ok((before, kept, after)) => {
                let mut at = i;
                let mut places: Vec<usize> = self.kept_rows().map(|k| k.at).collect();
                places.sort_unstable();
                for place in places {
                    if place <= at {
                        at += 1;
                    }
                }
                let (path, error) = self.session.other.remove(i);
                if let Some(choice) = self.by_agent.get_mut(&(path.clone(), 0)) {
                    choice.users = true;
                }
                self.undo.push(Undo::Kept(Box::new(KeptSide {
                    path,
                    error,
                    at,
                    side,
                    kept,
                    before,
                    after,
                })));
                self.status = match kept {
                    true => format!("kept {whose} version of {shown}"),
                    false => format!("deleted {shown}, as {as_it} did"),
                };
                Ok(())
            }
            Err(error) => {
                self.status = error.to_string();
                Err(self.status.clone())
            }
        }
    }

    /// Ends the step the operation in progress stopped on (GITOPS-6). Continuing first writes
    /// and stages every resolved file, and needs no open conflicts; aborting asks once. Git
    /// runs off the UI thread, then the unmerged files are read again: a rebase or sequence that
    /// stops on a later commit shows its conflicts.
    pub fn step(&mut self, step: Step, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some((repo, op)) = self.steppable(cx) else {
            return;
        };
        match step {
            Step::Continue => {
                self.confirming = None;
                let Some(files) = self.settled(true) else {
                    return;
                };
                if !files.is_empty() {
                    let staging = self.stage(files, cx);
                    cx.spawn(async move |this, cx| {
                        if staging.await.is_ok() {
                            let _ = this.update(cx, |this, cx| {
                                this.step(step, cx);
                                cx.notify();
                            });
                        }
                    })
                    .detach();
                    return;
                }
            }
            Step::Skip if !op.can_skip() => {
                self.status = format!("a {op} has no commit to skip");
                return;
            }
            // Both drop the resolutions: they run when asked twice in a row.
            Step::Skip | Step::Abort if self.confirming != Some(Asked::Step(step)) => {
                let question = match step {
                    Step::Skip => "skip this commit? its resolutions are lost".into(),
                    _ => format!("abort the {op}? resolutions are lost"),
                };
                self.ask(Asked::Step(step), question);
                return;
            }
            Step::Skip | Step::Abort => {}
        }
        // What is typed in the box counts, however it is continued.
        let typed = self.message.as_ref().filter(|_| step == Step::Continue);
        let typed = typed.map(|input| input.read(cx).value().trim().to_owned());
        self.spawn_step(repo, op, step, typed.filter(|typed| !typed.is_empty()), cx);
    }

    /// Continues as the view's Continue does (CONFLI-3): the first press shows the message git
    /// prepared for the commit, to edit, and the next writes it back and goes on. An operation
    /// with no message, such as `git am`, goes on at once.
    pub fn continue_with_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some((repo, op)) = self.steppable(cx) else {
            return;
        };
        self.confirming = None;
        let Some(files) = self.settled(true) else {
            return;
        };
        if !files.is_empty() {
            let staging = self.stage(files, cx);
            cx.spawn_in(window, async move |this, cx| {
                if staging.await.is_ok() {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.continue_with_message(window, cx);
                        cx.notify();
                    });
                }
            })
            .detach();
            return;
        }
        if let Some(input) = &self.message {
            let message = input.read(cx).value().trim().to_owned();
            if message.is_empty() {
                self.status = "the commit message is empty".into();
                return;
            }
            self.drop_message(window, cx);
            self.spawn_step(repo, op, Step::Continue, Some(message), cx);
            return;
        }
        self.busy = true;
        let task = cx
            .background_spawn(async move { (repo.picks_nothing(op), repo.operation_message(op)) });
        cx.spawn_in(window, async move |this, cx| {
            let (nothing, message) = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                this.nothing_left = nothing;
                match message {
                    // Git would refuse to commit it, and says to skip it.
                    _ if nothing => {
                        this.status = "nothing is left of this commit: skip it".into();
                    }
                    Ok(Some(message)) => this.show_message(message, window, cx),
                    Ok(None) => this.step(Step::Continue, cx),
                    Err(error) => this.status = error.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The repository and operation a step would act on; `None`, with the status saying why,
    /// when there is none or an edit is open.
    fn steppable(&mut self, cx: &App) -> Option<(Repo, Operation)> {
        if self.editing.is_some() {
            self.status = format!("finish editing the result first: {}", self.edit_keys(cx));
            return None;
        }
        let (Some(repo), Some(op)) = (self.repo.clone(), self.operation) else {
            self.status = "no merge, rebase, cherry-pick, revert, or am in progress".into();
            return None;
        };
        Some((repo, op))
    }

    /// Opens the box holding `message` for editing; secondary-enter in it continues.
    fn show_message(&mut self, message: String, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx).auto_grow(3, 12);
            state.set_value(message, window, cx);
            state
        });
        cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter {
                secondary: true, ..
            } = event
            {
                this.continue_with_message(window, cx);
                cx.notify();
            }
        })
        .detach();
        input.update(cx, |state, cx| state.focus(window, cx));
        // A new box is not drawn yet, so focus it again once it is.
        let box_ = input.downgrade();
        window.on_next_frame(move |window, cx| {
            let _ = box_.update(cx, |state, cx| state.focus(window, cx));
        });
        self.message = Some(input);
        self.status = "edit the commit message, then continue".into();
    }

    /// Closes the commit message box and takes the keys back.
    fn drop_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.message.take().is_some() {
            window.focus(&self.focus, cx);
        }
    }

    /// Runs `step`, writing `message` for its commit first.
    fn spawn_step(
        &mut self,
        repo: Repo,
        op: Operation,
        step: Step,
        message: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.confirming = None;
        self.busy = true;
        self.status = format!("{op}: running...");
        let task = cx.background_spawn(async move {
            let was = match step {
                Step::Abort => None,
                Step::Continue | Step::Skip => repo.began_at(op),
            };
            let done = match step {
                Step::Continue => match message {
                    Some(message) => repo.continue_with(op, &message),
                    None => repo.continue_operation(op),
                },
                Step::Skip => repo.skip_operation(op),
                Step::Abort => repo.abort_operation(op),
            };
            (done, was, watch::Reading::of(&repo, &[]))
        });
        cx.spawn(async move |this, cx| {
            let (done, was, now) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.stepped(op, step, done, was, now, cx);
                cx.emit(Stepped);
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows how `step` of `op` went. `was` is the commit the branch was at when it began.
    fn stepped(
        &mut self,
        op: Operation,
        step: Step,
        done: Result<(), git::Error>,
        was: Option<String>,
        reading: watch::Reading,
        cx: &mut App,
    ) {
        self.busy = false;
        if let Err(error) = &done
            && step != Step::Continue
            && (reading.operation, &reading.commits) == (self.operation, &self.commits)
        {
            // Nothing was done: what was settled stays.
            let why = error.to_string();
            self.reread(reading, cx);
            self.status = why;
            return;
        }
        // On to another commit: what stopped it are that one's conflicts.
        let moved = self.commits.1 != reading.commits.1;
        let now = reading.operation;
        let Some(conflicts) = self.take_in(reading, cx) else {
            return;
        };
        let was = was.as_deref().map(|oid| oid.get(..8).unwrap_or(oid));
        let ended = match (step, was) {
            (Step::Abort, _) => "aborted".into(),
            (_, None) => "finished".into(),
            (_, Some(was)) => format!("finished, was at {was}"),
        };
        self.status = match (done, now) {
            (Err(error), Some(_)) if conflicts && moved || error.resolved_as_before() => {
                format!("the {op} stopped again; {}", self.summary())
            }
            // Where it was: git refused, and says why.
            (Err(error), _) => error.to_string(),
            (Ok(()), Some(_)) if conflicts => {
                format!("the {op} stopped again; {}", self.summary())
            }
            (Ok(()), Some(now)) => format!("the {now} stopped without conflicts"),
            (Ok(()), None) if conflicts => {
                format!("{op} {ended}, {STASH_CONFLICTS}; {}", self.summary())
            }
            (Ok(()), None) => {
                let how = match step {
                    Step::Abort => "was aborted",
                    Step::Skip => "ended with its last commit skipped",
                    Step::Continue => "finished",
                };
                self.ended_with(op, how);
                if let (Some(said), Some(was)) = (&mut self.ended, was) {
                    said.push_str(&format!(" The branch was at {was}."));
                }
                format!("{op} {ended}")
            }
        };
    }

    /// Notes that `op` is over, `how`, for the page that says so, when no file conflicts any
    /// more.
    fn ended_with(&mut self, op: Operation, how: &str) {
        if self.session.files.is_empty() && self.session.other.is_empty() {
            self.ended = Some(format!("The {op} {how}."));
        }
    }

    /// What the operation `op`, which began outside the view, is called: `merge of price-rework`,
    /// `rebase onto main`.
    fn started(&self, op: Operation) -> String {
        match (op, &self.sides) {
            (Operation::Rebase, (Some(onto), _)) if onto.starts_with("onto ") => {
                format!("rebase {onto}")
            }
            (Operation::Rebase | Operation::Am, _) => op.to_string(),
            (_, (_, Some(name))) => format!("{op} of {name}"),
            _ => op.to_string(),
        }
    }

    /// Shows what was read in place of what is shown, and returns whether files conflict. `None`
    /// when they could not be read, which the status then says.
    fn take_in(&mut self, reading: watch::Reading, cx: &mut App) -> Option<bool> {
        self.operation = reading.operation;
        self.stash = reading.stash;
        self.sides = reading.sides;
        self.commits = reading.commits;
        match reading.session {
            Ok(session) => {
                let conflicts = !session.files.is_empty() || !session.other.is_empty();
                self.replace(session, cx);
                Some(conflicts)
            }
            Err(error) => {
                self.status = error.to_string();
                None
            }
        }
    }

    /// Shows `session` in place of the one shown.
    fn replace(&mut self, session: Session, cx: &mut App) {
        self.keep_untold(None, cx);
        self.session = session;
        self.columns.clear();
        self.changes.clear();
        self.staged.clear();
        self.overwrite = None;
        self.markers = None;
        self.written.clear();
        self.editing = None;
        self.message = None;
        self.nothing_left = false;
        self.ended = None;
        self.undo.clear();
        let cursor = self.session.next_open(None);
        self.file = usize::MAX;
        self.show(cursor.map_or(0, |c| c.file));
        self.go(cursor);
    }

    /// What replaces the columns once the operation is over: how it ended, and where to go on.
    fn ended_page(&self, said: String, cx: &Context<Self>) -> gpui::Div {
        let go = |id: &'static str, label: &'static str, action: Box<dyn gpui::Action>| {
            Button::new(id)
                .small()
                .label(label)
                .debug_selector(move || id.into())
                .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
        };
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_3()
            .debug_selector(|| "conflicts-ended".into())
            .child(
                div()
                    .text_lg()
                    .text_color(cx.theme().foreground)
                    .child(said),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(go("close-tab", "Close tab", Box::new(CloseTab)).primary())
                    .child(go("show-graph", "Commit Graph", Box::new(ShowGraph))),
            )
    }

    /// The commit message being edited before continuing, over the toolbar.
    fn message_panel(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        let input = self.message.as_ref()?;
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let heading = h_flex()
            .gap_2()
            .text_xs()
            .child(div().flex_1().text_color(muted).child("Commit message"))
            .child(
                Button::new("message-not-yet")
                    .ghost()
                    .xsmall()
                    .label("Not yet")
                    .debug_selector(|| "message-not-yet".into())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.drop_message(window, cx);
                        this.not_yet();
                        cx.notify();
                    })),
            );
        Some(
            v_flex()
                .gap_1()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(border)
                .debug_selector(|| "commit-message".into())
                .on_action(cx.listener(|this, _: &Escape, window, cx| {
                    this.drop_message(window, cx);
                    this.not_yet();
                    cx.notify();
                }))
                .child(heading)
                .child(Textarea::new(input)),
        )
    }

    /// The actions, grouped: the magic wand, stepping through conflicts, what to take for the
    /// current one, editing and marking the file, and the operation's own steps on the right.
    /// Each button's tooltip shows its key.
    fn toolbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let context = Some(crate::CONFLICTS_CONTEXT);
        let button = |id: &'static str, tip: &'static str, action: Box<dyn gpui::Action>| {
            Button::new(id)
                .small()
                .tooltip_with_action(tip, &*action, context)
                .on_click(move |_, window, cx| {
                    window.dispatch_action(action.boxed_clone(), cx);
                })
        };
        let separator = || crate::chrome::separator(cx);
        let group = || crate::chrome::group(cx);
        // The next step is filled, with a border too so that it keeps its width. The others only
        // have a border.
        let step = |b: Button, next: bool| {
            if next {
                b.primary().border_1()
            } else {
                b.outline()
            }
        };
        // The current conflict's choice, shown chosen in the control.
        let chosen = self.cursor.and_then(|c| {
            match self.session.files.get(c.file)?.regions.get(c.region)? {
                Region::Conflict {
                    state: State::Chosen(choice),
                    ..
                } => Some(choice.clone()),
                _ => None,
            }
        });
        // Marking is the next step once the shown file has nothing open.
        let open = self.session.left();
        let whole = self.editing.as_ref().is_some_and(|open| open.whole);
        let ready = !self.staged.contains(&self.file)
            && self
                .session
                .files
                .get(self.file)
                .is_some_and(|f| f.open().count() == 0);
        // What the result takes for the current conflict, as one segmented control.
        let take = group().gap(px(2.)).p(px(1.)).children(
            [
                (
                    "ours",
                    "Ours",
                    "Take ours",
                    Choice::Ours,
                    Box::new(AcceptOurs) as Box<dyn gpui::Action>,
                ),
                (
                    "theirs",
                    "Theirs",
                    "Take theirs",
                    Choice::Theirs,
                    Box::new(AcceptTheirs),
                ),
                (
                    "ours-theirs",
                    "Ours + theirs",
                    "Take ours, then theirs",
                    Choice::OursThenTheirs,
                    Box::new(AcceptOursThenTheirs),
                ),
                (
                    "theirs-ours",
                    "Theirs + ours",
                    "Take theirs, then ours",
                    Choice::TheirsThenOurs,
                    Box::new(AcceptTheirsThenOurs),
                ),
                (
                    "base",
                    "Base",
                    "Take the base",
                    Choice::Base,
                    Box::new(AcceptBase),
                ),
            ]
            .map(|(id, label, tip, choice, action)| {
                button(id, tip, action)
                    .ghost()
                    .xsmall()
                    .label(label)
                    .selected(chosen.as_ref() == Some(&choice))
            }),
        );
        // A narrow tab wraps it, so that no button is out of reach.
        h_flex()
            .min_h(px(36.))
            .flex_wrap()
            .gap_1()
            .px_2()
            .child(
                button(
                    "wand",
                    "Apply every obvious resolution",
                    Box::new(MagicWand),
                )
                .outline()
                .icon(IconName::WandSparkles)
                .label("Magic wand"),
            )
            .child(separator())
            .child(
                group()
                    .child(
                        button("previous", "Previous conflict", Box::new(PreviousConflict))
                            .ghost()
                            .xsmall()
                            .icon(IconName::ChevronUp),
                    )
                    .child(
                        button("next", "Next conflict", Box::new(NextConflict))
                            .ghost()
                            .xsmall()
                            .icon(IconName::ChevronDown),
                    ),
            )
            .child(
                button("show-base", "Show the merge base", Box::new(ToggleBase))
                    .outline()
                    .icon(IconName::GitCommitHorizontal)
                    .label("Base")
                    .selected(self.show_base),
            )
            .child(separator())
            .child(div().text_xs().text_color(muted).child("Take"))
            .child(take)
            .child(
                button("reopen", "Reopen the conflict", Box::new(Reopen))
                    .outline()
                    .icon(IconName::Undo2),
            )
            .child(
                button("undo", "Undo the last choice", Box::new(UndoChoice))
                    .outline()
                    .label("Undo")
                    .disabled(self.undo.is_empty()),
            )
            .child(separator())
            .child(
                group()
                    .child(
                        button("edit", "Edit the result", Box::new(EditResult))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Pencil)
                            .debug_selector(|| "edit-result".into())
                            // Not by the action, which a button with the focus does not take.
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        button(
                            "edit-whole",
                            "Edit the file's whole result",
                            Box::new(EditWholeResult),
                        )
                        .ghost()
                        .xsmall()
                        .icon(IconName::FileCode)
                        .selected(whole)
                        .debug_selector(|| "edit-whole".into()),
                    ),
            )
            .child(
                self.asking(
                    button("resolved", "Mark the file resolved", Box::new(MarkResolved))
                        .map(|b| step(b, ready))
                        .icon(IconName::Check)
                        .label("Mark resolved"),
                    self.overwrite == Some(self.file) || self.markers == Some(self.file),
                ),
            )
            .when(self.stash.is_some(), |bar| {
                let title = "Put these files back as they were before the stash, which is kept";
                bar.child(div().flex_1())
                    .child(crate::chrome::chip("stash applied", theme.info))
                    .child(
                        self.asking(
                            button("take-stash-out", title, Box::new(TakeStashOut))
                                .outline()
                                .icon(IconName::Undo2)
                                .label("Take the stash back out")
                                .debug_selector(|| "take-stash-out".into()),
                            self.confirming == Some(Asked::TakeStashOut),
                        ),
                    )
            })
            .when_some(self.operation, |bar, op| {
                bar.child(div().flex_1())
                    .child(crate::chrome::chip(
                        format!("{} in progress", op.command()),
                        theme.info,
                    ))
                    .child(
                        button(
                            "continue",
                            if open == 0 {
                                "Continue the operation"
                            } else {
                                "Continue the operation, once no conflict is open"
                            },
                            Box::new(ContinueOperation),
                        )
                        // The next step only once every conflict is settled, and not when
                        // nothing is left of the commit.
                        .map(|b| step(b, open == 0 && !self.nothing_left))
                        .debug_selector(|| "continue".into())
                        .icon(IconName::Play)
                        .label("Continue"),
                    )
                    .when(op.can_skip(), |bar| {
                        bar.child(
                            self.asking(
                                button("skip", "Skip this commit", Box::new(SkipOperation))
                                    .map(|b| step(b, self.nothing_left))
                                    .icon(IconName::SkipForward)
                                    .label("Skip"),
                                self.confirming == Some(Asked::Step(Step::Skip)),
                            ),
                        )
                    })
                    .child(
                        self.asking(
                            button("abort", "Abort the operation", Box::new(AbortOperation))
                                .outline()
                                .debug_selector(|| "abort".into())
                                .icon(IconName::Ban)
                                .label("Abort"),
                            self.confirming == Some(Asked::Step(Step::Abort)),
                        ),
                    )
            })
    }

    /// The unmerged files: each with its kind's icon, its name and directory, and how many
    /// conflicts it has open, or a check once resolved (two once staged).
    fn file_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (active, hover, muted, border) = (
            theme.list_active,
            theme.list_hover,
            theme.muted_foreground,
            theme.border,
        );
        let (danger, success, warning) = (theme.danger, theme.success, theme.warning);
        let info = theme.info;
        let row = |id: gpui::ElementId, path: &std::path::Path, icon: IconName| {
            let name = name_text(path);
            let dir = path.parent().map(path_text).filter(|d| !d.is_empty());
            h_flex()
                .id(id)
                .h(px(24.))
                .w_full()
                .gap_2()
                .px_2()
                .rounded_sm()
                .child(Icon::new(icon).xsmall().text_color(muted))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(div().flex_none().child(name))
                        .children(
                            dir.map(|d| div().truncate_path().text_xs().text_color(muted).child(d)),
                        ),
                )
        };
        let open_total = self.session.left();
        let files = self.session.files.iter().enumerate().map(|(i, f)| {
            let open = f.open().count();
            let state = if self.staged.contains(&i) {
                Icon::new(IconName::CheckCheck)
                    .xsmall()
                    .text_color(success)
                    .into_any_element()
            } else if open == 0 {
                Icon::new(IconName::Check)
                    .xsmall()
                    .text_color(success)
                    .into_any_element()
            } else {
                crate::chrome::chip(open.to_string(), danger).into_any_element()
            };
            let name = name_text(&f.path);
            let agents = (f.conflicts())
                .filter(|region| self.agents_choice(i, *region).is_some())
                .count();
            let mut tip = path_text(&f.path);
            if agents > 0 {
                tip += &format!(
                    "\n{agents} of {} settled by the agent",
                    f.conflicts().count()
                );
            }
            row(("file", i).into(), &f.path, crate::tree::file_icon(&name))
                .debug_selector(move || format!("conflict-file-{i}"))
                .cursor_pointer()
                .hover(|d| d.bg(hover))
                .when(i == self.file, |d| d.bg(active))
                .when(agents > 0, |d| {
                    let mark = crate::chrome::chip("agent", info);
                    d.child(mark.debug_selector(move || format!("agent-settled-{i}")))
                })
                .child(div().flex_none().child(state))
                .tooltip(move |window, cx| {
                    gpui::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_file(i);
                    cx.notify();
                }))
        });
        let mut other: Vec<AnyElement> = self
            .session
            .other
            .iter()
            .enumerate()
            .map(|(i, (path, error))| {
                let keep = |side: Keep| {
                    let (id, label, tip) = match side {
                        Keep::Ours => ("keep-ours", "Ours", "Keep our version, or its deletion"),
                        Keep::Theirs => (
                            "keep-theirs",
                            "Theirs",
                            "Keep their version, or its deletion",
                        ),
                    };
                    Button::new((id, i))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .debug_selector(move || format!("{id}-{i}"))
                        .tooltip(tip)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            let _ = this.keep_side(i, side);
                            cx.notify();
                        }))
                };
                row(("other", i).into(), path, IconName::TriangleAlert)
                    .debug_selector(move || format!("conflict-other-{i}"))
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(|d| d.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_other(i, cx)))
                    .child(keep(Keep::Ours))
                    .child(keep(Keep::Theirs))
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .xsmall()
                            .text_color(warning),
                    )
                    .tooltip({
                        let error =
                            format!("{}\nNot a text merge: {}", path_text(path), error.message);
                        move |window, cx| {
                            gpui::component::tooltip::Tooltip::new(error.clone()).build(window, cx)
                        }
                    })
                    .into_any_element()
            })
            .collect();
        // Rows of files kept a side of stay where they were, marked settled.
        let mut kept: Vec<&KeptSide> = self.kept_rows().collect();
        kept.sort_by_key(|k| k.at);
        for k in kept {
            let said = match (k.kept, k.side) {
                (true, Keep::Ours) => "kept ours",
                (true, Keep::Theirs) => "kept theirs",
                (false, _) => "deleted",
            };
            let at = k.at;
            let agents = (self.by_agent.get(&(k.path.clone(), 0))).filter(|choice| !choice.users);
            let said = match agents {
                Some(_) => format!("agent: {said}"),
                None => said.to_owned(),
            };
            let mut tip = format!("{}: {said}", path_text(&k.path));
            if let Some(note) = agents.and_then(|choice| choice.note.as_ref()) {
                tip += &format!("\n{note}");
            }
            let element = row(("kept", at).into(), &k.path, IconName::Check)
                .text_color(muted)
                .debug_selector(move || format!("conflict-kept-{at}"))
                .child(div().flex_none().text_xs().child(said))
                .child(Icon::new(IconName::Check).xsmall().text_color(success))
                .tooltip(move |window, cx| {
                    gpui::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
                .into_any_element();
            other.insert(at.min(other.len()), element);
        }
        let header = h_flex()
            .justify_between()
            .px_2()
            .pt_1()
            .pb_1()
            .text_sm()
            .text_color(muted)
            .child("Conflicts")
            .child(div().text_xs().child(match open_total {
                0 => "all resolved".to_owned(),
                1 => "1 open".to_owned(),
                n => format!("{n} open"),
            }));
        let resize = div()
            .id("conflict-files-resize")
            .debug_selector(|| "conflict-files-resize".into())
            .absolute()
            .top_0()
            .right(px(-3.))
            .h_full()
            .w(px(6.))
            .cursor_col_resize()
            .hover(|d| d.bg(muted.opacity(0.3)))
            .on_drag(DraggedList, |list, _, _, cx| cx.new(|_| list.clone()));
        v_flex()
            .debug_selector(|| "conflict-files".into())
            .relative()
            .flex_none()
            .w(px(self.list_width.unwrap_or(if self.narrow {
                180.
            } else {
                260.
            })))
            // Dragged wide in a wide window, it leaves room in a narrow one.
            .max_w(gpui::relative(0.6))
            .h_full()
            .child(resize)
            .border_r_1()
            .border_color(border)
            .child(header)
            .child(
                v_flex()
                    .id("files")
                    .flex_1()
                    .min_h_0()
                    .px_1()
                    .overflow_y_scroll()
                    .children(files)
                    .children(other),
            )
    }

    /// Highlights `side` of each region of file `file` as one text, so each cell is parsed in
    /// the context of the whole file: again only when that text or the theme changed. An open
    /// conflict's result takes our side's text.
    pub fn highlight(&mut self, file: usize, side: Side, cx: &App) {
        let Some(f) = self.session.files.get(file) else {
            return;
        };
        let mut text = String::new();
        let mut starts = Vec::with_capacity(f.regions.len());
        for region in &f.regions {
            starts.push(text.len());
            match side {
                Side::Ours => text.push_str(region.ours()),
                Side::Theirs => text.push_str(region.theirs()),
                Side::Base => text.push_str(region.base()),
                Side::Result => match region.result() {
                    Some(result) => text.push_str(&result),
                    None => text.push_str(region.ours()),
                },
            }
        }
        let theme = &cx.theme().highlight_theme;
        if let Some(column) = self.columns.get_mut(&(file, side)) {
            if column.text == text && Arc::ptr_eq(&column.theme, theme) {
                return;
            }
            column.restyle(text, starts, theme);
            return;
        }
        let language = crate::language_for(&f.path, &text).unwrap_or("text");
        let mut column = Column {
            highlighter: SyntaxHighlighter::new(language),
            text: String::new(),
            starts: Vec::new(),
            first_lines: Vec::new(),
            digits: 1,
            theme: theme.clone(),
            styles: Vec::new(),
        };
        column.restyle(text, starts, theme);
        self.columns.insert((file, side), column);
    }

    /// The syntax styles of region `region`'s cell in `side` of file `file`, shown as
    /// `display(text, show)` where `text` is the cell's text, from its column highlighted by
    /// `highlight`.
    pub fn cell_styles(
        &self,
        file: usize,
        region: usize,
        side: Side,
        text: &str,
        show: Show,
    ) -> Vec<(Range<usize>, gpui::HighlightStyle)> {
        let Some(column) = self.columns.get(&(file, side)) else {
            return Vec::new();
        };
        match column.starts.get(region) {
            Some(&start) if column.text[start..].starts_with(text) => {
                display_styles(text, show, start, &column.styles)
            }
            _ => Vec::new(),
        }
    }

    /// The line numbers of region `region`'s cell in `side` of file `file`, shown as
    /// `display(text, show)`, and how many digits the column's numbers take.
    pub fn cell_numbers(
        &self,
        file: usize,
        region: usize,
        side: Side,
        text: &str,
        show: Show,
    ) -> Option<(Vec<Option<usize>>, usize)> {
        let column = self.columns.get(&(file, side))?;
        let first = *column.first_lines.get(region)?;
        Some((display_numbers(text, show, first), column.digits))
    }

    /// What ours and theirs changed from the base in region `region` of file `file`, or where the
    /// base has nothing, what differs between them; read once. None in unchanged text.
    pub fn side_changes(&mut self, file: usize, region: usize) -> SideChanges {
        let Some(r) = (self.session.files.get(file)).and_then(|f| f.regions.get(region)) else {
            return SideChanges::default();
        };
        if matches!(r, Region::Unchanged(_)) {
            return SideChanges::default();
        }
        (self.changes.entry((file, region)))
            .or_insert_with(|| {
                // Text both added is all new: what differs in it is told apart.
                let from = |other| if r.base().is_empty() { other } else { r.base() };
                (
                    Diff::changed_from(from(r.theirs()), r.ours()),
                    Diff::changed_from(from(r.ours()), r.theirs()),
                )
            })
            .clone()
    }

    /// Row `row` of the shown file: the ours, result, and theirs cells of a region, or of a part
    /// of a long one.
    fn row(&mut self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        self.rows_built += 1;
        let (i, part) = self.region_at(row);
        let (ours_changed, theirs_changed) = self.side_changes(self.file, i);
        let Some(region) = self
            .session
            .files
            .get(self.file)
            .and_then(|f| f.regions.get(i))
        else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        // The conflict acted on is outlined like the focused pane's tab.
        let accent = theme.info;
        let (open_bg, auto_bg, chosen_bg, merged_bg) = (
            crate::chrome::tint(theme.danger, 0.15),
            crate::chrome::tint(theme.success, 0.15),
            crate::chrome::tint(theme.info, 0.15),
            crate::chrome::tint(theme.warning, 0.10),
        );
        let current = self.cursor
            == Some(Cursor {
                file: self.file,
                region: i,
            });
        let (side_bg, result_bg, result) = match region {
            Region::Unchanged(_) => (None, None, region.result().unwrap_or_default()),
            Region::Merged { .. } => (
                Some(merged_bg),
                Some(merged_bg),
                region.result().unwrap_or_default(),
            ),
            Region::Conflict { state, .. } => {
                let bg = match state {
                    State::Open => open_bg,
                    State::Auto(_) => auto_bg,
                    State::Chosen(_) => chosen_bg,
                };
                let result = region
                    .result()
                    // Its buttons cover the words in a narrow column, and say as much.
                    .unwrap_or_else(|| match self.narrow {
                        true => "\n".to_owned(),
                        false => "(unresolved)\n".to_owned(),
                    });
                (Some(open_bg), Some(bg), result)
            }
            // Its sides stay as they were: only the result was edited.
            Region::Edited { was, text } => {
                let side = matches!(**was, Region::Merged { .. }).then_some(merged_bg);
                (side, Some(chosen_bg), text.clone())
            }
        };
        // Changed regions are never collapsed.
        let show = match region {
            Region::Unchanged(_) => self.find.show_in(i),
            _ => Show::Part(part),
        };
        let before = part * ROW_LINES;
        let unresolved = region.result().is_none();
        let conflict = matches!(region, Region::Conflict { .. });
        // What settled it, right of the result, which keeps clear of it. A narrow column gives
        // all its room to the code: a conflict's is under the result there, as an agent's note is.
        let agents = self.agents_choice(self.file, i);
        let last = row + 1 == self.rows_of(i).end;
        let color = match agents {
            Some(_) => theme.info,
            None => theme.muted_foreground,
        };
        let shown = match self.narrow {
            true => last && conflict,
            false => part == 0,
        };
        let label = self.settled_label(self.file, i).filter(|_| shown);
        let label = label.map(|(label, tip)| {
            div()
                .id(("settled", i))
                .debug_selector(move || format!("settled-{i}"))
                .flex_none()
                .pr_1()
                .child(crate::chrome::chip(label, color))
                .tooltip(move |window, cx| {
                    gpui::component::tooltip::Tooltip::new(tip).build(window, cx)
                })
        });
        let note = agents
            .filter(|_| last)
            .and_then(|choice| choice.note.clone());
        let (beside, under) = match self.narrow {
            true => (None, label),
            false => (label, None),
        };
        let under = (under.is_some() || note.is_some()).then(|| {
            v_flex()
                .items_start()
                .gap_1()
                .px_2()
                .pb_1()
                .font_family(theme.font_family.clone())
                .text_xs()
                .text_color(theme.muted_foreground)
                .children(under)
                .children(note.map(|note| {
                    div()
                        .debug_selector(move || format!("agent-note-{i}"))
                        .w_full()
                        .child(note)
                }))
        });
        // An open conflict's sides are taken from its own row, as the toolbar takes them.
        let take = (conflict && unresolved && part == 0).then(|| {
            let button =
                |id: &'static str, label: &'static str, tip: &'static str, choice: Choice| {
                    div()
                        .debug_selector(move || format!("{id}-{i}"))
                        .not_italic()
                        .child(
                            Button::new((id, i))
                                .ghost()
                                .xsmall()
                                .label(label)
                                .tooltip(tip)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_region(i);
                                    this.set(State::Chosen(choice.clone()));
                                    cx.stop_propagation();
                                    cx.notify();
                                })),
                        )
                };
            h_flex()
                .absolute()
                .top_0()
                .right_1()
                .gap_0p5()
                .rounded_sm()
                .bg(theme.background)
                .child(button(
                    "take-ours",
                    "Ours",
                    "Take ours (alt-left)",
                    Choice::Ours,
                ))
                .child(button(
                    "take-theirs",
                    "Theirs",
                    "Take theirs (alt-right)",
                    Choice::Theirs,
                ))
                .child(button(
                    "take-both",
                    "Both",
                    "Take ours, then theirs (alt-shift-left)",
                    Choice::OursThenTheirs,
                ))
        });
        let file = self.file;
        // What each side changed from the base is filled, ours and theirs in their own color,
        // over the syntax styles: what of it is in the text shown, less the final line break.
        let fill = |styles: Vec<(Range<usize>, gpui::HighlightStyle)>,
                    changed: Vec<Range<usize>>,
                    text: &str,
                    color: Hsla| {
            let shown = show.bytes(text.strip_suffix('\n').unwrap_or(text));
            let within = |at: usize| at.clamp(shown.start, shown.end) - shown.start;
            let changed = (changed.into_iter())
                .map(|r| within(r.start)..within(r.end))
                .filter(|r| !r.is_empty())
                .map(|r| (r, color));
            crate::chrome::fill_over(styles, changed.collect())
        };
        let (ours_fill, theirs_fill) = (
            crate::chrome::tint(theme.success, 0.3),
            crate::chrome::tint(theme.info, 0.3),
        );
        let ours_styles = fill(
            self.cell_styles(file, i, Side::Ours, region.ours(), show),
            ours_changed,
            region.ours(),
            ours_fill,
        );
        let theirs_styles = fill(
            self.cell_styles(file, i, Side::Theirs, region.theirs(), show),
            theirs_changed,
            region.theirs(),
            theirs_fill,
        );
        // The placeholder is not code.
        let result_styles = match unresolved {
            true => Vec::new(),
            false => self.cell_styles(file, i, Side::Result, &result, show),
        };
        let muted = theme.muted_foreground;
        let gutter = |side: Side, text: &str| {
            let (numbers, digits) = self.cell_numbers(file, i, side, text, show)?;
            // A shorter side has none in the later rows.
            let first = numbers.iter().flatten().next()? - before;
            Some(Gutter {
                first,
                numbers,
                digits,
                color: muted.opacity(0.7),
            })
        };
        let ours_gutter = gutter(Side::Ours, region.ours());
        let theirs_gutter = gutter(Side::Theirs, region.theirs());
        let result_gutter = match unresolved {
            true => None,
            false => gutter(Side::Result, &result),
        };
        let view = cx.entity().downgrade();
        let tab_width = crate::settings::tab_width(cx);
        let cell = |side: Side, text: &str, styles, bg: Option<Hsla>, gutter| {
            let styles = self.mark_words(i, side, text, show, styles, theme);
            Cell {
                side,
                region: i,
                text: display(text, show),
                tab_width,
                styles,
                bg,
                hidden: crate::chrome::tint(theme.warning, 0.5),
                gutter,
                spots: self.spots(i, side),
                before,
            }
            .element(&view)
        };
        // The base, when shown, has a lighter fill than the sides.
        let base = self.show_base.then(|| {
            let text = region.base();
            let styles = self.cell_styles(file, i, Side::Base, text, show);
            let bg = side_bg.map(|bg| bg.opacity(0.5));
            cell(Side::Base, text, styles, bg, gutter(Side::Base, text))
        });
        let (ours, theirs) = (region.ours(), region.theirs());
        // Full width, so the columns line up with the header's.
        let row = h_flex()
            .id(("row", row))
            .w_full()
            // Each cell as tall as the row, so its color fills it.
            .items_stretch()
            .border_l_2()
            .border_color(if current {
                accent
            } else {
                gpui::transparent_black()
            })
            .children(base)
            .child(cell(Side::Ours, ours, ours_styles, side_bg, ours_gutter))
            .child(
                cell(Side::Result, &result, result_styles, None, result_gutter)
                    // The placeholder is not code.
                    .when(unresolved, |d| d.text_color(muted).italic())
                    .map(|cell| {
                        v_flex()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .when_some(result_bg, |d, bg| d.bg(bg))
                            .child(h_flex().items_start().child(cell).children(beside))
                            .children(under)
                            .children(take)
                    }),
            )
            .child(cell(
                Side::Theirs,
                theirs,
                theirs_styles,
                side_bg,
                theirs_gutter,
            ));
        if conflict {
            row.on_click(cx.listener(move |this, _, _, cx| {
                this.select_region(i);
                cx.notify();
            }))
            .into_any_element()
        } else {
            row.into_any_element()
        }
    }

    /// The shown file's rows, virtualized: only rows near the viewport are laid out (ARCH-5).
    fn regions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let mono = theme.mono_font_family.clone();
        let (border, muted) = (theme.border, theme.muted_foreground);
        // A column's label, then what it is in a chip, cut short to fit.
        let heading = |label: &'static str, name: Option<&String>| {
            h_flex()
                .flex_1()
                .min_w_0()
                .px_2()
                .gap_2()
                .overflow_hidden()
                .child(div().flex_none().child(label))
                .when_some(name.cloned(), |d, name| {
                    // The whole name, where the chip cuts it.
                    let tip = name.clone();
                    d.child(
                        div()
                            .id(label)
                            .min_w_0()
                            .truncate()
                            .px(px(6.))
                            .rounded_sm()
                            .text_xs()
                            .bg(muted.opacity(0.15))
                            .child(name)
                            .tooltip(move |window, cx| {
                                gpui::component::tooltip::Tooltip::new(tip.clone())
                                    .build(window, cx)
                            }),
                    )
                })
        };
        let header = h_flex()
            .border_b_1()
            .border_color(border)
            .text_color(muted)
            .when(self.show_base, |d| {
                d.child(heading("Base", None).debug_selector(|| "base-heading".into()))
            })
            .child(heading("Ours", self.sides.0.as_ref()))
            .child(heading("Result", None))
            .child(heading("Theirs", self.sides.1.as_ref()));
        let view = cx.entity().downgrade();
        let rows = list(self.rows.clone(), move |i, _, cx| {
            view.upgrade().map_or_else(
                || div().into_any_element(),
                |view| view.update(cx, |this, cx| this.row(i, cx)),
            )
        })
        .flex_1();
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .font_family(mono)
            .text_sm()
            .child(header)
            .child(rows)
    }
}

impl Render for ConflictView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for side in [Side::Ours, Side::Result, Side::Theirs] {
            self.highlight(self.file, side, cx);
        }
        if self.show_base {
            self.highlight(self.file, Side::Base, cx);
        }
        self.split_rows();
        // The result editor's lines follow conflicts above it settled while it is open.
        if let Some(open) = &self.editing {
            let line = match open.whole {
                true => 0,
                false => self.result_line(open.at),
            };
            if open.editor.read(cx).first_line != line {
                open.editor.update(cx, |editor, cx| {
                    editor.first_line = line;
                    cx.notify();
                });
            }
        }
        self.find_again(cx);
        // The whole result's editor and its boxes, the find bar, and a peek are within the view:
        // what is typed there is not for the view's keys.
        let whole = self.editing.as_ref().is_some_and(|open| open.whole);
        let typing = (whole || self.find.open || self.nav.peek.is_some() || self.message.is_some())
            && !self.focus.is_focused(window);
        let theme = cx.theme();
        let (bg, fg, border) = (theme.background, theme.foreground, theme.border);
        let updated = |cx: &mut Context<Self>| cx.notify();
        v_flex()
            .size_full()
            .relative()
            .child(crate::chrome::measured(cx, |this, width| {
                let was = std::mem::replace(&mut this.narrow, width < px(NARROW));
                if was != this.narrow {
                    // What settled a conflict is a line of its own in one of the two.
                    this.rows.remeasure();
                }
                was != this.narrow
            }))
            .bg(bg)
            .text_color(fg)
            .on_action(cx.listener(|this, _: &GoToDefinition, _, cx| this.go_to_definition(cx)))
            .on_action(cx.listener(|this, _: &FindReferences, _, cx| this.find_references(cx)))
            .on_action(cx.listener(|this, _: &PeekDefinition, window, cx| {
                this.peek_definition(window, cx);
            }))
            .on_action(cx.listener(|this, _: &FindInConflicts, window, cx| {
                this.open_find(window, cx);
            }))
            // The menu's Find in File.
            .on_action(
                cx.listener(|this, _: &gpui::component::input::Search, window, cx| {
                    this.open_find(window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &FindNext, window, cx| this.find_step(1, window, cx)))
            .on_action(cx.listener(|this, _: &FindPrevious, window, cx| {
                this.find_step(-1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &LineDown, window, cx| {
                this.scroll(1., 0., window, cx);
            }))
            .on_action(cx.listener(|this, _: &LineUp, window, cx| {
                this.scroll(-1., 0., window, cx);
            }))
            .on_action(cx.listener(|this, _: &PageDown, window, cx| {
                this.scroll(0., 1., window, cx);
            }))
            .on_action(cx.listener(|this, _: &PageUp, window, cx| {
                this.scroll(0., -1., window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::vim::FileStart, _, cx| {
                this.rows.scroll_to(ListOffset::default());
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::vim::FileEnd, _, cx| {
                this.rows.scroll_to_end();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &EditResult, window, cx| {
                if crate::chrome::on_button(&this.focus, window) {
                    return cx.propagate();
                }
                this.edit(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &EditWholeResult, window, cx| {
                this.edit_whole(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ApplyEdit, window, cx| {
                this.apply_edit(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(move |this, _: &MagicWand, _, cx| {
                this.magic_wand();
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &NextConflict, _, cx| {
                this.next();
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &PreviousConflict, _, cx| {
                this.previous();
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &NextAnyConflict, _, cx| {
                this.next_any();
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &PreviousAnyConflict, _, cx| {
                this.previous_any();
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &UndoChoice, _, cx| {
                this.undo();
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &AcceptOurs, _, cx| {
                this.set(State::Chosen(Choice::Ours));
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &AcceptTheirs, _, cx| {
                this.set(State::Chosen(Choice::Theirs));
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &AcceptOursThenTheirs, _, cx| {
                this.set(State::Chosen(Choice::OursThenTheirs));
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &AcceptTheirsThenOurs, _, cx| {
                this.set(State::Chosen(Choice::TheirsThenOurs));
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &AcceptBase, _, cx| {
                this.set(State::Chosen(Choice::Base));
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &ToggleBase, _, cx| {
                this.toggle_base();
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &Reopen, _, cx| {
                this.set(State::Open);
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &MarkResolved, _, cx| {
                this.mark_resolved(cx);
                updated(cx);
            }))
            .on_action(cx.listener(|this, _: &ContinueOperation, window, cx| {
                this.continue_with_message(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SkipOperation, window, cx| {
                this.drop_message(window, cx);
                this.step(Step::Skip, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &AbortOperation, window, cx| {
                this.drop_message(window, cx);
                this.step(Step::Abort, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &TakeStashOut, _, cx| {
                this.take_stash_out(cx);
                cx.notify();
            }))
            .when_some(self.ended.clone(), |d, said| {
                let page = self.ended_page(said, cx).track_focus(&self.focus);
                d.child(
                    page.key_context(crate::CONFLICTS_ENDED_CONTEXT)
                        .on_action(cx.listener(|this, _: &crate::Confirm, window, cx| {
                            match crate::chrome::on_button(&this.focus, window) {
                                true => cx.propagate(),
                                false => window.dispatch_action(Box::new(CloseTab), cx),
                            }
                        })),
                )
            })
            .when(self.ended.is_none(), |d| {
                d.child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .when(!typing, |d| {
                            // Once there is a search, vim's `N` goes back through it.
                            let searching = self.find.searching(cx);
                            d.key_context(match (crate::settings::settings(cx).vim, searching) {
                                (true, true) => "Conflicts VimConflicts Searching",
                                (true, false) => concat!("Conflicts", " ", "VimConflicts"),
                                (false, _) => crate::CONFLICTS_CONTEXT,
                            })
                        })
                        .track_focus(&self.focus)
                        .child(
                            div()
                                .border_b_1()
                                .border_color(border)
                                .child(self.toolbar(cx)),
                        )
                        // Under the toolbar, so that no button of it moves.
                        .children(self.question(cx))
                        .children(self.message_panel(cx))
                        .children(self.find_bar(cx))
                        .child(
                            h_flex()
                                .flex_1()
                                .min_h_0()
                                .on_drag_move(cx.listener(
                                    |this, event: &gpui::DragMoveEvent<DraggedList>, window, cx| {
                                        let room = f32::from(event.bounds.size.width);
                                        let wanted = f32::from(
                                            event.event.position.x - event.bounds.origin.x,
                                        );
                                        let most = (room - COLUMNS).max(LIST_LEAST);
                                        let width = wanted.clamp(LIST_LEAST, most);
                                        this.list_width = Some(width);
                                        crate::layout::conflicts_width_changed(width, window, cx);
                                        cx.notify();
                                    },
                                ))
                                .child(self.file_list(cx))
                                .map(|d| match self.editor_panel(true, cx) {
                                    Some(editor) => d.child(editor),
                                    None => d.child(self.regions(cx)),
                                }),
                        ),
                )
            })
            .children(self.editor_panel(false, cx))
            .children(self.peek_panel(cx))
            .child(div().px_2().py_1().border_t_1().border_color(border).child(
                // A question is asked under the toolbar.
                crate::chrome::Said::new(
                    "conflicts-status",
                    match self.asked() {
                        Some(_) => self.summary(),
                        None => self.status.clone(),
                    },
                ),
            ))
    }
}

/// The name of `repo`'s directory.
pub(crate) fn repo_name(repo: &Repo) -> String {
    let root = repo.root();
    root.file_name().map_or_else(
        || root.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// Opens a workspace window with a tab resolving `session`.
pub fn open(
    session: Session,
    repo: Option<Repo>,
    cx: &mut App,
) -> gpui::Task<anyhow::Result<(gpui::AnyWindowHandle, gpui::Entity<ConflictView>)>> {
    cx.spawn(async move |cx| {
        let target = crate::instance::new_window(cx)
            .await
            .map_err(anyhow::Error::msg)?;
        let workspace = target.workspace.clone();
        let opened = target.handle.update(cx, |_, window, cx| {
            workspace.update(cx, |ws, cx| ws.open_conflicts(session, repo, window, cx))
        })?;
        let (_, view) = opened.map_err(anyhow::Error::msg)?;
        Ok((target.handle, view))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_skip_numbers_and_punctuation() {
        let text = "let x_1 = f(2, y);";
        let words: Vec<&str> = identifiers(text).into_iter().map(|r| &text[r]).collect();
        assert_eq!(words, ["let", "x_1", "f", "y"]);
        assert_eq!(identifiers("é1 z"), [0..3, 4..5]);
        assert!(identifiers("").is_empty());
    }

    #[test]
    fn display_collapses_long_unchanged_text() {
        assert_eq!(display("a\nb\n", Show::Ends), "a\nb");
        assert_eq!(display("a", Show::Ends), "a");
        let long: String = (1..=10).map(|n| format!("{n}\n")).collect();
        assert_eq!(
            display(&long, Show::Ends),
            "1\n2\n3\n... 4 unchanged lines ...\n8\n9\n10"
        );
        assert_eq!(display(&long, Show::All), long.trim_end());
    }
}
