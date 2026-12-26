//! Commands a window executes (ARCH-6): requests and results as JSON-serializable types, shared
//! by the GUI, the CLI (CLI-5), and the agent API (AGENT-*).

use std::ops::Range;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// `true`, the default of a field that is set unless given.
fn yes() -> bool {
    true
}

/// A line range, 1-based and inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lines {
    pub start: usize,
    pub end: usize,
}

/// `3-5`, or `3` for one line.
impl std::fmt::Display for Lines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.start == self.end {
            true => write!(f, "{}", self.start),
            false => write!(f, "{}-{}", self.start, self.end),
        }
    }
}

impl Lines {
    /// The byte range of these lines in `text`, without the last line's line break: the end
    /// is clamped to the last line, and `None` when `start` is past it or `end < start`.
    pub fn byte_range(&self, text: &str) -> Option<Range<usize>> {
        if self.start == 0 || self.end < self.start {
            return None;
        }
        // Each line's start and end, without its line break.
        let mut offset = 0;
        let mut lines = Vec::new();
        for line in text.split_inclusive('\n') {
            let content = line.trim_end_matches(['\n', '\r']).len();
            lines.push(offset..offset + content);
            offset += line.len();
        }
        if lines.is_empty() {
            lines.push(0..0);
        }
        let first = lines.get(self.start - 1)?;
        let last = &lines[(self.end - 1).min(lines.len() - 1)];
        Some(first.start..last.end)
    }

    /// Refuses these lines unless they are all in `text`, the content of `of`.
    pub fn check(&self, text: &str, of: &str) -> Result<(), String> {
        let count = text.lines().count().max(1);
        if 1 <= self.start && self.start <= self.end && self.end <= count {
            return Ok(());
        }
        let are = match self.start == self.end {
            true => format!("line {self} is"),
            false => format!("lines {self} are"),
        };
        let has = match count {
            1 => "1 line".into(),
            _ => format!("{count} lines"),
        };
        Err(format!("{are} not in {of}, which has {has}"))
    }

    /// [`Self::check`] of the first of these lines: the last may be past the end.
    pub fn check_start(&self, text: &str, of: &str) -> Result<(), String> {
        let end = self.end.min(self.start);
        Lines { end, ..*self }.check(text, of)
    }

    /// The lines the byte range `range` of `text` spans. A non-empty range ending just after a
    /// line break ends on the line before.
    pub fn spanning(text: &str, range: Range<usize>) -> Lines {
        let bytes = text.as_bytes();
        let line_at = |offset: usize| bytes[..offset].iter().filter(|&&b| b == b'\n').count() + 1;
        let (from, to) = (range.start.min(bytes.len()), range.end.min(bytes.len()));
        let start = line_at(from);
        let mut end = line_at(to);
        if to > from && bytes[to - 1] == b'\n' {
            end -= 1;
        }
        Lines {
            start,
            end: end.max(start),
        }
    }
}

/// How a highlight looks (WORKSP-4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    /// What the user should look at.
    #[default]
    Focus,
    Info,
    Warning,
    Error,
    Added,
    Removed,
}

/// Who made a highlight (WORKSP-4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Owner {
    /// An agent's command.
    #[default]
    Agent,
    /// The user, in the window.
    User,
}

/// The window a command applies to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    /// The most recently focused window, or a new one when there is none.
    #[default]
    Focused,
    /// A new window.
    New,
    /// The window with this id.
    Window(u64),
}

/// How a split arranges its children (WORKSP-2): side by side, or stacked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Row,
    Column,
}

/// A window's split tree (WORKSP-2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Layout {
    Split(Split),
    Pane(Pane),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Split {
    pub split: Direction,
    pub children: Vec<Layout>,
}

/// A pane: its tabs as view ids, in order, and the shown one. When setting a layout, `pane`
/// keeps an existing pane's id and `active` defaults to the first view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pane {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<u64>,
    pub views: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<u64>,
}

/// What a view shows that is neither a file nor a diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shows {
    Conflicts,
    Issue,
    Settings,
    Graph,
    Tests,
    Run,
}

/// How the text of a work tree file that a view has stands to the file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unsaved {
    /// Whether it has edits that are not saved.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsaved: bool,
    /// Whether the file on disk is not the text the edits were made to, or was deleted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changed_on_disk: bool,
}

/// A file with unsaved edits in a view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsavedFile {
    /// Relative to the repository.
    pub path: PathBuf,
    #[serde(flatten)]
    pub edits: Unsaved,
}

/// What a view shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewInfo {
    pub view: u64,
    /// `None` for a file or a diff.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shows: Option<Shows>,
    pub repo: PathBuf,
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
    /// For a diff view, the revision `rev` is compared with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// Whether an agent session opened it (WORKSP-7).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent: bool,
    #[serde(flatten)]
    pub edits: Unsaved,
}

/// The panel at a window's side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Side {
    /// The section in front: `question`, `patch`, `tour`, `findings`, `messages`,
    /// `conversation`, `threads`, `pull_requests`, or `activity`.
    pub section: String,
    /// Whether the panel is hidden, all but its strip.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// The row the keys are at in the pull request list: its number and title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<String>,
}

/// What a pane shows: its shown view and the lines in view, of its file, or in a diff, of the
/// shown file's new version (its old version for removed lines only). `lines` is `None`
/// before the view is drawn, or when a diff shows no lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Visible {
    pub pane: u64,
    #[serde(flatten)]
    pub view: ViewInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<Lines>,
}

/// What an agent puts to the user for a decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskedKind {
    Question,
    Tour,
    Patch,
}

/// A question, tour, or patch of the agent's the user has not decided, or whose result the agent
/// has not read (AGENT-9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedItem {
    pub kind: AskedKind,
    /// Unique among those of its kind in the app.
    pub id: u64,
    pub title: String,
    /// Whether the user has yet to decide.
    pub pending: bool,
}

/// A message the user sent the agent from a window (AGENT-9): a note, and the selection when
/// the message was written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<Selected>,
}

/// A view's selection: as in [`Outcome::Selection`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selected {
    #[serde(flatten)]
    pub view: ViewInfo,
    pub lines: Lines,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_lines: Option<Lines>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<Columns>,
    pub text: String,
}

/// The characters a selection starts and ends at, counted from 1: `start` in its first line,
/// and `end`, the column after its last character, in its last line. Equal on one line when
/// nothing is selected: the cursor's column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Columns {
    pub start: usize,
    pub end: usize,
}

impl Columns {
    /// The byte range of these columns of `lines` of `text`: from `start` in the first line to
    /// before `end` in the last, each clamped to its line's end. `None` when the lines are not
    /// in `text`, a column is 0, or nothing is between them.
    pub fn byte_range(&self, lines: Lines, text: &str) -> Option<Range<usize>> {
        let within = lines.byte_range(text)?;
        if self.start == 0 || self.end == 0 {
            return None;
        }
        let span = &text[within.clone()];
        let first = span.split('\n').next().unwrap_or(span);
        let last_at = span.rfind('\n').map_or(0, |newline| newline + 1);
        let last = &span[last_at..];
        // The byte a 1-based column of `line` is at, or the line's end past it.
        let at = |line: &str, column: usize| {
            let line = line.trim_end_matches('\r');
            line.char_indices()
                .nth(column - 1)
                .map_or(line.len(), |(byte, _)| byte)
        };
        let start = within.start + at(first, self.start);
        let end = within.start + last_at + at(last, self.end);
        (start < end).then_some(start..end)
    }

    /// The columns of byte range `range` of `text`, whose lines are [`Lines::spanning`]'s.
    pub fn spanning(text: &str, range: Range<usize>) -> Columns {
        let (from, to) = (range.start.min(text.len()), range.end.min(text.len()));
        let column_at = |offset: usize| {
            let before = text.get(..offset).unwrap_or(text);
            let line = before.rfind('\n').map_or(0, |newline| newline + 1);
            before[line..].chars().count() + 1
        };
        // A selection ending after a line break ends on the line before, past its end.
        let ends_line = to > from && text.as_bytes()[to - 1] == b'\n';
        Columns {
            start: column_at(from),
            end: column_at(if ends_line { to - 1 } else { to }),
        }
    }
}

/// The first line a Markdown `note` says, without the marks of a heading, a list, a quote, or
/// bold. None for one that starts with code.
pub fn first_said(note: &str) -> Option<String> {
    let marks = |word: &str| word.trim_matches('#').is_empty() || [">", "-", "*"].contains(&word);
    let bare = |line: &str| {
        let mut line = line.trim();
        while let Some((first, rest)) = line.split_once(' ')
            && marks(first)
        {
            line = rest.trim_start();
        }
        line.to_owned()
    };
    let line = (note.lines().map(bare)).find(|line| line.chars().any(char::is_alphanumeric))?;
    (!line.starts_with("```")).then(|| line.replace("**", ""))
}

/// How an error names item `index` of a list of `kind`: `finding 2 (No timeout)`, counted from 1.
pub fn item_name(kind: &str, index: usize, title: &str) -> String {
    const LONGEST: usize = 60;
    let number = index + 1;
    let Some(title) = first_said(title) else {
        return format!("{kind} {number}");
    };
    match title.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{kind} {number} ({}...)", title[..end].trim_end()),
        None => format!("{kind} {number} ({title})"),
    }
}

/// Why none of a list's items was taken: what is wrong with each one `refused`.
pub fn none_added(mut refused: Vec<String>) -> String {
    refused.push("nothing was added".into());
    refused.join("\n")
}

/// Each of `items` as `check` gives it. When it refuses any none is taken, and the error is
/// what is wrong with every one of those, each named by its `kind`, number, and `title`.
pub fn check_each<T, U>(
    kind: &str,
    items: impl IntoIterator<Item = T>,
    title: impl Fn(&T) -> &str,
    mut check: impl FnMut(T) -> Result<U, String>,
) -> Result<Vec<U>, String> {
    let (mut taken, mut refused) = (Vec::new(), Vec::new());
    for (i, item) in items.into_iter().enumerate() {
        let name = item_name(kind, i, title(&item));
        match check(item) {
            Ok(item) => taken.push(item),
            Err(problem) => refused.push(format!("{name}: {problem}")),
        }
    }
    match refused.is_empty() {
        true => Ok(taken),
        false => Err(none_added(refused)),
    }
}

/// What an option of a question shows: a file at lines, or with `diff` its changes.
pub type Anchor = Place;

/// A patch an option of a question shows: a unified diff against `repo`'s work tree, shown as
/// a diff without being applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchAnchor {
    pub repo: PathBuf,
    pub patch: String,
}

/// An option of a question; choosing it in the window shows its anchor, or its patch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<Anchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch: Option<PatchAnchor>,
}

/// A question for the user (AGENT-4): options to choose one of (or several, with `multiple`),
/// and with `free_text` a text answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<Choice>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub multiple: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub free_text: bool,
}

impl Question {
    /// Why the user could not answer this, if they could not.
    pub fn problem(&self) -> Option<&'static str> {
        if self.text.trim().is_empty() {
            Some("a question needs text")
        } else if self.options.is_empty() && !self.free_text {
            Some("a question needs options or free_text")
        } else if self
            .options
            .iter()
            .any(|o| o.anchor.is_some() && o.patch.is_some())
        {
            Some("an option takes a path or a patch, not both")
        } else {
            None
        }
    }
}

/// Where a question stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Answer {
    /// Not answered yet.
    Pending,
    /// The options chosen (indexes and labels, in option order) and the text given.
    Answered {
        chosen: Vec<usize>,
        labels: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// The user dismissed it without answering.
    Dismissed,
    /// The asker cancelled it, with the text the user had written by then.
    Cancelled {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
}

/// A place to show: `path` of `repo` at `rev` (the work tree when `None`) scrolled to `lines`,
/// or with `diff` the changes to it from `base` (defaulting as for `open_diff`) with `lines` in
/// the new version, or with `pull` the changes to it in that pull request, shown in the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub repo: PathBuf,
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<Lines>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub diff: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The number of a pull request shown in the window, whose view shows the place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull: Option<u64>,
}

impl Place {
    /// `path:start-end` (`path:line` for one), with ` (changes)` for a diff and ` (#N)` for a
    /// pull request.
    pub fn describe(&self) -> String {
        let lines = self
            .lines
            .map(|lines| format!(":{lines}"))
            .unwrap_or_default();
        let kind = match self.pull {
            Some(number) => format!(" (#{number})"),
            None if self.diff => " (changes)".into(),
            None => String::new(),
        };
        format!("{}{lines}{kind}", self.path.display())
    }

    /// Why the place cannot be shown, from its fields alone.
    pub fn problem(&self) -> Option<&'static str> {
        (self.pull.is_some() && (self.rev.is_some() || self.base.is_some()))
            .then_some("a place in a pull request takes no rev or base")
    }
}

/// A stop on a tour (AGENT-5): a place, a Markdown note, and for a file, lines to highlight
/// while it is shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub note: String,
    #[serde(flatten)]
    pub place: Place,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub highlights: Vec<Mark>,
}

/// Lines of a tour step's file highlighted in `style` (`info` when `None`), with an optional
/// Markdown note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub lines: Lines,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Style>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// How much a finding matters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    High,
    #[default]
    Medium,
    Low,
}

/// An item of a review (AGENT-6): a title, a Markdown body, and the place it is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    #[serde(default)]
    pub severity: Severity,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
    #[serde(flatten)]
    pub place: Place,
}

/// The side of a comment that does not say: the new version.
fn right() -> crate::github::Side {
    crate::github::Side::Right
}

/// A comment of a pull request's pending review (AGENT-8), or for it: Markdown `body` on `lines`
/// of `path`, or on the whole file without them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewComment {
    /// Its node id, once it is in the review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub path: PathBuf,
    /// The version of the file `lines` are of.
    #[serde(default = "right")]
    pub side: crate::github::Side,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<Lines>,
    pub body: String,
}

/// How an agent settles a conflict (AGENT-8): with one side, both in either order, the merge
/// base, or the magic wand's word-level merge (CONFLI-3); `open` reopens it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Take {
    Ours,
    Theirs,
    OursThenTheirs,
    TheirsThenOurs,
    Base,
    Wand,
    Open,
}

/// A way to end the step a merge, rebase, cherry-pick, revert, or `git am` stopped on
/// (GITOPS-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationStep {
    Continue,
    Skip,
    Abort,
}

/// Where a conflict stands: open, or what settled it (`text` for text written into the result).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Settled {
    Open,
    Ours,
    Theirs,
    OursThenTheirs,
    TheirsThenOurs,
    Base,
    Wand,
    Text,
}

/// A conflict of a file in a conflict view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictState {
    /// Its number among the file's conflicts, from 0.
    pub conflict: usize,
    /// The 1-based line of the file's result it starts on, an open conflict taking our side.
    pub line: usize,
    pub state: Settled,
    /// Who settled it, unless it is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Owner>,
    /// Why the agent settled it so, while that stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub ours: String,
    pub base: String,
    pub theirs: String,
    /// Its text in the result, unless it is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
}

/// An unmerged file in a conflict view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictFile {
    /// Relative to the repository.
    pub path: PathBuf,
    /// Whether the window wrote and staged it, with nothing settled since.
    pub staged: bool,
    pub conflicts: Vec<ConflictState>,
}

/// An unmerged file that is not a three-way text merge (CONFLI-7), and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotText {
    pub path: PathBuf,
    pub reason: String,
}

/// The user's triage of a finding, or that the agent fixed it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Triage {
    #[default]
    Open,
    Accepted,
    Dismissed,
    Fixed,
}

/// A finding in a window and the user's triage of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindingState {
    /// Unique within the app.
    pub id: u64,
    #[serde(flatten)]
    pub finding: Finding,
    pub status: Triage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// What the agent said of its fix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Whether it was added to a pull request's review as a comment.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_review: bool,
    /// Whether the agent has it as the user left it: they asked it to fix it, or sent their note
    /// on one dismissed, or it is fixed, and their triage and note are the same since.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sent: bool,
}

/// The user's verdict on a tour step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Agree,
    Dismiss,
}

/// How the user reacted to a tour step; empty when they were not shown it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reaction {
    /// The finding it is about, in a tour of findings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finding: Option<u64>,
    /// Whether the step was shown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub seen: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// Where a proposed patch stands (AGENT-7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatus {
    /// The user has not decided.
    Pending,
    /// The user accepted it, and it was applied to the work tree.
    Accepted,
    /// The user rejected it.
    Rejected,
    /// The agent cancelled it.
    Cancelled,
    /// The user accepted it and applying it failed. Told once: it is pending again after, as
    /// they can try again.
    Failed,
}

/// Where a tour stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TourStatus {
    /// The user is still on it.
    Pending,
    /// The user finished it.
    Done,
    /// The user ended it before its last step.
    Ended,
    /// The agent cancelled it.
    Cancelled,
}

/// What [`Command::Symbol`] asks a language server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolAsk {
    Definition,
    References,
    Hover,
    Implementations,
    TypeDefinition,
    /// Where the function is called.
    Callers,
}

/// A place in a work tree file: its path from the repository root, and its line and column
/// (in characters) from 1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourcePlace {
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
}

/// A diagnostic a language server published, where it starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    #[serde(flatten)]
    pub place: SourcePlace,
    /// `error`, `warning`, `info`, or `hint`.
    pub severity: String,
    pub message: String,
    /// What reported it (`rustc`, `clippy`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    /// Checks that the app answers.
    Ping,
    /// Marks the work tree of the repository at `repo` reviewed: records a snapshot of it
    /// (WORKSP-9), which changes neither the work tree nor the index. A diff with base
    /// `reviewed` then shows what changed since.
    MarkReviewed { repo: PathBuf },
    /// Lists commit `commit`, which the agent made in the repository at `repo`, in the window's
    /// activity list: it changed `base` to `commit`, and `subject` is its message's first line
    /// (AGENT-8).
    Committed {
        repo: PathBuf,
        base: String,
        commit: String,
        subject: String,
    },
    /// Asks the language server of work tree file `path` of the repository at `repo` (ARCH-4)
    /// about the symbol at `line` and `column` (from 1, the column in characters), in the text
    /// a code view shows of the file, else the file's. Starts the server when it is not
    /// running.
    Symbol {
        repo: PathBuf,
        path: PathBuf,
        line: usize,
        column: usize,
        ask: SymbolAsk,
    },
    /// The diagnostics the language servers of the repository at `repo` published (NAVIGA-10),
    /// of `path` only when given, which is given to its server first.
    Diagnostics {
        repo: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<PathBuf>,
    },
    /// Opens `path` of the repository at `repo` in revision `rev` (the work tree when `None`),
    /// scrolled to `lines`, in pane `pane` (the focused one when `None`).
    Open {
        repo: PathBuf,
        path: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<Lines>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
    },
    /// Opens the files changed from revision `base` to revision `rev` (the work tree when
    /// `None`) within `path` (a file or directory; the whole repository when `None`) in pane
    /// `pane`. `base` defaults to the parent of `rev`, or `HEAD` for the work tree. With `lines`,
    /// goes to those of the new version of `path`, a file then, and highlights them.
    OpenDiff {
        repo: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<Lines>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
    },
    /// Opens pull request `pull` (REVIEW-1), whose commits are in the repository at `repo`: its
    /// overview and the files it changes from `base` (the merge base) to its head, in pane
    /// `pane`.
    OpenPr {
        repo: PathBuf,
        pull: Box<crate::github::PullRequest>,
        base: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
    },
    /// Opens what `link` is to ([`crate::links::parse`]) from the repository at `repo` when it
    /// is that one's, else from a folder opened lately that is (AGENT-12).
    Follow { repo: PathBuf, link: String },
    /// Opens the repository containing `path` (a directory, or a file to show) as `detente PATH`
    /// does (CLI-1): its conflicts in a conflict tab, else a new window showing its work tree.
    /// Without a path, opens a window on the welcome page (WORKSP-14). What a link in place of
    /// the path is to is looked for in the folder `from` before those opened lately.
    Start {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<PathBuf>,
    },
    /// Brings the window to the foreground, or, when the settings turn that off (WORKSP-7),
    /// asks for the user's attention instead.
    Raise,
    /// Fills the form for a new pull request from the branch checked out in the repository at
    /// `repo` (REVIEW-9) and shows it. Only the user opens the pull request. Into `base`, else
    /// the form's usual base; an empty `body` leaves what the form suggests. Refused while the
    /// form holds text the user wrote.
    DraftPull {
        repo: PathBuf,
        title: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        body: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        draft: bool,
    },
    /// Asks whether the agent has yet to be told how to wait for what it asks in the window: yes
    /// once in a session.
    Advise,
    /// Reads the window's layout.
    GetLayout,
    /// Finds the view that shows file `path`, or a diff that has it among its changes: one in
    /// front before one behind it, the focused pane's first.
    FindView { path: PathBuf },
    /// Rearranges the window's views into `layout`, which places each view exactly once.
    SetLayout { layout: Layout },
    /// Closes view `view`, and its pane when that was its last tab.
    Close { view: u64 },
    /// Shows view `view` in its pane, else the shown view of pane `pane`, and focuses it.
    Focus {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
    },
    /// Scrolls view `view` to `lines`: of its file, or in a diff, of the new version of the
    /// shown file, which becomes `path` when given. Nothing is highlighted. One of `lines` and
    /// `path` is needed, and `path` only names a file of a diff.
    Scroll {
        view: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<Lines>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<PathBuf>,
    },
    /// Reads the lines each pane shows.
    GetVisible,
    /// Reads the messages the user sent from the window since the last read, and clears them.
    GetMessages,
    /// Counts the messages `get_messages` would read, changing nothing: what `detente wait
    /// message` awaits.
    CountMessages,
    /// Shows `patch`, a unified diff against the work tree of the repository at `repo`, as a
    /// diff without applying it, until the user accepts it (applying it) or rejects it, or it
    /// is cancelled.
    ProposePatch {
        repo: PathBuf,
        patch: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// Reads where proposed patch `proposal` stands.
    GetProposal { proposal: u64 },
    /// Cancels proposed patch `proposal` unless the user accepted or rejected it.
    CancelProposal { proposal: u64 },
    /// Reads the selection of view `view` (the focused pane's shown view when `None`).
    GetSelection {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view: Option<u64>,
    },
    /// Shows `question` in the window until it is answered, dismissed, or cancelled.
    Ask { question: Question },
    /// Reads where question `question` stands.
    GetAnswer { question: u64 },
    /// Runs `check` (`get_answer`, `get_tour`, `get_proposal`, or `get_conflicts`) in the app
    /// whenever what it reads may have changed, and answers once its outcome is no longer
    /// [pending](Outcome::pending) or `timeout_ms` passes, with the outcome as it then stands:
    /// one request in place of asking again (ARCH-6). Other requests run meanwhile.
    Await {
        check: Box<Command>,
        timeout_ms: u64,
    },
    /// Cancels question `question` unless it was already answered or dismissed.
    CancelQuestion { question: u64 },
    /// Walks the user through `steps` until they finish or the tour is cancelled.
    Tour { steps: Vec<Step> },
    /// Reads where tour `tour` stands.
    GetTour { tour: u64 },
    /// Cancels tour `tour` unless the user finished it.
    CancelTour { tour: u64 },
    /// Walks the user through the window's open findings as a tour (AGENT-6); a step's verdict
    /// and comment are its finding's triage and comment.
    TourFindings,
    /// Adds the accepted findings on the shown pull request's files to its pending review as
    /// comments (AGENT-6), but for those on lines of the work tree in a file that is not as at
    /// the pull request's head. `in_review` is set on each once GitHub has it.
    ReviewFindings,
    /// Adds `comments` to the pending review of pull request `pull`, which the window shows
    /// (the one in front when `None`), starting a review when there is none, submitted by the user
    /// or [`Command::SubmitReview`] (AGENT-8). The outcome counts those being sent; the view reports what GitHub refuses.
    AddReviewComments {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pull: Option<u64>,
        comments: Vec<ReviewComment>,
    },
    /// Reads where the pending review of pull request `pull` stands, as for
    /// [`Command::AddReviewComments`].
    GetReview {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pull: Option<u64>,
    },
    /// Removes comment `comment` (its node id) from the pending review of pull request `pull`,
    /// as for [`Command::AddReviewComments`]. The outcome is the review's state as that is sent.
    RemoveReviewComment {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pull: Option<u64>,
        comment: String,
    },
    /// Submits the pending review of pull request `pull`, which the window shows (the one in
    /// front when `None`), as `event`, starting one when there is none (AGENT-8). `body` replaces
    /// the text of the review's summary box. The outcome is the review's state as it is sent;
    /// [`Command::GetReview`] reads whether GitHub took it.
    SubmitReview {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pull: Option<u64>,
        event: crate::github::ReviewEvent,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
    },
    /// Reads the review threads of pull request `pull`, which the window shows (the one in
    /// front when `None`), with their comments (AGENT-8).
    GetThreads {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pull: Option<u64>,
    },
    /// Adds `body` as a reply to review thread `thread` (its node id) of pull request `pull`,
    /// which the window shows (the one in front when `None`), to the pending review, starting a
    /// review when there is none (AGENT-8). The outcome is the review's state as it is sent.
    ReplyToThread {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pull: Option<u64>,
        thread: String,
        body: String,
    },
    /// Resolves review thread `thread` (its node id) of pull request `pull`, which the window
    /// shows (the one in front when `None`), or unresolves it when `resolved` is false
    /// (AGENT-8). The outcome is the threads as they are sent.
    ResolveThread {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pull: Option<u64>,
        thread: String,
        #[serde(default = "yes")]
        resolved: bool,
    },
    /// Lists the files of the work tree at `repo` with unsaved edits in a view of any window.
    UnsavedFiles { repo: PathBuf },
    /// Reads the conflicts of the repository at `repo` from its conflict tab, opening one
    /// when none is open (AGENT-8).
    GetConflicts { repo: PathBuf },
    /// Settles conflict `conflict` (its number among the file's conflicts, from 0) of `path` in
    /// the conflict tab of the repository at `repo`, opening one when none is open, with
    /// `take`, else with `text` as its result (AGENT-8). Nothing is written until the file is
    /// marked resolved. One the user settled is left as it is unless `replace` is set. `note` is
    /// shown under the result.
    ResolveConflict {
        repo: PathBuf,
        path: PathBuf,
        conflict: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        take: Option<Take>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        replace: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    /// Marks unmerged file `path` resolved in the conflict tab of the repository at `repo`,
    /// as the user would (CONFLI-5): writes and stages it when none of its conflicts is open.
    MarkResolved { repo: PathBuf, path: PathBuf },
    /// Continues, skips, or aborts the operation in progress in the repository at `repo` from
    /// its conflict tab (GITOPS-6), without asking first. The step runs in the background:
    /// the outcome's `running` is set until it ends.
    StepOperation { repo: PathBuf, step: OperationStep },
    /// Adds `findings` to the window's findings.
    AddFindings { findings: Vec<Finding> },
    /// Changes the given fields of finding `finding`.
    UpdateFinding {
        finding: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        severity: Option<Severity>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
        /// The lines of its file it is about now.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<Lines>,
        /// Marks it as [`Triage::Fixed`].
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        fixed: bool,
        /// What to say of the fix, for the user; only with `fixed`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    /// Reads the window's findings and their triage.
    ListFindings,
    /// Removes findings from the window's list, all or, when one is not there, none. Answers
    /// with those left.
    RemoveFindings { ids: Vec<u64> },
    /// Highlights `lines` of the file view `view` shows; in a diff view, of the new version of
    /// changed file `path`, else of the one it shows.
    Highlight {
        view: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<PathBuf>,
        lines: Lines,
        /// Only these characters of the lines, in a code view.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        columns: Option<Columns>,
        #[serde(default)]
        style: Style,
    },
    /// Highlights `lines` as [`Command::Highlight`] does, with a Markdown note; `info` style
    /// unless given. `clear` removes it as a highlight.
    Annotate {
        view: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<PathBuf>,
        lines: Lines,
        note: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<Style>,
    },
    /// Removes highlight `highlight`, else every highlight of view `view`, else every highlight
    /// in the window; with `owner`, only those it made.
    Clear {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        highlight: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner: Option<Owner>,
    },
    /// Reads the highlights and annotations in the window's views.
    ListHighlights,
    /// Says what the session holding the window is labeled in its title, unless `None`, and the
    /// directory its agent works in (AGENT-1).
    DescribeSession {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        dir: PathBuf,
    },
    /// Reads the window an earlier process of the MCP session sending this left disconnected:
    /// the only one of a session with its name that worked in directory `dir` and ended before
    /// the one sending this started, `running` ms ago (AGENT-1).
    LeftWindow { dir: PathBuf, running: u64 },
    /// Reads the window named session `name` holds (AGENT-10), whether or not it ended.
    SessionWindow { name: String },
    /// Reads the names of the named sessions (AGENT-10) that hold a window, whose agents worked in
    /// `dir`, in a directory of it, or in one it is in.
    SessionsIn { dir: PathBuf },
    /// Ends named session `name` (AGENT-10): its window is marked disconnected, as an MCP
    /// session's is when its connection closes.
    EndSession { name: String },
}

/// A highlight in a view of a window, as `list_highlights` reads it (WORKSP-4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Highlighted {
    pub highlight: u64,
    pub view: u64,
    /// The file it is on, within the view's repository.
    pub path: PathBuf,
    pub lines: Lines,
    /// The characters highlighted, when not whole lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<Columns>,
    pub style: Style,
    /// Who made it: an agent's command, or the user in the window.
    #[serde(default)]
    pub owner: Owner,
    /// The Markdown note of an annotation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    /// The highlights in a window's views, by view then id.
    Highlights {
        window: u64,
        highlights: Vec<Highlighted>,
    },
    Pong {
        version: String,
    },
    /// The window a session holds, or left, when there is one (AGENT-1, AGENT-10).
    Session {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<u64>,
    },
    /// The names of sessions, sorted ([`Command::SessionsIn`]).
    Sessions {
        names: Vec<String>,
    },
    /// A window is opening for `start`.
    Starting,
    /// Where a symbol is defined or referenced, as a language server answered. `indexing` is the
    /// work it had not finished then, as it names it (`Indexing: 3/10`): it may know more after.
    Places {
        places: Vec<SourcePlace>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        indexing: Option<String>,
        /// Whether they are those of the symbol's name, which an unfinished server found none of.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        by_name: bool,
    },
    /// What a language server says about a symbol, as Markdown, when it says anything.
    /// `indexing` as for [`Outcome::Places`].
    Hover {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hover: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        indexing: Option<String>,
    },
    /// Diagnostics the language servers published. `indexing` as for [`Outcome::Places`], also
    /// of a check of the code (`cargo check`).
    Diagnostics {
        diagnostics: Vec<Diagnostic>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        indexing: Option<String>,
    },
    /// The window that listed what it was told of.
    Recorded {
        window: u64,
    },
    /// The review snapshot recorded, and the one before it.
    Snapshot {
        commit: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        previous: Option<String>,
    },
    /// The view opened, the window it is in, and the focus highlight of the lines opened at.
    /// `held` when the window did not move there because the user was using it (WORKSP-7).
    Opened {
        window: u64,
        view: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        highlight: Option<u64>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        held: bool,
        #[serde(flatten)]
        edits: Unsaved,
    },
    /// The files of a work tree with unsaved edits.
    UnsavedFiles {
        files: Vec<UnsavedFile>,
    },
    /// The window raised, or, when `raised` is false, the window that asked for attention
    /// because the settings turn raising off.
    Raised {
        window: u64,
        raised: bool,
    },
    /// The window showing a drafted pull request.
    Drafted {
        window: u64,
    },
    /// The highlight added, unique within the app, and in a diff view the file it is on.
    Highlighted {
        highlight: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<PathBuf>,
    },
    /// How many highlights were removed.
    Cleared {
        count: usize,
    },
    /// A view's selection: the lines it spans (the cursor's line when nothing is selected) and
    /// the selected text, empty when nothing is. In a diff view, `lines` are in `rev`, and
    /// `base_lines` in `base`; a selection of removed lines only has `lines` in `base`.
    /// `columns` are where it starts and ends within its first and last line: in a code view
    /// always (the cursor's column when nothing is selected), in a diff view when text within
    /// lines is selected rather than rows.
    Selection {
        window: u64,
        #[serde(flatten)]
        selection: Selected,
    },
    /// The question asked, unique within the app.
    Asked {
        window: u64,
        question: u64,
    },
    /// The tour started, unique within the app.
    TourStarted {
        window: u64,
        tour: u64,
    },
    /// Where a tour stands: the step shown (0-based) and the user's reaction to each step.
    Tour {
        tour: u64,
        status: TourStatus,
        step: usize,
        reactions: Vec<Reaction>,
    },
    /// Comments being added to the pending review of pull request `pull`, and those already
    /// in it.
    Reviewing {
        window: u64,
        pull: u64,
        sending: usize,
        pending: usize,
    },
    /// The pending review of pull request `pull`: whether a comment or review is being sent,
    /// the review's comments, and why the last change sent to GitHub failed.
    Review {
        window: u64,
        pull: u64,
        sending: bool,
        comments: Vec<ReviewComment>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// The review threads of pull request `pull`, as the window has them: whether a comment or
    /// change is being sent, and why the last change sent to GitHub failed.
    Threads {
        window: u64,
        pull: u64,
        sending: bool,
        threads: Vec<crate::github::ReviewThread>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// The unmerged files of repository `repo` in its conflict tab: the operation in
    /// progress, how many conflicts are open (a file that is not text counting as one), each
    /// text file's conflicts, the files that are not text, the window's status line, and
    /// whether a step is running.
    Conflicts {
        /// The window the command was sent to, or that was opened for it, when the tab is in
        /// that one: it may be in another the user opened.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<u64>,
        repo: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        operation: Option<String>,
        open: usize,
        files: Vec<ConflictFile>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        other: Vec<NotText>,
        status: String,
        /// Whether a step of the operation is running.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        running: bool,
    },
    /// What a conflict of `path` was settled with, or that the file was marked resolved
    /// (without `conflict`, as for a file that is not text), and how many are open in it and
    /// in all. `window` as for [`Outcome::Conflicts`].
    Settled {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<u64>,
        path: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        conflict: Option<ConflictState>,
        open_in_file: usize,
        open: usize,
        status: String,
    },
    /// Findings of a window, oldest first: those added, changed, or all of them.
    Findings {
        window: u64,
        findings: Vec<FindingState>,
    },
    /// The findings being added to a pending review, and why others are not.
    ReviewingFindings {
        window: u64,
        findings: Vec<u64>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        refused: Vec<String>,
    },
    /// Where a question stands.
    Answer {
        question: u64,
        #[serde(flatten)]
        answer: Answer,
    },
    /// The patch proposed, unique within the app, and the diff view showing it.
    Proposed {
        window: u64,
        proposal: u64,
        view: u64,
    },
    /// Where a proposed patch stands; `error` says why accepting it last failed, `edited`
    /// is the patch as the user edited it, when they did, `note` what they said rejecting it,
    /// and `files` the files they chose to apply, when not all of its.
    Proposal {
        proposal: u64,
        status: ProposalStatus,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edited: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        files: Option<Vec<PathBuf>>,
    },
    /// The messages the user sent from a window, oldest first, and what the agent put to the
    /// user there that is not done with.
    Messages {
        window: u64,
        messages: Vec<Message>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        asked: Vec<AskedItem>,
    },
    /// The view [`Command::FindView`] found.
    Found {
        view: u64,
    },
    /// Whether the agent has yet to be told how to wait ([`Command::Advise`]).
    Advised {
        first: bool,
    },
    /// How many messages the user sent from a window wait to be read.
    MessageCount {
        window: u64,
        count: usize,
    },
    /// The lines each pane's shown view shows, pane by pane.
    Visible {
        window: u64,
        panes: Vec<Visible>,
    },
    /// The window's split tree, what each view shows, and the focused pane.
    Layout {
        window: u64,
        layout: Layout,
        views: Vec<ViewInfo>,
        focused: u64,
        /// The side panel, when it has anything.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        side: Option<Side>,
        /// Whether the `focus` or `scroll` answered was held because the user was using the
        /// window (WORKSP-7).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        held: bool,
    },
}

/// One line a client sends: a command for a window. `id` is echoed in the response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    #[serde(default)]
    pub target: Target,
    /// The name of the agent session sending it (AGENT-1): the window the command runs in
    /// belongs to the session while its connection stays open, and is titled with the name
    /// unless [`Command::DescribeSession`] gave it a label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// Whether `session` is a named session's name (AGENT-10): its window stays the
    /// session's when the connection closes, for the session's next connection to find with
    /// [`Command::SessionWindow`], until [`Command::EndSession`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub named: bool,
    #[serde(flatten)]
    pub command: Command,
}

/// One line the app sends back: the outcome of request `id`, or why it failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    pub result: Result<Outcome, String>,
}

/// The `open` command for `arg` (`PATH[:LINE[-END]]`, relative to `dir` unless absolute) at
/// `rev`: the repository is the one containing the path's nearest existing directory. `lines`,
/// when given,
/// replace any in `arg`.
pub fn open_command(
    dir: &Path,
    arg: &str,
    rev: Option<String>,
    lines: Option<Lines>,
) -> Result<Command, String> {
    let (path, parsed) = parse_location(arg);
    let path = dir.join(path);
    // The path itself when it is a directory, else the nearest one that exists: the file may
    // exist only at `rev`.
    let nearest = path.ancestors().find(|p| p.is_dir()).unwrap_or(dir);
    let repo = crate::git::Repo::discover(nearest).map_err(|e| format!("{arg}: {e}"))?;
    Ok(Command::Open {
        repo: repo.root().to_path_buf(),
        path,
        rev,
        lines: lines.or(parsed),
        pane: None,
    })
}

/// Splits `PATH[:LINE[-END]]` into a path and lines. A suffix that is not a line or line
/// range stays part of the path.
pub fn parse_location(arg: &str) -> (PathBuf, Option<Lines>) {
    let lines = |spec: &str| -> Option<Lines> {
        let (start, end) = match spec.split_once('-') {
            Some((start, end)) => (start.parse().ok()?, end.parse().ok()?),
            None => {
                let line = spec.parse().ok()?;
                (line, line)
            }
        };
        (start >= 1 && end >= start).then_some(Lines { start, end })
    };
    match arg.rsplit_once(':') {
        Some((path, spec)) if !path.is_empty() => match lines(spec) {
            Some(lines) => (PathBuf::from(path), Some(lines)),
            None => (PathBuf::from(arg), None),
        },
        _ => (PathBuf::from(arg), None),
    }
}

impl Outcome {
    /// Whether this is a question, tour, or proposed patch the user has not settled yet,
    /// conflicts whose operation's step is still running, or no message waiting.
    pub fn pending(&self) -> bool {
        matches!(
            self,
            Outcome::Answer {
                answer: Answer::Pending,
                ..
            } | Outcome::Tour {
                status: TourStatus::Pending,
                ..
            } | Outcome::Proposal {
                status: ProposalStatus::Pending,
                ..
            } | Outcome::Conflicts { running: true, .. }
                | Outcome::MessageCount { count: 0, .. }
        )
    }

    /// The window it is of, when it names one a command ran in.
    pub fn window(&self) -> Option<u64> {
        match self {
            Outcome::Opened { window, .. }
            | Outcome::Raised { window, .. }
            | Outcome::Selection { window, .. }
            | Outcome::Asked { window, .. }
            | Outcome::Drafted { window }
            | Outcome::Recorded { window }
            | Outcome::TourStarted { window, .. }
            | Outcome::Findings { window, .. }
            | Outcome::ReviewingFindings { window, .. }
            | Outcome::Highlights { window, .. }
            | Outcome::Reviewing { window, .. }
            | Outcome::Review { window, .. }
            | Outcome::Threads { window, .. }
            | Outcome::Visible { window, .. }
            | Outcome::Messages { window, .. }
            | Outcome::MessageCount { window, .. }
            | Outcome::Proposed { window, .. }
            | Outcome::Layout { window, .. } => Some(*window),
            Outcome::Conflicts { window, .. } | Outcome::Settled { window, .. } => *window,
            Outcome::Pong { .. }
            | Outcome::Starting
            | Outcome::Snapshot { .. }
            | Outcome::UnsavedFiles { .. }
            | Outcome::Session { .. }
            | Outcome::Sessions { .. }
            | Outcome::Highlighted { .. }
            | Outcome::Advised { .. }
            | Outcome::Found { .. }
            | Outcome::Cleared { .. }
            | Outcome::Tour { .. }
            | Outcome::Proposal { .. }
            | Outcome::Places { .. }
            | Outcome::Hover { .. }
            | Outcome::Diagnostics { .. }
            | Outcome::Answer { .. } => None,
        }
    }
}

impl Command {
    /// Whether [`Command::Await`] takes this as its check.
    pub fn awaitable(&self) -> bool {
        matches!(
            self,
            Command::GetAnswer { .. }
                | Command::GetTour { .. }
                | Command::GetProposal { .. }
                | Command::GetConflicts { .. }
                | Command::CountMessages
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_listed_by_its_first_line() {
        for (note, said) in [
            ("The **only** check\n\nIt is here.", Some("The only check")),
            ("\n\n## The `Push` call\n", Some("The `Push` call")),
            ("- one\n- two", Some("one")),
            ("> ### Quoted", Some("Quoted")),
            ("--force is not checked", Some("--force is not checked")),
            ("```rust\nfn a() {}\n```", None),
            (" \n", None),
            ("---\ntext", Some("text")),
        ] {
            assert_eq!(first_said(note).as_deref(), said, "{note:?}");
        }
    }

    #[test]
    fn a_lists_items_are_all_checked_and_none_taken_when_one_is_refused() {
        let check = |items: &[&'static str]| {
            check_each(
                "step",
                items.to_vec(),
                |item| item,
                |item| {
                    (!item.ends_with('?'))
                        .then_some(item.len())
                        .ok_or("unsure".into())
                },
            )
        };
        assert_eq!(check(&["a", "bc"]), Ok(vec![1, 2]));
        let long = format!("{}?", "word ".repeat(20));
        let long: &'static str = long.leak();
        assert_eq!(
            check(&["a?", "b", "", "?", long]).unwrap_err(),
            format!(
                "step 1 (a?): unsure\nstep 4: unsure\nstep 5 ({}...): unsure\nnothing was added",
                "word ".repeat(12).trim_end()
            )
        );
    }

    #[test]
    fn locations_take_lines_and_ranges() {
        let at = |start, end| Some(Lines { start, end });
        assert_eq!(parse_location("src/lib.rs"), ("src/lib.rs".into(), None));
        assert_eq!(
            parse_location("src/lib.rs:12"),
            ("src/lib.rs".into(), at(12, 12))
        );
        assert_eq!(
            parse_location("src/lib.rs:12-40"),
            ("src/lib.rs".into(), at(12, 40))
        );
        // Written as they are read.
        for lines in ["12", "12-40"] {
            let (_, read) = parse_location(&format!("src/lib.rs:{lines}"));
            assert_eq!(read.unwrap().to_string(), lines);
        }
        assert_eq!(parse_location("a:b"), ("a:b".into(), None), "not a line");
        assert_eq!(
            parse_location("f:0"),
            ("f:0".into(), None),
            "lines start at 1"
        );
        assert_eq!(parse_location("f:9-3"), ("f:9-3".into(), None), "backwards");
        assert_eq!(parse_location(":3"), (":3".into(), None), "no path");
    }

    #[test]
    fn a_repository_s_root_is_in_that_repository() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let ok = std::process::Command::new("git")
            .args(["init", "-q"])
            .arg(&root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let found = root.canonicalize().unwrap();
        for arg in [".", "", root.to_str().unwrap()] {
            let Ok(Command::Open { repo, .. }) = open_command(&root, arg, None, None) else {
                panic!("{arg:?} is not found in a repository");
            };
            assert_eq!(repo.canonicalize().unwrap(), found, "{arg:?}");
        }
    }

    #[test]
    fn lines_cover_their_bytes() {
        let text = "one\ntwo\r\nthree\n";
        let lines = |start, end| Lines { start, end }.byte_range(text);
        assert_eq!(lines(1, 1), Some(0..3));
        assert_eq!(lines(2, 2), Some(4..7), "without the CRLF");
        assert_eq!(lines(1, 3), Some(0..14));
        assert_eq!(lines(2, 9), Some(4..14), "clamped to the last line");
        assert_eq!(lines(4, 4), None, "past the last line");
        assert_eq!(lines(0, 1), None);
        assert_eq!(lines(3, 2), None);
        assert_eq!(Lines { start: 2, end: 2 }.byte_range("a\nb"), Some(2..3));
        assert_eq!(Lines { start: 1, end: 1 }.byte_range(""), Some(0..0));
    }

    #[test]
    fn columns_cover_their_bytes() {
        let text = "one\ntw\u{e9}o\r\nthree\n";
        let columns = |lines: (usize, usize), start, end| {
            let lines = Lines {
                start: lines.0,
                end: lines.1,
            };
            Columns { start, end }.byte_range(lines, text)
        };
        assert_eq!(columns((1, 1), 2, 3), Some(1..2));
        assert_eq!(columns((2, 2), 3, 5), Some(6..9), "characters, not bytes");
        assert_eq!(
            columns((2, 2), 2, 99),
            Some(5..9),
            "clamped, without the CRLF"
        );
        assert_eq!(columns((1, 3), 3, 2), Some(2..12), "across lines");
        assert_eq!(columns((1, 1), 2, 2), None, "nothing between them");
        assert_eq!(columns((1, 1), 9, 12), None, "past the line");
        assert_eq!(columns((1, 1), 0, 2), None);
        assert_eq!(columns((4, 4), 1, 2), None, "lines not in the text");
    }

    #[test]
    fn ranges_span_lines() {
        let text = "one\ntwo\nthree\n";
        let span = |range| {
            let Lines { start, end } = Lines::spanning(text, range);
            (start, end)
        };
        assert_eq!(span(0..0), (1, 1), "a cursor is on its line");
        assert_eq!(span(5..5), (2, 2));
        assert_eq!(span(0..3), (1, 1));
        assert_eq!(
            span(0..4),
            (1, 1),
            "a trailing line break stays on its line"
        );
        assert_eq!(span(2..9), (1, 3));
        assert_eq!(span(14..14), (4, 4), "after the last line break");
        assert_eq!(span(4..99), (2, 3), "clamped");
    }

    #[test]
    fn commands_are_tagged_json() {
        let open = Command::Open {
            repo: "/r".into(),
            path: "src/lib.rs".into(),
            rev: None,
            lines: Some(Lines { start: 3, end: 4 }),
            pane: None,
        };
        let json = serde_json::to_string(&open).unwrap();
        assert_eq!(
            json,
            r#"{"command":"open","repo":"/r","path":"src/lib.rs","lines":{"start":3,"end":4}}"#
        );
        assert_eq!(serde_json::from_str::<Command>(&json).unwrap(), open);
        assert_eq!(
            serde_json::to_string(&Target::Window(7)).unwrap(),
            r#"{"window":7}"#
        );
        assert_eq!(serde_json::to_string(&Target::New).unwrap(), r#""new""#);

        let wait = Command::Await {
            check: Box::new(Command::GetAnswer { question: 7 }),
            timeout_ms: 1000,
        };
        let json = serde_json::to_string(&wait).unwrap();
        assert_eq!(
            json,
            r#"{"command":"await","check":{"command":"get_answer","question":7},"timeout_ms":1000}"#
        );
        assert_eq!(serde_json::from_str::<Command>(&json).unwrap(), wait);
    }

    #[test]
    fn answers_carry_their_status() {
        let answer = Outcome::Answer {
            question: 2,
            answer: Answer::Answered {
                chosen: vec![1],
                labels: vec!["b".into()],
                text: None,
            },
        };
        let json = serde_json::to_string(&answer).unwrap();
        assert_eq!(
            json,
            r#"{"outcome":"answer","question":2,"status":"answered","chosen":[1],"labels":["b"]}"#
        );
        assert_eq!(serde_json::from_str::<Outcome>(&json).unwrap(), answer);
        let pending = Outcome::Answer {
            question: 2,
            answer: Answer::Pending,
        };
        let json = serde_json::to_string(&pending).unwrap();
        assert_eq!(
            json,
            r#"{"outcome":"answer","question":2,"status":"pending"}"#
        );
        assert_eq!(serde_json::from_str::<Outcome>(&json).unwrap(), pending);

        let question: Question = serde_json::from_str(r#"{"text":"?"}"#).unwrap();
        assert_eq!(
            question.problem(),
            Some("a question needs options or free_text")
        );
    }

    #[test]
    fn layouts_are_trees_of_panes() {
        let json = r#"{"split":"row","children":[{"pane":1,"views":[1,2],"active":2},{"split":"column","children":[{"views":[3]},{"views":[4]}]}]}"#;
        let layout: Layout = serde_json::from_str(json).unwrap();
        let pane = |pane, views: &[u64], active| {
            Layout::Pane(Pane {
                pane,
                views: views.to_vec(),
                active,
            })
        };
        assert_eq!(
            layout,
            Layout::Split(Split {
                split: Direction::Row,
                children: vec![
                    pane(Some(1), &[1, 2], Some(2)),
                    Layout::Split(Split {
                        split: Direction::Column,
                        children: vec![pane(None, &[3], None), pane(None, &[4], None)],
                    }),
                ],
            })
        );
        assert_eq!(serde_json::to_string(&layout).unwrap(), json);
        assert!(serde_json::from_str::<Layout>(r#"{"split":"row"}"#).is_err());
        assert!(serde_json::from_str::<Layout>(r#"{"views":[1],"extra":1}"#).is_err());
    }
}
