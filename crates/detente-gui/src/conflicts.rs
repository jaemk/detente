//! The conflict view (CONFLI-1, CONFLI-2, CONFLI-4, GITOPS-6): the unmerged files beside one
//! file's regions in three aligned columns (ours, result, theirs) under a toolbar, which also
//! continues, skips, or aborts the operation in progress.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use detente_core::diff::Diff;
use detente_core::git::{self, Keep, Repo};
use detente_core::operation::Operation;
use detente_core::resolution::{Choice, Cursor, FileResolution, Region, Session, State};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::highlighter::{HighlightTheme, SyntaxHighlighter};
use gpui::component::input::{Escape, InputEvent, Textarea, TextareaState};
use gpui::component::{ActiveTheme, Disableable, Icon, Selectable, Sizable, h_flex, v_flex};
use std::ops::Range;
use std::sync::Arc;

use detente_core::navigate::{Location, is_word};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, HighlightStyle, Hsla,
    InteractiveText, IntoElement, ListAlignment, ListOffset, ListState, StyledText, WeakEntity,
    Window, div, list, prelude::*, px,
};

mod agent;
mod watch;
pub use agent::view_of;

use crate::{
    AbortOperation, AcceptBase, AcceptOurs, AcceptOursThenTheirs, AcceptTheirs,
    AcceptTheirsThenOurs, ApplyEdit, CancelEdit, ContinueOperation, DiscardEdit, EditResult,
    EditWholeResult, GoBack, GoForward, MagicWand, MarkResolved, NextAnyConflict, NextConflict,
    PreviousAnyConflict, PreviousConflict, Reopen, SkipOperation, ToggleBase, UndoChoice,
};

/// A way to end the step an operation stopped on (GITOPS-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Continue,
    Skip,
    Abort,
}

/// Unchanged text longer than this many lines shows only its ends.
pub const COLLAPSE_LINES: usize = 8;
/// Lines kept at each end of collapsed unchanged text.
const CONTEXT_LINES: usize = 3;

/// `text` for display: without its final line break, and when `collapse` and longer than
/// `COLLAPSE_LINES`, its first and last `CONTEXT_LINES` lines around a count of the rest.
pub fn display(text: &str, collapse: bool) -> String {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let lines: Vec<&str> = text.split('\n').collect();
    if !collapse || lines.len() <= COLLAPSE_LINES {
        return text.to_owned();
    }
    let hidden = lines.len() - 2 * CONTEXT_LINES;
    let mut out = lines[..CONTEXT_LINES].join("\n");
    out.push_str(&format!("\n... {hidden} unchanged lines ...\n"));
    out.push_str(&lines[lines.len() - CONTEXT_LINES..].join("\n"));
    out
}

/// The line number of each line of `display(text, collapse)` for a text starting on line
/// `first` (from 0), from 1: `None` for the count of the lines hidden.
pub fn display_numbers(text: &str, collapse: bool, first: usize) -> Vec<Option<usize>> {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let lines = text.split('\n').count();
    if !collapse || lines <= COLLAPSE_LINES {
        return (first + 1..=first + lines).map(Some).collect();
    }
    let head = (first + 1..=first + CONTEXT_LINES).map(Some);
    let tail = (first + lines - CONTEXT_LINES + 1..=first + lines).map(Some);
    head.chain([None]).chain(tail).collect()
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
        self.text = text;
        self.starts = starts;
        self.theme = theme.clone();
    }
}

/// The styles of `display(text, collapse)`, from `styles`: those of a text holding `text` at
/// `start`.
pub fn display_styles(
    text: &str,
    collapse: bool,
    start: usize,
    styles: &[(Range<usize>, HighlightStyle)],
) -> Vec<(Range<usize>, HighlightStyle)> {
    let stripped = text.strip_suffix('\n').unwrap_or(text);
    // Spans of `text` shown, as (offset in `text`, offset in the display, length).
    let mut spans = vec![(0, 0, stripped.len())];
    let lines: Vec<&str> = stripped.split('\n').collect();
    if collapse && lines.len() > COLLAPSE_LINES {
        let head: usize = lines[..CONTEXT_LINES]
            .iter()
            .map(|l| l.len() + 1)
            .sum::<usize>()
            - 1;
        let tail: usize = lines[lines.len() - CONTEXT_LINES..]
            .iter()
            .map(|l| l.len() + 1)
            .sum::<usize>()
            - 1;
        let shown = display(text, collapse).len();
        spans = vec![(0, 0, head), (stripped.len() - tail, shown - tail, tail)];
    }
    let mut out = Vec::new();
    for (from, to, len) in spans {
        let (a, b) = (start + from, start + from + len);
        let first = styles.partition_point(|(r, _)| r.end <= a);
        for (r, style) in styles[first..].iter().take_while(|(r, _)| r.start < b) {
            let (s, e) = (r.start.max(a), r.end.min(b));
            if s < e {
                out.push((s - a + to..e - a + to, *style));
            }
        }
    }
    out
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

/// What settled `region`, as its result cell labels it (CONFLI-3): the merge's rule for text
/// only one side changed or both changed alike, the magic wand, or the choice made. `None` for
/// unchanged text and an open conflict.
pub fn settled_by(region: &Region) -> Option<&'static str> {
    use detente_core::merge::How;
    Some(match region {
        Region::Unchanged(_) => return None,
        Region::Merged { how, .. } => match how {
            How::Ours => "only ours changed",
            How::Theirs => "only theirs changed",
            How::Both => "same on both sides",
            How::Combined => "merged by words",
        },
        Region::Conflict { state, .. } => match state {
            State::Open => return None,
            State::Auto(_) => "magic wand: merged by words",
            State::Chosen(Choice::Ours) => "took ours",
            State::Chosen(Choice::Theirs) => "took theirs",
            State::Chosen(Choice::OursThenTheirs) => "took ours, then theirs",
            State::Chosen(Choice::TheirsThenOurs) => "took theirs, then ours",
            State::Chosen(Choice::Base) => "took the base",
            State::Chosen(Choice::Custom(_)) => "edited",
        },
        Region::Edited { .. } => "edited",
    })
}

/// The byte ranges of the identifiers in `text`.
pub fn identifiers(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match (start, is_word(c)) {
            (None, true) => start = Some(i),
            (Some(s), false) => {
                if !text[s..i].starts_with(|c: char| c.is_numeric()) {
                    found.push(s..i);
                }
                start = None;
            }
            _ => {}
        }
    }
    found
}

/// A column of a row whose identifiers open their definitions on secondary-click (CONFLI-6).
/// A line number gutter for a cell: each line's number (none for a line that is not the
/// file's), as wide as `digits` digits.
pub struct Gutter {
    pub numbers: Vec<Option<usize>>,
    pub digits: usize,
    pub color: Hsla,
}

/// One cell of a row: `text` with its syntax `styles`, each line beside its number when there
/// is a `gutter`; `secondary-click` on an identifier opens its definition.
fn code_cell(
    id: (&'static str, usize),
    text: String,
    styles: Vec<(Range<usize>, gpui::HighlightStyle)>,
    bg: Option<Hsla>,
    side: Side,
    view: WeakEntity<ConflictView>,
    gutter: Option<Gutter>,
) -> gpui::Div {
    let line =
        |n: usize, text: String, styles: Vec<(Range<usize>, gpui::HighlightStyle)>| {
            let ranges = identifiers(&text);
            let names: Vec<String> = ranges.iter().map(|r| text[r.clone()].to_owned()).collect();
            let view = view.clone();
            let element_id = gpui::ElementId::Name(format!("{}-{}-{n}", id.0, id.1).into());
            InteractiveText::new(element_id, StyledText::new(text).with_highlights(styles))
                .on_click(ranges, move |ix, window, cx| {
                    if !window.modifiers().secondary(cx) {
                        return;
                    }
                    let Some(name) = names.get(ix).cloned() else {
                        return;
                    };
                    let _ = view.update(cx, |view, cx| view.open_definition(side, name, cx));
                })
        };
    let cell = div()
        .flex_1()
        .min_w_0()
        .px_2()
        .overflow_hidden()
        .when_some(bg, |d, bg| d.bg(bg));
    let Some(gutter) = gutter else {
        return cell.child(line(0, text, styles));
    };
    // Line by line, so a wrapped line keeps its number at its top.
    let mut start = 0;
    let rows = text.split('\n').enumerate().map(|(n, part)| {
        let range = start..start + part.len();
        start = range.end + 1;
        let styles = (styles.iter())
            .filter(|(r, _)| r.start < range.end && r.end > range.start)
            .map(|(r, style)| {
                let from = r.start.max(range.start) - range.start;
                let to = r.end.min(range.end) - range.start;
                (from..to, *style)
            })
            .collect();
        let number = gutter.numbers.get(n).copied().flatten();
        h_flex()
            .items_start()
            .gap_2()
            .child(
                div()
                    .flex_none()
                    .min_w(gpui::rems(0.6 * gutter.digits as f32))
                    .text_right()
                    .text_color(gutter.color)
                    .child(number.map(|n| n.to_string()).unwrap_or_default()),
            )
            // An empty text has no height; a space keeps the line's.
            .child(div().min_w_0().flex_1().child(match part {
                "" => line(n, " ".to_owned(), Vec::new()),
                part => line(n, part.to_owned(), styles),
            }))
    });
    cell.child(v_flex().children(rows))
}

/// Pixels of rows laid out beyond each edge of the viewport.
const OVERDRAW: f32 = 400.0;

/// Definitions found from a conflict, for the workspace to show in a code view tab
/// (CONFLI-6): the first, with the picker when there are several.
pub struct ShowDefinitions {
    pub repo: Repo,
    pub rev: Option<String>,
    pub found: Vec<Location>,
}

impl gpui::EventEmitter<ShowDefinitions> for ConflictView {}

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
    /// The shown file's rows: one per region.
    rows: ListState,
    /// Rows built since the view opened.
    pub rows_built: usize,
    /// The open result editor.
    pub editing: Option<ResultEdit>,
    /// What each choice made changed, the latest last.
    undo: Vec<Undo>,
    /// The operation in progress in `repo`.
    pub operation: Option<Operation>,
    /// What ours and theirs are: a branch, or a commit's short id and subject.
    pub sides: (Option<String>, Option<String>),
    /// Whether the next abort runs: the first one asks.
    confirming: Option<Step>,
    /// Whether closing the edited result editor was asked about once.
    confirm_cancel: bool,
    /// The file edited by hand that marking resolved again overwrites.
    overwrite: Option<usize>,
    /// The file with a conflict marker left in its result that marking resolved again saves
    /// as it is (CONFLI-8).
    markers: Option<usize>,
    /// What the view last wrote to each file.
    written: BTreeMap<usize, String>,
    /// Each file's columns highlighted as a whole, by file and side.
    columns: HashMap<(usize, Side), Column>,
    /// What ours and theirs changed from the base in each region, by file and region.
    changes: HashMap<(usize, usize), SideChanges>,
    /// Whether a step is running.
    pub busy: bool,
    /// The message of the commit continuing makes, shown to edit before the step runs.
    pub message: Option<Entity<TextareaState>>,
    /// The repository's index file, checked for changes made outside the view (CONFLI-1).
    index: Option<std::path::PathBuf>,
    /// The index file's size and time when last checked.
    index_stamp: watch::Stamp,
}

/// What a choice taken back gives back.
enum Undo {
    /// The states conflicts had.
    States(Vec<(Cursor, State)>),
    /// The regions a file had before its whole result was edited.
    Regions(usize, Vec<Region>),
}

/// The result editor open on a conflict, or on a whole file.
pub struct ResultEdit {
    /// The conflict being edited; with `whole`, the one current when the editor opened.
    pub at: Cursor,
    /// Whether the whole result of the file is edited.
    pub whole: bool,
    pub editor: Entity<crate::code::CodeView>,
    /// The text edited when the editor opened, and the editor's text then: the same without
    /// its final newline.
    original: String,
    shown: String,
    /// Whether the text ended in a newline, which the editor does not show.
    newline: bool,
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
        agent::register(cx.entity().downgrade(), cx);
        let cursor = session.next_open(None);
        let file = cursor.map_or(0, |c| c.file);
        let count = session.files.get(file).map_or(0, |f| f.regions.len());
        let operation = repo.as_ref().and_then(Repo::operation);
        let sides = repo.as_ref().map(Repo::side_names).unwrap_or_default();
        let mut view = ConflictView {
            operation,
            sides,
            confirming: None,
            confirm_cancel: false,
            overwrite: None,
            markers: None,
            written: BTreeMap::new(),
            columns: HashMap::new(),
            changes: HashMap::new(),
            busy: false,
            message: None,
            file,
            session,
            repo,
            cursor: None,
            staged: BTreeSet::new(),
            status: String::new(),
            show_base: false,
            focus,
            rows: ListState::new(count, ListAlignment::Top, px(OVERDRAW)),
            rows_built: 0,
            editing: None,
            undo: Vec::new(),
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

    /// What takes the keyboard when the tab is shown.
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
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

    /// Shows `file`, resetting the rows when it is not the one shown.
    fn show(&mut self, file: usize) {
        if file != self.file {
            self.file = file;
            let count = self.session.files.get(file).map_or(0, |f| f.regions.len());
            self.rows.reset(count);
        }
    }

    /// Whether closing would lose work: a conflict settled in a file that is not written and
    /// staged since, or the result editor open.
    pub fn has_unwritten(&self) -> bool {
        self.editing.is_some()
            || self.session.files.iter().enumerate().any(|(i, f)| {
                !self.staged.contains(&i)
                    && f.regions.iter().any(|r| match r {
                        Region::Conflict { state, .. } => *state != State::Open,
                        Region::Edited { .. } => true,
                        Region::Unchanged(_) | Region::Merged { .. } => false,
                    })
            })
    }

    /// Conflicts left, across files ([`Session::left`]).
    pub fn summary(&self) -> String {
        match self.session.left() {
            0 => "no conflicts left".into(),
            1 => "1 conflict left".into(),
            n => format!("{n} conflicts left"),
        }
    }

    /// Makes `to` current, showing its file and scrolling its row into view.
    fn go(&mut self, to: Option<Cursor>) {
        // Anything done in between drops a pending skip or abort question: it asks again.
        self.confirming = None;
        if let Some(c) = to {
            self.show(c.file);
            self.reveal(c.region);
        }
        self.cursor = to;
    }

    /// Scrolls row `ix` to the top, below one row of context, unless it is fully in view. Rows
    /// far off screen have no measured height, so this scrolls by row, not by pixels.
    fn reveal(&self, ix: usize) {
        let view = self.rows.viewport_bounds();
        let shown = self
            .rows
            .bounds_for_item(ix)
            .is_some_and(|b| b.top() >= view.top() && b.bottom() <= view.bottom());
        if !shown {
            self.rows.scroll_to(ListOffset {
                item_ix: ix.saturating_sub(1),
                offset_in_item: px(0.0),
            });
        }
    }

    /// Shows `file`, at its first open conflict.
    pub fn select_file(&mut self, file: usize) {
        if file >= self.session.files.len() {
            return;
        }
        self.show(file);
        let to = self.session.files[file]
            .open()
            .next()
            .map(|region| Cursor { file, region });
        self.cursor = None;
        self.go(to);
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
        self.go(to);
    }

    pub fn previous(&mut self) {
        let to = self.session.previous_open(self.cursor);
        self.go(to);
    }

    /// Steps to the next conflict, settled ones too.
    pub fn next_any(&mut self) {
        let to = self.session.next_any(self.cursor);
        self.go(to);
    }

    /// Steps to the previous conflict, settled ones too.
    pub fn previous_any(&mut self) {
        let to = self.session.previous_any(self.cursor);
        self.go(to);
    }

    /// Gives the conflicts of the last choice, or of the magic wand's run, the states they had
    /// before it.
    pub fn undo(&mut self) {
        if self.editing_whole(None) {
            return;
        }
        let Some(step) = self.undo.pop() else {
            self.confirming = None;
            self.status = "nothing to undo".into();
            return;
        };
        self.overwrite = None;
        self.markers = None;
        match step {
            Undo::States(states) => {
                for (c, state) in &states {
                    self.session.files[c.file].set(c.region, state.clone());
                    self.staged.remove(&c.file);
                }
                self.rows.remeasure();
                self.go(states.first().map(|(c, _)| *c));
            }
            Undo::Regions(file, regions) => {
                self.set_regions(file, regions);
                self.show(file);
                let first = self.session.files[file].open().next();
                self.go(first.map(|region| Cursor { file, region }));
            }
        }
        self.status = self.summary();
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
            let count = self.session.files[file].regions.len();
            let top = self.rows.logical_scroll_top();
            self.rows.reset(count);
            self.rows.scroll_to(top);
        }
    }

    pub fn magic_wand(&mut self) {
        if self.editing_whole(None) {
            return;
        }
        self.confirming = None;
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
        let Some(c) = self.cursor else { return };
        if self.editing_whole(Some(c.file)) {
            return;
        }
        let settles = state != State::Open;
        let Some(Region::Conflict { state: was, .. }) =
            self.session.files[c.file].regions.get(c.region)
        else {
            return;
        };
        let was = was.clone();
        let changes = was != state;
        if !self.session.files[c.file].set(c.region, state) {
            return;
        }
        if changes {
            self.undo.push(Undo::States(vec![(c, was)]));
        }
        self.confirming = None;
        self.overwrite = None;
        self.markers = None;
        self.staged.remove(&c.file);
        if c.file == self.file {
            self.rows.remeasure_items(c.region..c.region + 1);
        }
        if settles && let Some(next) = self.session.next_open(Some(c)) {
            self.go(Some(next));
        }
        self.status = self.summary();
    }

    /// Looks up `name` in `side`'s revision and opens the first definition, preferring the shown
    /// file, in a code view window (CONFLI-6). The search runs off the UI thread.
    pub fn open_definition(&mut self, side: Side, name: String, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else {
            self.status = format!("{name}: no repository to search");
            cx.notify();
            return;
        };
        let rev = match side {
            Side::Ours => Some("HEAD".to_owned()),
            Side::Result => None,
            Side::Theirs => repo.their_head().map(str::to_owned),
            Side::Base => base_rev(&repo),
        };
        if matches!(side, Side::Theirs | Side::Base) && rev.is_none() {
            self.status = "no merge, rebase, cherry-pick, revert, or am in progress".into();
            cx.notify();
            return;
        }
        let here = self.session.files.get(self.file).map(|f| f.path.clone());
        let (search, wanted, query) = (repo.clone(), rev.clone(), name.clone());
        let found =
            cx.background_spawn(async move { search.definitions(wanted.as_deref(), &query) });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                let shown = rev.as_deref().unwrap_or("the work tree");
                let mut found = match found {
                    Ok(found) => found,
                    Err(error) => {
                        this.status = error.to_string();
                        cx.notify();
                        return;
                    }
                };
                found.sort_by_key(|l| Some(&l.path) != here.as_ref());
                this.status = match found.as_slice() {
                    [] => {
                        this.status = format!("no definition of {name} in {shown}");
                        cx.notify();
                        return;
                    }
                    [to] => format!("{name}: {}:{} in {shown}", to.path.display(), to.line + 1),
                    many => format!("{name}: {} definitions in {shown}", many.len()),
                };
                cx.emit(ShowDefinitions { repo, rev, found });
                cx.notify();
            });
        })
        .detach();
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
        let Some(c) = self.cursor else { return };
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
        let shown = original.strip_suffix('\n').unwrap_or(&original).to_owned();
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
            newline,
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
            .map(|r| match r.result() {
                Some(result) => result.matches('\n').count(),
                None => r.ours().matches('\n').count(),
            })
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
        } else if !text.is_empty() && open.newline {
            text.push('\n');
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
            if to.is_some() {
                self.go(to);
            }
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

    /// Writes the shown file and stages it, when it has no open conflicts (CONFLI-5), then
    /// goes to the next open conflict, when a later file or an earlier one has one. A file
    /// edited by hand is overwritten only when marked resolved a second time.
    pub fn mark_resolved(&mut self) {
        let last = Cursor {
            file: self.file,
            region: usize::MAX,
        };
        if self.mark_file(self.file).is_ok()
            && let Some(next) = self.session.next_open(Some(last))
        {
            self.go(Some(next));
        }
    }

    /// Drops a question asked and not answered: skipping, aborting, or writing the shown file.
    pub fn not_yet(&mut self) {
        self.confirming = None;
        self.overwrite = None;
        self.markers = None;
        self.status = self.summary();
    }

    /// `ask`, or while the view asks before running `action`, "Confirm: `what`" and Not yet.
    fn asking(
        &self,
        ask: Button,
        asked: bool,
        (id, what): (&'static str, &'static str),
        action: Box<dyn gpui::Action>,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        if !asked {
            return ask.into_any_element();
        }
        h_flex()
            .gap_1()
            .child(
                Button::new(id)
                    .danger()
                    .small()
                    .label(format!("Confirm: {what}"))
                    .debug_selector(move || id.into())
                    .on_click(move |_, window, cx| {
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
            )
            .into_any_element()
    }

    /// Marks file `i` resolved as [`Self::mark_resolved`] does the shown one; the status says
    /// what happened, and why when it failed.
    fn mark_file(&mut self, i: usize) -> Result<(), String> {
        self.confirming = None;
        let Some(f) = self.session.files.get(i) else {
            return Ok(());
        };
        let path = f.path.display().to_string();
        let marked = self.stage(i, self.overwrite == Some(i), self.markers == Some(i));
        if marked.is_ok() {
            self.overwrite = None;
            self.markers = None;
        }
        self.status = match &marked {
            Ok(true) => format!("{path} resolved and staged; {}", self.summary()),
            Ok(false) => format!("{path} was added with git; left as it is"),
            Err(error) => error.clone(),
        };
        marked.map(|_| ())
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
        match repo.keep(path, side) {
            Ok(kept) => {
                self.session.other.remove(i);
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

    /// Writes file `i` and stages it, when it has no open conflicts. False when the file was
    /// edited and added outside the view, which is left as it is. A file edited and still
    /// unmerged is written only with `overwrite`, and a result with a conflict marker left in
    /// it only with `markers` (CONFLI-8); each refusal records the file for the next mark.
    fn stage(&mut self, i: usize, overwrite: bool, markers: bool) -> Result<bool, String> {
        if self.editing_whole(Some(i)) {
            return Err(self.status.clone());
        }
        let Some(f) = self.session.files.get(i) else {
            return Ok(true);
        };
        let path = f.path.display().to_string();
        if !f.is_resolved() {
            return Err(format!("{path} still has open conflicts"));
        }
        if !markers && let Some(line) = f.stray_marker() {
            self.markers = Some(i);
            return Err(format!(
                "{path} has a conflict marker on line {line}; mark resolved again to save it as \
                 it is"
            ));
        }
        let Some(repo) = &self.repo else {
            return Err(format!("{path}: no repository to write to"));
        };
        let failed = |error: String| format!("{path}: {error}");
        let target = repo.root().join(&f.path);
        let ours = self.written.get(&i).is_some_and(|written| {
            std::fs::read_to_string(&target).is_ok_and(|found| found == *written)
        });
        if !overwrite && !ours && f.edited_by_hand(repo).map_err(|e| failed(e.to_string()))? {
            let unmerged = repo.unmerged().map_err(|e| failed(e.to_string()))?;
            if !unmerged.contains(&f.path) {
                self.staged.insert(i);
                return Ok(false);
            }
            self.overwrite = Some(i);
            return Err(format!(
                "{path} was edited by hand; mark resolved again to overwrite it, or `git add` it \
                 to keep the edits"
            ));
        }
        let result = f.result_for_work_tree(repo);
        std::fs::write(&target, &result)
            .map_err(|e| failed(e.to_string()))
            .and_then(|()| repo.add(&f.path).map_err(|e| failed(e.to_string())))?;
        self.written.insert(i, result);
        self.staged.insert(i);
        Ok(true)
    }

    /// Ends the step the operation in progress stopped on (GITOPS-6). Continuing first writes
    /// and stages every resolved file, and needs no open conflicts; aborting asks once. The git
    /// command runs off the UI thread, then the unmerged files are read again: a rebase or
    /// sequence that stops on a later commit shows its conflicts.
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
                if !self.settled() {
                    return;
                }
            }
            Step::Skip if !op.can_skip() => {
                self.status = format!("a {op} has no commit to skip");
                return;
            }
            // Both drop the resolutions: they run when asked twice in a row.
            Step::Skip | Step::Abort if self.confirming != Some(step) => {
                self.confirming = Some(step);
                self.status = match step {
                    Step::Skip => "skip this commit? its resolutions are lost".into(),
                    _ => format!("abort the {op}? resolutions are lost"),
                };
                return;
            }
            Step::Skip | Step::Abort => {}
        }
        self.spawn_step(repo, op, step, None, cx);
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
        if !self.settled() {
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
        let task = cx.background_spawn(async move { repo.operation_message(op) });
        cx.spawn_in(window, async move |this, cx| {
            let message = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match message {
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

    /// Whether continuing can go on: no conflict is open or left to keep a side of, and every
    /// resolved file is written and staged. The status says why not.
    fn settled(&mut self) -> bool {
        if self.session.open_count() > 0 {
            self.status = format!("{}; resolve them before continuing", self.summary());
            return false;
        }
        if let Some((path, _)) = self.session.other.first() {
            let more = match self.session.other.len() {
                1 => String::new(),
                n => format!(" and {} more", n - 1),
            };
            self.status = format!("keep a side of {}{more} before continuing", path.display());
            return false;
        }
        for i in 0..self.session.files.len() {
            if !self.staged.contains(&i)
                && let Err(error) = self.stage(i, false, false)
            {
                // Shown, for marking it resolved again.
                self.show(i);
                self.cursor = None;
                self.status = error;
                return false;
            }
        }
        true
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
            let done = match step {
                Step::Continue => message
                    .map_or(Ok(()), |m| repo.set_operation_message(op, &m))
                    .and_then(|()| repo.continue_operation(op)),
                Step::Skip => repo.skip_operation(op),
                Step::Abort => repo.abort_operation(op),
            };
            let sides = repo.side_names();
            (done, Session::load(&repo), repo.operation(), sides)
        });
        cx.spawn(async move |this, cx| {
            let (done, session, now, sides) = task.await;
            let _ = this.update(cx, |this, cx| {
                // On to another commit: what stopped it are that one's conflicts.
                let moved = this.sides.1 != sides.1;
                this.sides = sides;
                this.stepped(op, step, done, session, now, moved);
                cx.notify();
            });
        })
        .detach();
    }

    fn stepped(
        &mut self,
        op: Operation,
        step: Step,
        done: Result<(), git::Error>,
        session: Result<Session, git::Error>,
        now: Option<Operation>,
        moved: bool,
    ) {
        self.busy = false;
        self.operation = now;
        let session = match session {
            Ok(session) => session,
            Err(error) => {
                self.status = error.to_string();
                return;
            }
        };
        let conflicts = !session.files.is_empty() || !session.other.is_empty();
        self.replace(session);
        self.status = match (done, now) {
            (Err(_), Some(_)) | (Ok(()), _) if conflicts && moved => {
                format!("the {op} stopped again; {}", self.summary())
            }
            // Where it was: git refused, and says why.
            (Err(error), _) => error.to_string(),
            _ if conflicts => format!("the {op} stopped again; {}", self.summary()),
            (Ok(()), Some(now)) => format!("the {now} stopped without conflicts"),
            (Ok(()), None) if step == Step::Abort => format!("{op} aborted"),
            (Ok(()), None) => format!("{op} finished"),
        };
    }

    /// Shows `session` in place of the one shown.
    fn replace(&mut self, session: Session) {
        self.session = session;
        self.columns.clear();
        self.changes.clear();
        self.staged.clear();
        self.overwrite = None;
        self.markers = None;
        self.written.clear();
        self.editing = None;
        self.message = None;
        self.undo.clear();
        let cursor = self.session.next_open(None);
        self.file = usize::MAX;
        self.show(cursor.map_or(0, |c| c.file));
        self.go(cursor);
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
        let (muted, border) = (theme.muted_foreground, theme.border);
        let context = Some(crate::CONFLICTS_CONTEXT);
        let button = |id: &'static str, tip: &'static str, action: Box<dyn gpui::Action>| {
            Button::new(id)
                .ghost()
                .small()
                .tooltip_with_action(tip, &*action, context)
                .on_click(move |_, window, cx| {
                    window.dispatch_action(action.boxed_clone(), cx);
                })
        };
        let separator = || div().flex_none().w(px(1.)).h(px(16.)).mx_1().bg(border);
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
        let take = h_flex()
            .gap(px(2.))
            .p(px(1.))
            .rounded_md()
            .border_1()
            .border_color(border)
            .children(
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
                .icon(IconName::WandSparkles)
                .label("Magic wand"),
            )
            .child(separator())
            .child(
                button("previous", "Previous conflict", Box::new(PreviousConflict))
                    .icon(IconName::ChevronUp),
            )
            .child(
                button("next", "Next conflict", Box::new(NextConflict)).icon(IconName::ChevronDown),
            )
            .child(
                button("show-base", "Show the merge base", Box::new(ToggleBase))
                    .icon(IconName::GitCommitHorizontal)
                    .label("Base")
                    .selected(self.show_base),
            )
            .child(separator())
            .child(div().text_xs().text_color(muted).child("Take"))
            .child(take)
            .child(button("reopen", "Reopen the conflict", Box::new(Reopen)).icon(IconName::Undo2))
            .child(
                button("undo", "Undo the last choice", Box::new(UndoChoice))
                    .label("Undo")
                    .disabled(self.undo.is_empty()),
            )
            .child(separator())
            .child(button("edit", "Edit the result", Box::new(EditResult)).icon(IconName::Pencil))
            .child(
                button(
                    "edit-whole",
                    "Edit the file's whole result",
                    Box::new(EditWholeResult),
                )
                .icon(IconName::FileCode)
                .selected(whole)
                .debug_selector(|| "edit-whole".into()),
            )
            .child({
                let overwrite = self.overwrite == Some(self.file);
                let what = match overwrite {
                    true => ("confirm-overwrite", "overwrite the edits"),
                    false => ("confirm-marker", "save with the marker"),
                };
                self.asking(
                    button("resolved", "Mark the file resolved", Box::new(MarkResolved))
                        .when(ready, |b| b.primary())
                        .icon(IconName::Check)
                        .label("Mark resolved"),
                    overwrite || self.markers == Some(self.file),
                    what,
                    Box::new(MarkResolved),
                    cx,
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
                        // The next step only once every conflict is settled.
                        .when(open == 0, |b| b.primary())
                        .icon(IconName::Play)
                        .label("Continue"),
                    )
                    .when(op.can_skip(), |bar| {
                        bar.child(
                            self.asking(
                                button("skip", "Skip this commit", Box::new(SkipOperation))
                                    .icon(IconName::SkipForward)
                                    .label("Skip"),
                                self.confirming == Some(Step::Skip),
                                ("confirm-skip", "skip the commit"),
                                Box::new(SkipOperation),
                                cx,
                            ),
                        )
                    })
                    .child(
                        self.asking(
                            button("abort", "Abort the operation", Box::new(AbortOperation))
                                .icon(IconName::Ban)
                                .label("Abort"),
                            self.confirming == Some(Step::Abort),
                            ("confirm-abort", "abort"),
                            Box::new(AbortOperation),
                            cx,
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
        let row = |id: gpui::ElementId, path: &std::path::Path, icon: IconName| {
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into(),
            );
            let dir = path
                .parent()
                .map(|p| p.display().to_string())
                .filter(|d| !d.is_empty());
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
                        .children(dir.map(|d| {
                            div()
                                .min_w_0()
                                .text_ellipsis()
                                .overflow_hidden()
                                .text_xs()
                                .text_color(muted)
                                .child(d)
                        })),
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
            let name = f
                .path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            row(("file", i).into(), &f.path, crate::tree::file_icon(&name))
                .debug_selector(move || format!("conflict-file-{i}"))
                .cursor_pointer()
                .hover(|d| d.bg(hover))
                .when(i == self.file, |d| d.bg(active))
                .child(div().flex_none().child(state))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_file(i);
                    cx.notify();
                }))
        });
        let other = self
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
                        .tooltip(tip)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.keep_side(i, side);
                            cx.notify();
                        }))
                };
                row(("other", i).into(), path, IconName::TriangleAlert)
                    .text_color(muted)
                    .child(keep(Keep::Ours))
                    .child(keep(Keep::Theirs))
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .xsmall()
                            .text_color(warning),
                    )
                    .tooltip({
                        let error = format!("Not a text merge: {}", error.message);
                        move |window, cx| {
                            gpui::component::tooltip::Tooltip::new(error.clone()).build(window, cx)
                        }
                    })
            });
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
        v_flex()
            .w(px(260.0))
            .h_full()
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
            theme: theme.clone(),
            styles: Vec::new(),
        };
        column.restyle(text, starts, theme);
        self.columns.insert((file, side), column);
    }

    /// The syntax styles of region `region`'s cell in `side` of file `file`, shown as
    /// `display(text, collapse)` where `text` is the cell's text, from its column highlighted by
    /// `highlight`.
    pub fn cell_styles(
        &self,
        file: usize,
        region: usize,
        side: Side,
        text: &str,
        collapse: bool,
    ) -> Vec<(Range<usize>, gpui::HighlightStyle)> {
        let Some(column) = self.columns.get(&(file, side)) else {
            return Vec::new();
        };
        match column.starts.get(region) {
            Some(&start) if column.text[start..].starts_with(text) => {
                display_styles(text, collapse, start, &column.styles)
            }
            _ => Vec::new(),
        }
    }

    /// The line numbers of region `region`'s cell in `side` of file `file`, shown as
    /// `display(text, collapse)`, and how many digits the column's numbers take.
    pub fn cell_numbers(
        &self,
        file: usize,
        region: usize,
        side: Side,
        text: &str,
        collapse: bool,
    ) -> Option<(Vec<Option<usize>>, usize)> {
        let column = self.columns.get(&(file, side))?;
        let first = *column.first_lines.get(region)?;
        let digits = (column.text.matches('\n').count() + 1).to_string().len();
        Some((display_numbers(text, collapse, first), digits))
    }

    /// What ours and theirs changed from the base in region `region` of file `file`, read once;
    /// none in unchanged text.
    pub fn side_changes(&mut self, file: usize, region: usize) -> SideChanges {
        let Some(r) = (self.session.files.get(file)).and_then(|f| f.regions.get(region)) else {
            return SideChanges::default();
        };
        if matches!(r, Region::Unchanged(_)) {
            return SideChanges::default();
        }
        (self.changes.entry((file, region)))
            .or_insert_with(|| {
                let base = r.base();
                (
                    Diff::changed_from(base, r.ours()),
                    Diff::changed_from(base, r.theirs()),
                )
            })
            .clone()
    }

    /// Row `i` of the shown file: region `i`'s ours, result, and theirs cells.
    fn row(&mut self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        self.rows_built += 1;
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
            theme.danger.opacity(0.15),
            theme.success.opacity(0.15),
            theme.info.opacity(0.15),
            theme.warning.opacity(0.10),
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
                    .unwrap_or_else(|| "(unresolved)\n".to_owned());
                (Some(open_bg), Some(bg), result)
            }
            // Its sides stay as they were: only the result was edited.
            Region::Edited { was, text } => {
                let side = matches!(**was, Region::Merged { .. }).then_some(merged_bg);
                (side, Some(chosen_bg), text.clone())
            }
        };
        let collapse = matches!(region, Region::Unchanged(_));
        let unresolved = region.result().is_none();
        let conflict = matches!(region, Region::Conflict { .. });
        // What settled it, over the result's top right corner, on the view's background so
        // code under it does not show through.
        let label = settled_by(region).map(|label| {
            div()
                .absolute()
                .top_0()
                .right_1()
                .rounded_sm()
                .bg(theme.background)
                .child(crate::chrome::chip(label, theme.muted_foreground))
        });
        // An open conflict's sides are taken from its own row, as the toolbar takes them.
        let take = (conflict && unresolved).then(|| {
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
        // over the syntax styles. Changed regions are never collapsed, so their ranges are the
        // shown text's, less the final line break.
        let fill = |styles: Vec<(Range<usize>, gpui::HighlightStyle)>,
                    changed: Vec<Range<usize>>,
                    text: &str,
                    color: Hsla| {
            let shown = text.strip_suffix('\n').unwrap_or(text).len();
            let style = gpui::HighlightStyle {
                background_color: Some(color),
                ..Default::default()
            };
            let changed = (changed.into_iter())
                .map(|r| r.start.min(shown)..r.end.min(shown))
                .filter(|r| !r.is_empty())
                .map(|r| (r, style));
            gpui::combine_highlights(styles, changed).collect::<Vec<_>>()
        };
        let (ours_fill, theirs_fill) = (theme.success.opacity(0.3), theme.info.opacity(0.3));
        let ours_styles = fill(
            self.cell_styles(file, i, Side::Ours, region.ours(), collapse),
            ours_changed,
            region.ours(),
            ours_fill,
        );
        let theirs_styles = fill(
            self.cell_styles(file, i, Side::Theirs, region.theirs(), collapse),
            theirs_changed,
            region.theirs(),
            theirs_fill,
        );
        // The placeholder is not code.
        let result_styles = match unresolved {
            true => Vec::new(),
            false => self.cell_styles(file, i, Side::Result, &result, collapse),
        };
        let muted = theme.muted_foreground;
        let gutter = |side: Side, text: &str| {
            (self.cell_numbers(file, i, side, text, collapse)).map(|(numbers, digits)| Gutter {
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
        // The base, when shown, has a lighter fill than the sides.
        let base = self.show_base.then(|| {
            let text = region.base();
            (
                display(text, collapse),
                self.cell_styles(file, i, Side::Base, text, collapse),
                gutter(Side::Base, text),
            )
        });
        let ours = display(region.ours(), collapse);
        let theirs = display(region.theirs(), collapse);
        let result = display(&result, collapse);
        let view = cx.entity().downgrade();
        let base = base.map(|(text, styles, gutter)| {
            code_cell(
                ("base", i),
                text,
                styles,
                side_bg.map(|bg| bg.opacity(0.5)),
                Side::Base,
                view.clone(),
                gutter,
            )
        });
        // Full width, so the columns line up with the header's.
        let row = h_flex()
            .id(("region", i))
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
            .child(code_cell(
                ("ours", i),
                ours,
                ours_styles,
                side_bg,
                Side::Ours,
                view.clone(),
                ours_gutter,
            ))
            .child(
                code_cell(
                    ("result", i),
                    result,
                    result_styles,
                    result_bg,
                    Side::Result,
                    view.clone(),
                    result_gutter,
                )
                .relative()
                .children(label)
                .children(take)
                // The placeholder is not code.
                .when(unresolved, |d| d.text_color(muted).italic()),
            )
            .child(code_cell(
                ("theirs", i),
                theirs,
                theirs_styles,
                side_bg,
                Side::Theirs,
                view,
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
                    d.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .px(px(6.))
                            .rounded_sm()
                            .text_xs()
                            .bg(muted.opacity(0.15))
                            .child(name),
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
        // The whole result's editor, and its boxes, are within the view: what is typed there is
        // not for the view's keys.
        let whole = self.editing.as_ref().is_some_and(|open| open.whole);
        let typing = whole && !self.focus.is_focused(window);
        let theme = cx.theme();
        let (bg, fg, border) = (theme.background, theme.foreground, theme.border);
        let updated = |cx: &mut Context<Self>| cx.notify();
        v_flex()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .on_action(cx.listener(|this, _: &EditResult, window, cx| {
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
                this.mark_resolved();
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
            .children(self.message_panel(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .when(!typing, |d| {
                        d.key_context(match crate::settings::settings(cx).vim {
                            true => concat!("Conflicts", " ", "VimConflicts"),
                            false => crate::CONFLICTS_CONTEXT,
                        })
                    })
                    .track_focus(&self.focus)
                    .child(
                        div()
                            .border_b_1()
                            .border_color(border)
                            .child(self.toolbar(cx)),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_h_0()
                            .child(self.file_list(cx))
                            .map(|d| match self.editor_panel(true, cx) {
                                Some(editor) => d.child(editor),
                                None => d.child(self.regions(cx)),
                            }),
                    ),
            )
            .children(self.editor_panel(false, cx))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .border_t_1()
                    .border_color(border)
                    .child(self.status.clone()),
            )
    }
}

/// The name of `repo`'s directory.
fn repo_name(repo: &Repo) -> String {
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
        assert_eq!(display("a\nb\n", true), "a\nb");
        assert_eq!(display("a", true), "a");
        let long: String = (1..=10).map(|n| format!("{n}\n")).collect();
        assert_eq!(
            display(&long, true),
            "1\n2\n3\n... 4 unchanged lines ...\n8\n9\n10"
        );
        assert_eq!(display(&long, false), long.trim_end());
    }
}
