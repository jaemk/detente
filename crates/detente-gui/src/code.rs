//! The code view (NAVIGA-1, NAVIGA-3, NAVIGA-8, NAVIGA-9): one file of a revision in an
//! editor, with go to definition by secondary-click or F12 and back/forward history. Files of
//! the work tree are editable and saved with secondary-s; other revisions are read-only.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::str::FromStr;
use std::sync::Arc;

use detente_core::command::{Columns, Lines, Owner, Style};
use detente_core::git::{Error, NOT_TEXT, Repo};
use detente_core::navigate::{Declared, Location, word_at};

use gpui::base::input::{DiagnosticEntry, DiagnosticSeverity, RopeExt};
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{
    DefinitionProvider, Editor, EditorState, GutterDecoration, GutterDecorationCollection,
    GutterStyle, Input, InputEvent, InputState, LineDecoration, LineDecorationProvider,
    OverviewRulerDecoration, OverviewRulerDecorationCollection, OverviewRulerLane, Position,
    RangeDecoration, RangeDecorationCollection, RangeDecorationStyle, Rope, SpacerProvider,
};
use gpui::component::{ActiveTheme, Sizable, StyledExt, h_flex, v_flex};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, Hsla, ImageFormat, Task, WeakEntity, Window, div,
    prelude::*, px,
};
use lsp_types::{LocationLink, Range, ShowDocumentParams, Uri};

mod changes;
pub mod history;
mod notes;
mod preview;
pub mod refactor;
pub mod replace;
pub(crate) mod server;
mod symbols;

use crate::lsp::Ask;
use crate::picture::{self, Picture};
use crate::{
    Cancel, Confirm, FindEverywhere, FindReferences, GoBack, GoForward, GoToImplementation,
    GoToTypeDefinition, Save, SelectNext, SelectPrevious, ShowCallers,
};

/// The URI scheme of locations within the view's revision.
const SCHEME: &str = "detente";

/// `path` as a URI of [`SCHEME`]: bytes other than letters, digits, `-._~` and `/` are
/// percent-encoded, so a path with a space, brackets, or non-ASCII letters is a valid URI.
fn uri(path: &Path) -> Option<Uri> {
    let mut encoded = String::new();
    for byte in path.to_str()?.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                encoded.push(byte as char)
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    Uri::from_str(&format!("{SCHEME}:///{encoded}")).ok()
}

/// The path of a URI [`uri`] made.
fn path_of(uri: &Uri) -> Option<PathBuf> {
    let text = uri.as_str().strip_prefix(SCHEME)?.strip_prefix(":///")?;
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        match byte {
            b'%' => {
                let hex = std::str::from_utf8(after.get(..2)?).ok()?;
                bytes.push(u8::from_str_radix(hex, 16).ok()?);
                rest = &after[2..];
            }
            _ => {
                bytes.push(byte);
                rest = after;
            }
        }
    }
    String::from_utf8(bytes).ok().map(PathBuf::from)
}

/// Answers definition requests from the repository's definition index.
struct Definitions {
    repo: Repo,
    rev: Option<String>,
    /// The file shown, ranked first among candidates.
    path: Rc<RefCell<PathBuf>>,
    /// The candidates of the last request, ranked.
    found: Rc<RefCell<Vec<Location>>>,
    /// The view, told while a search runs and when it finds nothing.
    view: WeakEntity<CodeView>,
}

impl DefinitionProvider for Definitions {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Vec<LocationLink>>> {
        let text = text.to_string();
        let Some((_, name)) = word_at(&text, offset) else {
            return Task::ready(Ok(Vec::new()));
        };
        let name = name.to_owned();
        let (repo, rev, here) = (
            self.repo.clone(),
            self.rev.clone(),
            self.path.borrow().clone(),
        );
        // The language server that reads the revision answers first (NAVIGA-8).
        let client = crate::hidden::root(&repo, rev.as_deref(), cx)
            .and_then(|root| crate::lsp::running(&root, &here, cx));
        let file = here.clone();
        let query = name.clone();
        // An empty answer from the server: defined outside the work tree only.
        let search = cx.background_spawn(async move {
            let found = match crate::lsp::ask(client, Ask::Definitions, &file, &text, offset) {
                Some(found) => Ok((found.is_empty(), found)),
                None => repo.definitions(rev.as_deref(), &query).map(|f| (false, f)),
            };
            let read = match &found {
                Ok((_, found)) => read_outside(found),
                Err(_) => None,
            };
            (found, read)
        });
        let shared = self.found.clone();
        let view = self.view.clone();
        // The editor drops its task when the pointer moves on from a ctrl-hover: the search
        // runs on by itself, so the view stops saying it is searching when it ends.
        let (sent, result) = async_channel::bounded(1);
        cx.spawn(async move |cx| {
            let id = view
                .update(cx, |view, cx| {
                    view.search_id += 1;
                    view.searching = Some(name.clone());
                    cx.notify();
                    view.search_id
                })
                .unwrap_or_default();
            let (found, read) = search.await;
            let current = view
                .update(cx, |view, cx| {
                    let current = view.search_id == id;
                    if current {
                        view.searching = None;
                        view.read_ahead = read;
                        match &found {
                            Ok((true, _)) => {
                                view.status = format!("{name} is defined outside the work tree")
                            }
                            Ok((_, f)) if f.is_empty() => {
                                view.status = format!("no definition of {name}")
                            }
                            _ => {}
                        }
                        cx.notify();
                    }
                    current
                })
                .unwrap_or(true);
            let links = match (current, found) {
                // Cancelled, or another search started: its result is not shown.
                (false, _) => Ok(Vec::new()),
                (true, Err(error)) => Err(error),
                (true, Ok((_, mut found))) => {
                    found.sort_by_key(|l| l.path != here);
                    *shared.borrow_mut() = found.clone();
                    Ok(links(found))
                }
            };
            let _ = sent.send(links).await;
        })
        .detach();
        cx.spawn(async move |_| {
            let links = result.recv().await.unwrap_or_else(|_| Ok(Vec::new()));
            links.map_err(anyhow::Error::msg)
        })
    }
}

/// Where the logs of checks stand: absolute paths that name no file, so their views are
/// read-only and have no history or language server (REVIEW-2).
const CHECK_LOGS: &str = "/check-logs";

/// The path of the view of job `job`'s log, of the check named `name`.
pub(crate) fn log_path(job: u64, name: &str) -> PathBuf {
    let file = format!("{}.log", name.replace('/', "-"));
    Path::new(CHECK_LOGS).join(job.to_string()).join(file)
}

/// The check whose log `path` is the view of.
pub(crate) fn log_of(path: &Path) -> Option<std::borrow::Cow<'_, str>> {
    path.strip_prefix(CHECK_LOGS).ok()?;
    path.file_stem().map(|name| name.to_string_lossy())
}

/// The text of the first of `found` when it is outside the work tree, to show without reading
/// it on the UI thread. Blocks.
pub(crate) fn read_outside(found: &[Location]) -> Option<(PathBuf, String)> {
    let path = &found.first().filter(|to| to.path.is_absolute())?.path;
    Some((path.clone(), std::fs::read_to_string(path).ok()?))
}

/// `found` as links, in order.
fn links(found: Vec<Location>) -> Vec<LocationLink> {
    found
        .into_iter()
        .filter_map(|l| {
            let at = Position::new(l.line as u32, l.column as u32);
            let range = Range::new(at, at);
            Some(LocationLink {
                origin_selection_range: None,
                target_uri: uri(&l.path)?,
                target_range: range,
                target_selection_range: range,
            })
        })
        .collect()
}

/// The character the block cursor covers at byte `at` of `text`: `Some(None)` over a line's
/// end or an empty line, where it is as wide as a space, and `None` for a byte that is not on
/// a character boundary or beyond the text.
pub(crate) fn block_char(text: &ropey::Rope, at: usize) -> Option<Option<char>> {
    if at > text.len() || !text.is_char_boundary(at) {
        return None;
    }
    Some(
        text.chars_at(at)
            .next()
            .filter(|c| *c != '\n' && *c != '\r'),
    )
}

/// Lines of a file marked in a style (WORKSP-4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Highlight {
    /// Unique within the window.
    pub id: u64,
    pub path: PathBuf,
    pub lines: Lines,
    /// The characters marked, when not whole lines.
    pub columns: Option<Columns>,
    pub style: Style,
    pub owner: Owner,
    /// A Markdown note shown with the lines, making the highlight an annotation.
    pub note: Option<String>,
    /// The bookmark it shows, when it is kept between runs (`crate::bookmarks`).
    pub bookmark: Option<u64>,
}

/// Shows the view a code window was opened from, given the code window.
pub type CameFrom = Rc<dyn Fn(gpui::AnyWindowHandle, &mut App)>;

/// Lines kept in view below a location the view goes to.
const CONTEXT_BELOW: usize = 10;

/// How many lines the picker's preview shows before and after the chosen line.
const PREVIEW_AROUND: usize = 3;

/// Lines a peek shows before the definition's, and in all.
const PEEK_BEFORE: usize = 2;
const PEEK_LINES: usize = 12;

/// A definition shown below the cursor's line (NAVIGA-4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peek {
    /// The identifier peeked at.
    pub name: String,
    /// Its definitions, the shown file's first.
    pub choices: Vec<Location>,
    /// The one shown.
    pub chosen: usize,
    /// Its lines from [`PEEK_BEFORE`] before it, numbered from 1.
    pub lines: Vec<(usize, String)>,
    /// The byte the line it shows under starts at.
    under: usize,
}

/// How many files and how many lines a search everywhere lists at most.
const FIND_LIMIT: usize = 100;

/// How long typing in a search everywhere waits before searching.
const FIND_DELAY: std::time::Duration = std::time::Duration::from_millis(150);

/// The last search everywhere, which the next one starts with when nothing is selected.
struct LastFind(String);

impl gpui::Global for LastFind {}

/// Files over these sizes are shown without soft wrap. Wrapping measures every line of a file
/// before showing it, about 75 microseconds a distinct line (a 100,000-line file took 7 seconds
/// to open), where an unwrapped file shows at once. `ToggleWrap` wraps one anyway.
const WRAP_MAX_LINES: usize = 5_000;
const WRAP_MAX_BYTES: usize = 1 << 20;

/// Whether `text` is shown soft wrapped: when it is no larger than [`WRAP_MAX_LINES`] and
/// [`WRAP_MAX_BYTES`].
pub(crate) fn wraps(text: &str) -> bool {
    text.len() <= WRAP_MAX_BYTES && text.lines().count() <= WRAP_MAX_LINES
}

/// How often a work tree file is checked for a change made on disk.
const DISK_POLL: std::time::Duration = std::time::Duration::from_secs(1);

/// How often a work tree file's edits go to its language server and its diagnostics are read
/// (NAVIGA-10).
const LSP_POLL: std::time::Duration = std::time::Duration::from_millis(250);

/// How long after a file last changed its size and time are trusted to show a new change: a
/// second write in the same clock tick keeps both.
const DISK_SETTLED: std::time::Duration = std::time::Duration::from_secs(2);

/// The color a highlight in `style` is drawn in.
pub(crate) fn style_color(style: Style, theme: &gpui::component::Theme) -> Hsla {
    match style {
        Style::Focus => theme.primary,
        Style::Info => theme.info,
        Style::Warning => theme.warning,
        Style::Error => theme.danger,
        Style::Added => theme.success,
        Style::Removed => theme.red,
    }
}

/// How strongly a highlight in `style` fills its lines, as a share of the usual fill: the focus
/// is in the theme's primary color (near black or white), so it is filled lighter.
pub(crate) fn fill_share(style: Style) -> f32 {
    match style {
        Style::Focus => 0.4,
        _ => 1.,
    }
}

/// The editor decorations that draw highlights: a fill over the text, a bar in the gutter
/// labeled with [`badge`], and a mark on the scrollbar.
struct Decorations {
    fills: RangeDecorationCollection,
    /// The fills of a vim block selection, and their ranges.
    block: RangeDecorationCollection,
    block_shown: RefCell<Vec<std::ops::Range<usize>>>,
    /// The fills of the vim search's matches, and what they are of.
    matches: RangeDecorationCollection,
    matched: RefCell<Option<crate::vim::Matched>>,
    /// The whole-line highlights, as bands across the editor.
    bands: Rc<Bands>,
    gutter: GutterDecorationCollection,
    ruler: OverviewRulerDecorationCollection,
    /// The label and color of each gutter bar, in the same order.
    labels: RefCell<Vec<(gpui::SharedString, Hsla)>>,
    /// The highlight of each gutter bar, in the same order: its range follows edits.
    ids: RefCell<Vec<u64>>,
}

/// The bands of the whole-line highlights: each fills its lines across the editor's width,
/// where a fill of the text would end with each line's text.
struct Bands {
    editor: WeakEntity<EditorState>,
    /// The highlights' gutter marks, whose ranges follow edits.
    gutter: GutterDecorationCollection,
    /// The band color of each gutter mark, in the same order: none for a highlight of some
    /// columns.
    colors: RefCell<Vec<Option<Hsla>>>,
}

impl Bands {
    /// The rows (from 0) of each band and its color.
    fn spans(&self, cx: &App) -> Vec<(std::ops::RangeInclusive<usize>, Hsla)> {
        let colors = self.colors.borrow();
        if colors.iter().all(Option::is_none) {
            return Vec::new();
        }
        let Some(editor) = self.editor.upgrade() else {
            return Vec::new();
        };
        let ranges = self.gutter.get_ranges(cx);
        if ranges.len() != colors.len() {
            return Vec::new();
        }
        let text = editor.read(cx).text();
        let line = |byte: usize| text.byte_to_line_idx(byte.min(text.len()), ropey::LineType::LF);
        ranges
            .iter()
            .zip(colors.iter())
            .filter_map(|(range, color)| {
                let last = range.end.saturating_sub(1).max(range.start);
                Some((line(range.start)..=line(last), (*color)?))
            })
            .collect()
    }
}

impl LineDecorationProvider for Bands {
    fn line_decorations(&self, rows: std::ops::Range<usize>, cx: &App) -> Vec<LineDecoration> {
        self.spans(cx)
            .into_iter()
            .flat_map(|(span, color)| {
                let first = (*span.start()).max(rows.start);
                let last = (*span.end()).min(rows.end.saturating_sub(1));
                (first..=last).map(move |row| LineDecoration::new(row).with_background(color))
            })
            .collect()
    }
}

/// Why a file was not written.
enum SaveError {
    /// It was changed on disk since it was read, to this.
    ChangedOnDisk(Vec<u8>),
    Write(std::io::Error),
}

/// The width of the gutter strip highlights are marked in, wide enough for a label.
const GUTTER_WIDTH: f32 = 18.;
/// The space between the line numbers and the fold icons, gpui-component's default, set so
/// that relative numbers are painted where the editor's own are.
const NUMBER_GAP: f32 = 6.;
/// The fold icons' column, between the line numbers and the text (gpui-base's width).
const FOLD_WIDTH: f32 = 18.;

/// The gutter label of the user's highlights, drawn as a dot.
pub const USER_BADGE: &str = "\u{2022}";

/// The label of highlight `id` in the gutter: the id of an agent's, a dot for the user's.
pub fn badge(owner: Owner, id: u64) -> String {
    match owner {
        Owner::Agent => id.to_string(),
        Owner::User => USER_BADGE.into(),
    }
}

/// A file a view names but does not show as text: it is binary, not UTF-8, or cannot be read.
pub struct Unreadable {
    /// Why it is not shown.
    pub message: String,
    /// Its size in bytes, once read.
    pub size: Option<u64>,
    /// Its GitHub link, once read, when it has one.
    pub link: Option<String>,
    /// The image it holds, once read, drawn in place of the message.
    pub picture: Option<Picture>,
}

pub struct CodeView {
    repo: Repo,
    /// The revision shown, or the work tree when `None`.
    pub rev: Option<String>,
    /// Where the view is.
    pub location: Location,
    pub editor: Entity<EditorState>,
    shown: Rc<RefCell<PathBuf>>,
    /// Locations to go back to, most recent last.
    pub back: Vec<Location>,
    /// Locations to go forward to, most recent last.
    pub forward: Vec<Location>,
    /// Where back goes past the first location, for a window opened from another (NAVIGA-3):
    /// it shows that view again, given this view's window to come forward to.
    pub came_from: Option<CameFrom>,
    pub status: String,
    /// Definitions to pick from, when a name has several (NAVIGA-1).
    pub choices: Vec<Location>,
    /// The highlighted choice.
    pub chosen: usize,
    /// Each choice's line, trimmed.
    pub previews: Vec<String>,
    /// The lines around each choice, with their numbers (from 1), for the picker's preview.
    pub surroundings: Vec<Vec<(usize, String)>>,
    /// What the choices are, shown over them.
    pub choices_title: String,
    /// The name being searched for, while a search runs.
    pub searching: Option<String>,
    /// Which search `searching` and its result belong to: a search that is not the latest
    /// (started, or cancelled, since) is dropped when it finishes.
    pub search_id: u64,
    picker: FocusHandle,
    /// Whether the picker is a search everywhere, with its query box.
    pub finding: bool,
    /// Whether the search box filters the shown file's outline (NAVIGA-6) instead.
    pub outlining: bool,
    /// The shown file's declarations, while outlining.
    outline: Vec<detente_core::navigate::Symbol>,
    /// Whether the search box searches the repository's declarations (go to symbol) instead.
    pub symboling: bool,
    /// Whether the search box finds text to replace (NAVIGA-13), while finding.
    replacing: bool,
    /// Which occurrences of it are replaced.
    pub matching: detente_core::replace::Matching,
    /// The box holding what replaces it.
    pub replace_box: Entity<InputState>,
    /// The code actions the picker lists, while it lists them, and the server offering them.
    pub actions: Vec<detente_core::lsp::CodeAction>,
    acting_with: Option<Arc<detente_core::lsp::Client>>,
    /// How many of the first choices are files whose path matched rather than lines.
    pub name_matches: usize,
    /// What the shown search everywhere results were found for, filled in their lines.
    found_query: String,
    /// Whether `found_query` is an identifier, filled where it is a whole word as typed.
    found_word: bool,
    /// Whether Enter was pressed in the search everywhere while its search ran: the first
    /// result opens when it arrives.
    pick_found: bool,
    /// The box a search everywhere is typed in.
    pub find_box: Entity<InputState>,
    /// The shown file's text as last read or saved.
    pub(crate) saved: String,
    /// Unsaved edits of files navigated away from, by path: the text they were made to, and
    /// the edited text (NAVIGA-9).
    pub unsaved: HashMap<PathBuf, (String, String)>,
    /// The changed disk contents the last save refused to overwrite.
    overwrite: Option<Vec<u8>>,
    /// Contents on disk that differ from the edited text, already reported.
    stale: Option<String>,
    /// The shown file's size and modification time when it was last read from disk.
    pub(crate) disk_stamp: Option<(u64, std::time::SystemTime)>,
    /// Whether the shown work tree file was deleted on disk since it was read.
    gone: bool,
    /// Whether the view is its pane's shown tab, as the workspace last drew it: the disk and
    /// the language server are checked only then.
    pub(crate) in_front: std::cell::Cell<bool>,
    /// Highlights of every file the view has shown; those of the shown file are drawn.
    pub highlights: Vec<Highlight>,
    decorations: Decorations,
    /// The notes drawn in the editor, and the rows made for them.
    notes: Rc<notes::NoteRows>,
    /// The vim mode and count, used while the `vim` setting is on (WORKSP-12).
    pub vim: crate::vim::Vim,
    /// Records the keys typed in the editor for `.` and `u`, before bindings act on them.
    _vim_keys: [gpui::Subscription; 2],
    /// The box a vim search is typed in.
    pub vim_search: Entity<gpui::component::input::InputState>,
    /// The box a line number is typed in (`GoToLine`).
    pub line_box: Entity<InputState>,
    /// Whether the line box is open.
    pub going_to_line: bool,
    /// Whether blame shows beside the text (`ToggleBlame`).
    pub blaming: bool,
    /// The shown file's blame, while blaming, once read.
    pub blame: Option<history::Blame>,
    blame_running: bool,
    /// The line under the mouse in the blame column.
    blame_hover: Option<usize>,
    /// The box a new name is typed in (`Rename`).
    pub rename_box: Entity<InputState>,
    /// Whether the rename box is open.
    pub renaming: bool,
    /// The definition being peeked at, while one is.
    pub peek: Option<Peek>,
    peek_focus: FocusHandle,
    /// Whether the language server has the shown text as it is (NAVIGA-10).
    lsp_synced: bool,
    /// The file and the server's count of publications whose diagnostics are shown.
    diagnostics_shown: Option<(PathBuf, u64)>,
    /// Whether the text changed since the diagnostics were shown: the editor drops them on
    /// each edit, so they are shown again, whether or not the server publishes anew.
    diagnostics_stale: bool,
    /// After [`CodeView::show`] goes to a line: where it left the cursor, and where the cursor
    /// goes on the next frames. The editor scrolls only as far as the cursor, so passing
    /// through a line below the target keeps the lines after it in view.
    settling: Option<(Position, Vec<Position>)>,
    /// Whether the shown file's lines are soft wrapped: by its size ([`wraps`]), or as
    /// `ToggleWrap` last set it.
    pub wrapped: bool,
    /// Text that is no file: the conflict view's result editor. It has no header, language
    /// server, saving, or going to other files; `ApplyEdit`, `CancelEdit`, and `DiscardEdit` end it.
    pub scratch: bool,
    /// The line of the file the text's first line is, from 0: the line numbers shown and
    /// typed (Go to Line, `:N`, `:N,Ms`) are the file's. 0 but in the result editor.
    pub first_line: usize,
    /// A file's text read before the view showed it, taken in place of reading it again.
    read_ahead: Option<(PathBuf, String)>,
    /// The shown file's language and whether its lines end in CRLF, for the status bar.
    pub kind: crate::chrome::FileKind,
    /// Why the view's file is not shown, when it is not: a panel takes the editor's place.
    pub unreadable: Option<Unreadable>,
    /// The shown SVG file drawn in the editor's place, while asked for.
    pub drawn: Option<Picture>,
    /// The shown Markdown file drawn in the editor's place, while asked for.
    preview: Option<preview::Preview>,
    /// The lines changed since `HEAD`.
    changes: changes::Changes,
    symbols: symbols::Symbols,
    /// The shown file's language server and where it is, when the status bar names one.
    server: Option<(String, detente_core::lsp::State)>,
    /// The bookmarks shown, and whether their lines are to be found again.
    pub(crate) bookmarks: crate::bookmarks::Shown,
}

impl CodeView {
    /// A view of `location` in revision `rev` of `repo`.
    pub fn new(
        repo: Repo,
        rev: Option<String>,
        location: Location,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(repo, rev, location, None, None, window, cx)
    }

    /// A view of `location`, whose file's text in `rev` was read already as `text`.
    pub fn with_text(
        repo: Repo,
        rev: Option<String>,
        location: Location,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(repo, rev, location, None, Some(text), window, cx)
    }

    /// A view editing `text`, highlighted as the file at `path` is, its first line numbered as
    /// line `first_line` (from 0) of the file and its cursor on line `line` of the text: see
    /// [`CodeView::scratch`].
    pub fn scratch(
        repo: Repo,
        path: PathBuf,
        text: String,
        (first_line, line): (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let location = Location {
            path,
            line,
            column: 0,
        };
        let mut code = Self::build(repo, None, location, Some(text), None, window, cx);
        code.first_line = first_line;
        if line > 0 {
            code.go_to_text_line(line, window, cx);
        }
        code
    }

    /// Moves the cursor to the start of line `line` (from 0) of the text and scrolls to it.
    pub fn go_to_text_line(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.place(Position::new(line as u32, 0), window, cx);
        cx.notify();
    }

    /// Moves the cursor to `at` and scrolls to it, with lines after it in view.
    fn place(&mut self, at: Position, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |state, cx| {
            state.unfold_at(at, cx);
            state.set_cursor_position(at, window, cx);
        });
        // The editor scrolls only as far as the cursor, so the target would sit on the bottom
        // edge: passing through a line below it over the next two frames keeps the lines after
        // it in view (the editor's scroll uses the last frame's layout).
        let last = self
            .editor
            .read(cx)
            .value()
            .lines()
            .count()
            .saturating_sub(1);
        let below = Position::new((at.line as usize + CONTEXT_BELOW).min(last) as u32, 0);
        let placed = self.editor.read(cx).cursor_position();
        self.settling = Some((placed, vec![below, at]));
        let view = cx.entity().downgrade();
        window.on_next_frame(move |window, cx| {
            let _ = view.update(cx, |view, cx| view.settle_cursor(cx));
            window.on_next_frame(move |_, cx| {
                let _ = view.update(cx, |view, cx| view.settle_cursor(cx));
            });
        });
    }

    /// The line of the text that line `line` of the file (from 0) is, as shown in the gutter.
    pub fn text_line(&self, line: usize) -> usize {
        line.saturating_sub(self.first_line)
    }

    fn build(
        repo: Repo,
        rev: Option<String>,
        location: Location,
        scratch: Option<String>,
        read_ahead: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let shown = Rc::new(RefCell::new(PathBuf::new()));
        let found = Rc::new(RefCell::new(Vec::new()));
        let view = cx.entity().downgrade();
        let provider = Rc::new(Definitions {
            repo: repo.clone(),
            rev: rev.clone(),
            path: shown.clone(),
            found: found.clone(),
            view: view.clone(),
        });
        let editor = cx.new(|cx| {
            let mut state = EditorState::new(window, cx);
            if scratch.is_some() {
                // No fold icons: the file's line numbers are painted from the gap outward.
                return state.folding(false);
            }
            state.lsp_mut().definition_provider = Some(provider);
            state.lsp_mut().hover_provider = Some(Rc::new(crate::lsp::Hovers {
                repo: repo.clone(),
                rev: rev.clone(),
                path: shown.clone(),
            }));
            state.lsp_mut().show_document = Some(Rc::new(
                move |params: &ShowDocumentParams, window: &mut Window, cx: &mut App| {
                    follow(view.clone(), &found.borrow(), params, window, cx)
                },
            ));
            state
        });
        cx.observe(&editor, |_, _, cx| cx.notify()).detach();
        // The server reads the shown file from disk again once the view is gone. A scratch
        // view never gave the server its file.
        cx.on_release(|this: &mut Self, cx| {
            this.release_pictures(cx);
            if !this.scratch
                && this.unreadable.is_none()
                && let Some(root) = this.server_root(cx)
            {
                crate::lsp::close(&root, &this.shown.borrow(), cx);
            }
        })
        .detach();
        let vim_search = crate::vim::search_box(window, cx);
        let vim_keys = {
            let view = cx.entity().downgrade();
            let focus = gpui::Focusable::focus_handle(editor.read(cx), cx);
            let search = gpui::Focusable::focus_handle(vim_search.read(cx), cx);
            cx.intercept_keystrokes(move |event, window, cx| {
                let in_editor = focus.is_focused(window);
                if !in_editor && !search.is_focused(window) {
                    return;
                }
                let _ = view.update(cx, |this, cx| {
                    if !this.vim_on(cx) {
                        return;
                    }
                    // `.` types the keys of a search an operator waited for (`d/x`) too.
                    this.vim_record(&event.keystroke, cx);
                    if in_editor {
                        this.vim_replace_typed(&event.keystroke, cx);
                    }
                    // A macro has the keys typed in the search box too.
                    this.vim_macro_key(&event.keystroke);
                });
            })
        };
        // After each key, in any box of the view: `ctrl-o`'s command may be done.
        let vim_done = cx.observe_keystrokes(|this, _, _, cx| this.vim_key_done(cx));
        cx.subscribe(&editor, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.vim_text_changed();
                this.lsp_synced = false;
                this.diagnostics_stale = true;
                this.follow_edits(cx);
                this.bookmarks.edited();
                this.text_edited(cx);
                this.symbols_edited(cx);
            }
        })
        .detach();
        let decorations = editor.update(cx, |state, cx| {
            let gutter = state.create_gutter_decorations_collection(Vec::new(), cx);
            state.set_gutter_decorations_width(px(GUTTER_WIDTH), cx);
            let bands = Rc::new(Bands {
                editor: cx.entity().downgrade(),
                gutter: gutter.clone(),
                colors: RefCell::default(),
            });
            state.create_line_decorations_collection(bands.clone(), cx);
            Decorations {
                fills: state.create_range_decorations_collection(Vec::new(), cx),
                block: state.create_range_decorations_collection(Vec::new(), cx),
                block_shown: RefCell::default(),
                matches: state.create_range_decorations_collection(Vec::new(), cx),
                matched: RefCell::default(),
                bands: bands.clone(),
                gutter,
                ruler: state.create_overview_ruler_decorations_collection(Vec::new(), cx),
                labels: RefCell::default(),
                ids: RefCell::default(),
            }
        });
        let notes = Rc::new(notes::NoteRows::new(&editor, decorations.gutter.clone()));
        editor.update(cx, |state, cx| {
            state.set_spacer_provider(Some(notes.clone() as Rc<dyn SpacerProvider>), cx);
        });
        let mut code = CodeView {
            repo,
            rev,
            location: location.clone(),
            editor,
            shown,
            back: Vec::new(),
            forward: Vec::new(),
            came_from: None,
            status: String::new(),
            choices: Vec::new(),
            chosen: 0,
            previews: Vec::new(),
            surroundings: Vec::new(),
            choices_title: String::new(),
            searching: None,
            search_id: 0,
            picker: cx.focus_handle(),
            finding: false,
            outlining: false,
            outline: Vec::new(),
            symboling: false,
            replacing: false,
            // Text in another case is seldom meant.
            matching: detente_core::replace::Matching {
                case: true,
                word: false,
            },
            replace_box: replace::replace_box(window, cx),
            actions: Vec::new(),
            acting_with: None,
            name_matches: 0,
            found_query: String::new(),
            found_word: false,
            pick_found: false,
            find_box: find_box(window, cx),
            saved: String::new(),
            unsaved: HashMap::new(),
            overwrite: None,
            stale: None,
            disk_stamp: None,
            gone: false,
            in_front: std::cell::Cell::new(true),
            highlights: Vec::new(),
            decorations,
            notes,
            vim: Default::default(),
            _vim_keys: [vim_keys, vim_done],
            vim_search,
            line_box: line_box(window, cx),
            going_to_line: false,
            blaming: false,
            blame: None,
            blame_running: false,
            blame_hover: None,
            rename_box: refactor::rename_box(window, cx),
            renaming: false,
            peek: None,
            peek_focus: cx.focus_handle(),
            lsp_synced: false,
            diagnostics_shown: None,
            diagnostics_stale: false,
            settling: None,
            // The editor's default.
            wrapped: true,
            scratch: scratch.is_some(),
            first_line: 0,
            read_ahead: read_ahead.map(|text| (location.path.clone(), text)),
            kind: Default::default(),
            unreadable: None,
            drawn: None,
            preview: None,
            changes: Default::default(),
            symbols: Default::default(),
            server: None,
            bookmarks: Default::default(),
        };
        if let Some(text) = scratch {
            let language = crate::language_for(&location.path, &text).unwrap_or("text");
            code.kind = crate::chrome::FileKind::of(&location.path, &text);
            code.editor.update(cx, |state, cx| {
                state.set_highlighter(language, cx);
                state.set_value(text.clone(), window, cx);
            });
            code.saved = text;
            *code.shown.borrow_mut() = location.path;
            return code;
        }
        // A file that cannot be read is named, with why.
        let _ = code.show(location, window, cx);
        if code.rev.is_none() {
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(DISK_POLL).await;
                    let alive = this.update_in(cx, |this, window, cx| {
                        if this.in_front.get() {
                            this.check_disk(window, cx);
                            this.settle_bookmarks(cx);
                            this.refresh_blame(cx);
                            this.check_head(cx);
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LSP_POLL).await;
                let alive = this.update(cx, |this, cx| {
                    if this.in_front.get() {
                        this.check_diagnostics(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        code
    }

    /// Gives the file's language server the shown text when it changed, and shows the
    /// diagnostics it last published for the file when they are new (NAVIGA-10).
    pub fn check_diagnostics(&mut self, cx: &mut Context<Self>) {
        self.read_server_state(cx);
        // A library's problems are not the user's, and its server has it once it is asked about
        // a symbol there.
        if self.unreadable.is_some() || self.outside().is_some() {
            return;
        }
        let path = self.shown.borrow().clone();
        let Some(root) = self.server_root(cx) else {
            // The server on the pull request was stopped, or reads a newer head.
            if self.diagnostics_shown.take().is_some() {
                self.lsp_synced = false;
                self.show_diagnostics(Vec::new(), cx);
            }
            return;
        };
        let Some(client) = crate::lsp::running(&root, &path, cx) else {
            // A server that ran for the file stopped: it starts again, and is given the text
            // once it runs. One that stops before it publishes is not started again.
            if self.diagnostics_shown.take().is_some() {
                self.lsp_synced = false;
                crate::lsp::start(&root, &path, cx);
            }
            return;
        };
        // A server restarted elsewhere has not been given the file.
        if !self.lsp_synced || !client.is_open(&path) {
            self.lsp_synced = true;
            self.diagnostics_stale = true;
            let text = self.editor.read(cx).text().to_string();
            let (client, path) = (client.clone(), path.clone());
            cx.background_spawn(async move {
                if let Err(error) = client.sync(&path, &text) {
                    log::debug!("language server: {error}");
                }
            })
            .detach();
        }
        let shown = Some((path.clone(), client.published()));
        if self.diagnostics_shown == shown && !self.diagnostics_stale {
            return;
        }
        let text = self.editor.read(cx).text().to_string();
        // Only diagnostics of this text: another view of the file may have given the server
        // its own, or this view's is still on its way.
        if !client.holds(&path, &text) {
            return;
        }
        self.diagnostics_shown = shown;
        self.diagnostics_stale = false;
        let found = client.diagnostics(&path, &text);
        self.show_diagnostics(found, cx);
    }

    fn show_diagnostics(&mut self, found: Vec<lsp_types::Diagnostic>, cx: &mut Context<Self>) {
        self.editor.update(cx, |state, cx| {
            let text = state.text().clone();
            if let Some(diagnostics) = state.diagnostics_mut() {
                diagnostics.reset(&text);
                diagnostics.extend(found);
            }
            cx.notify();
        });
        cx.notify();
    }

    /// The diagnostic under the mouse, else the one at the cursor.
    pub fn problem(&self, cx: &App) -> Option<DiagnosticEntry> {
        let editor = self.editor.read(cx);
        if let Some(hovered) = editor.diagnostic_popover() {
            return Some((*hovered).clone());
        }
        let cursor = editor.cursor();
        editor
            .diagnostics()?
            .iter()
            .find(|d| d.range.contains(&cursor) || d.range.end == cursor)
            .cloned()
    }

    /// The shown file's errors and warnings.
    pub fn problem_counts(&self, cx: &App) -> (usize, usize) {
        let Some(diagnostics) = self.editor.read(cx).diagnostics() else {
            return (0, 0);
        };
        diagnostics
            .iter()
            .fold((0, 0), |(e, w), d| match d.severity {
                DiagnosticSeverity::Error => (e + 1, w),
                DiagnosticSeverity::Warning => (e, w + 1),
                _ => (e, w),
            })
    }

    /// The text of `path` as going there shows it: the editor's for the shown file, the
    /// unsaved edits of one left with them, else the revision's or the disk's.
    fn text_of(&self, path: &Path, cx: &App) -> Option<String> {
        if path == self.location.path {
            return Some(self.editor.read(cx).text().to_string());
        }
        if let Some((_, edited)) = self.unsaved.get(path) {
            return Some(edited.clone());
        }
        self.repo.read(self.rev.as_deref(), path).ok()
    }

    /// Lists `choices` in the picker with each one's line and the lines around it, highlighting
    /// the first.
    fn load_choices(&mut self, choices: Vec<Location>, cx: &App) {
        self.actions.clear();
        self.acting_with = None;
        let mut files: HashMap<PathBuf, Option<String>> = HashMap::new();
        self.previews = choices
            .iter()
            .map(|l| {
                let text = files
                    .entry(l.path.clone())
                    .or_insert_with(|| self.text_of(&l.path, cx));
                text.as_deref()
                    .and_then(|t| t.lines().nth(l.line))
                    .unwrap_or_default()
                    .trim()
                    .to_owned()
            })
            .collect();
        self.surroundings = choices
            .iter()
            .map(|l| {
                let text = files.get(&l.path).and_then(|t| t.as_deref());
                let from = l.line.saturating_sub(PREVIEW_AROUND);
                text.map(|t| {
                    t.lines()
                        .enumerate()
                        .skip(from)
                        .take(l.line - from + 1 + PREVIEW_AROUND)
                        .map(|(n, line)| (n + 1, line.to_owned()))
                        .collect()
                })
                .unwrap_or_default()
            })
            .collect();
        self.choices = choices;
        self.chosen = 0;
    }

    /// Shows `choices` to pick a definition from.
    pub fn choose(&mut self, choices: Vec<Location>, window: &mut Window, cx: &mut Context<Self>) {
        self.list_choices(choices, cx);
        window.focus(&self.picker, cx);
    }

    /// Lists `choices` to pick a definition from, leaving the focus where it is.
    fn list_choices(&mut self, choices: Vec<Location>, cx: &mut Context<Self>) {
        self.finding = false;
        self.name_matches = 0;
        self.status = format!("{} definitions", choices.len());
        self.choices_title = self.status.clone();
        self.found_query.clear();
        self.load_choices(choices, cx);
    }

    /// Lists the diagnostics the revision's language servers published in the picker, each
    /// with its severity and message (NAVIGA-10).
    pub fn show_problems(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.server_root(cx) else {
            self.status = "no language server reads this revision".into();
            cx.notify();
            return;
        };
        let Some(problems) = crate::lsp::problems(&root, cx) else {
            self.status = "no language server is running".into();
            cx.notify();
            return;
        };
        if problems.is_empty() {
            self.status = "no problems".into();
            cx.notify();
            return;
        }
        let labels: Vec<String> = problems.iter().map(crate::lsp::problem_label).collect();
        let title = crate::lsp::problem_counts(&problems);
        self.choose(
            problems.into_iter().map(|p| p.location).collect(),
            window,
            cx,
        );
        self.previews = labels;
        self.status = title.clone();
        self.choices_title = title;
        cx.notify();
    }

    /// The identifier at the editor's cursor.
    pub fn word_at_cursor(&self, cx: &App) -> Option<String> {
        let editor = self.editor.read(cx);
        let at = editor.cursor_position();
        let text = editor.text();
        let line = at.line as usize;
        if line >= text.len_lines(ropey::LineType::LF) {
            return None;
        }
        let line = text.line(line, ropey::LineType::LF).to_string();
        let line = line.trim_end_matches(['\n', '\r']);
        let offset = line
            .char_indices()
            .nth(at.character as usize)
            .map_or(line.len(), |(i, _)| i);
        word_at(line, offset).map(|(_, w)| w.to_owned())
    }

    /// The selected text, when some is selected within one line.
    fn selected_line(&self, cx: &App) -> Option<String> {
        let editor = self.editor.read(cx);
        let range = editor.selected_range();
        let text = editor.text();
        if range.is_empty() || range.end > text.len() {
            return None;
        }
        let selected = text.slice(range).to_string();
        let selected = selected.trim();
        (!selected.is_empty() && !selected.contains('\n')).then(|| selected.to_owned())
    }

    /// What a language server is asked about the cursor's symbol: the server for the shown
    /// file, if one runs that reads this revision, the file, its text, and the cursor's byte
    /// offset.
    fn at_cursor(
        &self,
        cx: &App,
    ) -> (
        Option<Arc<detente_core::lsp::Client>>,
        PathBuf,
        String,
        usize,
    ) {
        let path = self.shown.borrow().clone();
        let client = (self.server_root(cx)).and_then(|root| crate::lsp::running(&root, &path, cx));
        let editor = self.editor.read(cx);
        (client, path, editor.text().to_string(), editor.cursor())
    }

    /// Lists the references to the identifier at the cursor in the picker (NAVIGA-2).
    pub fn find_references(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find(Ask::References, window, cx);
    }

    /// Lists what `ask` finds of the identifier at the cursor in the picker: its references,
    /// else what only a language server knows of it. The search runs off the UI thread.
    pub fn find(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.word_at_cursor(cx) else {
            self.status = "no identifier at the cursor".into();
            return;
        };
        let (repo, rev, query) = (self.repo.clone(), self.rev.clone(), name.clone());
        let (client, path, text, offset) = self.at_cursor(cx);
        let found = cx.background_spawn(async move {
            if !ask.searched() {
                return crate::lsp::ask_server(client, ask, &path, &text, offset);
            }
            match crate::lsp::ask(client, ask, &path, &text, offset) {
                Some(found) => Ok(found),
                None => (repo.references(rev.as_deref(), &query)).map_err(|e| e.to_string()),
            }
        });
        self.search_id += 1;
        let id = self.search_id;
        self.searching = Some(name.clone());
        let from = self.location.path.clone();
        let focused = window.focused(cx);
        // An earlier message is about something else.
        self.status.clear();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.search_id != id {
                    // Cancelled, or another search started: its result is not shown.
                    return;
                }
                // The answer takes the focus only from where it was asked.
                let moved = window.focused(cx) != focused;
                this.searching = None;
                if this.location.path != from {
                    // The view went to another file meanwhile: the result is of the one before.
                    cx.notify();
                    return;
                }
                match found {
                    Ok(found) if found.is_empty() => {
                        this.status = format!("no {} {name}", ask.of());
                    }
                    Ok(found) => {
                        let n = found.len();
                        match moved {
                            true => this.list_choices(found, cx),
                            false => this.choose(found, window, cx),
                        }
                        this.found_query = name.clone();
                        this.found_word = true;
                        this.status = format!("{n} {} {name}", ask.of());
                        this.choices_title = this.status.clone();
                    }
                    Err(error) => this.status = error,
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows the definition of the identifier at the cursor below the cursor's line, with the
    /// focus in it to step through the others, go to one, or close it (NAVIGA-4). The search
    /// runs off the UI thread.
    pub fn peek_definition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.word_at_cursor(cx) else {
            self.status = "no identifier at the cursor".into();
            cx.notify();
            return;
        };
        let (repo, rev, query) = (self.repo.clone(), self.rev.clone(), name.clone());
        let (client, path, text, offset) = self.at_cursor(cx);
        let found = cx.background_spawn(async move {
            match crate::lsp::ask(client, Ask::Definitions, &path, &text, offset) {
                Some(found) => Ok((found.is_empty(), found)),
                None => repo.definitions(rev.as_deref(), &query).map(|f| (false, f)),
            }
        });
        self.search_id += 1;
        let id = self.search_id;
        self.searching = Some(name.clone());
        let from = self.location.path.clone();
        let under = {
            let editor = self.editor.read(cx);
            let line = editor.cursor_position().line as usize;
            editor.text().line_to_byte_idx(line, ropey::LineType::LF)
        };
        let focused = window.focused(cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.search_id != id {
                    return;
                }
                // The peek opens, taking the focus, only from where it was asked.
                let moved = window.focused(cx) != focused;
                this.searching = None;
                if this.location.path != from {
                    // The view went to another file meanwhile: the peek was of a line there.
                    cx.notify();
                    return;
                }
                match found {
                    Ok((true, _)) => {
                        this.status = format!("{name} is defined outside the work tree");
                    }
                    Ok((_, found)) if found.is_empty() => {
                        this.status = format!("no definition of {name}");
                    }
                    Ok((_, mut found)) => {
                        found.sort_by_key(|l| l.path != this.location.path);
                        this.status = match found.len() {
                            1 => format!("definition of {name}"),
                            n => format!("{n} definitions of {name}"),
                        };
                        if moved {
                            this.status.push_str(" (not shown: the focus moved)");
                            cx.notify();
                            return;
                        }
                        this.peek = Some(Peek {
                            name,
                            choices: found,
                            chosen: 0,
                            lines: Vec::new(),
                            under,
                        });
                        this.peek_load(cx);
                        window.focus(&this.peek_focus, cx);
                    }
                    Err(error) => this.status = error.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the lines of the peeked definition shown, as [`CodeView::text_of`] has them.
    fn peek_load(&mut self, cx: &App) {
        let Some(peek) = self.peek.as_ref() else {
            return;
        };
        let Some(to) = peek.choices.get(peek.chosen) else {
            return;
        };
        let text = self.text_of(&to.path, cx);
        let from = to.line.saturating_sub(PEEK_BEFORE);
        let lines = text
            .map(|t| {
                (t.lines().enumerate().skip(from).take(PEEK_LINES))
                    .map(|(n, line)| (n + 1, line.to_owned()))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(peek) = self.peek.as_mut() {
            peek.lines = lines;
        }
    }

    /// Shows the next of the peeked definitions, or the one `by` away.
    pub fn peek_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(peek) = self.peek.as_mut() else {
            return;
        };
        let n = peek.choices.len() as isize;
        peek.chosen = (peek.chosen as isize + by).rem_euclid(n.max(1)) as usize;
        self.peek_load(cx);
        cx.notify();
    }

    /// Closes the peek, going to the definition shown when `go`, else back to the editor.
    pub fn peek_close(&mut self, go: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(peek) = self.peek.take() else {
            return;
        };
        match peek.choices.get(peek.chosen).cloned() {
            Some(to) if go => self.navigate(to, window, cx),
            _ => {
                let editor = self.editor.focus_handle(cx);
                window.focus(&editor, cx);
            }
        }
        cx.notify();
    }

    /// The peeked definition, below the line it was peeked from: or at the editor's top while
    /// that line is out of view.
    fn peek_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let peek = self.peek.as_ref()?;
        let to = peek.choices.get(peek.chosen)?;
        let theme = cx.theme();
        let (border, active, muted, bg) = (
            theme.border,
            theme.list_active,
            theme.muted_foreground,
            theme.popover,
        );
        let editor = self.editor.read(cx);
        let viewport = editor.input_bounds();
        let line = editor
            .range_to_bounds(&(peek.under..peek.under))
            .filter(|at| at.top() >= viewport.top() && at.bottom() <= viewport.bottom());
        // Below the line, or above it when it is in the lower half, within the editor.
        let (corner, y, room) = match line {
            Some(at) if at.bottom() > viewport.center().y => (
                gpui::Anchor::BottomLeft,
                at.top(),
                at.top() - viewport.top(),
            ),
            Some(at) => (
                gpui::Anchor::TopLeft,
                at.bottom(),
                viewport.bottom() - at.bottom(),
            ),
            None => (gpui::Anchor::TopLeft, viewport.top(), viewport.size.height),
        };
        let left = viewport.left() + px(GUTTER_WIDTH);
        let width = (viewport.size.width - px(GUTTER_WIDTH) - px(16.)).max(px(240.));
        let line = to.line + 1;
        let header = h_flex()
            .gap_2()
            .px_2()
            .py_1()
            .text_xs()
            .text_color(muted)
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .child(format!("{}:{line}", to.path.display())),
            )
            .when(peek.choices.len() > 1, |d| {
                d.child(format!("{} of {}", peek.chosen + 1, peek.choices.len()))
            })
            .child("enter to go, up and down for others, esc to close")
            .child(
                Button::new("peek-close")
                    .ghost()
                    .xsmall()
                    .label("Close")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.peek_close(false, window, cx);
                    })),
            );
        let body = v_flex()
            .px_2()
            .py_1()
            .text_xs()
            .font_family(theme.mono_font_family.clone())
            .children(peek.lines.iter().map(|(n, text)| {
                h_flex()
                    .gap_2()
                    .when(*n == line, |d| d.bg(active))
                    .child(
                        div()
                            .w(px(32.0))
                            .flex_none()
                            .text_color(muted)
                            .child(n.to_string()),
                    )
                    .child(div().whitespace_nowrap().child(text.clone()))
            }));
        let panel = v_flex()
            .id("peek")
            .key_context(crate::PICKER_CONTEXT)
            .track_focus(&self.peek_focus)
            .w(width)
            .max_h(room.max(px(80.)))
            .bg(bg)
            .border_1()
            .border_color(border)
            .rounded_md()
            .shadow_md()
            .overflow_hidden()
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.peek_move(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.peek_move(1, cx)))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| {
                this.peek_close(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                this.peek_close(false, window, cx);
            }))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.peek_close(false, window, cx);
            }))
            .child(header)
            .child(body);
        Some(gpui::deferred(
            gpui::anchored()
                .anchor(corner)
                .position(gpui::point(left, y))
                .snap_to_window()
                .child(panel),
        ))
    }

    /// Stops waiting for the search in progress, if any (`escape`): its result is dropped when
    /// it arrives. Returns whether one was running.
    pub fn cancel_search(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(name) = self.searching.take() else {
            return false;
        };
        self.search_id += 1;
        self.status = format!("search for {name} cancelled");
        cx.notify();
        true
    }

    /// Opens the picker as a search everywhere: a box to type in, listing the files whose path
    /// matches and the lines that do, as it is typed. It starts with the word at the cursor.
    pub fn find_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finding = true;
        self.outlining = false;
        self.symboling = false;
        self.replacing = false;
        self.outline.clear();
        self.name_matches = 0;
        self.choices.clear();
        self.previews.clear();
        self.surroundings.clear();
        self.choices_title = "Find everywhere".into();
        // The selected text, else the last search (in any view), else the word at the cursor.
        let word = self
            .selected_line(cx)
            .or_else(|| cx.try_global::<LastFind>().map(|last| last.0.clone()))
            .or_else(|| self.word_at_cursor(cx))
            .unwrap_or_default();
        self.find_box.update(cx, |input, cx| {
            input.set_placeholder("Find files and text", window, cx);
            input.set_value(word, window, cx);
            input.select_all(window, cx);
            input.focus(window, cx);
        });
        self.find_run(window, cx);
        cx.notify();
    }

    /// Opens the picker on the shown file's outline (NAVIGA-6), with the box to filter it, at
    /// the declaration the cursor is in.
    pub fn outline_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.editor.read(cx);
        let line = editor.cursor_position().line as usize;
        let text = editor.text().to_string();
        self.outline = detente_core::declarations::outline(&self.shown.borrow(), &text);
        self.finding = true;
        self.outlining = true;
        self.symboling = false;
        self.replacing = false;
        self.find_box.update(cx, |input, cx| {
            input.set_placeholder("Filter declarations", window, cx);
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        self.find_run(window, cx);
        // The last declaration starting at or before the cursor.
        let at = self.choices.iter().rposition(|c| c.line <= line);
        self.chosen = at.unwrap_or(0);
        cx.notify();
    }

    /// Opens the picker on the repository's declarations (go to symbol), with the box to name
    /// them, starting with the selected text or the word at the cursor.
    pub fn symbols_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finding = true;
        self.outlining = false;
        self.symboling = true;
        self.replacing = false;
        self.outline.clear();
        self.name_matches = 0;
        self.choices.clear();
        self.previews.clear();
        self.surroundings.clear();
        self.choices_title = "Go to symbol".into();
        let word = (self.selected_line(cx))
            .or_else(|| self.word_at_cursor(cx))
            .unwrap_or_default();
        self.find_box.update(cx, |input, cx| {
            input.set_placeholder("Find declarations in the repository", window, cx);
            input.set_value(word, window, cx);
            input.select_all(window, cx);
            input.focus(window, cx);
        });
        self.find_run(window, cx);
        cx.notify();
    }

    /// Opens the picker as `search`.
    pub(crate) fn search_start(
        &mut self,
        search: Search,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match search {
            Search::Text => self.find_start(window, cx),
            Search::Symbols => self.symbols_start(window, cx),
            Search::Replace => self.replace_start(window, cx),
        }
    }

    /// Searches the repository's declarations for `query` once typing pauses: the work tree's
    /// language servers first, else (none running, or none answering with any) the names
    /// [`Repo::symbols`] finds. A search another one replaced is dropped when it finishes.
    fn symbols_run(&mut self, query: String, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let (repo, rev) = (self.repo.clone(), self.rev.clone());
        let clients = (self.server_root(cx).zip(crate::lsp::servers(cx)))
            .map(|(root, servers)| servers.clients(&root))
            .unwrap_or_default();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(FIND_DELAY).await;
            if this
                .update(cx, |this, _| this.search_id != id)
                .unwrap_or(true)
            {
                return;
            }
            let asked = query.clone();
            let found = cx
                .background_executor()
                .spawn(async move {
                    let mut found: Vec<Declared> = (clients.iter())
                        .filter_map(|c| c.workspace_symbols(&asked, crate::lsp::WAIT).ok())
                        .flatten()
                        .collect();
                    if !found.is_empty() {
                        found.truncate(FIND_LIMIT);
                        return Ok((found, true));
                    }
                    (repo.symbols(rev.as_deref(), &asked, FIND_LIMIT)).map(|found| (found, false))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.search_id != id {
                    return;
                }
                this.searching = None;
                let pick = std::mem::take(&mut this.pick_found);
                match found {
                    Ok((found, served)) => {
                        this.choices_title = match (found.len(), served) {
                            (n, true) => format!("Symbols: {n} from the language server"),
                            (n, false) => format!("Symbols: {n} by name"),
                        };
                        this.found_query = query.clone();
                        this.found_word = false;
                        this.load_symbols(found, cx);
                        if pick && !this.choices.is_empty() {
                            this.pick(0, window, cx);
                        }
                    }
                    Err(error) => this.status = error.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Lists `found` in the picker, each file's under it in the order of its best, each with
    /// its kind and name and the lines around.
    fn load_symbols(&mut self, found: Vec<Declared>, cx: &App) {
        let mut first: HashMap<PathBuf, usize> = HashMap::new();
        for (i, d) in found.iter().enumerate() {
            first.entry(d.at.path.clone()).or_insert(i);
        }
        let mut found = found;
        found.sort_by_key(|d| first.get(&d.at.path).copied().unwrap_or(0));
        let labels: Vec<String> = (found.iter())
            .map(|d| format!("{} {}", d.kind, d.name))
            .collect();
        self.load_choices(found.into_iter().map(|d| d.at).collect(), cx);
        self.previews = labels;
    }

    /// Lists the outline's declarations whose name holds `query` (each character in order,
    /// case ignored), each with its kind and name indented by its depth, and the lines around.
    fn outline_filter(&mut self, query: &str, cx: &App) {
        let query = query.to_lowercase();
        let text = self.editor.read(cx).text().to_string();
        let lines: Vec<&str> = text.lines().collect();
        let path = self.location.path.clone();
        let shown: Vec<&detente_core::navigate::Symbol> = (self.outline.iter())
            .filter(|s| {
                query.is_empty()
                    || detente_core::navigate::subsequence_spread(&s.name.to_lowercase(), &query)
                        .is_some()
            })
            .collect();
        self.previews = (shown.iter())
            .map(|s| format!("{}{} {}", "  ".repeat(s.depth), s.kind, s.name))
            .collect();
        self.surroundings = (shown.iter())
            .map(|s| {
                let from = s.line.saturating_sub(PREVIEW_AROUND);
                (lines.iter().enumerate())
                    .skip(from)
                    .take(s.line - from + 1 + PREVIEW_AROUND)
                    .map(|(n, line)| (n + 1, (*line).to_owned()))
                    .collect()
            })
            .collect();
        self.choices = (shown.iter())
            .map(|s| Location {
                path: path.clone(),
                line: s.line,
                column: s.column,
            })
            .collect();
        self.chosen = 0;
        self.choices_title = match (self.choices.len(), self.outline.len()) {
            (n, all) if n == all => format!("Outline: {n} declarations"),
            (n, all) => format!("Outline: {n} of {all} declarations"),
        };
    }

    /// Searches for what is typed in the search everywhere's box, off the UI thread once typing
    /// pauses; a search another one replaced is dropped when it finishes. While outlining, it
    /// filters the outline at once instead.
    fn find_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.find_box.read(cx).value().trim().to_owned();
        if self.outlining {
            self.outline_filter(&query, cx);
            cx.notify();
            return;
        }
        self.search_id += 1;
        let id = self.search_id;
        self.pick_found = false;
        if query.is_empty() {
            self.searching = None;
            self.name_matches = 0;
            self.choices.clear();
            self.choices_title = match (self.symboling, self.replacing) {
                (true, _) => "Go to symbol",
                (_, true) => "Replace everywhere",
                _ => "Find everywhere",
            }
            .into();
            cx.notify();
            return;
        }
        if self.symboling {
            self.searching = Some(query.clone());
            cx.notify();
            self.symbols_run(query, id, window, cx);
            return;
        }
        let (repo, rev) = (self.repo.clone(), self.rev.clone());
        let replacing = self.replacing.then_some(self.matching);
        self.searching = Some(query.clone());
        cx.set_global(LastFind(query.clone()));
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(FIND_DELAY).await;
            if this
                .update(cx, |this, _| this.search_id != id)
                .unwrap_or(true)
            {
                return;
            }
            let asked = query.clone();
            let found = cx
                .background_executor()
                .spawn(async move {
                    match replacing {
                        Some(matching) => {
                            let text = repo.lines_holding(&asked, matching, FIND_LIMIT)?;
                            Ok(detente_core::navigate::Found {
                                text,
                                ..Default::default()
                            })
                        }
                        None => repo.find(rev.as_deref(), &asked, FIND_LIMIT),
                    }
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.search_id != id {
                    return;
                }
                this.searching = None;
                let pick = std::mem::take(&mut this.pick_found);
                match found {
                    Ok(found) => {
                        this.name_matches = found.files.len();
                        let in_files = found
                            .text
                            .iter()
                            .map(|l| &l.path)
                            .collect::<std::collections::HashSet<_>>()
                            .len();
                        let (files, lines) = (found.files.len(), found.text.len());
                        this.choices_title = match replacing {
                            Some(_) => replace::summary(lines, in_files, FIND_LIMIT),
                            None => find_summary(files, lines, in_files, FIND_LIMIT),
                        };
                        this.found_query = query.clone();
                        this.found_word = false;
                        let places = found.files.into_iter().map(|path| Location {
                            path,
                            line: 0,
                            column: 0,
                        });
                        let all: Vec<Location> = places.chain(found.text).collect();
                        this.load_choices(all, cx);
                        if pick && !this.choices.is_empty() {
                            this.pick(0, window, cx);
                        }
                    }
                    Err(error) => this.status = error.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Goes to the highlighted result of a search everywhere and closes it.
    fn find_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The results shown are of what was typed before: the ones on the way open instead.
        if self.searching.is_some() && !self.outlining {
            self.pick_found = true;
            return;
        }
        if self.choices.is_empty() {
            return;
        }
        self.pick(self.chosen, window, cx);
    }

    /// Moves the highlighted choice by `by`, wrapping around.
    pub fn move_choice(&mut self, by: isize) {
        let n = self.choices.len() as isize;
        if n > 0 {
            self.chosen = (self.chosen as isize + by).rem_euclid(n) as usize;
        }
    }

    /// Ends a search everywhere, dropping a search still running.
    fn close_find(&mut self) {
        if self.finding {
            self.finding = false;
            self.outlining = false;
            self.symboling = false;
            self.replacing = false;
            self.outline.clear();
            self.name_matches = 0;
            self.searching = None;
            self.pick_found = false;
            self.search_id += 1;
        }
    }

    /// Goes to choice `ix` and closes the picker.
    pub fn pick(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.take_action(ix, window, cx) {
            return;
        }
        let Some(to) = self.choices.get(ix).cloned() else {
            return;
        };
        self.choices.clear();
        self.close_find();
        self.navigate(to, window, cx);
    }

    /// Goes to choice `ix`, keeping the picker open to go on to the others, and the focus in
    /// it.
    pub fn open_choice(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        // A code action is made, not visited.
        if self.take_action(ix, window, cx) {
            return;
        }
        let Some(to) = self.choices.get(ix).cloned() else {
            return;
        };
        self.chosen = ix;
        // Going to the choice it is already at would only grow the history.
        if self.location != to {
            self.navigate(to, window, cx);
        }
        window.focus(&self.picker, cx);
    }

    /// Closes the picker without moving.
    pub fn cancel_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choices.clear();
        self.actions.clear();
        self.acting_with = None;
        self.close_find();
        self.status.clear();
        let editor = self.editor.focus_handle(cx);
        window.focus(&editor, cx);
    }

    fn picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (border, active, muted) = (theme.border, theme.list_active, theme.muted_foreground);
        let (fg, warning) = (theme.foreground, theme.warning);
        let fill = gpui::HighlightStyle {
            color: Some(fg),
            background_color: Some(warning.opacity(0.25)),
            ..Default::default()
        };
        // Each file's choices under its path, with how many there are.
        let mut rows = Vec::new();
        let mut file: Option<&std::path::Path> = None;
        let mono = theme.mono_font_family.clone();
        // A line with more than one choice shows each one's column too.
        let shared = |i: usize| {
            let at = |j: usize| self.choices.get(j).map(|c| (&c.path, c.line));
            let here = at(i);
            (i > self.name_matches && at(i - 1) == here) || at(i + 1) == here
        };
        let labels: Vec<String> = (0..self.choices.len())
            .map(|i| {
                let l = &self.choices[i];
                if shared(i) {
                    format!("{}:{}", l.line + 1, l.column + 1)
                } else {
                    (l.line + 1).to_string()
                }
            })
            .collect();
        // Wide enough for the longest, so the numbers line up.
        let digits = labels[self.name_matches.min(labels.len())..]
            .iter()
            .map(String::len)
            .max()
            .unwrap_or(1);
        let heading = |text: &str, n: usize| {
            h_flex()
                .gap_2()
                .px_2()
                .pt_1()
                .text_sm()
                .font_semibold()
                .child(div().flex_1().child(text.to_owned()))
                .child(div().text_color(muted).child(n.to_string()))
                .into_any_element()
        };
        for (i, l) in self.choices.iter().enumerate() {
            if i < self.name_matches {
                // A file whose path matched: the path is the whole row.
                if i == 0 {
                    rows.push(heading("File names", self.name_matches));
                }
                rows.push(
                    h_flex()
                        .id(("choice", i))
                        .pl_4()
                        .pr_2()
                        .when(i == self.chosen, |d| d.bg(active))
                        .child(l.path.display().to_string())
                        .cursor_pointer()
                        .hover(|d| d.bg(active))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_choice(i, window, cx);
                            cx.notify();
                        }))
                        .into_any_element(),
                );
                continue;
            }
            if file != Some(l.path.as_path()) {
                file = Some(l.path.as_path());
                let n = self.choices[self.name_matches..]
                    .iter()
                    .filter(|c| c.path == l.path)
                    .count();
                rows.push(
                    h_flex()
                        .gap_2()
                        .px_2()
                        .pt_1()
                        .text_sm()
                        .font_semibold()
                        .child(div().flex_1().child(l.path.display().to_string()))
                        .child(div().text_color(muted).child(n.to_string()))
                        .into_any_element(),
                );
            }
            rows.push(
                h_flex()
                    .id(("choice", i))
                    .gap_2()
                    .pl_4()
                    .pr_2()
                    .when(i == self.chosen, |d| d.bg(active))
                    .child(
                        div()
                            .flex_none()
                            .min_w(gpui::rems(0.65 * digits as f32))
                            .text_right()
                            .font_family(mono.clone())
                            .child(labels[i].clone()),
                    )
                    .child({
                        let preview = self.previews.get(i).cloned().unwrap_or_default();
                        let found = match self.outlining {
                            true => Vec::new(),
                            false => self.picker_fills(&preview),
                        };
                        div()
                            .text_color(muted)
                            .min_w_0()
                            .truncate()
                            .font_family(mono.clone())
                            .child(
                                gpui::StyledText::new(preview)
                                    .with_highlights(found.into_iter().map(|r| (r, fill))),
                            )
                    })
                    .cursor_pointer()
                    .hover(|d| d.bg(active))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_choice(i, window, cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        // The lines around the highlighted choice, beside the list.
        let chosen_line = self.choices.get(self.chosen).map(|l| l.line + 1);
        let preview = v_flex()
            .id("picker-preview")
            .w(px(420.0))
            .flex_none()
            .overflow_hidden()
            .border_l_1()
            .border_color(border)
            .px_2()
            .font_family(cx.theme().mono_font_family.clone())
            .children(
                self.surroundings
                    .get(self.chosen)
                    .into_iter()
                    .flatten()
                    .map(|(n, text)| {
                        h_flex()
                            .gap_2()
                            .when(Some(*n) == chosen_line, |d| d.bg(active))
                            .child(
                                div()
                                    .w(px(32.0))
                                    .flex_none()
                                    .text_color(muted)
                                    .child(n.to_string()),
                            )
                            .child(div().whitespace_nowrap().child({
                                let found = match Some(*n) == chosen_line && !self.outlining {
                                    true => self.picker_fills(text),
                                    false => Vec::new(),
                                };
                                gpui::StyledText::new(text.clone())
                                    .with_highlights(found.into_iter().map(|r| (r, fill)))
                            }))
                    }),
            );
        if self.finding && self.choices.is_empty() && self.searching.is_none() {
            let typed = !self.find_box.read(cx).value().trim().is_empty();
            rows.push(
                div()
                    .px_2()
                    .py_1()
                    .text_color(muted)
                    .child(match (typed, self.outlining) {
                        (true, _) => "no matches",
                        (false, true) => "no declarations found",
                        (false, false) => "type to search",
                    })
                    .into_any_element(),
            );
        }
        let header = h_flex()
            .gap_2()
            .px_2()
            .py_1()
            .text_xs()
            .text_color(muted)
            .child(div().flex_1().child(self.choices_title.clone()))
            .child(if self.is_replacing() {
                "tab to the other box, enter there to preview, esc to close"
            } else if self.finding {
                "type to search, up and down to choose, enter to open, esc to close"
            } else {
                "click to open, enter to open and close, esc to close"
            })
            .child(
                Button::new("picker-close")
                    .ghost()
                    .xsmall()
                    .label("Close")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.cancel_pick(window, cx);
                        cx.notify();
                    })),
            );
        // Over the top of the editor, so the text does not move when it opens or closes.
        let ground = cx.theme().popover;
        v_flex()
            .id("picker")
            .debug_selector(|| "picker".into())
            .key_context(crate::PICKER_CONTEXT)
            .track_focus(&self.picker)
            .occlude()
            .absolute()
            .top_0()
            .left(px(8.))
            .right(px(8.))
            .max_h(gpui::relative(0.6))
            .overflow_hidden()
            .bg(ground)
            .border_1()
            .border_t_0()
            .rounded_b_md()
            .shadow_lg()
            .border_color(border)
            .child(header)
            .when(self.finding, |d| {
                d.child(
                    div()
                        .px_2()
                        .pb_1()
                        .child(Input::new(&self.find_box).small().cleanable(true)),
                )
            })
            .when(self.is_replacing(), |d| d.child(self.replace_row(cx)))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| {
                this.move_choice(-1);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| {
                this.move_choice(1);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| {
                match this.finding {
                    _ if this.enter_previews(window, cx) => this.preview_replace(window, cx),
                    true => this.find_pick(window, cx),
                    false => this.pick(this.chosen, window, cx),
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                this.cancel_pick(window, cx);
                cx.notify();
            }))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(
                        v_flex()
                            .id("picker-list")
                            .debug_selector(|| "picker-list".into())
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .children(rows),
                    )
                    .child(preview),
            )
    }

    /// Highlights `lines` of the shown file, with `note` drawn below them.
    pub fn highlight(
        &mut self,
        id: u64,
        lines: Lines,
        style: Style,
        owner: Owner,
        note: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.highlights.push(Highlight {
            id,
            path: self.location.path.clone(),
            lines,
            columns: None,
            style,
            owner,
            note,
            bookmark: None,
        });
        self.decorate(cx);
    }

    /// Narrows highlight `id` to `columns` of its lines.
    pub fn narrow(&mut self, id: u64, columns: Columns, cx: &mut Context<Self>) {
        if let Some(highlight) = self.highlights.iter_mut().find(|h| h.id == id) {
            highlight.columns = Some(columns);
        }
        self.decorate(cx);
    }

    /// Moves the cursor to the start of `lines` of the shown file and scrolls to them,
    /// remembering where it was to go back to.
    pub fn scroll_to(
        &mut self,
        lines: Lines,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let text = self.editor.read(cx).text().to_string();
        if lines.byte_range(&text).is_none() {
            return Err(format!(
                "lines {}-{} are not in the file",
                lines.start, lines.end
            ));
        }
        let to = Location {
            path: self.location.path.clone(),
            line: lines.start - 1,
            column: 0,
        };
        self.navigate(to, window, cx);
        Ok(())
    }

    /// The lines in view, `None` before the editor is drawn.
    pub fn visible_lines(&self, cx: &App) -> Option<Lines> {
        let editor = self.editor.read(cx);
        let rows = editor.visible_row_range()?;
        let text = editor.text();
        // As `str::lines` counts: a last line break ends a line, and does not start one.
        let ended = text.len() > 0 && text.byte(text.len() - 1) == b'\n';
        let lines = text.len_lines(ropey::LineType::LF) - usize::from(ended);
        let end = rows.end.min(lines.max(1));
        (rows.start < end).then(|| Lines {
            start: rows.start + 1,
            end,
        })
    }

    /// The annotations of the shown file, by line.
    pub fn notes(&self) -> Vec<&Highlight> {
        let shown = self.shown.borrow();
        let mut notes: Vec<&Highlight> = self
            .highlights
            .iter()
            .filter(|h| h.note.is_some() && h.path == *shown)
            .collect();
        notes.sort_by_key(|h| (h.lines.start, h.id));
        notes
    }

    /// Each line (from 0) of the shown file with notes drawn below it, and the rows they take.
    pub fn note_rows(&self, cx: &App) -> Vec<(usize, usize)> {
        self.notes.spaced(cx)
    }

    /// Removes the highlights `remove` picks, returning how many.
    pub fn clear_highlights(
        &mut self,
        remove: impl Fn(&Highlight) -> bool,
        cx: &mut Context<Self>,
    ) -> usize {
        let before = self.highlights.len();
        self.highlights.retain(|h| !remove(h));
        self.decorate(cx);
        before - self.highlights.len()
    }

    /// The gutter labels of the shown file's highlights, by the line each starts on, in
    /// drawing order.
    pub fn badges(&self, cx: &App) -> Vec<(usize, String)> {
        let text = self.editor.read(cx).text();
        let labels = self.decorations.labels.borrow();
        self.decorations
            .gutter
            .get_ranges(cx)
            .iter()
            .zip(labels.iter())
            .map(|(range, (label, _))| {
                let line =
                    text.byte_to_line_idx(range.start.min(text.len()), ropey::LineType::LF) + 1;
                (line, label.to_string())
            })
            .collect()
    }

    /// Paints the highlights' labels over their gutter bars, at the top of each.
    fn paint_badges(&self, cx: &App) -> impl IntoElement {
        let editor = self.editor.clone();
        let ranges = self.decorations.gutter.get_ranges(cx);
        let labels = self.decorations.labels.borrow().clone();
        let (font, size, fg) = (
            cx.theme().mono_font_family.clone(),
            cx.theme().mono_font_size * 0.8,
            cx.theme().background,
        );
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                if ranges.len() != labels.len() {
                    return;
                }
                let state = editor.read(cx);
                let (Some(height), viewport) = (state.line_height(), state.input_bounds()) else {
                    return;
                };
                let mut placed = Vec::new();
                for (range, (label, color)) in ranges.iter().zip(&labels) {
                    let Some(at) = state.range_to_bounds(&(range.start..range.start)) else {
                        continue;
                    };
                    let top = at.origin.y;
                    if top < viewport.top() || top + height > viewport.bottom() {
                        continue;
                    }
                    placed.push((top, label.clone(), *color));
                }
                for (top, label, color) in placed {
                    let origin = gpui::point(viewport.origin.x, top);
                    window.paint_quad(gpui::fill(
                        gpui::Bounds::new(origin, gpui::size(px(GUTTER_WIDTH), height)),
                        color,
                    ));
                    if label.as_ref() == USER_BADGE {
                        let dot = px(8.);
                        let at = origin
                            + gpui::point((px(GUTTER_WIDTH) - dot) / 2., (height - dot) / 2.);
                        window.paint_quad(
                            gpui::fill(gpui::Bounds::new(at, gpui::size(dot, dot)), fg)
                                .corner_radii(dot / 2.),
                        );
                        continue;
                    }
                    let run = gpui::TextRun {
                        len: label.len(),
                        font: gpui::font(font.clone()),
                        color: fg,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let line = window.text_system().shape_line(label, size, &[run], None);
                    let x = origin.x + (px(GUTTER_WIDTH) - line.width) / 2.;
                    let _ = line.paint(
                        gpui::point(x, top),
                        height,
                        gpui::TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// How much wider than the editor's own the painted line numbers are: the file's numbers
    /// past `first_line` can take more digits than the editor makes room for, at least 3.
    fn extra_digits_width(&self, window: &Window, cx: &App) -> gpui::Pixels {
        if self.first_line == 0 {
            return px(0.);
        }
        let digits = |n: usize| n.max(1).ilog10() as usize + 1;
        let lines = (self.editor.read(cx).text()).len_lines(ropey::LineType::LF);
        let extra = digits(self.first_line + lines).saturating_sub(digits(lines).max(3));
        if extra == 0 {
            return px(0.);
        }
        let font = gpui::font(cx.theme().mono_font_family.clone());
        let font_id = window.text_system().resolve_font(&font);
        let size = cx.theme().mono_font_size;
        let widest = "0123456789"
            .chars()
            .map(|digit| window.text_system().layout_width(font_id, size, digit))
            .fold(px(0.), gpui::Pixels::max);
        widest * extra as f32
    }

    /// The line numbers, painted where the editor paints its own, which are made clear: the
    /// file's when the text starts at `first_line`, and counted from the cursor's line when
    /// `relative` ([`relative_number`]).
    fn paint_numbers(&self, relative: bool, cx: &App) -> impl IntoElement {
        let editor = self.editor.clone();
        let first_line = self.first_line;
        // The result editor has no fold icons; its numbers may run into the widened gap.
        let fold = match self.scratch {
            true => px(0.),
            false => px(FOLD_WIDTH),
        };
        let (font, size, active, other) = (
            cx.theme().mono_font_family.clone(),
            cx.theme().mono_font_size,
            cx.theme().foreground,
            cx.theme().muted_foreground,
        );
        gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let state = editor.read(cx);
                let (Some(height), Some(rows)) = (state.line_height(), state.visible_row_range())
                else {
                    return;
                };
                let cursor = state.cursor_position().line as usize;
                // From the text outward: the gap, the fold icons, then the numbers.
                let right =
                    state.input_bounds().left() + state.line_number_width() - px(NUMBER_GAP) - fold;
                let rows: Vec<_> = rows
                    .filter_map(|row| Some((row, state.row_bounds(row)?)))
                    .collect();
                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                    for (row, at) in rows {
                        let number = match relative && row != cursor {
                            true => row.abs_diff(cursor),
                            false => first_line + row + 1,
                        };
                        let label: gpui::SharedString = number.to_string().into();
                        let run = gpui::TextRun {
                            len: label.len(),
                            font: gpui::font(font.clone()),
                            color: if row == cursor { active } else { other },
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let line = window.text_system().shape_line(label, size, &[run], None);
                        let origin = gpui::point(right - line.width, at.origin.y);
                        let _ = line.paint(origin, height, gpui::TextAlign::Left, None, window, cx);
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// Paints vim's block over the cursor's character in the editor's foreground color, the
    /// character drawn again in the background color (WORKSP-12). Nothing without focus, as
    /// the editor's own bar.
    fn paint_block_cursor(&self, at: Option<usize>, cx: &App) -> impl IntoElement {
        let editor = self.editor.clone();
        let (font, size, fg, bg) = (
            cx.theme().mono_font_family.clone(),
            cx.theme().mono_font_size,
            cx.theme().foreground,
            cx.theme().background,
        );
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                let Some(at) = at else {
                    return;
                };
                let state = editor.read(cx);
                if !state.focus_handle(cx).is_focused(window) {
                    return;
                }
                let Some(height) = state.line_height() else {
                    return;
                };
                let Some(character) = block_char(state.text(), at) else {
                    return;
                };
                let Some(start) = state.range_to_bounds(&(at..at)) else {
                    return;
                };
                let viewport = state.input_bounds();
                if start.origin.y < viewport.top() || start.origin.y + height > viewport.bottom() {
                    return;
                }
                let run = |len: usize, color| gpui::TextRun {
                    len,
                    font: gpui::font(font.clone()),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let shown: gpui::SharedString = character.unwrap_or(' ').to_string().into();
                let line = window.text_system().shape_line(
                    shown.clone(),
                    size,
                    &[run(shown.len(), bg)],
                    None,
                );
                window.paint_quad(gpui::fill(
                    gpui::Bounds::new(start.origin, gpui::size(line.width, height)),
                    fg,
                ));
                let _ = line.paint(
                    start.origin,
                    height,
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// The byte ranges of the highlights drawn in the editor, in drawing order.
    pub fn decorated(&self, cx: &App) -> Vec<std::ops::Range<usize>> {
        self.decorations.gutter.get_ranges(cx)
    }

    /// The rows (from 0) banded across the editor's width: the whole-line highlights.
    pub fn bands(&self, cx: &App) -> Vec<std::ops::RangeInclusive<usize>> {
        self.decorations
            .bands
            .spans(cx)
            .into_iter()
            .map(|(rows, _)| rows)
            .collect()
    }

    /// The ranges of the vim block selection filled.
    pub(crate) fn vim_block_shown(&self) -> std::cell::Ref<'_, Vec<std::ops::Range<usize>>> {
        self.decorations.block_shown.borrow()
    }

    /// Fills `ranges` of the vim block selection with `fills`.
    pub(crate) fn set_vim_block(
        &mut self,
        ranges: Vec<std::ops::Range<usize>>,
        fills: Vec<RangeDecoration>,
        cx: &mut Context<Self>,
    ) {
        *self.decorations.block_shown.borrow_mut() = ranges;
        self.decorations.block.set(fills, cx);
    }

    /// What the vim search matches filled are of.
    pub(crate) fn vim_matched(&self) -> std::cell::Ref<'_, Option<crate::vim::Matched>> {
        self.decorations.matched.borrow()
    }

    /// The vim search matches filled.
    pub(crate) fn vim_match_ranges(&self, cx: &App) -> Vec<std::ops::Range<usize>> {
        self.decorations.matches.get_ranges(cx)
    }

    /// Fills `ranges`, the matches of `of`.
    pub(crate) fn set_vim_matches(
        &mut self,
        of: Option<crate::vim::Matched>,
        ranges: Vec<std::ops::Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        let color = cx.theme().yellow.opacity(0.35);
        let fills = ranges
            .into_iter()
            .map(|range| {
                RangeDecoration::new(range)
                    .with_style(RangeDecorationStyle::Fill)
                    .with_color(color)
            })
            .collect();
        *self.decorations.matched.borrow_mut() = of;
        self.decorations.matches.set(fills, cx);
    }

    /// The byte ranges filled under the text: the highlights of some columns.
    pub fn fills(&self, cx: &App) -> Vec<std::ops::Range<usize>> {
        self.decorations.fills.get_ranges(cx)
    }

    /// Draws the shown file's highlights.
    pub(crate) fn decorate(&self, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).text().to_string();
        let shown = self.shown.borrow().clone();
        let theme = cx.theme();
        let color = |style: Style| style_color(style, theme);
        let mut ids = Vec::new();
        let mut notes = Vec::new();
        let drawn: Vec<(std::ops::Range<usize>, Hsla, String, bool, f32)> = self
            .highlights
            .iter()
            .filter(|h| h.path == shown)
            .filter_map(|h| {
                let range = match h.columns {
                    Some(columns) => columns.byte_range(h.lines, &text),
                    None => h.lines.byte_range(&text),
                }?;
                ids.push(h.id);
                let note = h.note.as_deref();
                notes.push(note.map(|note| notes::Note::new(h.id, h.lines, note, color(h.style))));
                Some((
                    range,
                    color(h.style),
                    badge(h.owner, h.id),
                    h.columns.is_none(),
                    fill_share(h.style),
                ))
            })
            .collect();
        *self.notes.notes.borrow_mut() = notes;
        *self.decorations.ids.borrow_mut() = ids;
        // Whole lines are banded across the editor; only some columns are filled.
        *self.decorations.bands.colors.borrow_mut() = drawn
            .iter()
            .map(|(_, color, _, whole, share)| whole.then(|| color.opacity(0.18 * share)))
            .collect();
        let fills = drawn
            .iter()
            .filter(|(_, _, _, whole, _)| !whole)
            .map(|(range, color, _, _, share)| {
                RangeDecoration::new(range.clone())
                    .with_style(RangeDecorationStyle::Fill)
                    .with_color(color.opacity(0.25 * share))
            })
            .collect();
        let gutter = drawn
            .iter()
            .map(|(range, color, _, _, _)| {
                GutterDecoration::new(range.clone()).with_color(color.opacity(0.4))
            })
            .collect();
        *self.decorations.labels.borrow_mut() = drawn
            .iter()
            .map(|(_, color, label, _, _)| (label.clone().into(), *color))
            .collect();
        let ruler = drawn
            .iter()
            .map(|(range, color, _, _, _)| {
                OverviewRulerDecoration::new(range.clone())
                    .with_lane(OverviewRulerLane::Left)
                    .with_color(*color)
            })
            .collect();
        self.decorations.fills.set(fills, cx);
        self.decorations.gutter.set(gutter, cx);
        self.decorations.ruler.set(ruler, cx);
        self.editor
            .update(cx, |state, cx| state.refresh_spacers(cx));
    }

    /// Moves the shown file's highlights to the lines (and columns) edits took their ranges
    /// to, so drawing them again and listing them keep up with the text.
    fn follow_edits(&mut self, cx: &App) {
        let ids = self.decorations.ids.borrow().clone();
        if ids.is_empty() {
            return;
        }
        let ranges = self.decorations.gutter.get_ranges(cx);
        if ranges.len() != ids.len() {
            return;
        }
        let text = self.editor.read(cx).text();
        let len = text.len();
        let line_of = |byte: usize| text.byte_to_line_idx(byte.min(len), ropey::LineType::LF);
        // The 1-based column of the character at `byte`, in characters.
        let column_of = |byte: usize| {
            let byte = byte.min(len);
            let start = text.line_to_byte_idx(line_of(byte), ropey::LineType::LF);
            text.byte_to_char_idx(byte) - text.byte_to_char_idx(start) + 1
        };
        for (range, id) in ranges.iter().zip(ids) {
            let Some(h) = self.highlights.iter_mut().find(|h| h.id == id) else {
                continue;
            };
            let end = range.end.max(range.start);
            h.lines = Lines {
                start: line_of(range.start) + 1,
                end: line_of(end) + 1,
            };
            if h.columns.is_some() {
                h.columns = Some(Columns {
                    start: column_of(range.start),
                    end: column_of(end),
                });
            }
        }
        for note in self.notes.notes.borrow_mut().iter_mut().flatten() {
            if let Some(h) = self.highlights.iter().find(|h| h.id == note.id) {
                note.lines = h.lines;
            }
        }
    }

    /// The repository shown.
    pub fn repo(&self) -> &Repo {
        &self.repo
    }

    /// The shown file when it is outside the work tree, such as a library's: it is read-only,
    /// with no saving, blame, history, or GitHub link (NAVIGA-1).
    pub fn outside(&self) -> Option<&Path> {
        Some(self.location.path.as_path()).filter(|path| path.is_absolute())
    }

    /// Why the shown file cannot be edited, when it cannot.
    pub(crate) fn read_only(&self) -> Option<&'static str> {
        match &self.rev {
            Some(_) => Some("a revision's file is read-only"),
            None => self
                .outside()
                .map(|_| "a file outside the repository is read-only"),
        }
    }

    /// The window title for the view.
    pub fn title(&self) -> String {
        if let Some(name) = self.outside().and_then(Path::file_name) {
            return format!("detente: {} (read-only)", name.to_string_lossy());
        }
        let rev = self
            .rev
            .as_deref()
            .map_or("work tree".into(), crate::short_rev);
        format!("detente: {} @ {rev}", self.location.path.display())
    }

    /// Soft wraps the shown file's lines, or stops wrapping them, until another file is shown.
    pub fn toggle_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wrapped = !self.wrapped;
        let wrap = self.wrapped;
        self.editor
            .update(cx, |state, cx| state.set_soft_wrap(wrap, window, cx));
        cx.notify();
    }

    /// Opens the box to type a line number in (`GoToLine`).
    pub fn go_to_line_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vim.count = None;
        self.vim.operator = None;
        self.going_to_line = true;
        self.line_box.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// Closes the line box, returning to the text. True when it was open.
    pub fn go_to_line_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !std::mem::take(&mut self.going_to_line) {
            return false;
        }
        self.editor.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
        true
    }

    /// Goes to the line typed in the line box, the last line past the end. A jump, so back
    /// returns.
    fn go_to_line_entered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.go_to_line_close(window, cx) {
            return;
        }
        let typed = self.line_box.read(cx).value().to_string();
        let Some((line, column)) = line_target(&typed) else {
            if !typed.trim().is_empty() {
                self.status = format!("not a line number: {}", typed.trim());
            }
            return;
        };
        let last = crate::vim::last_line(&self.editor.read(cx).text().to_string());
        let to = Location {
            path: self.location.path.clone(),
            line: self.text_line(line).min(last),
            column,
        };
        self.navigate(to, window, cx);
    }

    /// The line box with what it is for, while it is open.
    fn line_prompt(&self) -> Option<impl IntoElement + use<>> {
        self.going_to_line.then(|| {
            h_flex()
                .gap_1()
                .child("Go to line")
                .child(div().flex_1().child(Input::new(&self.line_box).small()))
        })
    }

    /// Whether the shown file has unsaved edits. Only the work tree is editable.
    pub fn modified(&self, cx: &App) -> bool {
        // The rope is compared in place: this runs on every frame.
        self.read_only().is_none()
            && !self.scratch
            && self.unreadable.is_none()
            && *self.editor.read(cx).text() != self.saved.as_str()
    }

    /// Whether the shown file or one navigated away from has unsaved edits.
    pub fn has_unsaved(&self, cx: &App) -> bool {
        self.modified(cx) || !self.unsaved.is_empty()
    }

    /// Writes the shown file to the work tree (NAVIGA-9). A file changed on disk since it was
    /// read is only overwritten by saving a second time.
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.unreadable.is_some() {
            self.status = format!("{} is not shown as text", self.location.path.display());
            return;
        }
        if self.rev.is_some() {
            self.status = "only the work tree can be saved".into();
            return;
        }
        if let Some(why) = self.read_only() {
            self.status = why.into();
            return;
        }
        let overwrite = self.overwrite.clone();
        match self.save_shown(overwrite.as_deref(), window, cx) {
            Ok(path) => self.status = format!("saved {}", path.display()),
            Err(SaveError::ChangedOnDisk(disk)) => {
                self.overwrite = Some(disk);
                self.status = "changed on disk; save again to overwrite it".into();
            }
            Err(SaveError::Write(error)) => self.status = format!("could not save: {error}"),
        }
    }

    /// Writes every file with unsaved edits: the shown one and those navigated away from,
    /// refusing those changed on disk, which only [`CodeView::save`] overwrites. A file
    /// written is no longer unsaved. Returns the first refusal, after trying them all.
    pub fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let mut refused = None;
        let mut refuse = |path: &Path, error: SaveError| {
            let why = match error {
                SaveError::ChangedOnDisk(_) => "changed on disk".to_string(),
                SaveError::Write(error) => error.to_string(),
            };
            refused.get_or_insert(format!("could not save {}: {why}", path.display()));
        };
        if self.modified(cx)
            && let Err(error) = self.save_shown(None, window, cx)
        {
            refuse(&self.shown.borrow(), error);
        }
        let mut away: Vec<PathBuf> = self.unsaved.keys().cloned().collect();
        away.sort();
        for path in away {
            let Some((saved, edited)) = self.unsaved.get(&path) else {
                continue;
            };
            let text = keep_crlf(saved, edited.clone());
            match self.write_file(&path, saved, &text, None, cx) {
                Ok(()) => {
                    self.unsaved.remove(&path);
                }
                Err(error) => refuse(&path, error),
            }
        }
        cx.notify();
        match refused {
            Some(refused) => {
                self.status = refused.clone();
                Err(refused)
            }
            None => Ok(()),
        }
    }

    /// Writes the editor's text to the shown file, and returns its path. `overwrite` is as
    /// in [`CodeView::write_file`].
    fn save_shown(
        &mut self,
        overwrite: Option<&[u8]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<PathBuf, SaveError> {
        let typed = self.editor.read(cx).text().to_string();
        let text = keep_crlf(&self.saved, typed.clone());
        let path = self.shown.borrow().clone();
        let saved = self.saved.clone();
        self.write_file(&path, &saved, &text, overwrite, cx)?;
        self.overwrite = None;
        self.gone = false;
        if crate::lsp::running(self.repo.root(), &path, cx).is_some() {
            self.lsp_synced = true;
        }
        if text != typed {
            self.end_lines_with_crlf(&typed, window, cx);
        }
        self.saved = text;
        self.settle_bookmarks(cx);
        Ok(path)
    }

    /// Writes `text` over work tree file `path`, which was read as `saved`. A file changed on
    /// disk since is refused, unless what is there is `overwrite`, already refused once.
    fn write_file(
        &self,
        path: &Path,
        saved: &str,
        text: &str,
        overwrite: Option<&[u8]>,
        cx: &mut Context<Self>,
    ) -> Result<(), SaveError> {
        let file = self.repo.root().join(path);
        if let Ok(disk) = std::fs::read(&file)
            && disk != saved.as_bytes()
            && disk != text.as_bytes()
            && overwrite != Some(disk.as_slice())
        {
            return Err(SaveError::ChangedOnDisk(disk));
        }
        // Its directory may have been deleted with it.
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(SaveError::Write)?;
        }
        std::fs::write(&file, text).map_err(SaveError::Write)?;
        // The server checks the saved file (NAVIGA-10).
        if let Some(client) = crate::lsp::running(self.repo.root(), path, cx) {
            let (text, path) = (text.to_string(), path.to_path_buf());
            cx.background_spawn(async move {
                let saved = client.sync(&path, &text).and_then(|()| client.saved(&path));
                if let Err(error) = saved {
                    log::debug!("language server: {error}");
                }
            })
            .detach();
        }
        Ok(())
    }

    /// Gives each lone `\n` of the editor's text, `typed`, its `\r`, as [`keep_crlf`] wrote the
    /// file, as edits that can be undone, with the cursor on its line and column.
    fn end_lines_with_crlf(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.editor.read(cx).cursor_position();
        self.editor.update(cx, |state, cx| {
            // Last first, so the offsets before stay.
            for (offset, _) in typed.match_indices('\n').rev() {
                if !typed[..offset].ends_with('\r') {
                    state.set_selected_range(offset..offset, cx);
                    state.replace("\r", window, cx);
                }
            }
        });
        place_cursor(&self.editor, at, cx);
    }

    /// Picks up a change made to the shown work tree file on disk (an agent's edit, a checkout,
    /// a formatter): an unedited file shows the new text, with the cursor kept where it was;
    /// one with unsaved edits keeps them and says so once, and saving asks before overwriting
    /// (NAVIGA-9). Returns whether the text was reloaded.
    pub fn check_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.read_only().is_some() {
            return false;
        }
        let path = self.shown.borrow().clone();
        // Not read again while its size and time stay, once they have settled.
        let stamp = self.disk_stamp_of(&path);
        let settled = stamp.is_some_and(|(_, at)| at.elapsed().is_ok_and(|age| age > DISK_SETTLED));
        if settled && stamp == self.disk_stamp {
            return false;
        }
        self.disk_stamp = stamp;
        // A missing file has no stamp: nothing to read until it is back.
        if self.gone && stamp.is_none() && self.missing(&path) {
            return false;
        }
        if self.unreadable.is_some() {
            // Shown once it reads as text.
            return self.repo.read(None, &path).is_ok()
                && self.show(self.location.clone(), window, cx);
        }
        let Ok(disk) = self.repo.read(None, &path) else {
            if !self.gone && self.missing(&path) {
                self.gone = true;
                self.status = "deleted on disk; saving writes it again".into();
                cx.notify();
            }
            return false;
        };
        if std::mem::take(&mut self.gone) {
            self.status.clear();
            cx.notify();
        }
        if disk == self.saved {
            self.stale = None;
            return false;
        }
        if self.modified(cx) {
            if self.stale.as_ref() != Some(&disk) {
                self.status = "changed on disk; your unsaved edits are kept".into();
                self.stale = Some(disk);
                cx.notify();
            }
            return false;
        }
        self.reload_text(disk, window, cx);
        self.status = "changed on disk; reloaded".into();
        cx.notify();
        true
    }

    /// Shows `text`, what the shown file now holds, with the cursor on its line and column.
    pub(crate) fn reload_text(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = self.editor.read(cx).cursor_position();
        self.saved = text.clone();
        self.stale = None;
        self.overwrite = None;
        self.editor
            .update(cx, |state, cx| state.set_value(text, window, cx));
        // A file reloaded in the background leaves the focus where it is.
        place_cursor(&self.editor, at, cx);
        // `set_value` is not an edit the editor reports.
        self.vim_text_replaced();
        self.lsp_synced = false;
        self.bookmarks.replaced();
        self.decorate(cx);
        self.compare_head(std::time::Duration::ZERO, cx);
        self.read_symbols(std::time::Duration::ZERO, cx);
        if self.drawn.is_some() {
            self.draw_svg(cx);
        }
        self.refresh_preview(cx);
    }

    /// Whether the shown work tree file was deleted on disk since it was read. Saving writes
    /// it again.
    pub fn gone(&self) -> bool {
        self.gone
    }

    fn missing(&self, path: &Path) -> bool {
        std::fs::symlink_metadata(self.repo.root().join(path))
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    }

    /// The size and modification time of the work tree file at `path`.
    fn disk_stamp_of(&self, path: &Path) -> Option<(u64, std::time::SystemTime)> {
        let meta = std::fs::metadata(self.repo.root().join(path)).ok()?;
        Some((meta.len(), meta.modified().ok()?))
    }

    /// Shows `to` without touching the history. False, with the error in the status, when its
    /// file cannot be read.
    fn show(&mut self, to: Location, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // A peek belongs to the place it was opened at.
        self.peek = None;
        // A file not shown is read again when asked for.
        let same_file = *self.shown.borrow() == to.path && self.unreadable.is_none();
        if !same_file && self.scratch {
            self.status = "the result editor has no other files".into();
            return false;
        }
        if !same_file {
            // Unsaved edits are restored with the text they were made to, so saving them
            // notices a change made on disk since.
            let read_ahead = self.read_ahead.take().filter(|(path, _)| *path == to.path);
            // A file read from disk now is not read again by the next disk check: restored
            // edits were made to text that may be older.
            let restored = self.unsaved.contains_key(&to.path);
            let read = match (self.unsaved.get(&to.path), read_ahead) {
                (Some(edit), _) => Ok(edit.clone()),
                (None, Some((_, text))) => Ok((text.clone(), text)),
                (None, None) => self
                    .repo
                    .read(self.rev.as_deref(), &to.path)
                    .map(|text| (text.clone(), text)),
            };
            match read {
                Ok((saved, shown)) => {
                    if self.modified(cx) {
                        let edited = self.editor.read(cx).text().to_string();
                        let from = self.shown.borrow().clone();
                        self.unsaved.insert(from, (self.saved.clone(), edited));
                    }
                    self.unsaved.remove(&to.path);
                    self.overwrite = None;
                    self.gone = false;
                    self.disk_stamp = match self.rev {
                        None if !restored => self.disk_stamp_of(&to.path),
                        _ => None,
                    };
                    self.saved = saved;
                    let language = crate::language_for(&to.path, &shown).unwrap_or("text");
                    self.kind = crate::chrome::FileKind::of(&to.path, &self.saved);
                    // Wrapping stops before the text changes and starts after, so the larger
                    // of the two texts is never wrapped.
                    let wrap = wraps(&shown);
                    let was = self.wrapped;
                    self.wrapped = wrap;
                    self.editor.update(cx, |state, cx| {
                        state.set_highlighter(language, cx);
                        if was && !wrap {
                            state.set_soft_wrap(false, window, cx);
                        }
                        state.set_value(shown, window, cx);
                        if wrap && !was {
                            state.set_soft_wrap(true, window, cx);
                        }
                    });
                    self.release_pictures(cx);
                    let unread = self.unreadable.take().is_some();
                    let was = self.shown.replace(to.path.clone());
                    // The server reads the file left from disk again: its unsaved edits are gone.
                    let root = self.server_root(cx);
                    if let Some(root) = root.as_ref().filter(|_| was != to.path || unread) {
                        crate::lsp::showing(root, &to.path, cx);
                        // A file not shown was never given to the server.
                        if !unread {
                            crate::lsp::close(root, &was, cx);
                        }
                    }
                    self.vim_text_replaced();
                    self.lsp_synced = false;
                    self.diagnostics_shown = None;
                    self.bookmarks.replaced();
                    self.decorate(cx);
                    if let Some(root) = root.filter(|_| to.path.is_relative()) {
                        crate::lsp::start(&root, &to.path, cx);
                    }
                    self.refresh_blame(cx);
                    self.read_head(cx);
                    self.forget_symbols();
                    self.read_symbols(std::time::Duration::ZERO, cx);
                    self.read_server_state(cx);
                }
                Err(error) => {
                    self.status = error.to_string();
                    // With no other file to keep, the view names this one and says why.
                    let shown = self.shown.borrow().clone();
                    let none = shown.as_os_str().is_empty();
                    if none || (self.unreadable.is_some() && shown == to.path) {
                        self.show_unreadable(to, &error, window, cx);
                    }
                    return false;
                }
            }
        }
        self.preview_goes_to(&to, !same_file, cx);
        self.place(Position::new(to.line as u32, to.column as u32), window, cx);
        self.location = to;
        // The status line shows where the cursor is.
        self.status.clear();
        if !self.scratch {
            window.set_window_title(&self.title());
        }
        true
    }

    /// Names `to`'s file, which `error` kept from being read as text, and reads its size and
    /// GitHub link off the UI thread.
    fn show_unreadable(
        &mut self,
        to: Location,
        error: &Error,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The status keeps git's words for a file that could not be read; one that is only not
        // text is said by the panel.
        let message = match error.message == NOT_TEXT {
            true => {
                self.status.clear();
                "This file is binary or not UTF-8, so it is not shown.".into()
            }
            false => error.message.clone(),
        };
        self.shown.replace(to.path.clone());
        self.forget_symbols();
        self.gone = false;
        self.disk_stamp = match self.rev {
            None => self.disk_stamp_of(&to.path),
            Some(_) => None,
        };
        self.saved.clear();
        self.kind = Default::default();
        // A picture of the file read before stays until the new one is read. An SVG file is
        // text, so one that is not is no picture.
        let format = (error.message == NOT_TEXT)
            .then(|| picture::format_of(&to.path))
            .flatten()
            .filter(|format| *format != ImageFormat::Svg);
        let kept = self.unreadable.take().and_then(|u| u.picture);
        self.unreadable = Some(Unreadable {
            message,
            size: None,
            link: None,
            picture: kept,
        });
        self.location = to;
        window.set_window_title(&self.title());
        let (repo, rev, path) = (
            self.repo.clone(),
            self.rev.clone(),
            self.location.path.clone(),
        );
        let reading = cx.background_spawn({
            let path = path.clone();
            async move {
                let size = repo.size(rev.as_deref(), &path);
                let link = (path.is_relative())
                    .then(|| repo.permalink(rev.as_deref(), &path, None).ok())
                    .flatten();
                let bytes = format
                    .filter(|_| size.is_some_and(|size| size <= picture::LIMIT))
                    .and_then(|format| {
                        let bytes = repo.read_bytes(rev.as_deref(), &path).ok()?;
                        Some((format, bytes))
                    });
                (size, link.map(|link| link.url), bytes)
            }
        });
        cx.spawn(async move |this, cx| {
            let (size, link, bytes) = reading.await;
            let _ = this.update(cx, |this, cx| {
                if *this.shown.borrow() != path {
                    return;
                }
                let picture = bytes.map(|(format, bytes)| Picture::new(format, bytes, cx));
                let Some(unreadable) = &mut this.unreadable else {
                    return;
                };
                unreadable.size = size;
                unreadable.link = link;
                if format.is_some() && size.is_some_and(|size| size > picture::LIMIT) {
                    unreadable.message = "This image is over 20 MB, so it is not shown.".into();
                }
                if let Some(old) = std::mem::replace(&mut unreadable.picture, picture) {
                    old.release(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Frees the decoded forms of the images the view draws.
    fn release_pictures(&mut self, cx: &mut App) {
        let unread = self.unreadable.as_mut().and_then(|u| u.picture.take());
        for picture in unread.into_iter().chain(self.drawn.take()) {
            picture.release(cx);
        }
    }

    /// Draws the SVG file's shown text in the editor's place.
    fn draw_svg(&mut self, cx: &mut App) {
        let text = self.editor.read(cx).text().to_string();
        let picture = Picture::new(ImageFormat::Svg, text.into_bytes(), cx);
        if let Some(old) = self.drawn.replace(picture) {
            old.release(cx);
        }
    }

    /// Shows the SVG file as an image, or as its text again.
    pub fn toggle_image(&mut self, cx: &mut Context<Self>) {
        match self.drawn.take() {
            Some(picture) => picture.release(cx),
            None => self.draw_svg(cx),
        }
        cx.notify();
    }

    /// The panel in the editor's place for a file not shown: why, its size, and where else to
    /// see it. It holds the editor's focus, so the view's keys work.
    fn unreadable_panel(
        &self,
        unreadable: &Unreadable,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let drawn = unreadable
            .picture
            .as_ref()
            .map(|picture| picture.draw(window, cx));
        let muted = cx.theme().muted_foreground;
        let path = self.location.path.clone();
        v_flex()
            .debug_selector(|| "unreadable".into())
            .track_focus(&self.editor.focus_handle(cx))
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .px_4()
            .map(|panel| match drawn {
                // The picture says its own size.
                Some(drawn) => panel.child(div().flex_1().min_h_0().w_full().child(drawn)),
                None => panel
                    .child(unreadable.message.clone())
                    .children(unreadable.size.map(|size| {
                        div()
                            .text_color(muted)
                            .child(crate::chrome::size_text(size))
                    })),
            })
            .child(
                h_flex()
                    .flex_none()
                    .pb_2()
                    .gap_2()
                    .children(unreadable.link.clone().map(|url| {
                        Button::new("unreadable-github")
                            .small()
                            .label("Open in GitHub")
                            .on_click(move |_, _, cx| cx.open_url(&url))
                    }))
                    .when(path.is_relative(), |buttons| {
                        buttons.child(
                            Button::new("unreadable-reveal")
                                .small()
                                .label("Show in Tree")
                                .on_click(move |_, window, cx| {
                                    let reveal = crate::RevealPath {
                                        path: path.clone(),
                                        dir: false,
                                    };
                                    window.dispatch_action(Box::new(reveal), cx);
                                }),
                        )
                    }),
            )
    }

    /// What the picker fills in `line`: the search everywhere's text, or the identifier whose
    /// references are listed.
    pub fn picker_fills(&self, line: &str) -> Vec<std::ops::Range<usize>> {
        match self.found_word {
            _ if self.is_replacing() => {
                detente_core::replace::places(line, &self.found_query, self.matching)
            }
            true => word_matches(line, &self.found_query),
            false => matches_in(line, &self.found_query),
        }
    }

    /// Where the cursor is, as the status line shows it: `Ln 4, Col 9`, and how many
    /// characters (or lines) are selected.
    pub fn position_text(&self, cx: &App) -> String {
        let editor = self.editor.read(cx);
        // In vim's visual modes the cursor is on the selection's last character, where the
        // editor's is after it.
        let (line, column) = match self.vim.visual {
            Some(visual) => Self::line_column(editor.text(), visual.head),
            None => {
                let at = editor.cursor_position();
                (at.line as usize, at.character as usize)
            }
        };
        let mut text = format!("Ln {}, Col {}", self.first_line + line + 1, column + 1);
        let range = editor.selected_range();
        let rope = editor.text();
        let whole = range.end <= rope.len()
            && rope.is_char_boundary(range.start)
            && rope.is_char_boundary(range.end);
        if !range.is_empty() && whole {
            // Read from the rope: this runs on every frame.
            let (mut chars, mut breaks, mut last) = (0, 0, None);
            for c in rope.slice(range).chars() {
                chars += 1;
                breaks += usize::from(c == '\n');
                last = Some(c);
            }
            // Whole lines end with their line break, which starts no line.
            let lines = breaks + 1 - usize::from(last == Some('\n'));
            text.push_str(&match (breaks, lines) {
                (0, _) => format!(" ({chars} selected)"),
                (_, 1) => " (1 line selected)".into(),
                (_, n) => format!(" ({n} lines selected)"),
            });
        }
        text
    }

    /// The line and the column in characters (both from 0) of byte `at` of the shown text.
    fn line_column(rope: &Rope, at: usize) -> (usize, usize) {
        let point = rope.offset_to_point(at.min(rope.len()));
        let start = rope.line_start_offset(point.row);
        let column = rope.slice(start..start + point.column).chars().count();
        (point.row, column)
    }

    /// The cursor's location in the shown file.
    pub(crate) fn here(&self, cx: &App) -> Location {
        let at = self.editor.read(cx).cursor_position();
        Location {
            path: self.location.path.clone(),
            line: at.line as usize,
            column: at.character as usize,
        }
    }

    /// Shows the shown file at `to`, where it was moved.
    pub(crate) fn show_moved(&mut self, to: Location, window: &mut Window, cx: &mut Context<Self>) {
        self.show(to, window, cx);
    }

    /// Goes to `to`, remembering the cursor's location to go back to.
    pub fn navigate(&mut self, to: Location, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.here(cx);
        if self.show(to, window, cx) {
            self.back.push(here);
            self.forward.clear();
        }
    }

    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(to) = self.back.last().cloned() {
            let here = self.here(cx);
            if self.show(to, window, cx) {
                self.back.pop();
                self.forward.push(here);
            }
        }
    }

    pub fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(to) = self.forward.last().cloned() {
            let here = self.here(cx);
            if self.show(to, window, cx) {
                self.forward.pop();
                self.back.push(here);
            }
        }
    }
}

/// The byte of `text` at `line` and `column` (from 0, in characters), clamped to the text and
/// to the line's end.
pub fn offset_at(text: &str, line: usize, column: usize) -> usize {
    let start = match line {
        0 => 0,
        n => match text.match_indices('\n').nth(n - 1) {
            Some((i, _)) => i + 1,
            None => return text.len(),
        },
    };
    let rest = &text[start..];
    let end = rest.find('\n').unwrap_or(rest.len());
    // Past the line's end is before its line break, `\r\n` as one.
    let end = end - usize::from(rest[..end].ends_with('\r'));
    start
        + rest[..end]
            .char_indices()
            .nth(column)
            .map_or(end, |(i, _)| i)
}

/// Puts `editor`'s cursor at `at` without moving the focus, which
/// `text` with the line breaks of `saved`: when every `\n` there follows a `\r`, each lone `\n`
/// of `text`, as Enter types one, becomes `\r\n`. A file with mixed endings, or none, is left as
/// typed.
fn keep_crlf(saved: &str, text: String) -> String {
    let crlf = saved.matches("\r\n").count();
    if crlf == 0 || crlf != saved.matches('\n').count() {
        return text;
    }
    let mut kept = String::with_capacity(text.len());
    let mut previous = None;
    for c in text.chars() {
        if c == '\n' && previous != Some('\r') {
            kept.push('\r');
        }
        kept.push(c);
        previous = Some(c);
    }
    kept
}

/// `InputState::set_cursor_position` takes: a box the user is typing in, or the picker, keeps
/// it.
impl CodeView {
    /// Takes the next step of [`CodeView::settling`], one a frame, while the cursor is where
    /// the last one left it: a move made meanwhile (`'A` then its first non-blank, a macro's
    /// next key) stays. Without the focus: the picker, going on to its choices, keeps it.
    pub fn settle_cursor(&mut self, cx: &mut Context<Self>) {
        let Some((left, mut steps)) = self.settling.take() else {
            return;
        };
        if steps.is_empty() || self.editor.read(cx).cursor_position() != left {
            return;
        }
        place_cursor(&self.editor, steps.remove(0), cx);
        if !steps.is_empty() {
            self.settling = Some((self.editor.read(cx).cursor_position(), steps));
        }
    }
}

fn place_cursor(editor: &Entity<EditorState>, at: Position, cx: &mut App) {
    editor.update(cx, |state, cx| {
        let text = state.value();
        let offset = offset_at(&text, at.line as usize, at.character as usize);
        state.set_selected_range_with_direction(offset..offset, false, cx);
    });
}

/// Shows a definition the editor follows, or a picker when `found` has several: in `view`,
/// after the editor's update ends.
fn follow(
    view: WeakEntity<CodeView>,
    found: &[Location],
    params: &ShowDocumentParams,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(path) = path_of(&params.uri) else {
        return false;
    };
    let at = params.selection.map(|r| r.start).unwrap_or_default();
    let to = Location {
        path,
        line: at.line as usize,
        column: at.character as usize,
    };
    let choices = if found.len() > 1 && found.first() == Some(&to) {
        found.to_vec()
    } else {
        Vec::new()
    };
    window.defer(cx, move |window, cx| {
        let _ = view.update(cx, |view, cx| {
            if choices.is_empty() {
                view.navigate(to, window, cx);
            } else {
                view.choose(choices, window, cx);
            }
            cx.notify();
        });
    });
    true
}

/// The box a search everywhere is typed in: typing searches, enter opens the highlighted result.
/// The search everywhere's heading: how many file names matched, and how many lines in how
/// many files, with a `+` when there were more than the `limit` kept.
pub fn find_summary(names: usize, lines: usize, in_files: usize, limit: usize) -> String {
    let count = |n: usize, one: &str| {
        let more = if n >= limit { "+" } else { "" };
        match n {
            1 => format!("1 {one}"),
            n => format!("{n}{more} {one}s"),
        }
    };
    let lines = (lines > 0).then(|| match in_files {
        1 => format!("{} in 1 file", count(lines, "line")),
        n => format!("{} in {n} files", count(lines, "line")),
    });
    let names = (names > 0).then(|| format!("{} named", count(names, "file")));
    match (names, lines) {
        (Some(names), Some(lines)) => format!("{names}, {lines}"),
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => "No matches".into(),
    }
}

/// The bytes of `line` that a search everywhere for `query` found: as typed, case ignored
/// unless `query` has an uppercase letter.
/// The bytes of `line` holding the identifier `name` as a whole word, as typed.
pub fn word_matches(line: &str, name: &str) -> Vec<std::ops::Range<usize>> {
    if name.is_empty() {
        return Vec::new();
    }
    let word = detente_core::navigate::is_word;
    line.match_indices(name)
        .map(|(i, _)| i..i + name.len())
        .filter(|r| {
            !line[..r.start].chars().next_back().is_some_and(word)
                && !line[r.end..].chars().next().is_some_and(word)
        })
        .collect()
}

pub fn matches_in(line: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    let query = query.trim();
    if query.chars().count() < 2 {
        return Vec::new();
    }
    let smart = !query.chars().any(char::is_uppercase);
    let (hay, needle) = match smart {
        true => (line.to_lowercase(), query.to_lowercase()),
        false => (line.to_owned(), query.to_owned()),
    };
    // Lowercasing can change lengths; then the bytes would not line up.
    if hay.len() != line.len() {
        return Vec::new();
    }
    hay.match_indices(&needle)
        .map(|(i, m)| i..i + m.len())
        .filter(|r| line.is_char_boundary(r.start) && line.is_char_boundary(r.end))
        .collect()
}

/// What the picker's box searches for across the repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Search {
    /// Files by path, and lines (`FindEverywhere`).
    Text,
    /// Declarations (`GoToSymbol`).
    Symbols,
    /// Lines, to replace the text in them (`ReplaceEverywhere`).
    Replace,
}

fn find_box(window: &mut Window, cx: &mut Context<CodeView>) -> Entity<InputState> {
    let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find files and text"));
    cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
        if !this.finding {
            return;
        }
        match event {
            InputEvent::Change => this.find_run(window, cx),
            InputEvent::PressEnter { .. } => this.find_pick(window, cx),
            _ => {}
        }
    })
    .detach();
    input
}

/// The box a line number is typed in, entered with enter.
fn line_box(window: &mut Window, cx: &mut Context<CodeView>) -> Entity<InputState> {
    let input = cx.new(|cx| InputState::new(window, cx).placeholder("LINE or LINE:COLUMN"));
    cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
        if let InputEvent::PressEnter { .. } = event {
            this.go_to_line_entered(window, cx);
        }
    })
    .detach();
    input
}

/// The 0-based line and column `typed` names: `LINE` or `LINE:COLUMN`, counted from 1, after
/// an optional `:` as vim takes it.
pub fn line_target(typed: &str) -> Option<(usize, usize)> {
    let typed = typed.trim();
    let typed = typed.strip_prefix(':').unwrap_or(typed);
    let (line, column) = match typed.split_once(':') {
        Some((line, column)) => (line, Some(column)),
        None => (typed, None),
    };
    let from_one = |n: &str| n.trim().parse::<usize>().ok()?.checked_sub(1);
    let column = match column {
        Some(column) => from_one(column)?,
        None => 0,
    };
    Some((from_one(line)?, column))
}

/// The number shown beside line `number` (from 1) with the `relative_line_numbers` setting:
/// its distance from `cursor`'s line (from 1), which shows its own number, as vim's `number`
/// with `relativenumber`.
pub fn relative_number(number: usize, cursor: usize) -> usize {
    match number == cursor {
        true => number,
        false => number.abs_diff(cursor),
    }
}

impl Render for CodeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.vim_paint_block(cx);
        self.vim_paint_matches(cx);
        let theme = cx.theme();
        let (bg, fg, border, muted, info) = (
            theme.background,
            theme.foreground,
            theme.border,
            theme.muted_foreground,
            theme.info,
        );
        let modified = self.modified(cx);
        self.vim_sync(cx);
        let normal = self.vim_normal(cx);
        let block = self.vim_block(cx);
        let read_only = self.read_only().is_some();
        let outside = self.outside().is_some();
        let relative = crate::settings::settings(cx).relative_line_numbers;
        // The numbers are painted over the editor's own when they are not its own.
        let painted = relative || self.first_line > 0;
        let number_gap = px(NUMBER_GAP) + self.extra_digits_width(window, cx);
        let mode = self.vim_mode(cx);
        let problem = self.problem(cx);
        let (errors, warnings) = self.problem_counts(cx);
        let server = self.server_chip(cx);
        let contexts = self.key_contexts(cx);
        let scratch = self.scratch;
        let view = crate::vim::handlers(v_flex(), cx)
            .size_full()
            .bg(bg)
            .text_color(fg)
            .key_context(contexts.as_str())
            .on_action(cx.listener(|this, _: &crate::ToggleWrap, window, cx| {
                this.toggle_wrap(window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::GoToLine, window, cx| {
                this.go_to_line_start(window, cx);
            }))
            .when(!scratch, |d| {
                d.on_action(cx.listener(|this, _: &crate::ToggleBlame, _, cx| {
                    this.toggle_blame(cx);
                }))
                .on_action(cx.listener(
                    |this, _: &crate::TogglePreview, _, cx| {
                        this.toggle_preview(cx);
                    },
                ))
            })
            .on_action(cx.listener(|this, _: &Save, window, cx| {
                match this.scratch {
                    true => window.dispatch_action(Box::new(crate::ApplyEdit), cx),
                    false => this.save(window, cx),
                }
                cx.notify();
            }));
        // The result editor leaves going elsewhere to the view holding it.
        let view = match scratch {
            true => view,
            false => self.navigation(view, cx),
        };
        let picker =
            (!self.choices.is_empty() || self.finding).then(|| self.picker(cx).into_any_element());
        let unreadable = self
            .unreadable
            .as_ref()
            .map(|unreadable| {
                self.unreadable_panel(unreadable, window, cx)
                    .into_any_element()
            })
            .or_else(|| {
                let drawn = self.drawn.as_ref()?;
                Some(
                    div()
                        .debug_selector(|| "drawn".into())
                        .track_focus(&self.editor.focus_handle(cx))
                        .size_full()
                        .child(drawn.draw(window, cx))
                        .into_any_element(),
                )
            })
            .or_else(|| Some(self.draw_preview(self.preview.as_ref()?, cx)));
        let shown = unreadable.is_none();
        let blame = self.blame_column(cx);
        let editor = Editor::new(&self.editor)
            // Painted numbers go over the editor's own, made clear.
            .when(painted, |editor| {
                let clear = gpui::transparent_black();
                editor.gutter_style(
                    GutterStyle::default()
                        .with_gap(number_gap)
                        .with_line_number_color(clear)
                        .with_active_line_number_color(clear),
                )
            })
            .h(gpui::relative(1.0))
            // In vim's normal mode keys are commands, not text.
            .readonly(read_only || normal)
            .context_menu({
                let editor = self.editor.clone();
                let work_tree = !read_only && !scratch;
                move |menu, _, cx| {
                    let can = editor.read(cx).context_menu_capabilities();
                    let menu = gpui::component::input::default_context_menu(menu, can);
                    let menu = match work_tree {
                        true => menu
                            .separator()
                            .menu("Rename Symbol...", Box::new(crate::Rename))
                            .menu("Code Actions...", Box::new(crate::CodeActions))
                            .menu("Format Document", Box::new(crate::FormatDocument)),
                        false => menu,
                    };
                    match scratch || outside {
                        true => menu,
                        false => menu
                            .separator()
                            .menu("Blame", Box::new(crate::ToggleBlame))
                            .menu("File History...", Box::new(crate::FileHistory))
                            .menu("Open in GitHub", Box::new(crate::OpenInGitHub)),
                    }
                }
            });
        let view = view.when(self.marks_changes(), |d| {
            d.on_action(cx.listener(|this, _: &crate::NextChange, window, cx| {
                this.step_change(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::PreviousChange, window, cx| {
                this.step_change(false, window, cx);
            }))
        });
        view.when(!scratch, |d| d.child(self.header(modified, cx)))
            .child(
                div()
                    .debug_selector(|| "code-body".into())
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .map(|body| match unreadable {
                        Some(panel) => body.child(panel),
                        None => body
                            .child(
                                h_flex()
                                    .size_full()
                                    .children(blame)
                                    .child(div().flex_1().min_w_0().h_full().child(editor)),
                            )
                            .child(self.paint_badges(cx))
                            .child(self.paint_notes(cx))
                            .child(self.paint_changes(cx))
                            .when(painted, |d| d.child(self.paint_numbers(relative, cx)))
                            .child(self.paint_block_cursor(block, cx))
                            .children(self.peek_panel(cx))
                            .children(self.change_panel(cx)),
                    })
                    .children(picker),
            )
            .children(
                self.vim_search_prompt()
                    .map(|prompt| div().px_2().border_t_1().border_color(border).child(prompt)),
            )
            .children(
                self.line_prompt()
                    .map(|prompt| div().px_2().border_t_1().border_color(border).child(prompt)),
            )
            .children(
                self.rename_prompt()
                    .map(|prompt| div().px_2().border_t_1().border_color(border).child(prompt)),
            )
            .children(problem.map(|problem| {
                let (label, color) = severity(problem.severity, cx);
                let source = problem
                    .source
                    .as_ref()
                    .map(|s| format!(" ({s})"))
                    .unwrap_or_default();
                h_flex()
                    .px_2()
                    .py_1()
                    .gap_2()
                    .items_start()
                    .border_t_1()
                    .border_color(border)
                    .child(div().flex_none().text_color(color).child(label))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(format!("{}{source}", problem.message)),
                    )
            }))
            .child(
                crate::chrome::status_bar(cx)
                    .child(div().min_w_0().truncate().child(match mode {
                        Some(mode) => format!("{mode}  {}", self.status),
                        None => self.status.clone(),
                    }))
                    .children(self.searching.as_ref().map(|name| {
                        div()
                            .flex_none()
                            .text_color(info)
                            .child(format!("searching for {name}..."))
                    }))
                    .child({
                        let plural = |n: usize, what: &str| match n {
                            1 => format!("1 {what}"),
                            n => format!("{n} {what}s"),
                        };
                        let (danger, warning) = (cx.theme().danger, cx.theme().warning);
                        let place = h_flex()
                            .gap_3()
                            .children(server)
                            .when(errors > 0, |d| {
                                d.child(div().text_color(danger).child(plural(errors, "error")))
                            })
                            .when(warnings > 0, |d| {
                                d.child(
                                    div().text_color(warning).child(plural(warnings, "warning")),
                                )
                            })
                            .when(shown, |d| {
                                d.child(
                                    div()
                                        .id("cursor-position")
                                        .text_color(muted)
                                        .cursor_pointer()
                                        .hover(|d| d.text_color(fg))
                                        .child(self.position_text(cx))
                                        .tooltip(|window, cx| {
                                            gpui::component::tooltip::Tooltip::new("Go to Line")
                                                .build(window, cx)
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.go_to_line_start(window, cx)
                                        })),
                                )
                            });
                        crate::chrome::status_end(place, self.kind, cx)
                    }),
            )
    }
}

impl CodeView {
    /// The actions that go elsewhere: back and forward, references, definitions, problems,
    /// and the pickers.
    fn navigation(&self, view: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        view
            // With nothing to go back or forward to in the view, the workspace goes to the view
            // shown before (NAVIGA-3).
            .on_action(cx.listener(|this, _: &GoBack, window, cx| {
                if this.back.is_empty() {
                    if let Some(back) = this.came_from.clone() {
                        let here = window.window_handle();
                        cx.defer(move |cx| back(here, cx));
                        return;
                    }
                    cx.propagate();
                }
                this.go_back(window, cx);
                cx.notify();
            }))
            // Opened from another window, mouse button 4 goes back to it as the keys do; in a
            // workspace the workspace sends the buttons.
            .when(self.came_from.is_some(), |d| {
                d.on_mouse_down(
                    gpui::MouseButton::Navigate(gpui::NavigationDirection::Back),
                    |_, window, cx| window.dispatch_action(Box::new(GoBack), cx),
                )
                .on_mouse_down(
                    gpui::MouseButton::Navigate(gpui::NavigationDirection::Forward),
                    |_, window, cx| window.dispatch_action(Box::new(GoForward), cx),
                )
            })
            .on_action(cx.listener(|this, _: &GoToImplementation, window, cx| {
                this.find(Ask::Implementations, window, cx);
            }))
            .on_action(cx.listener(|this, _: &GoToTypeDefinition, window, cx| {
                this.find(Ask::TypeDefinitions, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowCallers, window, cx| {
                this.find(Ask::Callers, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FindReferences, window, cx| {
                this.find_references(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::PeekDefinition, window, cx| {
                this.peek_definition(window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::Problems, window, cx| {
                this.show_problems(window, cx);
            }))
            .when(self.server.is_some(), |d| {
                d.on_action(
                    cx.listener(|this, _: &crate::RestartLanguageServer, _, cx| {
                        this.restart_server(cx);
                    }),
                )
            })
            .on_action(cx.listener(|this, _: &FindEverywhere, window, cx| {
                this.find_start(window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::GoToSymbol, window, cx| {
                this.symbols_start(window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &crate::ReplaceEverywhere, window, cx| {
                    this.replace_start(window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &crate::Rename, window, cx| {
                this.rename_start(window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::FormatDocument, window, cx| {
                this.format_document(window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::CodeActions, window, cx| {
                this.code_actions_start(window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::Outline, window, cx| {
                this.outline_start(window, cx);
            }))
            .on_action(cx.listener(|this, _: &GoForward, window, cx| {
                if this.forward.is_empty() {
                    cx.propagate();
                }
                this.go_forward(window, cx);
                cx.notify();
            }))
    }

    /// The path, an unsaved-edits dot, and the revision.
    fn header(&self, modified: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        h_flex()
            .h(px(28.))
            .gap_2()
            .px_3()
            .border_b_1()
            .border_color(border)
            .map(|header| match self.outside() {
                // Not in the tree, so named in full with nothing to click.
                Some(path) => header.child(
                    div()
                        .debug_selector(|| "outside-path".into())
                        .min_w_0()
                        .truncate()
                        .child(match log_of(path) {
                            Some(check) => format!("Log of check {check}"),
                            None => path.display().to_string(),
                        }),
                ),
                None => header.child(crate::chrome::breadcrumb(
                    self.repo.root(),
                    &self.location.path,
                    cx,
                )),
            })
            .child(self.symbol_path(cx))
            .when(modified, |d| {
                d.child(
                    div()
                        .id("modified")
                        .flex_none()
                        .size(px(7.))
                        .rounded_full()
                        .bg(muted)
                        .tooltip(|window, cx| {
                            gpui::component::tooltip::Tooltip::new("Unsaved edits")
                                .build(window, cx)
                        }),
                )
            })
            .child(div().flex_1())
            .when(
                self.unreadable.is_none()
                    && picture::format_of(&self.location.path) == Some(ImageFormat::Svg),
                |d| {
                    d.child(
                        Button::new("show-image")
                            .ghost()
                            .xsmall()
                            .label(match self.drawn {
                                Some(_) => "Show Text",
                                None => "Show Image",
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_image(cx))),
                    )
                },
            )
            .when(self.has_preview(), |d| {
                d.child(
                    Button::new("show-preview")
                        .debug_selector(|| "show-preview".into())
                        .ghost()
                        .xsmall()
                        .label(match self.previewing() {
                            true => "Show Text",
                            false => "Preview",
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_preview(cx))),
                )
            })
            .when(self.gone, |d| {
                d.child(crate::chrome::chip("deleted", cx.theme().danger))
            })
            .child(crate::chrome::chip(
                match self.outside() {
                    Some(_) => "read-only".into(),
                    None => self
                        .rev
                        .as_deref()
                        .map_or("work tree".into(), crate::short_rev),
                },
                muted,
            ))
    }
}

/// How a diagnostic's severity is named and colored.
fn severity(severity: DiagnosticSeverity, cx: &App) -> (&'static str, Hsla) {
    let theme = cx.theme();
    match severity {
        DiagnosticSeverity::Error => ("error", theme.danger),
        DiagnosticSeverity::Warning => ("warning", theme.warning),
        DiagnosticSeverity::Info => ("info", theme.info),
        DiagnosticSeverity::Hint => ("hint", theme.muted_foreground),
    }
}

/// Opens a window on `location` in revision `rev` of `repo`.
pub fn open(
    repo: Repo,
    rev: Option<String>,
    location: Location,
    cx: &mut App,
) -> Task<anyhow::Result<(gpui::AnyWindowHandle, Entity<CodeView>)>> {
    open_choices(repo, rev, vec![location], cx)
}

/// Opens a window on the first of `choices`, with a picker when there are several.
pub fn open_choices(
    repo: Repo,
    rev: Option<String>,
    mut choices: Vec<Location>,
    cx: &mut App,
) -> Task<anyhow::Result<(gpui::AnyWindowHandle, Entity<CodeView>)>> {
    let Some(first) = choices.first().cloned() else {
        return Task::ready(Err(anyhow::anyhow!("no location to show")));
    };
    if choices.len() < 2 {
        choices.clear();
    }
    crate::open_window("detente", cx, move |window, cx| {
        let mut code = CodeView::new(repo, rev, first, window, cx);
        if !choices.is_empty() {
            code.choose(choices, window, cx);
        }
        let this = cx.entity().downgrade();
        let saving = this.clone();
        crate::guard::watch(
            window,
            cx,
            move |cx| crate::guard::Loss {
                files: this
                    .read_with(cx, |code, cx| code.has_unsaved(cx))
                    .unwrap_or(false),
                text: false,
            },
            move |window, cx| {
                saving
                    .update(cx, |code, cx| code.save_all(window, cx))
                    .unwrap_or(Ok(()))
            },
        );
        code
    })
}

#[cfg(test)]
mod tests {
    use super::{Path, PathBuf, block_char, keep_crlf, path_of, uri};

    #[test]
    fn crlf_files_keep_their_line_breaks() {
        let kept = |saved: &str, text: &str| keep_crlf(saved, text.to_owned());
        assert_eq!(kept("a\r\nb\r\n", "a\r\nx\nb\r\n"), "a\r\nx\r\nb\r\n");
        assert_eq!(kept("a\r\n", "\n\n"), "\r\n\r\n");
        assert_eq!(kept("a\nb\n", "a\nx\nb\n"), "a\nx\nb\n", "LF stays");
        assert_eq!(kept("a\r\nb\n", "a\nb\n"), "a\nb\n", "mixed is left alone");
        assert_eq!(kept("a", "a\nb"), "a\nb", "no line break to follow");
    }

    #[test]
    fn uris_keep_any_path() {
        for path in ["src/a.rs", "a b/[id].tsx", "caf\u{e9}/x%y.rs", "#q?.rs"] {
            let made = uri(Path::new(path)).unwrap();
            assert_eq!(path_of(&made), Some(PathBuf::from(path)), "{made:?}");
        }
        assert_eq!(uri(Path::new("a b")).unwrap().as_str(), "detente:///a%20b");
    }

    fn block_char_in(text: &str, at: usize) -> Option<Option<char>> {
        block_char(&ropey::Rope::from_str(text), at)
    }

    #[test]
    fn the_block_covers_the_character_at_the_cursor() {
        assert_eq!(block_char_in("héllo", 0), Some(Some('h')));
        assert_eq!(block_char_in("héllo", 1), Some(Some('é')));
        assert_eq!(block_char_in("héllo", 2), None, "inside a character");
        assert_eq!(block_char_in("héllo", 3), Some(Some('l')));
        // A line's end and an empty line get a block as wide as a space.
        assert_eq!(block_char_in("ab\ncd", 2), Some(None));
        assert_eq!(block_char_in("ab\r\ncd", 2), Some(None));
        assert_eq!(block_char_in("ab", 2), Some(None));
        assert_eq!(block_char_in("", 0), Some(None));
        assert_eq!(block_char_in("ab", 3), None, "past the end");
    }

    #[test]
    fn places_read_from_the_rope_match_the_texts() {
        let texts = ["", "a", "héllo\nwörld\n", "ab\r\ncd\n\nef", "\n\n"];
        for text in texts {
            let rope = ropey::Rope::from_str(text);
            let ends = text.char_indices().map(|(i, _)| i).chain([text.len()]);
            for at in ends.clone() {
                assert_eq!(
                    super::CodeView::line_column(&rope, at),
                    detente_core::vim::line_column(text, at),
                    "{text:?} at {at}"
                );
                for anchor in ends.clone() {
                    for line in [false, true] {
                        assert_eq!(
                            crate::vim::visual_range(&rope, anchor, at, line),
                            detente_core::vim::visual_range(text, anchor, at, line),
                            "{text:?} from {anchor} to {at}, lines {line}"
                        );
                    }
                }
            }
        }
    }
}
