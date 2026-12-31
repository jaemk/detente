//! The code view (NAVIGA-1, NAVIGA-3, NAVIGA-8, NAVIGA-9): one file of a revision in an
//! editor, with go to definition by secondary-click or F12 and back/forward history. Files of
//! the work tree are editable and saved with secondary-s; other revisions are read-only.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::str::FromStr;
use std::sync::Arc;

use detente_core::command::{Columns, Lines, Owner, Style};
use detente_core::git::{Error, NOT_TEXT, Repo};
use detente_core::line_shift::{Trail, Version};
use detente_core::matching::{Matcher, Matching};
use detente_core::navigate::{Declared, Location, word_at};
use detente_core::replace::keep_crlf;
use detente_core::unsent::Unsent;
use detente_core::within::Within;

use gpui::base::input::RopeExt;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{
    self, DefinitionProvider, Editor, EditorState, GutterDecoration, GutterDecorationCollection,
    GutterStyle, Input, InputEvent, InputState, LineDecoration, LineDecorationProvider,
    OverviewRulerDecoration, OverviewRulerDecorationCollection, OverviewRulerLane, Position,
    RangeDecoration, RangeDecorationCollection, RangeDecorationStyle, Rope, SpacerProvider,
    TabSize,
};
use gpui::component::{ActiveTheme, Sizable, StyledExt, h_flex, v_flex};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, Hsla, ImageFormat, Task, WeakEntity, Window, div,
    prelude::*, px,
};
use lsp_types::{LocationLink, Range, ShowDocumentParams, Uri};

mod changes;
mod choices;
pub mod find;
pub mod history;
mod invisible;
mod job_log;
mod lines;
mod notes;
pub(crate) mod occurrences;
pub(crate) mod on_disk;
mod place;
mod preview;
mod problems;
pub mod refactor;
pub mod replace;
pub(crate) mod results;
pub(crate) mod server;
mod symbols;
use place::Landing;
pub use place::Visited;
pub(crate) use place::{GoBeside, SearchLeft};
pub use symbols::RunTestAt;

use crate::chrome::path_text;
use crate::find_bar::Part;
use crate::lsp::{Ask, ByName, found_by};
use crate::peek::Peek;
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
    found: Rc<RefCell<Defined>>,
    /// Whether the user asked for it, by a key or the menu: the editor asks at each move of the
    /// mouse, and each press of the key for shortcuts, too.
    asked: Rc<Cell<bool>>,
    /// The name such a move found nothing for, and when.
    without: Rc<RefCell<Option<(Name, std::time::Instant)>>>,
    /// The view, told while a search runs and when it finds nothing.
    view: WeakEntity<CodeView>,
}

/// A name in a text: its file, where it starts, itself, and how long the text is.
type Name = (PathBuf, usize, String, usize);

/// How long the mouse stays on a name before its definition is looked for.
const HOVER_DELAY: std::time::Duration = std::time::Duration::from_millis(150);

/// How long a name without a definition under the mouse is not asked about again.
const WITHOUT_LASTS: std::time::Duration = std::time::Duration::from_secs(5);

/// What the last request for a definition found.
#[derive(Default)]
struct Defined {
    name: String,
    by_name: Option<ByName>,
    /// The candidates, ranked.
    places: Vec<Location>,
}

impl DefinitionProvider for Definitions {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Vec<LocationLink>>> {
        let rope = text;
        let text = text.to_string();
        // An address, or a ticket, leads to its page.
        let tickets = crate::links::tickets();
        if let Some((range, page)) = detente_core::links::page_at(&text, offset, &tickets) {
            let link = Uri::from_str(&page).map(|target_uri| LocationLink {
                origin_selection_range: Some(Range::new(
                    rope.offset_to_position(range.start),
                    rope.offset_to_position(range.end),
                )),
                target_uri,
                target_range: Range::default(),
                target_selection_range: Range::default(),
            });
            return Task::ready(Ok(link.into_iter().collect()));
        }
        let asked = self.asked.take();
        let Some((range, name)) = word_at(&text, offset) else {
            return Task::ready(Ok(Vec::new()));
        };
        let name = name.to_owned();
        let (repo, rev, here) = (
            self.repo.clone(),
            self.rev.clone(),
            self.path.borrow().clone(),
        );
        let hovered = (here.clone(), range.start, name.clone(), text.len());
        if !asked {
            let now = cx.background_executor().now();
            let without = self.without.borrow();
            let known = without.as_ref().is_some_and(|(name, at)| {
                *name == hovered && now.duration_since(*at) < WITHOUT_LASTS
            });
            if known || !occurrences::is_name(&name) {
                return Task::ready(Ok(Vec::new()));
            }
        }
        // The language server that reads the revision answers first (NAVIGA-8).
        let root = crate::hidden::root(&repo, rev.as_deref(), cx);
        let client = crate::lsp::reading(root.as_deref(), &here, cx);
        let file = here.clone();
        let query = name.clone();
        let search = async move {
            let asked = client.and_then(|client| {
                crate::lsp::ask(&client, Ask::Definitions, &file, &text, offset)
            });
            let found = match asked {
                Ok(found) => Ok((None, found)),
                Err(why) => (repo.definitions(rev.as_deref(), &query)).map(|f| (Some(why), f)),
            };
            let read = match &found {
                Ok((_, found)) => read_outside(found),
                Err(_) => None,
            };
            (found, read)
        };
        let shared = self.found.clone();
        let view = self.view.clone();
        if !asked {
            let without = self.without.clone();
            // Dropped once the mouse moves on, which the view does not say.
            return cx.spawn(async move |cx| {
                cx.background_executor().timer(HOVER_DELAY).await;
                let (found, read) = cx.background_executor().spawn(search).await;
                let (by_name, mut places) = found.map_err(anyhow::Error::msg)?;
                if places.is_empty() {
                    let now = cx.background_executor().now();
                    *without.borrow_mut() = Some((hovered, now));
                    return Ok(Vec::new());
                }
                let _ = view.update(cx, |view, cx| {
                    view.read_ahead = read;
                    if by_name.is_some() {
                        view.kept_edits(cx).follow(&mut places);
                    }
                });
                Ok(ranked(places, &here, name, by_name, &shared))
            });
        }
        let search = cx.background_spawn(search);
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
            let (mut found, read) = search.await;
            let current = view
                .update(cx, |view, cx| {
                    if let Ok((Some(_), places)) = &mut found {
                        view.kept_edits(cx).follow(places);
                    }
                    let current = view.search_id == id;
                    if current {
                        view.searching = None;
                        view.read_ahead = read;
                        match &found {
                            // An empty answer from the server: defined outside the work tree only.
                            Ok((None, f)) if f.is_empty() => {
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
                (true, Ok((by_name, places))) => Ok(ranked(places, &here, name, by_name, &shared)),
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

/// The definitions `places` of `name` as links, those in the file `here` first, kept in `shared`
/// for when one is followed.
fn ranked(
    mut places: Vec<Location>,
    here: &Path,
    name: String,
    by_name: Option<ByName>,
    shared: &RefCell<Defined>,
) -> Vec<LocationLink> {
    places.sort_by_key(|l| l.path != here);
    *shared.borrow_mut() = Defined {
        name,
        by_name,
        places: places.clone(),
    };
    links(places)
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
    /// Unique within the app.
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

/// How many files and how many lines a search everywhere lists at most.
const FIND_LIMIT: usize = 500;

/// How long typing in a search everywhere waits before searching.
const FIND_DELAY: std::time::Duration = std::time::Duration::from_millis(150);

/// The code views of every window, for one to know what the others have not saved.
#[derive(Default)]
struct Views(Vec<WeakEntity<CodeView>>);

impl gpui::Global for Views {}

/// The code views of every window.
pub(crate) fn views(cx: &App) -> Vec<Entity<CodeView>> {
    let views = cx.try_global::<Views>().map(|views| views.0.iter());
    (views.into_iter().flatten())
        .filter_map(WeakEntity::upgrade)
        .collect()
}

/// Saves the files of the work tree at `root` with unsaved edits, or `only` some of them, in every
/// window, as [`CodeView::save_files`] does those of a view: what runs there reads the disk. Files
/// deleted there stay so. Returns the first refusal, after trying them all.
pub(crate) fn save_work_tree(
    root: &Path,
    only: Option<&[PathBuf]>,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    let mut saved = Ok(());
    for view in views(cx) {
        if view.read(cx).repo.root() == root {
            let written = view.update(cx, |view, cx| view.save_files(false, only, window, cx));
            saved = saved.and(written.map(|_| ()));
        }
    }
    saved
}

/// Has what is kept of the files at or in `from` of the work tree at `root`, moved to `to`, go with
/// them: the places the views of every window go back to, their marks and changes, and the
/// results last listed.
pub(crate) fn follow_paths(root: &Path, from: &Path, to: &Path, cx: &mut App) {
    results::follow_paths(root, from, to, cx);
    let views = (cx.try_global::<Views>()).map_or_else(Vec::new, |views| views.0.clone());
    for view in views.iter().filter_map(WeakEntity::upgrade) {
        if view.read(cx).rev.is_none() && view.read(cx).repo.root() == root {
            view.update(cx, |view, cx| view.follow_paths(from, to, cx));
        }
    }
}

/// What the status says of a file deleted on disk.
const DELETED: &str = "deleted on disk; saving writes it again";

/// What is said of the edits a crash left of a file, and of those of one changed on disk since.
const BACK: &str = "your edits from before detente quit are back, not saved";
const BACK_TO_CHANGED: &str =
    "your edits from before detente quit are back, not saved; the file changed on disk since";

/// The last search everywhere, which the next one starts with when nothing is selected.
struct LastFind(String, Matching);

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

/// A file with a line of more bytes than this is not shown until asked for: laying the line out
/// takes seconds at each key in it (2 s at 500 KB), and every window stands still meanwhile.
const LONG_LINE: usize = 1 << 18;

/// How often a work tree file is checked for a change made on disk.
const DISK_POLL: std::time::Duration = std::time::Duration::from_secs(1);

/// The bytes of the longest line of `text`, when that is more than [`LONG_LINE`].
fn long_line(text: &str) -> Option<usize> {
    if text.len() <= LONG_LINE {
        return None;
    }
    let longest = text.lines().map(str::len).max();
    longest.filter(|longest| *longest > LONG_LINE)
}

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
    /// The fills of the other places of the name at the cursor.
    occurrences: RangeDecorationCollection,
    /// The fills of a vim block selection, and their ranges.
    block: RangeDecorationCollection,
    block_shown: RefCell<Vec<std::ops::Range<usize>>>,
    /// The fills of the vim search's matches, and what they are of.
    matches: RangeDecorationCollection,
    matched: RefCell<Option<crate::vim::Matched>>,
    /// The fills of the find bar's matches.
    found: RangeDecorationCollection,
    /// The whole-line highlights, as bands across the editor.
    bands: Rc<Bands>,
    gutter: GutterDecorationCollection,
    ruler: OverviewRulerDecorationCollection,
    /// The marks of the changes from `HEAD` beside the scrollbar.
    changes: OverviewRulerDecorationCollection,
    /// The marks of the errors and warnings beside the scrollbar.
    problems: OverviewRulerDecorationCollection,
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
    /// Whether it is text that can be shown, slowly.
    pub slow: bool,
}

pub struct CodeView {
    repo: Repo,
    /// The revision shown, or the work tree when `None`.
    pub rev: Option<String>,
    window: gpui::AnyWindowHandle,
    /// Where the view is.
    pub location: Location,
    pub editor: Entity<EditorState>,
    shown: Rc<RefCell<PathBuf>>,
    /// Locations to go back to, most recent last.
    pub back: Vec<Visited>,
    /// Locations to go forward to, most recent last.
    pub forward: Vec<Visited>,
    /// Where back goes past the first location, for a window opened from another (NAVIGA-3):
    /// it shows that view again, given this view's window to come forward to.
    pub came_from: Option<CameFrom>,
    pub status: String,
    /// Definitions to pick from, when a name has several (NAVIGA-1).
    pub choices: Vec<Location>,
    /// The highlighted choice.
    pub chosen: usize,
    /// Each choice's line, trimmed, or its label.
    pub previews: Vec<String>,
    listed: choices::Listed,
    /// What the choices are, shown over them.
    pub choices_title: String,
    /// What to say when the search is closed, when it was begun from another view.
    pub(crate) search_from: Option<SearchLeft>,
    /// The name being searched for, while a search runs.
    pub searching: Option<String>,
    /// Which search `searching` and its result belong to: a search that is not the latest
    /// (started, or cancelled, since) is dropped when it finishes.
    pub search_id: u64,
    pub(crate) picker: FocusHandle,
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
    /// What a search everywhere, or a replacement, takes for a match.
    pub matching: Matching,
    /// What found the lines the picker lists, to fill what it matched.
    found: Option<Matcher>,
    /// Why the search failed, e.g. what is typed is no regular expression.
    find_error: Option<String>,
    /// The box holding what replaces it.
    pub replace_box: Entity<InputState>,
    /// The code actions the picker lists, while it lists them, and what they were offered for.
    pub actions: Vec<detente_core::lsp::CodeAction>,
    offered: Option<refactor::Offered>,
    /// The marks of the job's log shown, when one is.
    log: Option<Rc<job_log::Marked>>,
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
    /// The box naming the files that a search everywhere, or a replacement, looks in.
    pub within_box: Entity<InputState>,
    /// Finding text in the shown file.
    pub in_file: find::InFile,
    /// The shown file's text as last read or saved.
    pub(crate) saved: String,
    /// Unsaved edits of files navigated away from, by path: the text they were made to, and
    /// the edited text (NAVIGA-9). A file deleted on disk is among them without an edit too: its
    /// text is nowhere else.
    pub unsaved: HashMap<PathBuf, (String, String)>,
    /// The changed disk contents the last save refused to overwrite.
    overwrite: Option<Vec<u8>>,
    /// The changes the editor is still to report that are texts [`CodeView::put_text`] put in, not
    /// edits of the user's.
    texts_put: usize,
    /// The last edit made in several files at once, which undoing it here takes back in all.
    together: Option<refactor::Together>,
    /// What is on disk, once it was seen that the unsaved edits were not made to that.
    stale: Option<on_disk::Stale>,
    /// What of the shown file's text hides or reorders its code.
    hidden: invisible::Hidden,
    /// The shown file's size and modification time when it was last read from disk.
    pub(crate) disk_stamp: Option<(u64, std::time::SystemTime)>,
    /// Whether the shown work tree file was deleted on disk since it was read.
    gone: bool,
    /// Whether the view is its pane's shown tab, as the workspace last drew it: the disk and
    /// the language server are checked only then.
    pub(crate) in_front: std::cell::Cell<bool>,
    /// Highlights of every file the view has shown; those of the shown file are drawn.
    pub highlights: Vec<Highlight>,
    /// Where their lines were in the texts reloaded, by their ids.
    trails: HashMap<u64, Trail>,
    decorations: Decorations,
    /// The notes drawn in the editor, and the rows made for them.
    notes: Rc<notes::NoteRows>,
    /// The vim mode and count, used while the `vim` setting is on (WORKSP-12).
    pub vim: crate::vim::Vim,
    /// Records the keys typed in the editor for `.` and `u`, before bindings act on them.
    _vim_keys: [gpui::Subscription; 3],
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
    /// The byte the line the peek shows under starts at.
    peek_under: usize,
    peek_focus: FocusHandle,
    /// Whether the language server has the shown text as it is (NAVIGA-10).
    lsp_synced: bool,
    /// The file and the server's count of publications whose diagnostics are shown.
    diagnostics_shown: Option<(PathBuf, u64)>,
    /// Whether the text changed since the diagnostics were shown: the editor drops them on
    /// each edit, so they are shown again, whether or not the server publishes anew.
    diagnostics_stale: bool,
    /// The errors and warnings last shown.
    problem_tally: (usize, usize),
    /// What is in view, kept there when the lines wrap anew, and where the view goes.
    kept: place::Kept,
    /// Whether the editor adds the closing bracket or quote to an opening one, as it does until
    /// told otherwise.
    closes_brackets: bool,
    /// Whether the shown file's lines are soft wrapped: by the `wrap_lines` setting and its size
    /// ([`wraps`]), or as
    /// `ToggleWrap` last set it.
    pub wrapped: bool,
    /// What one level of indentation is in the shown file, and how wide its tabs show.
    pub tabs: TabSize,
    /// Text that is no file: the conflict view's result editor. It has no header, language
    /// server, saving, or going to other files; `ApplyEdit`, `CancelEdit`, and `DiscardEdit` end it.
    pub scratch: bool,
    /// The line of the file the text's first line is, from 0: the line numbers shown and
    /// typed (Go to Line, `:N`, `:N,Ms`) are the file's. 0 but in the result editor.
    pub first_line: usize,
    /// A file's text read before the view showed it, taken in place of reading it again.
    read_ahead: Option<(PathBuf, String)>,
    /// Whether the next definition the editor looks for is one asked for ([`Definitions::asked`]).
    definition_asked: Rc<Cell<bool>>,
    /// Set as a definition or a link is followed.
    followed: Rc<Cell<bool>>,
    /// The shown file's language and whether its lines end in CRLF, for the status bar.
    pub kind: crate::chrome::FileKind,
    /// Why the view's file is not shown, when it is not: a panel takes the editor's place.
    pub unreadable: Option<Unreadable>,
    /// The file to show with its long lines, as was asked for.
    slow_shown: Option<PathBuf>,
    /// The shown SVG file drawn in the editor's place, while asked for.
    pub drawn: Option<Picture>,
    /// The shown Markdown file drawn in the editor's place, while asked for.
    preview: Option<preview::Preview>,
    /// The lines changed since `HEAD`.
    changes: changes::Changes,
    symbols: symbols::Symbols,
    occurrences: occurrences::Occurrences,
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
        let at = Position::new(line as u32, 0);
        self.place(at, Landing::Through(line), false, window, cx);
        cx.notify();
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
        let found = Rc::new(RefCell::new(Defined::default()));
        let view = cx.entity().downgrade();
        let definition_asked = Rc::<Cell<bool>>::default();
        let followed = Rc::<Cell<bool>>::default();
        let provider = Rc::new(Definitions {
            repo: repo.clone(),
            rev: rev.clone(),
            path: shown.clone(),
            found: found.clone(),
            asked: definition_asked.clone(),
            without: Rc::default(),
            view: view.clone(),
        });
        let follows = followed.clone();
        let editor = cx.new(|cx| {
            // Finding text is the view's.
            let mut state = EditorState::new(window, cx).searchable(false);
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
                    follows.set(true);
                    let done = follows.clone();
                    cx.defer(move |_| done.set(false));
                    follow(view.clone(), &found.borrow(), params, window, cx)
                },
            ));
            state
        });
        cx.observe(&editor, |_, _, cx| cx.notify()).detach();
        let this = cx.entity().downgrade();
        let views = &mut cx.default_global::<Views>().0;
        views.retain(|view| view.upgrade().is_some());
        views.push(this);
        // The server reads the view's files from disk again once the view is gone. A scratch
        // view never gave the server its file.
        let owner = cx.entity_id();
        cx.on_release(move |this: &mut Self, cx| {
            this.release_pictures(cx);
            this.drop_unsaved(cx);
            crate::unsent::hold(owner, Vec::new(), cx);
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
                    this.vim_record(&event.keystroke, window, cx);
                    if in_editor {
                        this.vim_replace_typed(&event.keystroke, cx);
                    }
                    // A macro has the keys typed in the search box too.
                    this.vim_macro_key(&event.keystroke, cx);
                    if in_editor
                        && this.vim_refuses(&event.keystroke, &event.context_stack, window, cx)
                    {
                        cx.stop_propagation();
                    }
                });
            })
        };
        // After each key, in any box of the view: `ctrl-o`'s command may be done.
        let vim_done = cx.observe_keystrokes(|this, _, _, cx| this.vim_key_done(cx));
        let vim_waits = cx.observe_pending_input(window, Self::vim_wait);
        cx.subscribe(&editor, |this, _, event: &InputEvent, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let before = this.follow_lines(cx);
            this.in_file.text_changed();
            if this.texts_put > 0 {
                this.texts_put -= 1;
                return;
            }
            if let Some(stale) = &mut this.stale {
                stale.edited();
            }
            this.vim_text_changed(cx);
            this.lsp_synced = false;
            this.diagnostics_stale = true;
            this.follow_edits(before.as_ref(), cx);
            this.follow_together(cx);
            this.bookmarks.edited();
            this.text_edited(cx);
            this.symbols_edited(cx);
            this.occurrences_edited();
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
                occurrences: state.create_range_decorations_collection(Vec::new(), cx),
                block: state.create_range_decorations_collection(Vec::new(), cx),
                block_shown: RefCell::default(),
                matches: state.create_range_decorations_collection(Vec::new(), cx),
                matched: RefCell::default(),
                found: state.create_range_decorations_collection(Vec::new(), cx),
                bands: bands.clone(),
                gutter,
                ruler: state.create_overview_ruler_decorations_collection(Vec::new(), cx),
                changes: state.create_overview_ruler_decorations_collection(Vec::new(), cx),
                problems: state.create_overview_ruler_decorations_collection(Vec::new(), cx),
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
            window: window.window_handle(),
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
            listed: Default::default(),
            choices_title: String::new(),
            search_from: None,
            searching: None,
            search_id: 0,
            picker: cx.focus_handle(),
            finding: false,
            outlining: false,
            outline: Vec::new(),
            symboling: false,
            replacing: false,
            matching: Matching::default(),
            found: None,
            find_error: None,
            replace_box: replace::replace_box(window, cx),
            actions: Vec::new(),
            offered: None,
            log: None,
            name_matches: 0,
            found_query: String::new(),
            found_word: false,
            pick_found: false,
            find_box: find_box(window, cx),
            within_box: within_box(window, cx),
            in_file: find::InFile::new(window, cx),
            saved: String::new(),
            unsaved: HashMap::new(),
            overwrite: None,
            texts_put: 0,
            together: None,
            stale: None,
            hidden: Default::default(),
            disk_stamp: None,
            gone: false,
            in_front: std::cell::Cell::new(true),
            highlights: Vec::new(),
            trails: HashMap::new(),
            decorations,
            notes,
            vim: Default::default(),
            _vim_keys: [vim_keys, vim_done, vim_waits],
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
            peek_under: 0,
            peek_focus: cx.focus_handle(),
            lsp_synced: false,
            diagnostics_shown: None,
            diagnostics_stale: false,
            problem_tally: (0, 0),
            kept: Default::default(),
            // The editor's default.
            closes_brackets: true,
            wrapped: true,
            tabs: TabSize::default(),
            scratch: scratch.is_some(),
            first_line: 0,
            read_ahead: read_ahead.map(|text| (location.path.clone(), text)),
            definition_asked,
            followed,
            kind: Default::default(),
            unreadable: None,
            slow_shown: None,
            drawn: None,
            preview: None,
            changes: Default::default(),
            symbols: Default::default(),
            occurrences: Default::default(),
            server: None,
            bookmarks: Default::default(),
        };
        // What the editor draws keeps the colors it was given.
        cx.observe_global::<gpui::component::Theme>(|this: &mut Self, cx| {
            this.decorate(cx);
            this.mark_scrollbar(cx);
            this.diagnostics_stale = true;
        })
        .detach();
        if let Some(text) = scratch {
            let language = crate::language_for(&location.path, &text).unwrap_or("text");
            code.kind = crate::chrome::FileKind::of(&location.path, &text);
            code.indent_as(&location.path, &text, cx);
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
                        this.keep_unsaved(cx);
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

    /// Shows `choices`, which are `what` (`references to x`), to pick one from.
    pub fn choose(
        &mut self,
        choices: Vec<Location>,
        what: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.list_choices(choices, what, cx);
        window.focus(&self.picker, cx);
    }

    /// Whether the picker is open.
    fn picking(&self) -> bool {
        !self.choices.is_empty() || self.finding
    }

    /// Whether the picker's or the peek's list has the keys, and no box.
    pub(crate) fn lists_have_keys(&self, window: &Window) -> bool {
        self.picker.is_focused(window) || self.peek_focus.is_focused(window)
    }

    /// Lists `choices`, which are `what`, to pick one from, leaving the focus where it is.
    fn list_choices(&mut self, choices: Vec<Location>, what: &str, cx: &mut Context<Self>) {
        self.close_find();
        self.status = format!("{} {what}", choices.len());
        self.choices_title = self.status.clone();
        self.found_query.clear();
        self.list(choices, None, cx);
        self.listed.what = Some(what.to_owned());
        // They are gone through from the one the cursor is on.
        let here = self.here(cx);
        let on = |to: &Location| {
            to.path == here.path && to.line == here.line && to.column <= here.column
        };
        self.keep_results(self.choices.iter().rposition(on), cx);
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
    /// file, if one runs that reads this revision, else why names are searched for, the file, its
    /// text, and the cursor's byte offset.
    fn at_cursor(
        &self,
        cx: &App,
    ) -> (
        Result<Arc<detente_core::lsp::Client>, ByName>,
        PathBuf,
        String,
        usize,
    ) {
        let path = self.shown.borrow().clone();
        let client = crate::lsp::reading(self.server_root(cx).as_deref(), &path, cx);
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
        let edits = self.kept_edits(cx);
        let found = cx.background_spawn(async move {
            if !ask.searched() {
                return crate::lsp::ask_server(client.ok(), ask, &path, &text, offset)
                    .map(|found| (None, found));
            }
            match client.and_then(|client| crate::lsp::ask(&client, ask, &path, &text, offset)) {
                Ok(found) => Ok((None, found)),
                Err(why) => (repo.references(rev.as_deref(), &query))
                    .map(|found| (Some(why), edits.followed(found)))
                    .map_err(|e| e.to_string()),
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
                    Ok((_, found)) if found.is_empty() => {
                        this.status = format!("no {} {name}", ask.of());
                    }
                    Ok((by_name, found)) => {
                        let what = format!("{} {name}{}", ask.of(), found_by(by_name));
                        match moved {
                            true => this.list_choices(found, &what, cx),
                            false => this.choose(found, &what, window, cx),
                        }
                        this.found_query = name.clone();
                        this.found_word = true;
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
        let edits = self.kept_edits(cx);
        let found = cx.background_spawn(async move {
            let asked = client.and_then(|client| {
                crate::lsp::ask(&client, Ask::Definitions, &path, &text, offset)
            });
            match asked {
                Ok(found) => Ok((None, found)),
                Err(why) => (repo.definitions(rev.as_deref(), &query))
                    .map(|found| (Some(why), edits.followed(found))),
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
                    Ok((None, found)) if found.is_empty() => {
                        this.status = format!("{name} is defined outside the work tree");
                    }
                    Ok((_, found)) if found.is_empty() => {
                        this.status = format!("no definition of {name}");
                    }
                    Ok((by_name, mut found)) => {
                        found.sort_by_key(|l| l.path != this.location.path);
                        let by = found_by(by_name);
                        this.status = match found.len() {
                            1 => format!("definition of {name}{by}"),
                            n => format!("{n} definitions of {name}{by}"),
                        };
                        if moved {
                            this.status.push_str(" (not shown: the focus moved)");
                            cx.notify();
                            return;
                        }
                        this.peek = Some(Peek::new(name, found));
                        this.peek_under = under;
                        this.peek_load(cx);
                        this.close_hover(cx);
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
    fn peek_load(&mut self, cx: &mut Context<Self>) {
        let shown = self.peek.as_ref().and_then(Peek::shown);
        let text = shown.and_then(|to| self.text_of(&to.path, cx));
        if let Some(peek) = self.peek.as_mut() {
            peek.read(text, |this| Some(&mut this.peek.as_mut()?.colors), cx);
        }
    }

    /// Shows the next of the peeked definitions, or the one `by` away.
    pub fn peek_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(peek) = self.peek.as_mut() else {
            return;
        };
        peek.step(by);
        self.peek_load(cx);
        cx.notify();
    }

    /// Closes the peek, going to the definition shown when `go`, else back to the editor.
    pub fn peek_close(&mut self, go: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(peek) = self.peek.take() else {
            return;
        };
        match peek.shown().cloned() {
            Some(to) if go => self.navigate(to, window, cx),
            _ => {
                let editor = self.editor.focus_handle(cx);
                window.focus(&editor, cx);
            }
        }
        cx.notify();
    }

    /// Where a panel about the text's byte `at` goes, as [`crate::peek::beside`] says.
    fn beside_line(&self, at: usize, cx: &App) -> (gpui::Anchor, gpui::Pixels, gpui::Pixels) {
        let editor = self.editor.read(cx);
        crate::peek::beside(editor.range_to_bounds(&(at..at)), editor.input_bounds())
    }

    /// Closes what the mouse resting on a name or a problem shows, for a panel that opens.
    fn close_hover(&self, cx: &mut Context<Self>) {
        self.editor.update(cx, |state, cx| {
            state.clear_hover_state(cx);
            state.clear_diagnostic_popover(cx);
        });
    }

    /// The peeked definition, below the line it was peeked from: or at the editor's top while
    /// that line is out of view.
    fn peek_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let peek = self.peek.as_ref()?;
        let viewport = self.editor.read(cx).input_bounds();
        let (corner, y, room) = self.beside_line(self.peek_under, cx);
        let left = viewport.left() + px(GUTTER_WIDTH);
        let width = (viewport.size.width - px(GUTTER_WIDTH) - px(16.)).max(px(240.));
        let panel = (peek.panel(
            width,
            room,
            cx.listener(|this, _, window, cx| this.peek_close(false, window, cx)),
            cx,
        )?)
        .track_focus(&self.peek_focus)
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
        }));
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
        self.clear_choices();
        self.choices_title = "Find everywhere".into();
        // The selected text, else the last search (in any view), else the word at the cursor.
        let (word, matching) = (self
            .selected_line(cx)
            .map(|text| (text, Matching::default())))
        .or_else(|| {
            cx.try_global::<LastFind>()
                .map(|last| (last.0.clone(), last.1))
        })
        .unwrap_or_else(|| {
            (
                self.word_at_cursor(cx).unwrap_or_default(),
                Matching::default(),
            )
        });
        self.matching = matching;
        self.find_box.update(cx, |input, cx| {
            input.set_placeholder("Find files and text", window, cx);
            input.set_value(word, window, cx);
            input.select_all(window, cx);
            input.focus(window, cx);
        });
        // One left from an earlier search would hide files from this one.
        (self.within_box).update(cx, |input, cx| input.set_value("", window, cx));
        self.find_run(window, cx);
        cx.notify();
    }

    /// Opens the picker on the shown file's outline (NAVIGA-6), with the box to filter it, at
    /// the declaration the cursor is in.
    pub fn outline_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.editor.read(cx);
        let line = editor.cursor_position().line as usize;
        let text = editor.text().to_string();
        self.close_find();
        self.outline = detente_core::declarations::outline(&self.shown.borrow(), &text);
        self.finding = true;
        self.outlining = true;
        let filter = match detente_core::markdown::is_markdown(&self.location.path) {
            true => "Filter sections",
            false => "Filter declarations",
        };
        self.find_box.update(cx, |input, cx| {
            input.set_placeholder(filter, window, cx);
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        self.find_run(window, cx);
        // The last declaration starting at or before the cursor.
        if let Some(at) = self.choices.iter().rposition(|c| c.line <= line) {
            self.show_choice(at, gpui::ScrollStrategy::Center, cx);
        }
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
        self.clear_choices();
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
        search: &Search,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match search {
            Search::Text => self.find_start(window, cx),
            Search::Symbols => self.symbols_start(window, cx),
            Search::Replace => self.replace_start(window, cx),
            Search::Within(folder) => {
                self.find_start(window, cx);
                let named = Within::naming(folder);
                (self.within_box).update(cx, |input, cx| input.set_value(named, window, cx));
                self.find_run(window, cx);
            }
        }
    }

    /// Whether the picker is searching the repository's files, which the box of the files to look
    /// in is for.
    pub(crate) fn finds_in_files(&self) -> bool {
        self.finding && !self.outlining && !self.symboling
    }

    /// The files that a search everywhere looks in.
    pub(crate) fn within(&self, cx: &App) -> Within {
        Within::read(&self.within_box.read(cx).value())
    }

    /// Searches the repository's declarations for `query` once typing pauses: the work tree's
    /// language servers first, else (none running, or none answering with any) the names
    /// [`Repo::symbols`] finds. A search another one replaced is dropped when it finishes.
    fn symbols_run(&mut self, query: String, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let (repo, rev) = (self.repo.clone(), self.rev.clone());
        let root = self.server_root(cx);
        let readers = (root.as_deref().zip(crate::lsp::servers(cx)))
            .map(|(root, servers)| servers.readers(root))
            .unwrap_or_default();
        let shown = crate::lsp::reading(root.as_deref(), &self.shown.borrow(), cx);
        let none = shown.err().unwrap_or(ByName::NoServer);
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
                    let rev = rev.as_deref();
                    crate::lsp::symbols(&repo, rev, &readers, none, &asked, FIND_LIMIT)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.search_id != id {
                    return;
                }
                this.searching = None;
                let pick = std::mem::take(&mut this.pick_found);
                match found {
                    Ok((found, said)) => {
                        this.choices_title = format!("Symbols: {said}");
                        this.found_query = query.clone();
                        this.found_word = false;
                        this.list_symbols(found, cx);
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

    /// Searches for what is typed in the search everywhere's box, off the UI thread once typing
    /// pauses; a search another one replaced is dropped when it finishes. While outlining, it
    /// filters the outline at once instead.
    fn find_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_hover(cx);
        let query = self.find_box.read(cx).value().trim().to_owned();
        if self.outlining {
            self.list_outline(&query, cx);
            cx.notify();
            return;
        }
        self.search_id += 1;
        let id = self.search_id;
        self.pick_found = false;
        if query.is_empty() {
            self.searching = None;
            self.clear_choices();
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
        let files = self.files(cx);
        let (replacing, matching) = (self.replacing, self.matching);
        let within = self.within(cx);
        self.searching = Some(query.clone());
        cx.set_global(LastFind(query.clone(), matching));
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
                        true => files.find_lines(&asked, matching, &within),
                        false => files.find(&asked, matching, &within),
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
                        this.list_found(found, &query, matching, cx);
                        if pick && !this.choices.is_empty() {
                            this.pick(0, window, cx);
                        }
                    }
                    Err(error) => {
                        this.clear_choices();
                        this.choices_title = "Nothing searched".into();
                        this.find_error = Some(error.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Turns a part of what the search everywhere takes for a match on or off, and searches again.
    pub(crate) fn match_as(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        if self.finds_in_files() {
            *part(&mut self.matching) ^= true;
            self.find_run(window, cx);
        }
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

    /// Ends a search everywhere, dropping a search still running, so what it finds does not
    /// replace what the picker lists next.
    fn close_find(&mut self) {
        self.finding = false;
        self.outlining = false;
        self.symboling = false;
        self.replacing = false;
        self.outline.clear();
        self.searching = None;
        self.pick_found = false;
        self.search_id += 1;
    }

    /// Goes to choice `ix` and closes the picker.
    pub fn pick(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.take_action(ix, window, cx) {
            return;
        }
        let Some(to) = self.choices.get(ix).cloned() else {
            return;
        };
        self.search_from = None;
        let (named, outlined) = (self.names_file(ix), self.outlining);
        self.keep_results(Some(ix), cx);
        self.clear_choices();
        self.close_find();
        match named {
            true => self.open_file(&to.path, window, cx),
            false if outlined => self.go_to_section(to, window, cx),
            false => self.navigate(to, window, cx),
        }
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
        self.search_from = None;
        self.keep_results(Some(ix), cx);
        self.chosen = ix;
        if self.names_file(ix) {
            self.open_file(&to.path, window, cx);
        } else if self.location != to {
            // Going to the choice it is already at would only grow the history.
            match self.outlining {
                true => self.go_to_section(to, window, cx),
                false => self.navigate(to, window, cx),
            }
        }
        window.focus(&self.picker, cx);
    }

    /// Closes the picker without moving.
    pub fn cancel_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_choices();
        self.close_find();
        self.status.clear();
        let editor = self.editor.focus_handle(cx);
        window.focus(&editor, cx);
        if let Some(left) = self.search_from.take() {
            cx.emit(left);
        }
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

    /// Refuses `lines` unless they start in the shown file.
    pub fn check_lines(&self, lines: Lines, cx: &App) -> Result<(), String> {
        let text = self.editor.read(cx).text().to_string();
        lines.check_start(&text, &self.location.path.display().to_string())
    }

    /// Moves the cursor to the start of `lines` of the shown file and scrolls to them,
    /// remembering where it was to go back to.
    pub fn scroll_to(
        &mut self,
        lines: Lines,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.check_lines(lines, cx)?;
        let to = Location {
            path: self.location.path.clone(),
            line: lines.start - 1,
            column: 0,
        };
        self.navigate_to(to, lines.end - 1, window, cx);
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
        let color = crate::chrome::tint(cx.theme().yellow, 0.35);
        let next = of.as_ref().and_then(|of| of.next.clone());
        let fills = ranges
            .into_iter()
            .map(|range| {
                let color = match next.as_ref() == Some(&range) {
                    true => crate::chrome::tint(cx.theme().yellow, 0.75),
                    false => color,
                };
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
            .map(|(_, color, _, whole, share)| {
                whole.then(|| crate::chrome::tint(*color, 0.18 * share))
            })
            .collect();
        let fills = drawn
            .iter()
            .filter(|(_, _, _, whole, _)| !whole)
            .map(|(range, color, _, _, share)| {
                RangeDecoration::new(range.clone())
                    .with_style(RangeDecorationStyle::Fill)
                    .with_color(crate::chrome::tint(*color, 0.25 * share))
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
    ///
    /// An edit that replaced several lines at once, as a rename in many places does, takes a range
    /// in it to all of them: the lines are then found in `before`, the text until now.
    fn follow_edits(&mut self, before: Option<&ropey::Rope>, cx: &mut Context<Self>) {
        let ids = self.decorations.ids.borrow().clone();
        if ids.is_empty() {
            return;
        }
        let ranges = self.decorations.gutter.get_ranges(cx);
        if ranges.len() != ids.len() {
            return;
        }
        let text = self.editor.read(cx).text().clone();
        let shift = (before.filter(|before| place::several_lines(before, &text)))
            .and_then(|before| place::line_shift(before, &text));
        let mut found = false;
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
            let lines = Lines {
                start: line_of(range.start) + 1,
                end: line_of(end) + 1,
            };
            let shifted = shift.as_ref().map(|shift| shift.lines(h.lines));
            if let Some(shifted) = shifted.filter(|shifted| *shifted != lines) {
                h.lines = shifted;
                found = true;
                continue;
            }
            h.lines = lines;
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
        if found {
            self.decorate(cx);
        }
    }

    /// Moves the shown file's highlights to where the lines they were on in `was`, the text it
    /// showed until now, are in the one that took its place.
    fn follow_reload(&mut self, was: &ropey::Rope, cx: &App) {
        let ids: HashSet<u64> = self.highlights.iter().map(|h| h.id).collect();
        self.trails.retain(|id, _| ids.contains(id));
        let now = self.editor.read(cx).text();
        if ids.is_empty() || was == now {
            return;
        }
        let (was, now) = (Version::of(was.to_string()), Version::of(now.to_string()));
        let path = &self.location.path;
        for highlight in self.highlights.iter_mut().filter(|h| h.path == *path) {
            let trail = self.trails.entry(highlight.id).or_default();
            highlight.lines = trail.follow(&was, highlight.lines, &now, |from| from.shift_to(&now));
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
            return format!("detente: {} (read-only)", path_text(name.as_ref()));
        }
        let rev = self
            .rev
            .as_deref()
            .map_or("work tree".into(), crate::short_rev);
        format!("detente: {} @ {rev}", path_text(&self.location.path))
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

    /// Whether the shown file or one navigated away from has unsaved edits, or was deleted on disk,
    /// so its text would go with the view.
    pub fn has_unsaved(&self, cx: &App) -> bool {
        self.modified(cx) || self.gone || !self.unsaved.is_empty()
    }

    /// The files that [`CodeView::has_unsaved`] is about, the shown one first.
    pub(crate) fn all_unsaved(&self, cx: &App) -> Vec<PathBuf> {
        let shown = (self.modified(cx) || self.gone).then(|| self.location.path.clone());
        shown.into_iter().chain(self.left_unsaved()).collect()
    }

    /// The files navigated away from that [`CodeView::has_unsaved`] is about, by path.
    pub fn left_unsaved(&self) -> Vec<PathBuf> {
        let mut left: Vec<PathBuf> = self.unsaved.keys().cloned().collect();
        left.sort();
        left
    }

    /// Has the texts [`CodeView::has_unsaved`] is about kept until they are saved or dropped, for a
    /// crash not to take them (ARCH-5).
    fn keep_unsaved(&self, cx: &mut Context<Self>) {
        let texts = (self.all_unsaved(cx).into_iter()).filter_map(|path| {
            let read = match self.unsaved.get(&path) {
                Some((read, _)) => read,
                None => &self.saved,
            };
            Unsent::file(self.repo.root(), &path, read, &self.text_of(&path, cx)?)
        });
        let texts = texts.collect();
        crate::unsent::hold(cx.entity_id(), texts, cx);
    }

    /// Makes the edits a crash left of `path` unsaved ones again, as those of a file navigated away
    /// from, and returns what to say of them.
    fn take_back(&mut self, path: &Path, cx: &mut App) -> Option<&'static str> {
        if self.rev.is_some() || self.unsaved.contains_key(path) {
            return None;
        }
        let edits = crate::unsent::take_file(self.repo.root(), path, cx)?;
        let disk = self.repo.read(None, path).ok();
        let says = match &disk {
            Some(disk) if *disk == edits.1 => return None,
            Some(disk) if *disk != edits.0 => BACK_TO_CHANGED,
            _ => BACK,
        };
        self.stale = (disk.filter(|disk| *disk != edits.0)).map(on_disk::Stale::new);
        self.unsaved.insert(path.to_owned(), edits);
        Some(says)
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
                let text = String::from_utf8(disk.clone()).ok();
                self.stale = text.map(on_disk::Stale::new);
                self.overwrite = Some(disk);
                self.status = "changed on disk; save again to overwrite it".into();
            }
            Err(SaveError::Write(error)) => self.status = format!("could not save: {error}"),
        }
    }

    /// Saves the shown file over whatever is there on disk.
    pub(crate) fn save_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // As when saving was refused for what is there now.
        self.overwrite = std::fs::read(self.repo.root().join(&*self.shown.borrow())).ok();
        self.save(window, cx);
    }

    /// Writes every file [`CodeView::has_unsaved`] is about: the shown one and those navigated away
    /// from, refusing those changed on disk, which only [`CodeView::save`] overwrites. A file
    /// written is no longer unsaved. Returns the first refusal, after trying them all.
    pub fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.save_files(true, None, window, cx).map(|_| ())
    }

    /// [`CodeView::save_all`], with files deleted on disk that have no edits written again only when
    /// `deleted`, and `only` some of the files when given. Returns how many it wrote.
    pub(crate) fn save_files(
        &mut self,
        deleted: bool,
        only: Option<&[PathBuf]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<usize, String> {
        let mut written = 0;
        let mut refused = None;
        let mut refuse = |path: &Path, error: SaveError| {
            let why = match error {
                SaveError::ChangedOnDisk(_) => "changed on disk".to_string(),
                SaveError::Write(error) => error.to_string(),
            };
            refused.get_or_insert(format!("could not save {}: {why}", path.display()));
        };
        let wanted = |path: &PathBuf| only.is_none_or(|only| only.contains(path));
        if wanted(&self.location.path) && (self.modified(cx) || (deleted && self.gone)) {
            match self.save_shown(None, window, cx) {
                Ok(_) => written += 1,
                Err(error) => refuse(&self.shown.borrow(), error),
            }
        }
        for path in self.left_unsaved().into_iter().filter(wanted) {
            let Some((saved, edited)) = self.unsaved.get(&path) else {
                continue;
            };
            if !deleted && saved == edited {
                continue;
            }
            let text = keep_crlf(saved, edited.clone());
            match self.write_file(&path, saved, &text, None) {
                Ok(()) => {
                    written += 1;
                    self.unsaved.remove(&path);
                    crate::lsp::saved(self.repo.root(), &path, &text, true, cx);
                }
                Err(error) => refuse(&path, error),
            }
        }
        self.keep_unsaved(cx);
        cx.notify();
        match refused {
            Some(refused) => {
                self.status = refused.clone();
                Err(refused)
            }
            None => Ok(written),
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
        self.write_file(&path, &saved, &text, overwrite)?;
        crate::lsp::saved(self.repo.root(), &path, &text, false, cx);
        self.overwrite = None;
        self.stale = None;
        self.gone = false;
        if crate::lsp::running(self.repo.root(), &path, cx).is_some() {
            self.lsp_synced = true;
        }
        if text != typed {
            self.end_lines_with_crlf(&typed, window, cx);
        }
        self.saved = text;
        self.hidden.now(&self.saved);
        self.settle_bookmarks(cx);
        self.keep_unsaved(cx);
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
        detente_core::files::write_over(&file, text).map_err(SaveError::Write)
    }

    /// Drops the unsaved edits of the files navigated away from.
    pub(crate) fn drop_unsaved(&mut self, cx: &mut App) {
        let root = self.repo.root().to_owned();
        for (path, _) in self.unsaved.drain() {
            crate::lsp::close(&root, &path, cx);
        }
    }

    /// Drops every unsaved edit, the shown file's too.
    pub(crate) fn drop_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_unsaved(cx);
        self.drop_shown(window, cx);
    }

    /// Drops the shown file's unsaved edits, and lets its text go when it was deleted on disk.
    pub(crate) fn drop_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.gone = false;
        if self.modified(cx) {
            self.reload_text(self.saved.clone(), window, cx);
        }
        self.keep_unsaved(cx);
    }

    /// Stops keeping files navigated away from after they were deleted on disk, once they are there
    /// again.
    fn drop_restored(&mut self, cx: &mut Context<Self>) {
        let restored: Vec<PathBuf> = (self.unsaved.iter())
            .filter(|(path, (saved, edited))| saved == edited && !self.missing(path))
            .map(|(path, _)| path.clone())
            .collect();
        for path in restored {
            self.unsaved.remove(&path);
            crate::lsp::close(self.repo.root(), &path, cx);
            cx.notify();
        }
    }

    /// Whether another view of the work tree, in any window, has unsaved edits of `path`.
    fn unsaved_elsewhere(&self, path: &Path, cx: &Context<Self>) -> bool {
        let this = cx.entity_id();
        (views(cx).iter().filter(|view| view.entity_id() != this)).any(|view| {
            let view = view.read(cx);
            view.rev.is_none()
                && view.repo.root() == self.repo.root()
                && view.unsaved_in(path, cx).is_some()
        })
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
        self.drop_restored(cx);
        if self.previewing() {
            // Its pictures are files too.
            cx.notify();
        }
        let path = self.shown.borrow().clone();
        // Not read again while its size and time stay, once they have settled.
        let stamp = self.disk_stamp_of(&path);
        let settled = stamp.is_some_and(|(_, at)| at.elapsed().is_ok_and(|age| age > DISK_SETTLED));
        // What is on disk was not shown for the edits' sake, which are undone.
        let undone = self.stale.is_some() && !self.modified(cx);
        if settled && stamp == self.disk_stamp && !undone {
            return false;
        }
        let was = std::mem::replace(&mut self.disk_stamp, stamp);
        // A missing file has no stamp: nothing to read until it is back.
        if self.gone && stamp.is_none() && self.missing(&path) {
            return false;
        }
        if self.unreadable.is_some() {
            // Shown once it reads as text, and a picture as it is now.
            return (was != stamp || self.repo.read(None, &path).is_ok())
                && self.show(self.location.clone(), window, cx);
        }
        let Ok(disk) = self.repo.read(None, &path) else {
            if !self.gone && self.missing(&path) {
                self.gone = true;
                self.status = DELETED.into();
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
            if self.stale.as_ref().is_none_or(|stale| stale.text != disk) {
                self.status = "changed on disk; your unsaved edits are kept".into();
                self.stale = Some(on_disk::Stale::new(disk));
                cx.notify();
            }
            return false;
        }
        self.reload_text(disk, window, cx);
        self.status = "changed on disk; reloaded".into();
        cx.notify();
        true
    }

    /// Has the editor indent as the file at `path` holding `text` is indented: with tabs, or
    /// with as many spaces.
    fn indent_as(&mut self, path: &Path, text: &str, cx: &mut Context<Self>) {
        let unit = detente_core::vim::indent_unit(path, text);
        let tabs = tab_size(&unit, crate::settings::tab_width(cx));
        self.tabs = tabs;
        (self.editor).update(cx, |state, cx| state.set_tab_size(tabs, cx));
    }

    /// Puts `text` in the place of the editor's as one edit, which can be undone. What follows an
    /// edit of the user's does not: that is the caller's.
    fn put_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if *self.editor.read(cx).text() == text {
            return;
        }
        let before = self.editor.read(cx).text().to_string();
        self.texts_put += 1;
        self.replace_changed(&before, text, &[], window, cx);
    }

    /// Shows `text`, what the shown file now holds, with the cursor on its line and column. It is
    /// an edit, which can be undone.
    pub(crate) fn reload_text(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reload_as(text.clone(), text, window, cx);
    }

    /// [`Self::reload_text`] of a file that holds `saved`, showing `text` as edits of it.
    fn reload_as(
        &mut self,
        saved: String,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = self.editor.read(cx).cursor_position();
        let was = self.editor.read(cx).text().clone();
        self.vim_settle(cx);
        self.saved = saved;
        self.hidden.now(&self.saved);
        self.stale = None;
        self.overwrite = None;
        let path = self.location.path.clone();
        self.indent_as(&path, &text, cx);
        self.put_text(&text, window, cx);
        // A file reloaded in the background leaves the focus where it is.
        place_cursor(&self.editor, at, cx);
        self.vim_reloaded(cx);
        self.lsp_synced = false;
        self.bookmarks.replaced();
        self.follow_reload(&was, cx);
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
        let landing = Landing::Through(to.line);
        self.show_as(to, landing, window, cx)
    }

    /// [`CodeView::show`], with the view as `landing` says.
    fn show_as(
        &mut self,
        to: Location,
        landing: Landing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // A peek belongs to the place it was opened at.
        self.peek = None;
        // A file not shown is read again when asked for.
        let same_file = *self.shown.borrow() == to.path && self.unreadable.is_none();
        if !same_file && self.scratch {
            self.status = "the result editor has no other files".into();
            return false;
        }
        let mut back = None;
        if !same_file {
            // Unsaved edits are restored with the text they were made to, so saving them
            // notices a change made on disk since.
            let read_ahead = self.read_ahead.take().filter(|(path, _)| *path == to.path);
            back = self.take_back(&to.path, cx);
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
            let long = match &read {
                Ok((_, text)) if self.slow_shown.as_ref() != Some(&to.path) => long_line(text),
                _ => None,
            };
            let slow = long.is_some();
            let read = long.map_or(read, |size| {
                let size = crate::chrome::size_text(size as u64);
                Err(Error {
                    command: format!("read {}", to.path.display()),
                    message: format!("a line of it has {size}, so it is not shown"),
                })
            });
            match read {
                Ok((saved, shown)) => {
                    if self.modified(cx) || self.gone {
                        let edited = self.editor.read(cx).text().to_string();
                        let from = self.shown.borrow().clone();
                        self.unsaved.insert(from, (self.saved.clone(), edited));
                    }
                    self.unsaved.remove(&to.path);
                    self.overwrite = None;
                    if back.is_none() {
                        self.stale = None;
                    }
                    self.gone = restored && self.missing(&to.path);
                    self.disk_stamp = match self.rev {
                        None if !restored => self.disk_stamp_of(&to.path),
                        _ => None,
                    };
                    self.saved = saved;
                    self.hidden = invisible::Hidden::of(&self.saved);
                    let language = crate::language_for(&to.path, &shown).unwrap_or("text");
                    self.kind = crate::chrome::FileKind::of(&to.path, &self.saved);
                    // Wrapping stops before the text changes and starts after, so the larger
                    // of the two texts is never wrapped.
                    let wrap = crate::settings::settings(cx).wrap_lines && wraps(&shown);
                    let was = self.wrapped;
                    self.wrapped = wrap;
                    self.follow_lines(cx);
                    self.vim_settle(cx);
                    self.indent_as(&to.path, &shown, cx);
                    self.editor.update(cx, |state, cx| {
                        state.set_highlighter(language, cx);
                        if was && !wrap {
                            state.set_soft_wrap(false, window, cx);
                        }
                        state.set_value(self.saved.clone(), window, cx);
                    });
                    // Restored edits are one to the text they were made to, which can be undone.
                    self.put_text(&shown, window, cx);
                    if shown != self.saved {
                        // The colors are those of an edit to a text read before, which this was
                        // not yet: read whole when drawn.
                        (self.editor).update(cx, |state, cx| state.set_highlighter(language, cx));
                    }
                    if wrap && !was {
                        (self.editor).update(cx, |state, cx| state.set_soft_wrap(true, window, cx));
                    }
                    self.release_pictures(cx);
                    let unread = self.unreadable.take().is_some();
                    let was = self.shown.replace(to.path.clone());
                    let root = self.server_root(cx);
                    if let Some(root) = root.as_ref().filter(|_| was != to.path || unread) {
                        // One left with unsaved edits stayed open there.
                        if !restored || back.is_some() {
                            crate::lsp::showing(root, &to.path, cx);
                        }
                        // A file not shown was never given to the server.
                        if !unread {
                            self.leave_in_server(root, &was, cx);
                        }
                    }
                    self.vim_shown(was, &to.path, cx);
                    self.lsp_synced = false;
                    self.diagnostics_shown = None;
                    self.decorations.problems.set(Vec::new(), cx);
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
                        self.show_unreadable(to, &error, slow, window, cx);
                    }
                    return false;
                }
            }
        }
        self.preview_goes_to(&to, !same_file, cx);
        let at = Position::new(to.line as u32, to.column as u32);
        self.place(at, landing, !same_file, window, cx);
        self.location = to;
        // The status line shows where the cursor is.
        self.status.clear();
        if self.gone && !same_file {
            self.status = DELETED.into();
        }
        if let Some(back) = back {
            self.status = back.into();
            // Now, as they are written without those taken back shortly.
            self.keep_unsaved(cx);
        }
        if !self.scratch {
            window.set_window_title(&self.title());
        }
        true
    }

    /// Leaves `path`, navigated away from, in its server: open with the text kept of it, else
    /// closed, for the server to read it from disk again.
    fn leave_in_server(&self, root: &Path, path: &Path, cx: &mut App) {
        let Some((_, edited)) = self.unsaved.get(path) else {
            return crate::lsp::close(root, path, cx);
        };
        if let Some(client) = crate::lsp::running(root, path, cx) {
            crate::lsp::give(client, path.to_owned(), edited.clone(), cx);
        }
    }

    /// Names `to`'s file, which `error` kept from being read as text, and reads its size and
    /// GitHub link off the UI thread.
    fn show_unreadable(
        &mut self,
        to: Location,
        error: &Error,
        slow: bool,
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
            false if slow => {
                self.status.clear();
                let what = error
                    .message
                    .replacen("a line of it", "A line of this file", 1);
                format!("{what}. Each key takes seconds in such a line.")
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
            slow,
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
        let root = self.repo().root().to_path_buf();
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
                    .when(unreadable.slow, |buttons| {
                        buttons.child(
                            Button::new("unreadable-show")
                                .small()
                                .label("Show Anyway")
                                .debug_selector(|| "unreadable-show".into())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let at = this.location.clone();
                                    this.slow_shown = Some(at.path.clone());
                                    this.show(at, window, cx);
                                    cx.notify();
                                })),
                        )
                    })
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
                                        root: root.clone(),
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
        match (&self.found, self.found_word) {
            (Some(found), _) => found.places(line),
            (None, true) => word_matches(line, &self.found_query),
            (None, false) => matches_in(line, &self.found_query),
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
        let landing = self.visited(cx).landing();
        self.show_as(to, landing, window, cx);
    }

    /// Goes to `to`, remembering the place the view is at to go back to.
    pub fn navigate(&mut self, to: Location, window: &mut Window, cx: &mut Context<Self>) {
        let through = to.line;
        self.navigate_to(to, through, window, cx);
    }

    /// [`CodeView::navigate`], to be shown through line `last` where it is in view.
    pub(crate) fn navigate_to(
        &mut self,
        to: Location,
        last: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.kept_beside(&to.path, cx) {
            let through = Some(last);
            return cx.emit(GoBeside { to, through });
        }
        let here = self.visited(cx);
        if self.show_as(to, Landing::Through(last), window, cx) {
            self.remember(here);
        }
    }

    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.step_history(false, window, cx);
    }

    pub fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.step_history(true, window, cx);
    }

    /// Goes to the place before this one in the history, or the one after. Those of a file that
    /// can not be read any more are dropped on the way, and the status names it.
    fn step_history(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.visited(cx);
        let mut lost: Vec<PathBuf> = Vec::new();
        loop {
            let places = if forward { &self.forward } else { &self.back };
            let Some(to) = places.last().cloned() else {
                break;
            };
            let path = to.at.path.clone();
            if self.kept_beside(&path, cx) {
                match forward {
                    true => self.forward.pop(),
                    false => self.back.pop(),
                };
                let (to, through) = (to.at.clone(), Some(to.at.line));
                return cx.emit(GoBeside { to, through });
            }
            let landing = to.landing();
            if self.show_as(to.at, landing, window, cx) {
                if forward {
                    self.forward.pop();
                    self.back.push(here);
                } else {
                    self.back.pop();
                    self.forward.push(here);
                }
                break;
            }
            self.back.retain(|place| place.at.path != path);
            self.forward.retain(|place| place.at.path != path);
            lost.push(path);
        }
        let Some(first) = lost.first().map(|path| path.display()) else {
            return;
        };
        let how = match lost.iter().all(|path| self.missing(path)) {
            true => "gone",
            false => "not readable",
        };
        self.status = match lost.len() {
            1 => format!("{first} is {how}"),
            n => format!("{first} and {} more are {how}", n - 1),
        };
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
/// `InputState::set_cursor_position` takes: a box the user is typing in, or the picker, keeps
/// it.
fn place_cursor(editor: &Entity<EditorState>, at: Position, cx: &mut App) {
    editor.update(cx, |state, cx| {
        let text = state.value();
        let offset = offset_at(&text, at.line as usize, at.character as usize);
        state.set_selected_range_with_direction(offset..offset, false, cx);
    });
}

/// Whether the cursor of `editor` is on a web address or a ticket.
fn on_address(editor: &EditorState) -> bool {
    let (rope, cursor) = (editor.text(), editor.cursor());
    let row = rope.offset_to_point(cursor).row;
    let start = rope.line_start_offset(row);
    let line = rope.slice(start..rope.line_end_offset(row)).to_string();
    detente_core::links::page_at(&line, cursor - start, &crate::links::tickets()).is_some()
}

/// Shows a definition the editor follows, or a picker when `found` has several: in `view`,
/// after the editor's update ends. A web address is opened.
fn follow(
    view: WeakEntity<CodeView>,
    found: &Defined,
    params: &ShowDocumentParams,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(path) = path_of(&params.uri) else {
        if params.external == Some(true) {
            let url = params.uri.as_str().to_owned();
            window.defer(cx, |window, cx| crate::links::go_to(url, window, cx));
        }
        return params.external == Some(true);
    };
    let at = params.selection.map(|r| r.start).unwrap_or_default();
    let to = Location {
        path,
        line: at.line as usize,
        column: at.character as usize,
    };
    let choices = if found.places.len() > 1 && found.places.first() == Some(&to) {
        found.places.clone()
    } else {
        Vec::new()
    };
    let (name, by) = (found.name.clone(), found_by(found.by_name));
    window.defer(cx, move |window, cx| {
        let _ = view.update(cx, |view, cx| {
            if choices.is_empty() {
                view.navigate(to.clone(), window, cx);
                if !by.is_empty() && view.location == to {
                    view.status = format!("definition of {name}{by}");
                }
            } else {
                view.choose(choices, &format!("definitions of {name}{by}"), window, cx);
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

/// The bytes of `line` that a search everywhere for `query` found: as typed, case ignored
/// unless `query` has an uppercase letter.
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Search {
    /// Files by path, and lines (`FindEverywhere`).
    Text,
    /// The same in one folder, from the repository's root (`FindInFolder`).
    Within(PathBuf),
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

/// The box naming the files to look in, as [`Within`] reads it: a change of it searches again.
fn within_box(window: &mut Window, cx: &mut Context<CodeView>) -> Entity<InputState> {
    let input = cx.new(|cx| InputState::new(window, cx).placeholder("src, *.rs, !*.snap"));
    cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
        if this.finds_in_files() && matches!(event, InputEvent::Change) {
            this.find_run(window, cx);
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

/// What the editor indents by for a file whose level of indentation is `unit`, with tabs shown
/// `width` wide.
fn tab_size(unit: &str, width: usize) -> TabSize {
    let hard_tabs = unit == "\t";
    TabSize {
        tab_size: if hard_tabs { width } else { unit.len() },
        hard_tabs,
    }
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
        self.paint_found(cx);
        self.mark_occurrences(cx);
        // The setting may have changed since the file was shown.
        let tab_width = crate::settings::tab_width(cx);
        if self.tabs.hard_tabs && self.tabs.tab_size != tab_width {
            self.tabs.tab_size = tab_width;
            let tabs = self.tabs;
            (self.editor).update(cx, |editor, cx| editor.set_tab_size(tabs, cx));
        }
        let closes = crate::settings::settings(cx).close_brackets;
        if self.closes_brackets != closes {
            self.closes_brackets = closes;
            (self.editor).update(cx, |editor, cx| editor.set_auto_close(closes, window, cx));
        }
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
        let problem = self.problem_line(cx);
        let problems = self.problems_chip(cx);
        let server = self.server_chip(cx);
        let contexts = self.key_contexts(window, cx);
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
            .on_action(cx.listener(|this, _: &input::Search, window, cx| {
                this.open_find_bar(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &input::Replace, window, cx| {
                this.open_find_bar(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::FindNext, window, cx| {
                this.find_step(1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::FindPrevious, window, cx| {
                this.find_step(-1, window, cx);
            }))
            .when(!scratch, |d| {
                d.on_action(cx.listener(|this, _: &crate::ToggleBlame, _, cx| {
                    this.toggle_blame(cx);
                }))
                .on_action(cx.listener(
                    |this, _: &crate::TogglePreview, window, cx| {
                        this.toggle_preview(window, cx);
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
        let view = self.line_edits(view, cx);
        // The result editor leaves going elsewhere to the view holding it.
        let view = match scratch {
            true => view,
            false => self.navigation(view, cx),
        };
        let picker = self.picking().then(|| self.picker(cx));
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
            .or_else(|| Some(self.draw_preview(self.preview.as_ref()?, window, cx)));
        let shown = unreadable.is_none();
        let blame = self.blame_column(cx);
        let editor = Editor::new(&self.editor)
            // It fills its pane, which has the lines around it.
            .bordered(false)
            .rounded_none()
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
                let tested =
                    !scratch && !outside && detente_core::test_here::may_have(&self.location.path);
                move |menu, window, cx| {
                    let editor = editor.read(cx);
                    let can = editor.context_menu_capabilities();
                    let definition = match on_address(editor) {
                        true => "Open Link",
                        false => "Go to Definition",
                    };
                    let edits = !can.is_disabled() && !can.is_readonly();
                    // With nothing selected, the cursor's line.
                    let copy = !can.is_disabled();
                    let defined = !can.is_disabled() && can.has_definition();
                    let mut groups: Vec<crate::chrome::MaybeItems> = vec![
                        vec![
                            (definition, defined, Box::new(input::GoToDefinition)),
                            ("Find References", true, Box::new(crate::FindReferences)),
                        ],
                        vec![
                            ("Cut", edits, Box::new(input::Cut)),
                            ("Copy", copy, Box::new(input::Copy)),
                            ("Paste", edits, Box::new(input::Paste)),
                            ("Select All", true, Box::new(input::SelectAll)),
                        ],
                    ];
                    if tested {
                        groups.push(vec![("Run Test Here", true, Box::new(crate::RunTestHere))]);
                    }
                    if work_tree {
                        groups.push(vec![
                            ("Rename Symbol...", true, Box::new(crate::Rename)),
                            ("Code Actions...", true, Box::new(crate::CodeActions)),
                            ("Format Document", true, Box::new(crate::FormatDocument)),
                        ]);
                    }
                    if !scratch && !outside {
                        groups.push(vec![
                            ("Blame", true, Box::new(crate::ToggleBlame)),
                            ("File History...", true, Box::new(crate::FileHistory)),
                            ("Pull Request of Line", true, Box::new(crate::PullOfLine)),
                            ("Open in Your Editor", true, Box::new(crate::OpenInEditor)),
                            ("Open in GitHub", true, Box::new(crate::OpenInGitHub)),
                            ("Copy GitHub Link", true, Box::new(crate::CopyGitHubLink)),
                        ]);
                    }
                    crate::chrome::fill_menu(menu, groups, window, cx)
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
            .children(self.disk_bar(modified, cx))
            .children(self.hidden_bar(cx))
            .children(self.find_bar(cx))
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
                                h_flex().size_full().children(blame).child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .child(editor)
                                        .on_mouse_down(
                                            gpui::MouseButton::Left,
                                            cx.listener(Self::clicked_through),
                                        ),
                                ),
                            )
                            .child(self.keep_place())
                            .child(self.paint_tests(cx))
                            .child(self.paint_badges(cx))
                            .child(self.paint_notes(cx))
                            .child(self.paint_changes(cx))
                            .when(painted, |d| d.child(self.paint_numbers(relative, cx)))
                            .child(self.paint_block_cursor(block, cx))
                            .children(self.peek_panel(cx))
                            .children(self.rename_panel(cx))
                            .children(self.change_panel(cx)),
                    })
                    .children(picker),
            )
            .children(
                self.vim_search_prompt(cx)
                    .map(|prompt| div().px_2().border_t_1().border_color(border).child(prompt)),
            )
            .children(
                self.vim_question_prompt(cx)
                    .map(|prompt| div().px_2().border_t_1().border_color(border).child(prompt)),
            )
            .children(
                self.line_prompt()
                    .map(|prompt| div().px_2().border_t_1().border_color(border).child(prompt)),
            )
            .children(problem)
            .child(
                crate::chrome::status_bar(cx)
                    .child(div().flex_auto().min_w_0().truncate().child(match mode {
                        Some(mode) => {
                            let recording = self.vim_recording(cx);
                            let said = recording.map(|said| said + "  ").unwrap_or_default();
                            format!("{mode}  {said}{}", self.status)
                        }
                        None => self.status.clone(),
                    }))
                    .children(self.searching.as_ref().map(|name| {
                        div()
                            .flex_none()
                            .text_color(info)
                            .child(format!("searching for {name}..."))
                    }))
                    .children(server)
                    .children(problems)
                    .when(shown, |d| {
                        d.child(
                            div()
                                .id("cursor-position")
                                .debug_selector(|| "cursor-position".into())
                                .flex_none()
                                .whitespace_nowrap()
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
                    })
                    .child(crate::chrome::status_end(self.kind, cx)),
            )
    }
}

impl CodeView {
    /// Goes to the definition of the name clicked on with the key for shortcuts when the editor
    /// did not: it follows only one already found with the mouse on it.
    fn clicked_through(
        &mut self,
        click: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let held = click.modifiers;
        if self.followed.get() || !held.secondary(cx) || held.alt || held.shift {
            return;
        }
        let editor = self.editor.read(cx);
        let (text, cursor) = (editor.text().to_string(), editor.cursor());
        let on_name = word_at(&text, cursor).is_some_and(|(range, name)| {
            let drawn = editor.range_to_bounds(&range);
            occurrences::is_name(name) && drawn.is_some_and(|at| at.contains(&click.position))
        });
        if on_name && click.click_count == 1 && !self.scratch {
            window.dispatch_action(Box::new(input::GoToDefinition), cx);
        }
    }

    /// The actions that go elsewhere: back and forward, references, definitions, problems,
    /// and the pickers.
    fn navigation(&self, view: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        view
            // The editor looks for it, as it does for a name under the mouse.
            .capture_action(cx.listener(|this, _: &input::GoToDefinition, _, cx| {
                this.definition_asked.set(true);
                let asked = this.definition_asked.clone();
                cx.defer(move |_| asked.set(false));
            }))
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
            .on_action(cx.listener(|this, _: &crate::NextProblem, window, cx| {
                this.step_problem(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::PreviousProblem, window, cx| {
                this.step_problem(false, window, cx);
            }))
            // Those of another revision are the workspace's to show.
            .on_action(cx.listener(|this, _: &crate::NextResult, window, cx| {
                if !this.step_result(true, window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &crate::PreviousResult, window, cx| {
                if !this.step_result(false, window, cx) {
                    cx.propagate();
                }
            }))
            .when(self.server.is_some(), |d| {
                d.on_action(
                    cx.listener(|this, _: &crate::RestartLanguageServer, _, cx| {
                        this.restart_server(cx);
                    }),
                )
            })
            .on_action(crate::chrome::do_named)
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
            .child(self.path_line(modified, cx))
            .when(
                self.unreadable.is_none()
                    && picture::format_of(&self.location.path) == Some(ImageFormat::Svg),
                |d| {
                    d.child(
                        Button::new("show-image")
                            .outline()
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
                        .outline()
                        .xsmall()
                        .label(match self.previewing() {
                            true => "Show Text",
                            false => "Preview",
                        })
                        .on_click(
                            cx.listener(|this, _, window, cx| this.toggle_preview(window, cx)),
                        ),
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
            code.choose(choices, "definitions", window, cx);
        }
        let this = cx.entity().downgrade();
        let saving = this.clone();
        crate::guard::watch(
            window,
            cx,
            |_, _| {},
            move |cx| crate::guard::Loss {
                files: this
                    .read_with(cx, |code, cx| code.all_unsaved(cx))
                    .unwrap_or_default(),
                ..crate::guard::Loss::default()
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
    use super::{Path, PathBuf, block_char, path_of, uri};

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
