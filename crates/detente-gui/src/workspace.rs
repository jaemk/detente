//! A workspace window (WORKSP-1 to WORKSP-3): a tree of splits whose leaves are panes of tabs,
//! each tab a code, diff, or conflict view from any repository with an id unique within the
//! window.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use detente_core::command::{self, Direction, Layout, Lines, Owner, Shows, Style, ViewInfo};
use detente_core::git::Repo;
use detente_core::github::{PullRequest, Repository, Viewed};
use detente_core::job_log::JobLog;
use detente_core::navigate::Location;
use detente_core::remotes::Push;
use gpui::assets::IconName;
use gpui::component::Icon;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::resizable::{ResizableState, h_resizable, resizable_panel, v_resizable};
use gpui::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui::{
    AnyElement, Context, DragMoveEvent, Entity, Focusable, MouseButton, NavigationDirection,
    Window, div, prelude::*, px,
};

use crate::branches::{GitChoice, Pick};
use crate::chrome::{PathText, name_text, path_text};
use crate::code::{CodeView, GoBeside, RunTestAt};
use crate::conflicts::ConflictView;
use crate::diff::{ChecksFinished, DiffView};
use crate::findings::Found;
use crate::graph::GraphView;
use crate::guard::Loss;
use crate::ids::{self, Counted};
use crate::issue::{IssueTab, ShownIssue};
use crate::menu_bar::{Marks, MenuBar};
use crate::notify::{Subject, notify};
use crate::panes::Beside;
use crate::questions::Asked;
use crate::remotes::Sync;
use crate::reopen::Reopen;
use crate::restore::Waiting;
use crate::run_page::RunTab;
use crate::settings_view::SettingsView;
use crate::test_run::{State as TestState, TestRun};
use crate::tours::Touring;
use crate::{
    AcceptFinding, CloseTab, DismissFinding, GoBack, GoForward, MessageAgent, MoveTabToNextPane,
    MoveTabToPreviousPane, NextActivity, NextFinding, NextPane, NextStep, PreviousActivity,
    PreviousFinding, PreviousPane, PreviousStep, ReopenTab, SplitDown, SplitRight,
    WORKSPACE_CONTEXT,
};
use detente_core::command::Triage;

/// The commits a history lists at a time.
const HISTORY_PAGE: usize = 200;

/// What the wait for a diff is called.
pub(crate) const READING_CHANGES: &str = "Reading the changes...";

/// The side panel's width until dragged.
pub const SIDE_WIDTH: f32 = 360.;

/// The narrowest the side panel is dragged to.
pub const MIN_SIDE_WIDTH: f32 = 200.;

/// What the file tree and the side panel leave the views between them, narrowing in a window with
/// less.
const VIEWS_WIDTH: f32 = 420.;

/// The width of the strip a hidden panel leaves.
const STRIP_WIDTH: f32 = 28.;

/// The side panel's edge, being dragged to resize it.
#[derive(Clone)]
pub struct DraggedSide;

/// A section of the side panel, each shown under its tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideTab {
    Question,
    Patch,
    Tour,
    Findings,
    Messages,
    Conversation,
    Threads,
    PullRequests,
    Activity,
}

impl SideTab {
    pub fn label(self) -> &'static str {
        match self {
            SideTab::Question => "Question",
            SideTab::Patch => "Patch",
            SideTab::Tour => "Tour",
            SideTab::Findings => "Findings",
            SideTab::Messages => "Messages",
            SideTab::Conversation => "Conversation",
            SideTab::Threads => "Threads",
            // Issues and Actions runs are in it too.
            SideTab::PullRequests => "GitHub",
            SideTab::Activity => "Activity",
        }
    }

    /// Its name in a command's answer.
    fn name(self) -> String {
        match self {
            SideTab::PullRequests => "pull_requests".into(),
            _ => self.label().to_lowercase(),
        }
    }
}

impl Render for DraggedSide {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub struct Tab {
    pub id: u64,
    pub view: View,
}

/// Where the keys were in a view.
struct KeysIn {
    /// The view's own.
    own: gpui::FocusHandle,
    /// The box of it that had them as they left it last, if one had.
    last: Option<gpui::WeakFocusHandle>,
    _left: gpui::Subscription,
}

/// What the button of a notice opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoticeMore {
    /// The page on GitHub of something that could not be read.
    Page(String),
    /// The crash log.
    Log(std::path::PathBuf),
    /// The files with edits left of the last run, while there are some.
    OpenKept,
    /// Lets go of those edits.
    DropKept,
    /// What the link is to, once its repository is cloned to the folder named.
    Clone(detente_core::links::Link, String),
}

/// What a tab shows (WORKSP-3).
#[derive(Clone)]
pub enum View {
    Code(Entity<CodeView>),
    Diff(Entity<DiffView>),
    Conflicts(Entity<ConflictView>),
    Issue(Entity<IssueTab>),
    /// The settings, as controls (WORKSP-12).
    Settings(Entity<SettingsView>),
    /// A repository's commit graph (GITOPS-8).
    Graph(Entity<GraphView>),
    /// A run of a repository's tests (REVIEW-12).
    TestRun(Entity<TestRun>),
    /// A run of a GitHub Actions workflow (REVIEW-14).
    Run(Entity<RunTab>),
    /// A tab kept from the last run and not read yet (WORKSP-1).
    Waiting(Entity<Waiting>),
}

impl View {
    /// What takes the keyboard when the view is shown: the code view's editor, or the diff.
    pub fn focus_handle(&self, cx: &gpui::App) -> gpui::FocusHandle {
        match self {
            View::Waiting(v) => v.read(cx).focus.clone(),
            View::Code(v) => v.read(cx).editor.focus_handle(cx),
            View::Diff(v) => v.focus_handle(cx),
            View::Conflicts(v) => v.read(cx).focus_handle(cx),
            View::Issue(v) => v.read(cx).focus.clone(),
            View::Settings(v) => v.read(cx).focus.clone(),
            View::Graph(v) => v.read(cx).focus.clone(),
            View::TestRun(v) => v.read(cx).focus.clone(),
            View::Run(v) => v.read(cx).focus.clone(),
        }
    }

    pub fn title(&self, cx: &gpui::App) -> String {
        match self {
            View::Code(v) => v.read(cx).title(),
            View::Diff(v) => v.read(cx).title(),
            View::Conflicts(v) => v.read(cx).title(),
            View::Issue(v) => v.read(cx).title.clone(),
            View::Settings(_) => "Settings".to_owned(),
            View::Graph(v) => v.read(cx).title(),
            View::TestRun(v) => v.read(cx).title(),
            View::Run(v) => v.read(cx).title(),
            View::Waiting(v) => v.read(cx).title.clone(),
        }
    }

    /// Tells the view whether it is its pane's shown tab: one behind another is not polled.
    fn set_in_front(&self, front: bool, cx: &gpui::App) {
        match self {
            View::Code(v) => v.read(cx).in_front.set(front),
            View::Diff(v) => v.read(cx).in_front.set(front),
            View::Graph(v) => v.read(cx).in_front.set(front),
            View::Run(v) => v.read(cx).in_front.set(front),
            View::Conflicts(_)
            | View::Issue(_)
            | View::Settings(_)
            | View::TestRun(_)
            | View::Waiting(_) => {}
        }
    }

    /// The view's tab label.
    pub fn label(&self, cx: &gpui::App) -> String {
        label(self, cx)
    }

    /// Whether closing the view loses work: unsaved edits, or text written for GitHub and
    /// not sent.
    pub fn modified(&self, cx: &gpui::App) -> bool {
        match self {
            View::Code(v) => v.read(cx).has_unsaved(cx),
            View::Diff(v) => v.read(cx).has_unsent(cx),
            View::Conflicts(v) => v.read(cx).has_unwritten(),
            View::Settings(v) => v.read(cx).has_unwritten(cx),
            View::Graph(v) => v.read(cx).has_edited_plan(cx),
            // What is written on an issue is kept when its tab closes.
            View::Issue(_) | View::TestRun(_) | View::Run(_) | View::Waiting(_) => false,
        }
    }

    /// How the text of the file it shows stands to that, for an agent.
    pub(crate) fn edits(&self, cx: &gpui::App) -> command::Unsaved {
        (self.code()).map_or_else(Default::default, |v| v.read(cx).edits(cx))
    }

    /// What the view's tab says under the mouse: its title, and the files navigated away from with
    /// unsaved edits, which the label does not name.
    pub fn tooltip(&self, cx: &gpui::App) -> String {
        let title = self.title(cx);
        let title = title.strip_prefix("detente: ").unwrap_or(&title);
        match self {
            // As its header has it.
            View::Issue(_) => crate::chrome::plain_title(title),
            View::Diff(v) if v.read(cx).pull.is_some() => crate::chrome::plain_title(title),
            View::Code(v) => match v.read(cx).left_unsaved().as_slice() {
                [] => title.to_owned(),
                left => {
                    let left: Vec<_> = left.iter().map(|path| path.display().to_string()).collect();
                    format!("{title}\nUnsaved edits in {}", left.join(", "))
                }
            },
            _ => title.to_owned(),
        }
    }

    /// Whether the view shows a work tree file deleted on disk.
    fn gone(&self, cx: &gpui::App) -> bool {
        self.code().is_some_and(|v| v.read(cx).gone())
    }

    pub fn code(&self) -> Option<&Entity<CodeView>> {
        match self {
            View::Code(v) => Some(v),
            _ => None,
        }
    }

    pub fn diff(&self) -> Option<&Entity<DiffView>> {
        match self {
            View::Diff(v) => Some(v),
            _ => None,
        }
    }

    pub fn graph(&self) -> Option<&Entity<GraphView>> {
        match self {
            View::Graph(v) => Some(v),
            _ => None,
        }
    }

    pub fn conflicts(&self) -> Option<&Entity<ConflictView>> {
        match self {
            View::Conflicts(v) => Some(v),
            _ => None,
        }
    }

    fn element(&self) -> AnyElement {
        match self {
            View::Code(v) => v.clone().into_any_element(),
            View::Diff(v) => v.clone().into_any_element(),
            View::Conflicts(v) => v.clone().into_any_element(),
            View::Issue(v) => v.clone().into_any_element(),
            View::Settings(v) => v.clone().into_any_element(),
            View::Graph(v) => v.clone().into_any_element(),
            View::TestRun(v) => v.clone().into_any_element(),
            View::Run(v) => v.clone().into_any_element(),
            View::Waiting(v) => v.clone().into_any_element(),
        }
    }
}

/// A leaf of the split tree: tabs, one of them shown.
pub struct Pane {
    /// Unique within the window.
    pub id: u64,
    pub tabs: Vec<Tab>,
    /// The index of the shown tab.
    pub active: usize,
    /// The tab strip's scroll position.
    pub(crate) scroll: gpui::ScrollHandle,
    /// The tab the strip last scrolled into view: it scrolls again when another is shown.
    pub(crate) revealed: std::cell::Cell<Option<u64>>,
}

impl Pane {
    pub(crate) fn new(id: u64, tabs: Vec<Tab>, active: usize) -> Self {
        Pane {
            id,
            tabs,
            active,
            scroll: Default::default(),
            revealed: Default::default(),
        }
    }
}

/// The start of a key sequence typed, and what can follow it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyHint {
    /// The keys typed so far, e.g. `g`.
    pub typed: String,
    /// The keys that can come next and the titles of their actions, by keys.
    pub next: Vec<(String, String)>,
}

pub enum Node {
    Pane(Pane),
    Split {
        /// Unique within the window; a new split gets a new id, so its sizes start even.
        id: u64,
        direction: Direction,
        children: Vec<Node>,
    },
}

/// What showing a place reads from git.
enum PlaceRead {
    /// The repository and the file's text, `None` for the view to read and say why not.
    File(Repo, Option<String>),
    /// The repository, the base, and what the diff reads.
    Diff(Repo, String, Box<crate::diff::Read>),
    /// The repository, the text of the file with its markers, and the conflicts it is one of.
    Conflicts(Repo, Option<String>, Box<detente_core::resolution::Session>),
}

impl PlaceRead {
    fn new(place: &command::Place) -> Result<Self, String> {
        let repo = Repo::discover(&place.repo).map_err(|e| e.to_string())?;
        if !place.diff {
            let text = repo.read(place.rev.as_deref(), &place.path).ok();
            if place.rev.is_none()
                && repo.is_unmerged(&place.path)
                && let Ok(session) = detente_core::resolution::Session::load(&repo)
                && session.files.iter().any(|file| file.path == place.path)
            {
                return Ok(Self::Conflicts(repo, text, Box::new(session)));
            }
            return Ok(Self::File(repo, text));
        }
        let base = place.base.clone().unwrap_or_else(|| "HEAD".into());
        let read = crate::diff::Read::new(&repo, &base, place.rev.as_deref(), None)?;
        Ok(Self::Diff(repo, base, Box::new(read)))
    }
}

pub struct Workspace {
    /// The window's id, unique within the app.
    pub id: u64,
    pub root: Node,
    /// The id of the focused pane, where `open` puts views by default.
    pub focused: u64,
    next_pane: u64,
    /// The tab the middle button went down on: it closes when the button comes up there.
    middle_pressed: Option<u64>,
    next_split: u64,
    next_view: u64,
    /// The views an agent session opened.
    agent_views: std::collections::HashSet<u64>,
    /// The focus highlight `open` placed in each view, by view id; the next open replaces it.
    opened_at: HashMap<u64, u64>,
    /// The decided questions, tours, and patches whose result the agent has read.
    pub(crate) told: HashSet<(command::AskedKind, u64)>,
    pub(crate) followed: crate::findings::Followed,
    /// Questions asked in the window (AGENT-4), oldest first, answered ones included.
    pub questions: Vec<Asked>,
    /// Tours given in the window (AGENT-5), oldest first, finished ones included.
    pub tours: Vec<Touring>,
    /// Findings added to the window (AGENT-6), oldest first.
    pub findings: Vec<Found>,
    /// The finding the user selected, whose detail the panel shows.
    pub selected_finding: Option<u64>,
    /// The removal of findings the panel is asking to have confirmed.
    pub(crate) removing_findings: Option<crate::findings::Removing>,
    /// The comment box of the finding selected, made with the first findings.
    pub finding_comment: Option<Entity<gpui::component::input::TextareaState>>,
    /// Where the list of findings is scrolled to.
    pub finding_scroll: gpui::ScrollHandle,
    /// The agent session the window belongs to (AGENT-1), once one sent it a command.
    pub session: Option<AgentSession>,
    /// What commands did in the window (WORKSP-10), oldest first.
    pub activity: Vec<crate::activity::Activity>,
    /// The activity entry shown last, where stepping continues from.
    pub activity_at: Option<usize>,
    /// Whether a timer draws the activity list again for its ages.
    pub(crate) ageing: bool,
    /// The activity list's scroll position, kept as entries come.
    pub(crate) activity_scroll: gpui::UniformListScrollHandle,
    /// Whether the activity panel shows only its header.
    pub activity_collapsed: bool,
    /// The side panel's width in pixels, set by dragging its edge.
    pub side_width: f32,
    /// Whether the side panel is hidden to a strip. It shows regardless while something in it
    /// waits for the user, until they put it away.
    pub side_hidden: bool,
    /// Whether the user hid the side panel while something in it waited for them, which holds
    /// until the agent adds something.
    side_put_away: bool,
    /// Whether the user showed the side panel while it held only the activity, which starts
    /// hidden.
    pub side_shown: bool,
    /// The side panel's section shown, when the user or a section that came chose one.
    pub side_tab: Option<SideTab>,
    /// The side panel's sections when last drawn, in order.
    pub side_present: Vec<SideTab>,
    /// Whether it was last drawn as a strip.
    side_folded: bool,
    /// The last question, patch, tour, and finding when the side panel was last drawn, by id, to
    /// bring one the agent adds to the front.
    side_seen: [u64; 4],
    /// The file tree on the window's left (WORKSP-13).
    pub tree: crate::tree::FileTree,
    /// The search the next file a diff view opens in a code view starts there.
    search_on_open: Option<crate::code::Search>,
    /// Views shown before, to go back to (NAVIGA-3), most recent last.
    pub visited: Vec<u64>,
    /// Views gone back from, to go forward to, most recent last.
    pub revisit: Vec<u64>,
    /// The view of the pane a click under way gave the focus, until the click is done.
    clicked_into: Option<u64>,
    /// Where the keys were in the views shown, by the view's id.
    keys_in: HashMap<u64, KeysIn>,
    /// The pane a dragged tab would split if dropped, and which way.
    split_drop: Option<(u64, Direction)>,
    /// Tabs closed, to open again, most recent last.
    pub closed: Vec<crate::reopen::Closed>,
    /// What was shown, most recent last.
    pub(crate) used: Vec<crate::used::Used>,
    /// How each split shares its room, by its id.
    pub(crate) splits: HashMap<u64, gpui::Entity<ResizableState>>,
    /// The tab being opened again, once git has read it.
    pub(crate) reopening: Option<gpui::Task<()>>,
    /// Messages the user sent the agent (AGENT-9), oldest first, until it reads them.
    pub messages: Vec<command::Message>,
    /// The waits for them of agents, each while it is held.
    pub(crate) listeners: Vec<std::rc::Weak<()>>,
    /// Whether an agent was told of the messages, and has yet to read them.
    pub(crate) told_of_messages: bool,
    /// Whether the session's agent was told how to wait for what it asks.
    advised: bool,
    /// The message being written, if one is.
    pub composing: Option<crate::messages::Composing>,
    /// The waiting message whose removal is being confirmed, by position and note.
    pub(crate) removing_message: Option<(usize, String)>,
    /// The open question chosen to show over the oldest, while it is open.
    pub(crate) question_shown: Option<u64>,
    /// The pending proposal chosen to show over the oldest, while it is pending.
    pub(crate) proposal_shown: Option<u64>,
    /// What the user wrote of patches the agent cancelled: each stays in the panel until they
    /// close it.
    pub(crate) patches_withdrawn: Vec<crate::proposals::Withdrawn>,
    /// The pull requests listed in the side panel (REVIEW-1), while they are.
    pub pull_list: Option<crate::pulls::PullList>,
    /// What is said in the bar over the panes (e.g. why a folder could not be opened).
    pub notice: Option<String>,
    /// A notice, and what its button opens.
    pub(crate) notice_more: Option<(String, Vec<NoticeMore>)>,
    /// The notice last shown that says something was done: it is drawn as good news.
    notice_done: Option<String>,
    /// Whether a fetch, pull, or push is under way (`sync`).
    pub(crate) syncing: bool,
    /// Takes a notice away after a while ([`Workspace::tell`]).
    pub(crate) notice_leaves: Option<gpui::Task<()>>,
    /// The panel signing in to GitHub, when open.
    pub signing_in: Option<crate::sign_in::SignInPanel>,
    /// The panel updating detente, when open.
    pub updating: Option<crate::update::UpdatePanel>,
    /// Comments written on issues in the list panel and not posted, by work tree and issue
    /// number: an issue shown again has its own back.
    pub issue_drafts: HashMap<(std::path::PathBuf, u64), String>,
    /// The comment being edited and its unsaved text on issues shown before, by the same.
    pub(crate) issue_edits: HashMap<(std::path::PathBuf, u64), detente_core::unsent::CommentEdit>,
    /// The title and description of an issue edited and not saved, by the work tree's root and
    /// the issue's number.
    pub(crate) issue_texts: HashMap<(std::path::PathBuf, u64), detente_core::unsent::TextsEdit>,
    /// The issues shown in tabs, by the work tree's root and the issue's number.
    pub issue_tabs: HashMap<(std::path::PathBuf, u64), ShownIssue>,
    /// The issue last acted on in a tab, which the issue's methods are about.
    pub(crate) issue_at: Option<(std::path::PathBuf, u64)>,
    /// The pull requests being written and not opened yet, by work tree.
    pub new_pulls: HashMap<std::path::PathBuf, crate::new_pull::NewPullForm>,
    /// The issue being written for each work tree.
    pub new_issues: HashMap<std::path::PathBuf, crate::new_issue::NewIssueForm>,
    /// The diff view whose pull request's base the palette is choosing.
    choosing_base: Option<gpui::WeakEntity<DiffView>>,
    /// Patches proposed in the window (AGENT-7), oldest first, decided ones included.
    pub proposals: Vec<crate::proposals::Proposing>,
    /// Counts what was asked to be shown once git has read it, so a later one replaces one
    /// still being read.
    pub(crate) shows_asked: u64,
    /// The patch accepted last, which can still be taken back.
    pub taken: Option<crate::proposals::Taken>,
    /// The window's own focus, so its key bindings work when no view or box has the focus;
    /// made on the first render.
    pub(crate) focus: Option<gpui::FocusHandle>,
    /// The menus along the window's top, where the platform has no menu bar.
    pub menu_bar: Option<Entity<MenuBar>>,
    /// When the user last pressed a key or button in the window.
    pub(crate) last_input: Option<Instant>,
    /// When the last key that wrote a character was.
    pub(crate) last_typed: Option<Instant>,
    /// Whether an agent's command that moves a view is running.
    pub(crate) of_agent: bool,
    /// Whether an agent's command is running with its moves held (WORKSP-7).
    pub(crate) holding: bool,
    /// Set when a held command moved the focus anyway, since what had it went away: the focus
    /// stays where it moved.
    pub(crate) refocused: bool,
    /// Whether the agent's last move was held.
    pub held: bool,
    /// Where the agent moved while its moves were held, until the user goes there.
    pub pending: Option<crate::follow::Pending>,
    /// The command palette, while open.
    pub palette: Option<crate::palette::Palette>,
    /// The repository this window keeps its tabs for (WORKSP-1).
    pub(crate) kept: Option<crate::restore::Kept>,
    /// The settings error the user dismissed: its bar shows again when the error changes.
    pub dismissed_settings_error: Option<String>,
    /// The keys that can follow the start of a sequence typed, while one is (`g`, `ctrl-w`).
    pub key_hint: Option<KeyHint>,
    /// Updates [`Workspace::key_hint`] as keys are typed; made at the first draw.
    pending_keys: Option<gpui::Subscription>,
}

/// An agent session's hold on a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSession {
    /// What its requests call it.
    pub name: String,
    /// Titles the window: its name, unless the agent set another.
    pub label: String,
    /// Where its agent works, once it said so.
    pub dir: Option<std::path::PathBuf>,
    pub link: Link,
}

/// How an agent session reaches its window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    /// An MCP session (AGENT-1) sending on this app connection.
    Connection(u64),
    /// A named session (AGENT-10), whose window outlives each connection.
    Named,
    /// The session ended (disconnected) at `at`: its connection closed, or the named session was
    /// ended. Its next command takes the window back.
    Ended { named: bool, at: Instant },
}

impl AgentSession {
    pub fn new(name: String, link: Link) -> Self {
        AgentSession {
            label: name.clone(),
            name,
            dir: None,
            link,
        }
    }

    /// Whether its agent may still ask for something.
    pub(crate) fn connected(&self) -> bool {
        !matches!(self.link, Link::Ended { .. })
    }

    /// Whether this is named session `name`'s hold, whether or not it ended.
    pub fn is_named(&self, name: &str) -> bool {
        self.name == name && matches!(self.link, Link::Named | Link::Ended { named: true, .. })
    }

    /// Whether the window is one that an MCP session called `name`, whose agent worked in `dir`,
    /// left before another one of these started, `running` ago (AGENT-1): one that ran beside it
    /// is no later process of the session.
    pub(crate) fn left_to(&self, name: &str, dir: &std::path::Path, running: Duration) -> bool {
        // A client starts the next process while the app has yet to see that the last one ended.
        const SEEN: Duration = Duration::from_secs(1);
        self.name == name
            && self.dir.as_deref() == Some(dir)
            && matches!(self.link, Link::Ended { named: false, at } if at.elapsed() + SEEN >= running)
    }

    /// That the session ended and what takes its window back, once it did.
    pub fn disconnected(&self) -> Option<String> {
        let Link::Ended { named, .. } = self.link else {
            return None;
        };
        let back = match &self.dir {
            _ if named => " Its next command reconnects this window.".to_owned(),
            Some(dir) => format!(
                " The next one started in {} takes this window back, unless it left others too.",
                crate::start::home_relative(dir)
            ),
            None => String::new(),
        };
        let label = &self.label;
        Some(format!("Agent session \"{label}\" disconnected.{back}"))
    }
}

impl Workspace {
    pub fn new(id: u64) -> Self {
        Workspace {
            id,
            middle_pressed: None,
            root: Node::Pane(Pane::new(1, Vec::new(), 0)),
            focused: 1,
            next_pane: 2,
            next_split: 1,
            next_view: 1,
            agent_views: Default::default(),
            opened_at: HashMap::new(),
            told: HashSet::new(),
            followed: Default::default(),
            questions: Vec::new(),
            tours: Vec::new(),
            findings: Vec::new(),
            selected_finding: None,
            removing_findings: None,
            finding_comment: None,
            finding_scroll: gpui::ScrollHandle::new(),
            session: None,
            activity: Vec::new(),
            activity_at: None,
            ageing: false,
            activity_scroll: gpui::UniformListScrollHandle::new(),
            activity_collapsed: false,
            side_width: SIDE_WIDTH,
            side_hidden: false,
            side_put_away: false,
            side_shown: false,
            side_tab: None,
            side_present: Vec::new(),
            side_folded: false,
            side_seen: [0; 4],
            tree: Default::default(),
            search_on_open: None,
            visited: Vec::new(),
            revisit: Vec::new(),
            clicked_into: None,
            keys_in: HashMap::new(),
            split_drop: None,
            closed: Vec::new(),
            used: Vec::new(),
            splits: HashMap::new(),
            reopening: None,
            messages: Vec::new(),
            listeners: Vec::new(),
            told_of_messages: false,
            advised: false,
            composing: None,
            removing_message: None,
            question_shown: None,
            proposal_shown: None,
            patches_withdrawn: Vec::new(),
            pull_list: None,
            notice: None,
            notice_more: None,
            notice_done: None,
            notice_leaves: None,
            syncing: false,
            signing_in: None,
            updating: None,
            issue_drafts: HashMap::new(),
            issue_edits: HashMap::new(),
            issue_texts: HashMap::new(),
            issue_tabs: HashMap::new(),
            issue_at: None,
            new_pulls: HashMap::new(),
            new_issues: HashMap::new(),
            choosing_base: None,
            proposals: Vec::new(),
            shows_asked: 0,
            taken: None,
            focus: None,
            menu_bar: None,
            last_input: None,
            last_typed: None,
            of_agent: false,
            holding: false,
            refocused: false,
            held: false,
            pending: None,
            palette: None,
            kept: None,
            dismissed_settings_error: None,
            key_hint: None,
            pending_keys: None,
        }
    }

    /// The window's title: the shown view's, after its agent session's label (marked when the
    /// session disconnected).
    pub fn title(&self, cx: &gpui::App) -> String {
        let view = self
            .active_view()
            .map_or_else(|| "detente".into(), |view| view.title(cx));
        match &self.session {
            None => view,
            Some(AgentSession {
                label,
                link: Link::Ended { .. },
                ..
            }) => format!("{label} (disconnected) - {view}"),
            Some(AgentSession { label, .. }) => format!("{label} - {view}"),
        }
    }

    /// Sets the window's title to [`Self::title`] when it is not already.
    fn refresh_title(&self, window: &mut Window, cx: &gpui::App) {
        let title = self.title(cx);
        if window.window_title() != title {
            window.set_window_title(&title);
        }
    }

    /// Gives the window to agent session `name` reaching it by `link`, titling it.
    pub fn attach(
        &mut self,
        name: String,
        link: Link,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let held = self.session.clone().filter(|held| held.name == name);
        let mut session = held.unwrap_or_else(|| AgentSession::new(name, link));
        session.link = link;
        self.hold(session, window, cx);
    }

    /// Titles the window with `label`, when there is one, for agent session `name`, whose agent
    /// works in `dir` ([`detente_core::command::Command::DescribeSession`]).
    pub(crate) fn describe_session(
        &mut self,
        name: String,
        label: Option<String>,
        dir: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let held = self.session.clone().filter(|held| held.name == name);
        let mut session = held.unwrap_or_else(|| {
            let (named, at) = (false, Instant::now());
            AgentSession::new(name, Link::Ended { named, at })
        });
        if let Some(label) = label {
            session.label = label;
        }
        session.dir = Some(dir.clone());
        self.hold(session, window, cx);
        self.list_session_files(dir, cx);
    }

    fn hold(&mut self, session: AgentSession, window: &mut Window, cx: &mut Context<Self>) {
        let session = Some(session);
        if self.session != session {
            self.session = session;
            self.refresh_title(window, cx);
            cx.notify();
            // The others say who reads their messages.
            cx.refresh_windows();
        }
    }

    /// Whether the window's session is told now, for the first time, how to wait for the user.
    pub(crate) fn advise(&mut self) -> bool {
        !std::mem::replace(&mut self.advised, true)
    }

    /// Marks the window disconnected when its session sent on `connection`. Returns whether it
    /// did.
    pub fn detach(&mut self, connection: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match &self.session {
            Some(session) if session.link == Link::Connection(connection) => {
                self.end_session(false, window, cx);
                true
            }
            _ => false,
        }
    }

    /// Marks the window disconnected when named session `name` (AGENT-10) holds it. Returns
    /// whether it did.
    pub fn end_named(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match &self.session {
            Some(session) if session.name == name && session.link == Link::Named => {
                self.end_session(true, window, cx);
                true
            }
            _ => false,
        }
    }

    fn end_session(&mut self, named: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = &mut self.session {
            let at = Instant::now();
            session.link = Link::Ended { named, at };
            self.advised = false;
            self.refresh_title(window, cx);
            cx.notify();
            cx.refresh_windows();
        }
    }

    /// The bar saying the window's agent session ended, when it did.
    fn disconnected_bar(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let said = self.session.as_ref()?.disconnected()?;
        let theme = cx.theme();
        Some(
            div()
                .px_3()
                .py_1()
                .text_sm()
                .bg(crate::chrome::tint(theme.warning, 0.15))
                .border_b_1()
                .border_color(theme.border)
                .child(said)
                .into_any_element(),
        )
    }

    /// Lists what can follow the keys typed while they start a sequence.
    fn update_key_hint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hint = window.pending_input_keystrokes().map(|typed| {
            let typed = typed.to_vec();
            let os = cx.platform_info().os;
            let menus = crate::menu_bar::labels(cx);
            let mut next: Vec<(String, String)> = window
                .possible_bindings_for_input(&typed)
                .iter()
                .filter(|b| b.action().name() != "zed::NoAction")
                .map(|b| {
                    let keys = b.keystrokes()[typed.len()..]
                        .iter()
                        .map(|k| k.unparse(os))
                        .collect::<Vec<_>>()
                        .join(" ");
                    // As the menus and the palette have it.
                    let name = b.action().name();
                    let title = match menus.get(name) {
                        Some((label, _)) => label.clone(),
                        None => detente_core::palette::title(name),
                    };
                    (keys, title)
                })
                .collect();
            next.sort();
            next.dedup_by(|a, b| a.0 == b.0);
            KeyHint {
                typed: typed
                    .iter()
                    .map(|k| k.unparse(os))
                    .collect::<Vec<_>>()
                    .join(" "),
                next,
            }
        });
        if hint != self.key_hint {
            self.key_hint = hint;
            cx.notify();
        }
    }

    /// The window's menu bar. Where the platform shows the menus instead, they are told what
    /// this window has on while it is in front.
    fn show_menus(
        &mut self,
        focus: gpui::FocusHandle,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<MenuBar>> {
        let marks = Marks(self.turned_on(cx));
        if !crate::menu_bar::SHOWN {
            if window.is_window_active() && cx.try_global() != Some(&marks) {
                cx.set_global(marks);
                cx.defer(|cx| cx.set_menus(crate::menus(cx)));
            }
            return None;
        }
        // The Conflicts menu while conflicts are shown, else those of a review.
        let skip: &[&str] = match self.active_view() {
            Some(View::Conflicts(_)) => &["Review", "Pull Request"],
            _ => &["Conflicts"],
        };
        let view = self.active_view().map(|view| view.focus_handle(cx));
        let places = view.into_iter().chain([focus]).collect();
        let bar = self
            .menu_bar
            .get_or_insert_with(|| cx.new(|cx| MenuBar::new(cx)));
        let bar = bar.clone();
        bar.update(cx, |bar, _| bar.show(skip, marks, places));
        Some(bar)
    }

    /// The actions that turned on what they turn on and off in the window and its shown view, by
    /// name.
    fn turned_on(&self, cx: &gpui::App) -> Vec<&'static str> {
        let side = !self.side_present.is_empty() && !self.side_folded;
        let mut all: Vec<(&dyn gpui::Action, bool)> = vec![
            (&crate::ToggleFileTree, !self.tree.hidden),
            (&crate::ToggleSidePanel, side),
        ];
        match self.active_view() {
            Some(View::Code(code)) => {
                let code = code.read(cx);
                all.push((&crate::ToggleWrap, code.wrapped));
                all.push((&crate::TogglePreview, code.previewing()));
                all.push((&crate::ToggleBlame, code.blaming));
            }
            Some(View::Diff(diff)) => {
                let diff = diff.read(cx);
                let viewed = diff.viewed(diff.path());
                all.push((&crate::ToggleSplit, diff.split));
                all.push((&crate::ToggleAllFiles, diff.all_files()));
                all.push((&crate::ToggleWhitespace, diff.ignore_whitespace));
                all.push((&crate::ToggleViewed, viewed == Some(Viewed::Viewed)));
                all.push((&crate::ToggleWaitingThreads, diff.lists_waiting(cx)));
            }
            Some(View::Conflicts(conflicts)) => {
                all.push((&crate::ToggleBase, conflicts.read(cx).show_base));
            }
            _ => {}
        }
        let on = all.into_iter().filter(|(_, on)| *on);
        on.map(|(action, _)| action.name()).collect()
    }

    /// The box listing what can follow the keys typed, over the window's bottom right corner.
    fn render_key_hint(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let hint = self.key_hint.as_ref().filter(|h| !h.next.is_empty())?;
        let theme = cx.theme();
        let size = window.viewport_size();
        let rows = hint.next.iter().take(24).map(|(keys, title)| {
            h_flex()
                .gap_3()
                .child(
                    div()
                        .w(px(72.))
                        .flex_none()
                        .text_color(theme.foreground)
                        .child(keys.clone()),
                )
                .child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(title.clone()),
                )
        });
        let panel = v_flex()
            .p_2()
            .gap_0p5()
            .text_xs()
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .rounded_md()
            .shadow_md()
            .child(
                div()
                    .pb_1()
                    .text_color(theme.muted_foreground)
                    .child(format!("{} ...", hint.typed)),
            )
            .children(rows)
            .when(hint.next.len() > 24, |d| {
                d.child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(format!("and {} more", hint.next.len() - 24)),
                )
            });
        Some(
            gpui::deferred(
                gpui::anchored()
                    .anchor(gpui::Anchor::BottomRight)
                    .position(gpui::point(size.width - px(12.), size.height - px(36.)))
                    .snap_to_window()
                    .child(panel),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// What the diff in front and the window have to say (its notice, and where the agent went)
    /// over the foot of the panes: they stay where they are as it comes and goes, so a click lands
    /// on what was under the pointer.
    fn said_bars(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mut bars = match self.active_view() {
            Some(View::Diff(diff)) => diff.update(cx, |diff, cx| diff.said_by_window(cx)),
            _ => Vec::new(),
        };
        bars.extend(
            [self.notice_bar(cx), self.pending_bar(cx)]
                .into_iter()
                .flatten(),
        );
        crate::chrome::over_foot(bars, cx)
    }

    /// The window's notice (e.g. why a folder could not be opened), with a button to dismiss it.
    fn notice_bar(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (notice, sign_in) = crate::sign_in::said("notice-sign-in", self.notice.as_ref()?, cx);
        let more = (self.notice_more.as_ref())
            .filter(|(of, _)| self.notice.as_ref() == Some(of))
            .map(|(_, more)| more.clone())
            .unwrap_or_default();
        let kept = crate::unsent::files(cx).count();
        let theme = cx.theme();
        let good = self.notice_is_good();
        let color = if good { theme.success } else { theme.warning };
        Some(
            crate::chrome::said_bar(color)
                .when(good, |d| {
                    d.child(Icon::from(IconName::CircleCheck).small().text_color(color))
                })
                .child(
                    div()
                        .min_w_0()
                        .child(crate::chrome::Said::new("notice", notice)),
                )
                .children(sign_in)
                .children(more.into_iter().filter_map(|more| {
                    let (id, label) = match &more {
                        NoticeMore::Page(_) => ("notice-page", "Open on GitHub".to_owned()),
                        NoticeMore::Log(_) => ("notice-log", "Open Log".to_owned()),
                        NoticeMore::OpenKept | NoticeMore::DropKept if kept == 0 => return None,
                        NoticeMore::OpenKept if kept == 1 => ("notice-kept", "Open File".into()),
                        NoticeMore::OpenKept => ("notice-kept", "Open Files".into()),
                        NoticeMore::DropKept => ("notice-drop-kept", "Discard Edits...".into()),
                        NoticeMore::Clone(_, to) => ("notice-clone", format!("Clone to {to}")),
                    };
                    let button = Button::new(id).debug_selector(move || id.into());
                    let button = match more {
                        NoticeMore::Clone(..) | NoticeMore::OpenKept => button.primary(),
                        _ => button.outline(),
                    };
                    let clicked = cx.listener(move |this, _, window, cx| match &more {
                        NoticeMore::Page(url) => cx.open_url(url),
                        NoticeMore::Log(path) => cx.open_with_system(path),
                        NoticeMore::OpenKept => this.open_kept(window, cx),
                        NoticeMore::DropKept => this.drop_kept(window, cx),
                        NoticeMore::Clone(link, _) => this.clone_link(link.clone(), window, cx),
                    });
                    Some(button.xsmall().label(label).on_click(clicked))
                }))
                .child(
                    Button::new("dismiss-notice")
                        .ghost()
                        .xsmall()
                        .icon(IconName::X)
                        .tooltip("Dismiss")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.notice = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// Shows why an action the user took did nothing, in the notice bar, and logs it. It leaves
    /// after a while, unless something failed (it says what could not be done) or it offers to
    /// sign in.
    pub fn tell(&mut self, error: impl std::fmt::Display, cx: &mut Context<Self>) {
        let error = error.to_string();
        log::info!("{error}");
        self.notice = Some(error.clone());
        let stays = error.contains("could not") || crate::sign_in::of_token(&error);
        self.notice_leaves = (!stays).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(crate::NOTICE_LASTS).await;
                let _ = this.update(cx, |this, cx| {
                    this.notice.take_if(|notice| *notice == error);
                    cx.notify();
                });
            })
        });
        cx.notify();
    }

    /// [`Self::tell`] of something the user asked for that was done.
    pub(crate) fn tell_done(&mut self, done: impl std::fmt::Display, cx: &mut Context<Self>) {
        self.tell(done, cx);
        self.notice_done = self.notice.clone();
    }

    /// Whether the notice bar says that something was done, not why something was not.
    pub fn notice_is_good(&self) -> bool {
        self.notice.is_some() && self.notice == self.notice_done
    }

    /// [`Self::tell`] of something that ran a while and failed: it stays until dismissed.
    pub(crate) fn tell_failed(&mut self, error: impl std::fmt::Display, cx: &mut Context<Self>) {
        self.tell(error, cx);
        self.notice_leaves = None;
    }

    /// Takes away what [`Self::tell_failed`] said, which is of the past once something is begun again.
    pub(crate) fn forget_failure(&mut self) {
        let asks = |(why, _): &(String, _)| Some(why) == self.notice.as_ref();
        let asks = self.notice_more.as_ref().is_some_and(asks);
        if self.notice_leaves.is_none() && !self.notice_is_good() && !asks {
            self.notice = None;
        }
    }

    /// The bar saying what in the settings file could not be put in effect (an unknown action
    /// in `[keys]`, a font not installed, a file that does not parse), with buttons to open the
    /// file and dismiss the bar until the error changes.
    fn settings_bar(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let error = crate::settings::error(cx)?;
        if self.dismissed_settings_error.as_ref() == Some(&error) {
            return None;
        }
        let theme = cx.theme();
        let dismissed = error.clone();
        Some(
            h_flex()
                .gap_2()
                .px_3()
                .py_1()
                .text_sm()
                .bg(crate::chrome::tint(theme.danger, 0.12))
                .border_b_1()
                .border_color(theme.border)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(format!("Settings not applied: {error}")),
                )
                .child(
                    Button::new("open-settings")
                        .ghost()
                        .xsmall()
                        .label("Open Settings File")
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(crate::OpenSettings), cx)
                        }),
                )
                .child(
                    Button::new("dismiss-settings-error")
                        .ghost()
                        .xsmall()
                        .icon(IconName::X)
                        .tooltip("Dismiss")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dismissed_settings_error = Some(dismissed.clone());
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// The bar offering to install a language server that is not installed (ARCH-4): the
    /// command that installs it, with buttons to run it, cancel it, copy it, or not install
    /// it, this run or ever.
    fn missing_server_bar(&self, cx: &Context<Self>) -> Option<AnyElement> {
        use crate::lsp::Install;
        let missing = crate::lsp::first_missing(cx)?;
        let theme = cx.theme();
        let program = missing.program().to_owned();
        let shown = missing.install.as_ref().map(|c| c.join(" "));
        let text = match &missing.state {
            Install::Asking => format!(
                "{program} ({} language server) is not installed, so definitions and references \
                 are searched for by name. {}",
                missing.language, missing.how
            ),
            Install::Installing => format!(
                "Installing {program}: {}...",
                shown.clone().unwrap_or_default()
            ),
            Install::Failed(error) => format!(
                "Could not install {program}: {error}. Run `{}` in a terminal.",
                shown.clone().unwrap_or_default()
            ),
        };
        let command = missing.command.clone();
        let program_to_skip = program.clone();
        let asking = missing.state == Install::Asking;
        let busy = missing.state == Install::Installing;
        Some(
            h_flex()
                .gap_2()
                .px_3()
                .py_1()
                .text_sm()
                .bg(crate::chrome::tint(theme.info, 0.12))
                .border_b_1()
                .border_color(theme.border)
                .child(div().flex_1().min_w_0().child(text))
                .children((asking && shown.is_some()).then(|| {
                    let command = command.clone();
                    Button::new("install-server")
                        .small()
                        .primary()
                        .label("Install")
                        .tooltip(shown.clone().unwrap_or_default())
                        .on_click(move |_, _, cx| crate::lsp::install(&command, cx))
                }))
                .children(shown.filter(|_| !busy).map(|shown| {
                    Button::new("copy-install")
                        .small()
                        .ghost()
                        .label("Copy Command")
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(shown.clone()))
                        })
                }))
                .children(busy.then(|| {
                    let command = command.clone();
                    Button::new("cancel-install")
                        .small()
                        .ghost()
                        .label("Cancel")
                        .debug_selector(|| "cancel-install".into())
                        .on_click(move |_, _, cx| crate::lsp::cancel_install(&command, cx))
                }))
                .children((!busy).then(|| {
                    Button::new("dont-ask-install")
                        .small()
                        .ghost()
                        .label("Don't Ask Again")
                        .tooltip("Adds it to lsp.dont_ask in the settings")
                        .debug_selector(|| "dont-ask-install".into())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let choice =
                                detente_core::settings::Choice::DontAsk(program_to_skip.clone());
                            if let Err(error) = crate::settings::choose(&choice, cx) {
                                this.tell(error, cx);
                            }
                        }))
                }))
                .children((!busy).then(|| {
                    Button::new("dismiss-install")
                        .ghost()
                        .xsmall()
                        .icon(IconName::X)
                        .tooltip("Not now (until detente restarts)")
                        .on_click(move |_, _, cx| crate::lsp::dismiss_missing(&command, cx))
                }))
                .into_any_element(),
        )
    }

    /// Whether closing the window would lose work ([`Workspace::loss`]).
    pub fn has_unsaved(&self, cx: &gpui::App) -> bool {
        self.loss(cx).any()
    }

    /// What closing the window would lose: unsaved files; text not sent to GitHub or written
    /// for the agent; conflict choices not written; and the user's triage of findings.
    pub fn loss(&self, cx: &gpui::App) -> Loss {
        let code = self.tabs().filter_map(|t| t.view.code());
        let conflicts = || self.tabs().filter_map(|t| t.view.conflicts());
        let graph = |t: &&Tab| matches!(t.view, View::Graph(_));
        let mut others = (self.tabs())
            .filter(|t| t.view.code().is_none() && t.view.conflicts().is_none() && !graph(t));
        Loss {
            files: code.flat_map(|v| v.read(cx).all_unsaved(cx)).collect(),
            conflicts: conflicts().flat_map(|v| v.read(cx).unwritten()).collect(),
            text: others.any(|t| t.view.modified(cx))
                || conflicts().any(|v| v.read(cx).editing.is_some())
                || self.has_unposted(cx)
                || self.new_pulls.values().any(|form| form.written(cx))
                || self.new_issues.values().any(|form| form.written(cx))
                || self.has_unsent_to_agent(cx),
            commits: self.tabs().any(|t| graph(&t) && t.view.modified(cx)),
            findings: self.finding_states(cx).iter().any(|found| {
                let chosen = found.status == Triage::Accepted || found.comment.is_some();
                chosen && !found.in_review && !found.sent
            }),
        }
    }

    /// Whether something written for the agent has not reached it: a message being written,
    /// one not read while a session is there to read it, an edit of a proposed patch, a typed
    /// answer, or what was written of something the agent withdrew.
    fn has_unsent_to_agent(&self, cx: &gpui::App) -> bool {
        let typed = |text: &gpui::Entity<gpui::component::input::TextareaState>| {
            !text.read(cx).value().trim().is_empty()
        };
        (self.session.is_some() && !self.messages.is_empty())
            || self.composing.as_ref().is_some_and(|c| typed(&c.note))
            || self.proposals.iter().any(|p| p.has_unsaved_edit(cx))
            || self.patches_withdrawn.iter().any(|w| w.written(cx))
            || self.tours.iter().any(|t| t.kept && typed(&t.comment))
            || (self.questions.iter()).any(|q| q.listed() && q.text.as_ref().is_some_and(typed))
    }

    /// Writes what is typed in the settings tab `view`, or in any, which is about to close: the
    /// box typed in writes it once it is left, and then it is gone.
    pub(crate) fn write_settings(
        &mut self,
        view: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self
            .tabs()
            .filter(|tab| view.is_none_or(|view| tab.id == view));
        let settings = settings.filter_map(|tab| match &tab.view {
            View::Settings(settings) => Some(settings.clone()),
            _ => None,
        });
        for settings in settings.collect::<Vec<_>>() {
            settings.update(cx, |settings, cx| settings.write_typed(window, cx));
        }
    }

    /// Writes every file with unsaved edits, as [`CodeView::save_all`] does in each view, and
    /// says in the notice bar why the first one refused was.
    pub fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let views: Vec<_> = self.tabs().filter_map(|t| t.view.code().cloned()).collect();
        self.save_views(&views, true, window, cx).map(|_| ())
    }

    /// Saves the files with unsaved edits, or drops the edits, and closes the window, which asks
    /// about what is left to lose.
    fn all_files(&mut self, all: &crate::AllFiles, window: &mut Window, cx: &mut Context<Self>) {
        let views: Vec<_> = self.tabs().filter_map(|t| t.view.code().cloned()).collect();
        if all.write {
            // As in vim, not those deleted on disk that have no edits.
            let Ok(count) = self.save_views(&views, false, window, cx) else {
                return;
            };
            let saved = match count {
                0 => "no file has unsaved edits".to_owned(),
                _ => format!("saved {}", crate::activity::counted(count, "file")),
            };
            self.tell_done(saved, cx);
        }
        if all.quit && all.force {
            for view in &views {
                view.update(cx, |view, cx| view.drop_edits(window, cx));
            }
        }
        if all.quit {
            // Asking reads the workspace.
            window.defer(cx, crate::guard::close);
        }
    }

    /// [`CodeView::save_files`] of each of `views`, saying the first refusal. Returns how many files
    /// were written.
    fn save_views(
        &mut self,
        views: &[gpui::Entity<CodeView>],
        deleted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<usize, String> {
        let mut written = 0;
        let mut refused = None;
        for view in views {
            match view.update(cx, |view, cx| view.save_files(deleted, None, window, cx)) {
                Ok(count) => written += count,
                Err(error) => {
                    refused.get_or_insert(error);
                }
            }
        }
        match refused {
            Some(refused) => {
                self.tell(&refused, cx);
                Err(refused)
            }
            None => Ok(written),
        }
    }

    /// The panes, depth first.
    pub fn panes(&self) -> Vec<&Pane> {
        fn walk<'a>(node: &'a Node, out: &mut Vec<&'a Pane>) {
            match node {
                Node::Pane(pane) => out.push(pane),
                Node::Split { children, .. } => children.iter().for_each(|c| walk(c, out)),
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        out
    }

    pub(crate) fn pane_mut(&mut self, id: u64) -> Option<&mut Pane> {
        fn walk(node: &mut Node, id: u64) -> Option<&mut Pane> {
            match node {
                Node::Pane(pane) => (pane.id == id).then_some(pane),
                Node::Split { children, .. } => children.iter_mut().find_map(|c| walk(c, id)),
            }
        }
        walk(&mut self.root, id)
    }

    /// Every tab, pane by pane.
    pub fn tabs(&self) -> impl Iterator<Item = &Tab> {
        self.panes().into_iter().flat_map(|pane| pane.tabs.iter())
    }

    /// Shows `lines` (or the top) of `path` in `repo` at `rev` in pane `pane` (the focused one
    /// when `None`): in the tab already showing that file (in any pane, unless `pane` is
    /// given), else in a new tab. `lines` get a focus highlight, replacing the one the last
    /// open placed in that tab. Returns the tab's view id and the highlight's id.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        &mut self,
        repo: Repo,
        rev: Option<String>,
        path: std::path::PathBuf,
        lines: Option<Lines>,
        pane: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(u64, Option<u64>), String> {
        self.open_text(repo, rev, path, None, lines, pane, window, cx)
    }

    /// [`Workspace::open`], with the file's text when it was read already.
    #[allow(clippy::too_many_arguments)]
    pub fn open_text(
        &mut self,
        repo: Repo,
        rev: Option<String>,
        path: std::path::PathBuf,
        text: Option<String>,
        lines: Option<Lines>,
        pane: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(u64, Option<u64>), String> {
        let location = Location {
            path,
            line: lines.map(|l| l.start - 1).unwrap_or(0),
            column: 0,
        };
        let view = self.show_text(repo, rev, location, text, pane, window, cx)?;
        if let Some(old) = self.opened_at.remove(&view) {
            let _ = self.clear(Some(view), Some(old), None, cx);
        }
        let highlight = lines.and_then(|lines| {
            self.highlight(view, None, lines, None, Style::Focus, cx)
                .ok()
        });
        if let Some(id) = highlight {
            self.opened_at.insert(view, id);
        }
        Ok((view, highlight))
    }

    /// The code view with id `id`.
    pub fn view(&self, id: u64) -> Option<&Entity<CodeView>> {
        self.tabs().find(|t| t.id == id)?.view.code()
    }

    /// The diff view with id `id`.
    pub fn diff(&self, id: u64) -> Option<&Entity<DiffView>> {
        self.tabs().find(|t| t.id == id)?.view.diff()
    }

    /// Why there is no view `id`, for an agent: with the views there are.
    fn no_view(&self, id: u64, cx: &gpui::App) -> String {
        format!("no view {id}; {}", self.views_open(cx))
    }

    /// The views of the window, in a sentence.
    fn views_open(&self, cx: &gpui::App) -> String {
        let named = |tab: &Tab| {
            let title = tab.view.title(cx);
            let title = title.strip_prefix("detente: ").unwrap_or(&title);
            format!("{} ({title})", tab.id)
        };
        let views: Vec<String> = self.tabs().map(named).collect();
        match views.is_empty() {
            true => "the window has none".into(),
            false => format!("the window has {}", views.join(", ")),
        }
    }

    /// The view that shows file `path`, or has it among its changes
    /// ([`detente_core::command::Command::FindView`]).
    pub(crate) fn view_with(&self, path: &std::path::Path, cx: &gpui::App) -> Result<u64, String> {
        let panes = self.panes();
        let mut views: Vec<_> = (panes.iter())
            .flat_map(|pane| {
                let elsewhere = pane.id != self.focused;
                let tabs = pane.tabs.iter().enumerate();
                tabs.map(move |(i, tab)| ((i != pane.active, elsewhere), tab.id))
            })
            .collect();
        views.sort_by_key(|(order, _)| *order);
        (views.into_iter().map(|(_, id)| id))
            .find(|id| self.marked_file(*id, Some(path), cx).is_ok())
            .ok_or_else(|| {
                format!(
                    "no view shows {}: open it first; {}",
                    path.display(),
                    self.views_open(cx)
                )
            })
    }

    /// The id of the focused pane's shown tab.
    pub(crate) fn active_tab(&self) -> Option<u64> {
        let panes = self.panes();
        let pane = panes.iter().find(|p| p.id == self.focused)?;
        pane.tabs.get(pane.active).map(|tab| tab.id)
    }

    /// The code view with id `id`, or why there is none.
    pub(crate) fn code_view(&self, id: u64, cx: &gpui::App) -> Result<Entity<CodeView>, String> {
        let tab = self
            .tabs()
            .find(|t| t.id == id)
            .ok_or_else(|| self.no_view(id, cx))?;
        match &tab.view {
            View::Code(code) => Ok(code.clone()),
            View::Diff(_) => Err(format!("view {id} is a diff, not a file")),
            View::Conflicts(_) => Err(format!(
                "view {id} shows conflicts, not a file: say why you settled one with the note of \
                 resolve_conflict"
            )),
            _ => Err(format!("view {id} shows no file")),
        }
    }

    /// The changed file of diff view `view` that `path` names, or the one it shows without.
    /// `None` when the view shows one file, which `path` may name too.
    fn marked_file(
        &self,
        view: u64,
        path: Option<&std::path::Path>,
        cx: &gpui::App,
    ) -> Result<Option<std::path::PathBuf>, String> {
        let Some(diff) = self.diff(view) else {
            let Some(path) = path else {
                return Ok(None);
            };
            let code = self.code_view(view, cx)?;
            let code = code.read(cx);
            let shown = &code.location.path;
            return match crate::instance::within(code.repo(), path)? == *shown {
                true => Ok(None),
                false => Err(format!("view {view} shows {}", shown.display())),
            };
        };
        let diff = diff.read(cx);
        let Some(path) = path else {
            return Ok(Some(diff.path().to_path_buf()));
        };
        let path = crate::instance::within(diff.repo(), path)?;
        match diff.files.iter().any(|file| file.path == path) {
            true => Ok(Some(path)),
            false => Err(format!("{} did not change in view {view}", path.display())),
        }
    }

    /// Checks that `lines` are in the new version of `path`, a changed file of diff view `view`,
    /// as it is read when it is not the one shown.
    pub(crate) fn check_lines(
        &self,
        view: u64,
        path: &std::path::Path,
        lines: Lines,
        cx: &gpui::App,
    ) -> Result<gpui::Task<Result<(), String>>, String> {
        let path = self.marked_file(view, Some(path), cx)?;
        let (Some(path), Some(diff)) = (path, self.diff(view)) else {
            return Ok(gpui::Task::ready(Ok(())));
        };
        let diff = diff.read(cx);
        // `mark` checks these.
        if path == diff.path() || diff.rev.is_none() {
            return Ok(gpui::Task::ready(Ok(())));
        }
        let (repo, rev) = (diff.repo().clone(), diff.rev.clone());
        Ok(cx.background_spawn(async move {
            crate::instance::check_new_lines(&repo, rev.as_deref(), &path, lines)
        }))
    }

    /// Highlights `lines` of the file view `view` shows; for a diff view, of the new version of
    /// changed file `path`, else of the one it shows. With `columns`, only those characters of
    /// the lines.
    pub fn highlight(
        &mut self,
        view: u64,
        path: Option<&std::path::Path>,
        lines: Lines,
        columns: Option<command::Columns>,
        style: Style,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let Some(columns) = columns else {
            return self.mark(view, path, lines, style, Owner::Agent, None, cx);
        };
        let file = self.marked_file(view, path, cx)?;
        let not_a_range = format!(
            "columns {}-{} are not a range of characters in lines {}-{}",
            columns.start, columns.end, lines.start, lines.end
        );
        if let Some(diff) = self.diff(view) {
            let diff = diff.read(cx);
            if let Some(file) = file.filter(|file| file != diff.path()) {
                return Err(format!(
                    "scroll the view to {} to highlight characters of it",
                    file.display()
                ));
            }
            diff.check_lines(diff.path(), lines)?;
            if !diff.has_columns(lines, columns) {
                return Err(not_a_range);
            }
            let mark = crate::diff::Mark {
                id: 0,
                path: diff.path().to_path_buf(),
                lines,
                columns: Some(columns),
                style,
                owner: Owner::Agent,
                note: None,
                bookmark: None,
            };
            return self.mark_diff(view, mark, cx);
        }
        let code = self.code_view(view, cx)?;
        let text = code.read(cx).editor.read(cx).text().to_string();
        if lines.byte_range(&text).is_some() && columns.byte_range(lines, &text).is_none() {
            return Err(not_a_range);
        }
        let id = self.mark(view, None, lines, style, Owner::Agent, None, cx)?;
        code.update(cx, |code, cx| code.narrow(id, columns, cx));
        Ok(id)
    }

    /// Highlights `lines` as [`Self::highlight`] does, with a Markdown note (WORKSP-4).
    pub fn annotate(
        &mut self,
        view: u64,
        path: Option<&std::path::Path>,
        lines: Lines,
        note: String,
        style: Style,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        if note.trim().is_empty() {
            return Err("the note is empty".into());
        }
        self.mark(view, path, lines, style, Owner::Agent, Some(note), cx)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn mark(
        &mut self,
        view: u64,
        path: Option<&std::path::Path>,
        lines: Lines,
        style: Style,
        owner: Owner,
        note: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let file = self.marked_file(view, path, cx)?;
        if let Some((diff, path)) = self.diff(view).zip(file) {
            diff.read(cx).check_lines(&path, lines)?;
            let mark = crate::diff::Mark {
                id: 0,
                path,
                lines,
                columns: None,
                style,
                owner,
                note,
                bookmark: None,
            };
            return self.mark_diff(view, mark, cx);
        }
        let entity = self.code_view(view, cx)?;
        entity.read(cx).check_lines(lines, cx)?;
        let id = ids::next(Counted::Highlight, cx);
        entity.update(cx, |code, cx| {
            code.highlight(id, lines, style, owner, note, cx)
        });
        Ok(id)
    }

    /// Adds `mark`, lines of the new version of a file, to diff view `view` under a new id,
    /// e.g. for a tour step (AGENT-5).
    pub(crate) fn mark_diff(
        &mut self,
        view: u64,
        mut mark: crate::diff::Mark,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let diff = self
            .diff(view)
            .cloned()
            .ok_or(format!("view {view} is not a diff"))?;
        mark.id = ids::next(Counted::Highlight, cx);
        let id = mark.id;
        diff.update(cx, |diff, cx| diff.add_mark(mark, cx));
        Ok(id)
    }

    /// Removes highlight `highlight` of view `view`, a file or a diff; nothing when the view
    /// or the highlight is gone.
    pub(crate) fn clear_mark(&mut self, view: u64, highlight: u64, cx: &mut Context<Self>) {
        if let Some(diff) = self.diff(view).cloned() {
            diff.update(cx, |diff, cx| diff.remove_marks(|m| m.id == highlight, cx));
        } else {
            let _ = self.clear(Some(view), Some(highlight), None, cx);
        }
    }

    /// Removes highlight `highlight`, else the highlights of `view`, else every highlight;
    /// with `owner`, only those it made. The user's highlights kept between runs go only when
    /// `highlight` or `owner` names them. A view that closes keeps them.
    pub fn clear(
        &mut self,
        view: Option<u64>,
        highlight: Option<u64>,
        owner: Option<Owner>,
        cx: &mut Context<Self>,
    ) -> Result<usize, String> {
        let diffs: Vec<Entity<DiffView>> = self
            .tabs()
            .filter(|t| view.is_none_or(|id| t.id == id))
            .filter_map(|t| t.view.diff().cloned())
            .collect();
        let views: Vec<Entity<CodeView>> = match view {
            Some(_) if !diffs.is_empty() => Vec::new(),
            Some(id) => vec![self.code_view(id, cx)?],
            None => self.tabs().filter_map(|t| t.view.code().cloned()).collect(),
        };
        let named = highlight.is_some() || owner == Some(Owner::User);
        let goes = |id: u64, of: Owner, bookmark: Option<u64>| {
            highlight.is_none_or(|highlight| id == highlight)
                && owner.is_none_or(|owner| of == owner)
                && (named || bookmark.is_none())
        };
        let mut count = 0;
        // The bookmarks removed, by repository: other views show them too.
        let mut kept: Vec<(std::path::PathBuf, Vec<u64>)> = Vec::new();
        for diff in diffs {
            count += diff.update(cx, |diff, cx| {
                let gone = (diff.marks.iter()).filter(|m| goes(m.id, m.owner, m.bookmark));
                let gone = gone.filter_map(|m| m.bookmark).collect();
                kept.push((diff.repo().root().to_path_buf(), gone));
                diff.remove_marks(|m| goes(m.id, m.owner, m.bookmark), cx)
            });
        }
        for view in views {
            count += view.update(cx, |code, cx| {
                let gone = (code.highlights.iter()).filter(|h| goes(h.id, h.owner, h.bookmark));
                let gone = gone.filter_map(|h| h.bookmark).collect();
                kept.push((code.repo().root().to_path_buf(), gone));
                code.clear_highlights(|h| goes(h.id, h.owner, h.bookmark), cx)
            });
        }
        for (root, ids) in kept {
            crate::bookmarks::remove(&root, &ids, cx);
        }
        Ok(count)
    }

    /// The split tree as a [`Layout`].
    pub fn layout(&self) -> Layout {
        fn walk(node: &Node) -> Layout {
            match node {
                Node::Pane(pane) => Layout::Pane(command::Pane {
                    pane: Some(pane.id),
                    views: pane.tabs.iter().map(|t| t.id).collect(),
                    active: pane.tabs.get(pane.active).map(|t| t.id),
                }),
                Node::Split {
                    direction,
                    children,
                    ..
                } => Layout::Split(command::Split {
                    split: *direction,
                    children: children.iter().map(walk).collect(),
                }),
            }
        }
        walk(&self.root)
    }

    /// What each view shows, by view id.
    pub fn views(&self, cx: &gpui::App) -> Vec<ViewInfo> {
        let mut views: Vec<ViewInfo> = self.tabs().map(|tab| self.told(tab, cx)).collect();
        views.sort_by_key(|v| v.view);
        views
    }

    /// The selection of view `view` (the focused pane's shown view when `None`): what the view
    /// shows, the lines selected (the cursor's when nothing is), and the selected text.
    pub fn selection(
        &self,
        view: Option<u64>,
        cx: &gpui::App,
    ) -> Result<command::Selected, String> {
        let tab = match view {
            Some(id) => self
                .tabs()
                .find(|t| t.id == id)
                .ok_or_else(|| self.no_view(id, cx))?,
            None => self
                .panes()
                .into_iter()
                .find(|p| p.id == self.focused)
                .and_then(|p| p.tabs.get(p.active))
                .ok_or("nothing is open")?,
        };
        let code = match &tab.view {
            View::Code(code) => code,
            View::Issue(_) => return Err(format!("view {} shows an issue", tab.id)),
            View::Settings(_) => return Err(format!("view {} shows the settings", tab.id)),
            View::Graph(_) => return Err(format!("view {} shows the commit graph", tab.id)),
            View::TestRun(_) => return Err(format!("view {} shows a run of tests", tab.id)),
            View::Run(_) => return Err(format!("view {} shows an Actions run", tab.id)),
            View::Waiting(_) => return Err(format!("view {} is not read yet", tab.id)),
            View::Conflicts(_) => {
                return Err(format!(
                    "view {} shows conflicts; read them with get_conflicts",
                    tab.id
                ));
            }
            View::Diff(diff) => {
                let diff = diff.read(cx);
                let (new, old, text) = diff.selection();
                let (lines, base_lines) = match (new, old) {
                    (Some(new), old) => (new, old),
                    (None, Some(old)) => (old, Some(old)),
                    (None, None) => return Err(format!("view {} shows no lines", tab.id)),
                };
                return Ok(command::Selected {
                    view: self.told(tab, cx),
                    lines,
                    base_lines,
                    columns: diff.columns(),
                    text,
                });
            }
        };
        let editor = code.read(cx).editor.read(cx);
        let text = editor.text().to_string();
        let range = editor.selected_range();
        let selected = text.get(range.clone()).unwrap_or_default().to_owned();
        Ok(command::Selected {
            view: self.told(tab, cx),
            lines: Lines::spanning(&text, range.clone()),
            base_lines: None,
            columns: Some(command::Columns::spanning(&text, range)),
            text: selected,
        })
    }

    /// Whether the focused pane shows a diff with only removed lines selected: lines of the old
    /// version alone. Unchanged lines have equal old and new numbers, so the numbers cannot tell.
    pub(crate) fn only_old_lines_selected(&self, cx: &gpui::App) -> bool {
        let pane = self.panes().into_iter().find(|p| p.id == self.focused);
        match pane.and_then(|p| p.tabs.get(p.active)).map(|tab| &tab.view) {
            Some(View::Diff(diff)) => {
                let (new, old, _) = diff.read(cx).selection();
                new.is_none() && old.is_some()
            }
            _ => false,
        }
    }

    /// The GitHub link to the focused view's selected lines (`OpenInGitHub`): at the view's
    /// revision, or `HEAD` for the work tree; in a diff, the new version's lines, or the old
    /// version's at the base when only removed lines are selected.
    pub fn github_link(&self, cx: &gpui::App) -> Result<detente_core::github::Permalink, String> {
        let (repo, rev, path, lines) = self.selected_place(cx)?;
        repo.permalink(rev.as_deref(), &path, Some((lines.start, lines.end)))
    }

    /// Opens `link`, saying when GitHub may not have the commit it is at.
    pub(crate) fn follow_permalink(
        &mut self,
        link: Result<detente_core::github::Permalink, String>,
        cx: &mut Context<Self>,
    ) {
        match link {
            Ok(link) => {
                cx.open_url(&link.url);
                self.notice = link.unpushed.map(not_pushed);
            }
            Err(error) => self.tell(error, cx),
        }
        cx.notify();
    }

    /// Where the focused view's selected lines are: the revision (the work tree when `None`) and
    /// the file's path in it, which are the old version's when only removed lines are selected.
    fn selected_place(
        &self,
        cx: &gpui::App,
    ) -> Result<(Repo, Option<String>, std::path::PathBuf, Lines), String> {
        let selected = self.selection(None, cx)?;
        let (view, lines) = (selected.view, selected.lines);
        if view.path.is_absolute() {
            return Err(outside_repository(&view.path));
        }
        let repo = Repo::discover(&view.repo).map_err(|e| e.to_string())?;
        if !self.only_old_lines_selected(cx) {
            return Ok((repo, view.rev, view.path, lines));
        }
        let from = self.active_view().and_then(View::diff).and_then(|diff| {
            let diff = diff.read(cx);
            diff.files.get(diff.selected)?.from.clone()
        });
        Ok((repo, view.base, from.unwrap_or(view.path), lines))
    }

    /// What each pane shows: its shown view and the lines in view.
    pub fn visible(&self, cx: &gpui::App) -> Vec<command::Visible> {
        self.panes()
            .into_iter()
            .filter_map(|pane| {
                let tab = pane.tabs.get(pane.active)?;
                let lines = match &tab.view {
                    View::Code(code) => code.read(cx).visible_lines(cx),
                    View::Diff(diff) => diff.read(cx).visible_lines(),
                    View::Conflicts(_)
                    | View::Issue(_)
                    | View::Settings(_)
                    | View::Graph(_)
                    | View::TestRun(_)
                    | View::Run(_)
                    | View::Waiting(_) => None,
                };
                Some(command::Visible {
                    pane: pane.id,
                    view: self.told(tab, cx),
                    lines,
                })
            })
            .collect()
    }

    /// Gives the keys to what is around the element that had them and is gone, e.g. a box taken
    /// out with its row, else to the shown view: with nothing, no key binding applies.
    pub(crate) fn take_lost_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui::component::WindowExt as _;
        // These keep it within them.
        if window.has_active_dialog(cx) || window.has_active_sheet(cx) {
            return;
        }
        let target = (window.focus_lost_restore_target(cx))
            .or_else(|| self.active_view().map(|view| view.focus_handle(cx)));
        if let Some(target) = target {
            window.focus(&target, cx);
            // One moved here is not drawn otherwise.
            window.defer(cx, |window, _| window.refresh());
        }
    }

    /// Shows view `view` in its pane, else pane `pane`'s shown view, and focuses it.
    pub fn focus_view(
        &mut self,
        view: Option<u64>,
        pane: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (pane, index) = match (view, pane) {
            (Some(id), _) => self
                .panes()
                .into_iter()
                .find_map(|p| Some((p.id, p.tabs.iter().position(|t| t.id == id)?)))
                .ok_or_else(|| self.no_view(id, cx))?,
            (None, Some(id)) => self
                .panes()
                .into_iter()
                .find(|p| p.id == id)
                .map(|p| (p.id, p.active))
                .ok_or(format!("no pane {id}"))?,
            (None, None) => return Err("focus needs a view or a pane".into()),
        };
        self.activate(pane, index, window, cx);
        Ok(())
    }

    /// Scrolls view `view` to `lines`: in a diff, of the new version of the shown file, which
    /// becomes `path` (one of its changed files) when given; among conflicts, to the one that has
    /// them in the file's result.
    pub fn scroll(
        &mut self,
        view: u64,
        lines: Option<Lines>,
        path: Option<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let tab = self
            .tabs()
            .find(|t| t.id == view)
            .ok_or_else(|| self.no_view(view, cx))?;
        match (tab.view.clone(), lines, path) {
            (_, None, None) => Err("scroll takes lines or a path".into()),
            (View::Code(_), _, Some(_)) => Err(format!("view {view} is not a diff")),
            (View::Issue(_), _, _) => Err(format!("view {view} shows an issue")),
            (View::Settings(_), _, _) => Err(format!("view {view} shows the settings")),
            (View::Graph(_), _, _) => Err(format!("view {view} shows the commit graph")),
            (View::TestRun(_), _, _) => Err(format!("view {view} shows a run of tests")),
            (View::Run(_), _, _) => Err(format!("view {view} shows an Actions run")),
            (View::Waiting(_), _, _) => Err(format!("view {view} is not read yet; focus it first")),
            (shown, lines, path) if self.holding => {
                if let (View::Code(code), Some(lines)) = (&shown, lines) {
                    code.read(cx).check_lines(lines, cx)?;
                }
                self.pending = Some(crate::follow::Pending { view, lines, path });
                Ok(())
            }
            (View::Code(code), Some(lines), None) => {
                code.update(cx, |code, cx| code.scroll_to(lines, window, cx))
            }
            (View::Conflicts(conflicts), lines, path) => conflicts.update(cx, |view, cx| {
                view.go_to_place(path.as_deref(), lines.map(|lines| lines.start), cx)
            }),
            (View::Diff(diff), lines, path) => diff.update(cx, |diff, cx| {
                if let Some(path) = path {
                    let path = crate::instance::within(diff.repo(), &path)?;
                    diff.show_file(&path, None, window, cx)?;
                }
                match lines {
                    Some(lines) => diff.scroll_to_line(lines.start, window, cx),
                    None => Ok(()),
                }
            }),
        }
    }

    /// Rearranges the views into `layout`. Each view must be placed exactly once, and each
    /// pane hold at least one view (unless the window has none). Pane ids given must name
    /// panes of the window; other panes get new ids. Splits of one child are replaced by it.
    pub fn set_layout(
        &mut self,
        layout: Layout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let views: HashSet<u64> = self.tabs().map(|t| t.id).collect();
        let panes: HashSet<u64> = self.panes().iter().map(|p| p.id).collect();
        let mut placed = HashSet::new();
        let mut named = HashSet::new();
        check(&layout, &views, &panes, &mut placed, &mut named)?;
        if let Some(missing) = views.iter().filter(|v| !placed.contains(*v)).min() {
            return Err(format!("view {missing} is not placed"));
        }

        // The view shown in the focused pane keeps the focus.
        let shown = self
            .panes()
            .into_iter()
            .find(|p| p.id == self.focused)
            .and_then(|p| p.tabs.get(p.active))
            .map(|t| t.id);
        let old = std::mem::replace(&mut self.root, empty_pane(0));
        let mut tabs = HashMap::new();
        take_tabs(old, &mut tabs);
        self.root = self.build(layout, &mut tabs);

        let panes = self.panes();
        let focus = shown
            .and_then(|view| panes.iter().find(|p| p.tabs.iter().any(|t| t.id == view)))
            .or(panes.first())
            .map(|p| (p.id, p.active));
        if let Some((pane, index)) = focus {
            self.activate(pane, index, window, cx);
        }
        cx.notify();
        Ok(())
    }

    fn build(&mut self, layout: Layout, tabs: &mut HashMap<u64, Tab>) -> Node {
        match layout {
            Layout::Pane(pane) => {
                let id = pane.pane.unwrap_or_else(|| {
                    self.next_pane += 1;
                    self.next_pane - 1
                });
                let tabs: Vec<Tab> = pane.views.iter().filter_map(|v| tabs.remove(v)).collect();
                let active = pane
                    .active
                    .and_then(|a| tabs.iter().position(|t| t.id == a))
                    .unwrap_or(0);
                Node::Pane(Pane::new(id, tabs, active))
            }
            Layout::Split(mut split) if split.children.len() == 1 => {
                self.build(split.children.remove(0), tabs)
            }
            Layout::Split(split) => {
                let id = self.split_id();
                Node::Split {
                    id,
                    direction: split.split,
                    children: split
                        .children
                        .into_iter()
                        .map(|c| self.build(c, tabs))
                        .collect(),
                }
            }
        }
    }

    /// The widths the file tree and the side panel, `side` wide, are drawn at: as they are, less
    /// what a narrow window has to give the views. The side panel narrows first.
    pub(crate) fn fitted_widths(&self, side: f32, window: &Window) -> (f32, f32) {
        let tree = match self.tree.hidden {
            true => STRIP_WIDTH,
            false => self.tree.width,
        };
        let room = f32::from(window.viewport_size().width) - VIEWS_WIDTH;
        let over = (tree + side - room).max(0.);
        let from_side = over.min((side - MIN_SIDE_WIDTH).max(0.));
        let from_tree = (over - from_side).min((tree - crate::tree::MIN_TREE_WIDTH).max(0.));
        (tree - from_tree, side - from_side)
    }

    /// Sets the side panel's width, kept between [`MIN_SIDE_WIDTH`] and most of the window.
    pub fn set_side_width(&mut self, width: f32, window: &Window, cx: &mut Context<Self>) {
        let most = (f32::from(window.viewport_size().width) * 0.7).max(MIN_SIDE_WIDTH);
        self.side_width = width.clamp(MIN_SIDE_WIDTH, most);
        crate::layout::side_width_changed(self.side_width, window, cx);
        cx.notify();
    }

    /// Hides the side panel to a strip, or shows it again.
    pub fn toggle_side_panel(&mut self, cx: &mut Context<Self>) {
        if self.side_folded {
            self.side_hidden = false;
            self.side_shown = true;
        } else {
            self.side_hidden = true;
            self.side_put_away = true;
        }
        // Until it is drawn again.
        self.side_folded = self.side_hidden;
        crate::layout::side_hidden_changed(self.side_hidden, cx);
        cx.notify();
    }

    /// Whether the side panel is hidden to a strip, unless something in it needs it shown:
    /// hidden by the user, or holding only the activity, which starts hidden.
    pub fn side_panel_hidden(&self) -> bool {
        self.side_hidden || (self.side_present == [SideTab::Activity] && !self.side_shown)
    }

    /// Whether something in side panel section `tab` waits for the user: what the agent asks or
    /// proposes, or a message they are writing.
    fn side_waits(&self, tab: SideTab) -> bool {
        match tab {
            SideTab::Question | SideTab::Tour | SideTab::Findings => true,
            // It also holds the last accepted one, which waits for no one.
            SideTab::Patch => {
                let pending = detente_core::command::ProposalStatus::Pending;
                !self.patches_withdrawn.is_empty()
                    || self.proposals.iter().any(|p| p.status == pending)
            }
            SideTab::Messages => self.composing.is_some(),
            _ => false,
        }
    }

    /// Brings side panel section `tab`, which waits for the user, to the front, and the panel
    /// back when they had put it away.
    pub(crate) fn bring_side_tab(&mut self, tab: SideTab) {
        self.side_tab = Some(tab);
        self.side_put_away = false;
    }

    /// Goes from the patches, with none left to decide on, to a section that has something new for
    /// the user, when there is one. The last accepted patch can be taken back in its section.
    pub(crate) fn leave_decided_patches(&mut self, cx: &gpui::App) {
        if self.side_front() != Some(SideTab::Patch) || self.side_waits(SideTab::Patch) {
            return;
        }
        let states = self.finding_states(cx);
        let next = self.side_present.iter().copied().find(|&tab| match tab {
            SideTab::Findings => states.iter().any(|found| found.status == Triage::Open),
            tab => self.side_waits(tab),
        });
        if next.is_some() {
            self.side_tab = next;
        }
    }

    /// What the side panel shows, for a client to read.
    pub fn side(&self) -> Option<detente_core::command::Side> {
        let section = self.side_front()?;
        let list = (self.pull_list.as_ref()).filter(|_| section == SideTab::PullRequests);
        Some(detente_core::command::Side {
            section: section.name(),
            hidden: self.side_folded,
            row: list.and_then(|list| list.row_at_keys()),
        })
    }

    /// The side panel's section in front: the one chosen while it is there, else the first that
    /// waits for the user, or the first.
    pub fn side_front(&self) -> Option<SideTab> {
        let mut present = self.side_present.iter().copied();
        self.side_tab
            .filter(|tab| self.side_present.contains(tab))
            .or_else(|| present.find(|tab| self.side_waits(*tab)))
            .or_else(|| self.side_present.first().copied())
    }

    /// Shows side panel section `tab`, which the user asked for: a hidden panel comes back in
    /// this window, and stays hidden in those opened later.
    pub fn show_side_tab(&mut self, tab: SideTab, cx: &mut Context<Self>) {
        self.side_hidden = false;
        self.side_tab = Some(tab);
        cx.notify();
    }

    /// Notifies that the checks of `diff`'s pull request finished.
    fn notify_checks(
        &mut self,
        diff: &Entity<DiffView>,
        done: &ChecksFinished,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Its tab may be closed since.
        let mut tabs = self.tabs();
        let Some(view) = tabs.find(|tab| tab.view.diff() == Some(diff)) else {
            return;
        };
        let subject = Subject::Pull(view.id);
        let title = match done.passed {
            true => "detente: checks passed",
            false => "detente: checks failed",
        };
        let body = format!("#{} {}", done.number, done.title);
        let active = window.is_window_active();
        notify(active, self.id, subject, title, &body, cx);
    }

    /// Notifies that `run`'s tests ended.
    pub(crate) fn notify_tests(
        &mut self,
        run: &Entity<TestRun>,
        _: &crate::test_run::Finished,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The color of its tab's icon.
        cx.notify();
        let mut tabs = self.tabs();
        let tab = tabs.find(|tab| matches!(&tab.view, View::TestRun(shown) if shown == run));
        let Some(view) = tab.map(|tab| tab.id) else {
            return;
        };
        let shown = run.read(cx);
        let title = match shown.state {
            _ if shown.none_ran() => "detente: no test ran",
            TestState::Ended(detente_core::runs::End::Passed) => "detente: tests passed",
            _ => "detente: tests failed",
        };
        let body = format!("{}: {}", shown.title(), shown.status());
        let active = window.is_window_active();
        notify(active, self.id, Subject::Tests(view), title, &body, cx);
    }

    /// Shows what a clicked notification is about. A pull request whose checks finished is read.
    pub(crate) fn show_notified(
        &mut self,
        subject: Subject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let side = match subject {
            Subject::Question(id) => {
                self.show_question(id, window, cx);
                SideTab::Question
            }
            Subject::Tour(_) => SideTab::Tour,
            Subject::Patch(id) => {
                self.choose_proposal(id, window, cx);
                SideTab::Patch
            }
            Subject::Findings => SideTab::Findings,
            Subject::Pull(id) => {
                let _ = self.focus_view(Some(id), None, window, cx);
                if let Some(diff) = self.diff(id).cloned() {
                    diff.update(cx, |diff, cx| diff.read_finished_checks(window, cx));
                }
                return;
            }
            Subject::Tests(id) => {
                let _ = self.focus_view(Some(id), None, window, cx);
                return;
            }
        };
        self.side_shown = true;
        self.show_side_tab(side, cx);
    }

    /// Lists what the user did in diff view `diff` in the activity list (WORKSP-10).
    fn record_user_did(
        &mut self,
        diff: &Entity<DiffView>,
        done: &crate::activity::UserDid,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let crate::activity::Did::Committed { .. } = &done.did {
            let root = diff.read(cx).repo().root().to_path_buf();
            let owner = detente_core::command::Owner::User;
            self.record_commit(root, done.did.clone(), owner, cx);
            return;
        }
        let view = self
            .tabs()
            .find(|tab| tab.view.diff() == Some(diff))
            .map(|tab| tab.id);
        if let Some(view) = view {
            self.record_user(view, done.clone(), cx);
        }
    }

    /// Queues a comment written in diff view `diff` for the agent, with its lines, as a message
    /// (AGENT-9).
    fn queue_for_agent(
        &mut self,
        diff: &Entity<DiffView>,
        sent: &crate::diff::SentToAgent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let note = &sent.0;
        let Some(tab) = self.tabs().find(|tab| tab.view.diff() == Some(diff)) else {
            return;
        };
        let (lines, base_lines) = match (note.new, note.old) {
            (Some(new), old) => (new, old),
            (None, Some(old)) => (old, Some(old)),
            (None, None) => return,
        };
        let mut view = self.info(tab, cx);
        view.path = note.path.clone();
        let selection = command::Selected {
            view,
            lines,
            base_lines,
            columns: None,
            text: note.text.clone(),
        };
        self.messages.push(command::Message {
            note: note.body.clone(),
            selection: Some(selection),
        });
        cx.notify();
    }

    /// Starts `search` from wherever the keys are (NAVIGA-5): in the shown code view; from a
    /// diff, in a code view of the cursor's line; else in one opened on the shown repository.
    fn find_anywhere(
        &mut self,
        search: crate::code::Search,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.active_view().cloned() {
            Some(View::Code(code)) => {
                code.update(cx, |code, cx| code.search_start(&search, window, cx));
            }
            Some(View::Diff(diff)) if diff.update(cx, |diff, cx| diff.open_to_search(cx)) => {
                // Read when the diff's request for the code view arrives.
                self.search_on_open = Some(search);
            }
            _ => self.find_in_repository(search, window, cx),
        }
    }

    /// Shows the file and line a diff view asked for in a code view of the focused pane, where
    /// definitions and references are a key away (REVIEW-8).
    fn open_file_of_diff(
        &mut self,
        diff: &Entity<DiffView>,
        event: &crate::diff::OpenFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let repo = diff.read(cx).repo().clone();
        let to = Location {
            path: event.path.clone(),
            line: event.line - 1,
            column: 0,
        };
        let search = self.search_on_open.take();
        let (from, first_new) = (self.active_tab(), self.next_view());
        match self.show(repo, event.rev.clone(), to, None, window, cx) {
            Ok(id) => {
                if let Some(search) = search {
                    self.search_from(id, from, id >= first_new, search, window, cx);
                }
            }
            Err(error) => diff.update(cx, |diff, cx| {
                diff.status = Some(error);
                cx.notify();
            }),
        }
    }

    /// Begins `search` in code view `id`, which `opened` for it, to go back to view `from` when it
    /// is closed without going anywhere.
    pub(crate) fn search_from(
        &mut self,
        id: u64,
        from: Option<u64>,
        opened: bool,
        search: crate::code::Search,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(code) = self.code_view(id, cx) else {
            return;
        };
        code.update(cx, |code, cx| {
            code.search_from = from
                .filter(|from| *from != id)
                .map(|from| crate::code::SearchLeft { from, opened });
            code.search_start(&search, window, cx);
        });
    }

    /// Shows the view again that a search was begun from, closing the one opened for it.
    fn leave_search(
        &mut self,
        code: &Entity<CodeView>,
        left: &crate::code::SearchLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = |view: &View| view.code() == Some(code);
        let id = self.tabs().find(|tab| shown(&tab.view)).map(|tab| tab.id);
        let Some((pane, index)) = self.place_of(left.from) else {
            return;
        };
        self.activate(pane, index, window, cx);
        // It holds nothing: what was searched for is kept by the search.
        if let Some(id) = id.filter(|_| left.opened)
            && self.close(id, window, cx).is_ok()
        {
            self.closed.pop();
        }
    }

    /// Shows the definition peeked at in a diff view, in a code view of the focused pane.
    fn open_place_of_diff(
        &mut self,
        diff: &Entity<DiffView>,
        event: &crate::diff::OpenPeeked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let repo = diff.read(cx).repo().clone();
        let crate::diff::OpenPeeked { rev, to, text } = event.clone();
        if let Err(error) = self.show_text(repo, rev, to, text, None, window, cx) {
            diff.update(cx, |diff, cx| {
                diff.status = Some(error);
                cx.notify();
            });
        }
    }

    /// Lists the problems (NAVIGA-10) of a pull request with a language server, else the work
    /// tree's, in a code view of the focused pane at the first, from a diff view; its status bar
    /// says when there are none.
    fn show_problems(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(View::Diff(diff)) = self.active_view().cloned() else {
            return;
        };
        let (repo, rev) = {
            let diff = diff.read(cx);
            (diff.repo().clone(), diff.rev.clone())
        };
        let (root, rev) = match crate::hidden::root(&repo, rev.as_deref(), cx) {
            Some(root) => (root, rev),
            None => (repo.root().to_owned(), None),
        };
        let status = match crate::lsp::problems(&root, cx) {
            Err(why) => why,
            Ok(problems) => {
                let first = problems[0].location.clone();
                match self.show(repo, rev, first, None, window, cx) {
                    Ok(view) => {
                        if let Some(code) = self.view(view).cloned() {
                            code.update(cx, |code, cx| code.show_problems(window, cx));
                        }
                        return;
                    }
                    Err(error) => error,
                }
            }
        };
        diff.update(cx, |diff, cx| {
            diff.status = Some(status);
            cx.notify();
        });
    }

    /// Searches for the definitions a diff view asks for off the UI thread, then shows them in
    /// a code view tab of the focused pane, with the picker when there are several; the diff's
    /// status bar says what was found (REVIEW-8).
    fn open_definition(
        &mut self,
        diff: &Entity<DiffView>,
        event: &crate::diff::OpenDefinition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (repo, here) = {
            let d = diff.read(cx);
            (d.repo().clone(), d.path().to_path_buf())
        };
        let (rev, name, wanted_ask) = (event.rev.clone(), event.name.clone(), event.ask);
        // What no search finds is asked only where a server answers: the work tree, and a pull
        // request with one.
        if !wanted_ask.searched() && event.at.is_none() {
            diff.update(cx, |diff, cx| {
                let what = wanted_ask.of();
                diff.status = Some(match diff.pull.is_some() {
                    true => format!("{what} a name need its language server (Actions)"),
                    false => format!("{what} a name are found in the work tree only"),
                });
                cx.notify();
            });
            return;
        }
        let found = crate::lsp::look_up(
            repo.clone(),
            rev.clone(),
            name.clone(),
            wanted_ask,
            event.at.clone(),
            cx,
        );
        let asked = diff.update(cx, |diff, cx| {
            diff.searching = Some(name.clone());
            diff.status = None;
            diff.definitions_asked += 1;
            cx.notify();
            diff.definitions_asked
        });
        // Where the user was: the answer opens nothing once they have gone elsewhere.
        let focused = window.focused(cx);
        let diff = diff.downgrade();
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            let latest = diff.update(cx, |diff, cx| {
                let latest = diff.definitions_asked == asked;
                if latest {
                    diff.searching = None;
                    cx.notify();
                }
                latest
            });
            if !latest.unwrap_or(false) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let moved = window.focused(cx) != focused;
                let shown = rev
                    .as_deref()
                    .map_or("the work tree".into(), crate::short_rev);
                // Definitions are gone to; the rest are listed.
                let listed = wanted_ask != crate::lsp::Ask::Definitions;
                let what = wanted_ask.of();
                let status = match found {
                    Err(error) => error,
                    Ok(found) if found.outside => {
                        format!("{name} is defined outside the work tree")
                    }
                    Ok(found) if found.places.is_empty() && listed => {
                        format!("no {what} {name} in {shown}")
                    }
                    Ok(found) if found.places.is_empty() => {
                        format!("no definition of {name} in {shown}")
                    }
                    Ok(found) => {
                        let by = crate::lsp::found_by(found.by_name);
                        let (mut found, read) = (found.places, found.read);
                        found.sort_by_key(|l| l.path != here);
                        let status = match found.as_slice() {
                            [to] if !listed => {
                                let (path, line) = (to.path.display(), to.line + 1);
                                format!("{name}: {path}:{line} in {shown}{by}")
                            }
                            many => {
                                let (n, noun) = (many.len(), wanted_ask.noun());
                                format!("{name}: {n} {noun} in {shown}{by}")
                            }
                        };
                        if moved {
                            format!("{status} (not opened: the focus moved)")
                        } else {
                            let to = found[0].clone();
                            let text = read.filter(|(path, _)| *path == to.path).map(|r| r.1);
                            match this.show_text(repo, rev, to, text, None, window, cx) {
                                Ok(view) => {
                                    if (found.len() > 1 || listed)
                                        && let Some(code) = this.view(view).cloned()
                                    {
                                        let what = format!("{what} {name}{by}");
                                        code.update(cx, |code, cx| {
                                            code.choose(found, &what, window, cx);
                                        });
                                    }
                                    status
                                }
                                Err(error) => error,
                            }
                        }
                    }
                };
                let _ = diff.update(cx, |diff, cx| {
                    diff.status = Some(status);
                    cx.notify();
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows the next of the places last listed, or the one before, in a code view, when the view
    /// in front does not go there itself (`CodeView::step_result`).
    fn step_result(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(step) = crate::code::results::step(forward, cx) else {
            return self.tell(
                "No results to go through: find references or a text first",
                cx,
            );
        };
        let shown = self.show(step.repo, step.rev, step.to, None, window, cx);
        match shown.map(|view| self.view(view).cloned()) {
            Ok(code) => {
                if let Some(code) = code {
                    code.update(cx, |code, cx| {
                        code.status = step.said;
                        cx.notify();
                    });
                }
            }
            Err(error) => self.tell(format!("{}: {error}", step.said), cx),
        }
    }

    /// Shows `location` in the tab showing its file, else in a new tab of pane `pane` (the
    /// focused one when `None`).
    pub(crate) fn show(
        &mut self,
        repo: Repo,
        rev: Option<String>,
        location: Location,
        pane: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        self.show_text(repo, rev, location, None, pane, window, cx)
    }

    /// [`Workspace::show`], with the file's text when it was read already.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn show_text(
        &mut self,
        repo: Repo,
        rev: Option<String>,
        location: Location,
        text: Option<String>,
        pane: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let existing = self.tab_of(&repo, rev.as_deref(), &location.path, pane, cx);
        let (pane, index, id) = match existing {
            Some((pane, index, id, view)) => {
                if self.holding {
                    let line = location.line + 1;
                    self.pending = Some(crate::follow::Pending {
                        view: id,
                        lines: Some(Lines {
                            start: line,
                            end: line,
                        }),
                        path: None,
                    });
                } else if let Some(view) = view.code() {
                    view.update(cx, |view, cx| view.navigate(location, window, cx));
                }
                (pane, index, id)
            }
            None => {
                // A second copy would be without the edits, and saving it would lose them.
                let kept = |pane| self.tab_of(&repo, rev.as_deref(), &location.path, pane, cx);
                if rev.is_none()
                    && let Some((.., view)) = pane.and_then(|_| kept(None))
                    && (view.code()).is_some_and(|v| v.read(cx).keeps(&location.path, cx))
                {
                    return Err(crate::files::unsaved(&location.path));
                }
                let target = self.target_pane(pane)?;
                let view = cx.new(|cx| match text {
                    Some(text) => CodeView::with_text(repo, rev, location, text, window, cx),
                    None => CodeView::new(repo, rev, location, window, cx),
                });
                self.follow_code(&view, window, cx);
                self.add_tab(target, View::Code(view))?
            }
        };
        self.activate(pane, index, window, cx);
        Ok(id)
    }

    /// Shows the files changed from `base` to `rev` (the work tree when `None`) within `scope`
    /// (the whole repository when `None`): in the tab showing that diff (in any pane, unless
    /// `pane` is given), reloaded, else in a new tab of pane `pane` (the focused one when
    /// `None`). Refuses when nothing changed. Returns the tab's view id.
    #[allow(clippy::too_many_arguments)]
    pub fn open_diff(
        &mut self,
        repo: Repo,
        scope: Option<std::path::PathBuf>,
        base: String,
        rev: Option<String>,
        pane: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        self.open_diff_read(repo, scope, base, rev, None, pane, window, cx)
    }

    /// Shows what changed in the shown repository's work tree from `base` (`reviewed` for the
    /// last review snapshot), read off the UI thread, and lists it in the activity list; says
    /// why when nothing changed.
    pub fn show_changes(
        &mut self,
        base: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_changes_from(
            move |repo| crate::instance::diff_base(repo, base, None),
            window,
            cx,
        );
    }

    /// Lists the commits of the pull request `diff` shows, oldest first, each to limit the diff
    /// to (REVIEW-7).
    pub(crate) fn list_pull_commits(
        &mut self,
        diff: &Entity<DiffView>,
        _: &crate::diff::ListCommits,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (entries, all) = {
            let diff = diff.read(cx);
            let (rows, shown) = (diff.commit_rows(), diff.limited_commits());
            let all = crate::activity::counted(rows.len(), "commit");
            let whole = crate::LimitToCommit { oid: None };
            let whole = crate::palette::Entry::new(whole, "All changes", Some(all));
            let entries = rows.into_iter().map(|(oid, subject, about)| {
                let is = shown.contains(&oid);
                let action = crate::LimitToCommit { oid: Some(oid) };
                let entry = crate::palette::Entry::new(action, subject, Some(about));
                entry.found_by_doc().in_use(is)
            });
            let entries: Vec<_> = entries.collect();
            (entries, whole.in_use(shown.is_empty()))
        };
        if entries.is_empty() {
            self.tell("its commits are not read yet", cx);
            return;
        }
        let entries = std::iter::once(all).chain(entries).collect();
        let (asked, none) = ("Show what a commit changes", "no commit matches");
        self.palette_show(entries, asked, none, window, cx);
        self.palette_choose_in_use(cx);
    }

    /// Limits the diff of the pull request shown to commit `oid`, or shows all its changes.
    fn limit_shown(&mut self, oid: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(diff) = self.active_view().and_then(View::diff).cloned() else {
            return;
        };
        diff.update(cx, |diff, cx| {
            let result = match oid {
                Some(oid) => diff.limit_to_commit(oid, false, window, cx),
                None => diff.limit(None, window, cx),
            };
            diff.report(result, cx);
        });
    }

    /// Lists the shown repository's branches and recent commits to compare the work tree with
    /// (`CompareWith`), read off the UI thread.
    pub fn compare_with(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.shown_repo(cx) else {
            self.tell("no repository is shown", cx);
            return;
        };
        // What the diff in front is from, among the first two choices.
        let shown = self.active_view().and_then(View::diff).map(|v| v.read(cx));
        let shown = shown.filter(|diff| diff.local());
        let from_head = shown.is_some_and(|diff| diff.base == "HEAD");
        let from_review = shown.is_some_and(|diff| diff.since_reviewed);
        let root = repo.root().to_path_buf();
        let read = move || {
            let mut branches = repo.branches().map_err(|e| e.to_string())?;
            // What a branch is compared with most comes before the others, which are by date.
            let (remotes, names) = repo.default_branches();
            branches.sort_by_key(|branch| {
                let name = branch.name.as_str();
                let own = match names.is_empty() {
                    true => matches!(name, "main" | "master"),
                    false => names.iter().any(|of| of == name),
                };
                let of_remote = |of: &String| of.strip_prefix("refs/remotes/") == Some(name);
                (!own, !remotes.iter().any(of_remote))
            });
            let commits = repo.history(0, 50).map_err(|e| e.to_string())?;
            Ok((repo.last_reviewed_at(), branches, commits))
        };
        self.palette_read(
            "Compare the work tree with a branch or commit",
            "no branches or commits match",
            read,
            move |(reviewed, branches, commits)| {
                let last = |base, title: &str, doc: String, is| {
                    let root = root.clone();
                    let action = crate::ShowChangesSince { root, base };
                    crate::palette::Entry::new(action, title, Some(doc)).in_use(is)
                };
                let commit = commits.first().map(|c| {
                    let doc = format!("{} {}", c.hash, c.subject);
                    last("HEAD", "Last commit", doc, from_head)
                });
                let review = reviewed.and_then(|at| {
                    let at = jiff::Timestamp::from_second(at).ok()?.to_string();
                    let doc = crate::chrome::when(&at, jiff::Timestamp::now());
                    Some(last("reviewed", "Last review", doc, from_review))
                });
                let first: Vec<_> = commit.into_iter().chain(review).collect();
                let entry = |rev: String, title: String, doc: String| {
                    let root = root.clone();
                    let action = crate::CompareWithRevision { root, rev };
                    crate::palette::Entry::new(action, title, Some(doc)).found_by_doc()
                };
                let branches = (branches.into_iter())
                    .map(|b| entry(b.name.clone(), b.name, format!("branch: {}", b.subject)));
                let commits = commits.into_iter().map(|c| {
                    let title = format!("{} {}", c.hash, c.subject);
                    let date = crate::code::history::date(c.time);
                    entry(c.hash, title, format!("commit: {date} {}", c.author))
                });
                let entries = first.into_iter().chain(branches).chain(commits);
                Ok((entries.collect(), None))
            },
            window,
            cx,
        );
    }

    /// Lists the commits that changed the shown code view's file in the palette (NAVIGA-12),
    /// read off the UI thread; choosing one shows what it changed in the file.
    pub fn file_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = match self.active_view() {
            Some(View::Code(code)) => {
                let code = code.read(cx);
                let path = code.location.path.clone();
                Some((code.repo().clone(), code.rev.clone(), path))
            }
            Some(View::Diff(diff)) => {
                let diff = diff.read(cx);
                let path = diff.path().to_path_buf();
                Some((diff.repo().clone(), diff.rev.clone(), path))
            }
            _ => None,
        };
        // A diff with nothing changed has an empty path.
        let Some((repo, rev, path)) = shown.filter(|(_, _, path)| !path.as_os_str().is_empty())
        else {
            self.tell("no file is shown", cx);
            return;
        };
        self.history_of(repo, rev, path, 0, window, cx);
    }

    /// Lists the commits of `rev` (of `HEAD` without one) that changed the file at `path` of
    /// `repo` in the palette, 200 after the newest `skip`, with how many lines of it each did.
    pub(crate) fn history_of(
        &mut self,
        repo: Repo,
        rev: Option<String>,
        path: std::path::PathBuf,
        skip: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if path.is_absolute() {
            self.tell(outside_repository(&path), cx);
            return;
        }
        let asked = path.clone();
        let next = crate::MoreFileHistory {
            root: repo.root().to_path_buf(),
            rev: rev.clone(),
            path: path.clone(),
            skip: skip + HISTORY_PAGE,
        };
        self.palette_read(
            "Commits that changed the file, newest first",
            "no commits match",
            // One more than listed says whether there are older ones.
            move || {
                let count = skip + HISTORY_PAGE + 1;
                (repo.file_log(rev.as_deref(), &asked, count)).map_err(|e| e.to_string())
            },
            move |mut commits| {
                commits.drain(..skip.min(commits.len()));
                if commits.is_empty() {
                    return Err(format!("{} has no commits", path.display()));
                }
                let older = commits.len() > HISTORY_PAGE;
                commits.truncate(HISTORY_PAGE);
                let mut entries: Vec<_> = (commits.into_iter())
                    .map(|c| {
                        let title = format!("{} {}", c.hash, c.subject);
                        let date = crate::code::history::date(c.time);
                        let mut doc = format!("{date} {}", c.author);
                        if let Some((added, removed)) = c.lines {
                            doc.push_str(&format!(", +{added} -{removed}"));
                        }
                        if c.path != path {
                            doc.push_str(&format!(", as {}", c.path.display()));
                        }
                        let (rev, path) = (c.hash, c.path);
                        let root = next.root.clone();
                        let action = crate::ShowCommit { root, rev, path };
                        crate::palette::Entry::new(action, title, Some(doc)).found_by_doc()
                    })
                    .collect();
                if older {
                    entries.push(crate::palette::Entry::new(next, "More...", None));
                }
                Ok((entries, None))
            },
            window,
            cx,
        );
    }

    /// Reads the log of job `show.job` off the UI thread and shows it in a code view, at its
    /// first error or at a step (REVIEW-2).
    fn show_check_log(
        &mut self,
        show: &crate::ShowCheckLog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let crate::ShowCheckLog {
            root,
            repository,
            job,
            name,
            step,
            failed,
        } = show.clone();
        let (asked, here) = (self.next_show(), self.shown());
        let connect = cx.default_global::<crate::diff::GitHub>().clone();
        let page = format!("{}/runs/{job}", repository.url());
        let path = crate::code::log_path(job, &name);
        let reading = crate::busy::read("Reading the log...", cx, async move {
            let repo = Repo::discover(&root).map_err(|e| e.to_string())?;
            let mut client = connect.0(&repository.host)?;
            let (log, line) = client.check_log_since(&repository, job, step.as_deref())?;
            let log = JobLog::new(&log);
            let began = line.map(|line| log.row_of(line));
            let error = began.filter(|_| failed).and_then(|row| log.error_from(row));
            let line = error.or(began).or(log.first_error);
            Ok::<_, String>((repo, log, line))
        });
        self.tell(format!("reading the log of {name}..."), cx);
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.shows_asked != asked {
                    return;
                }
                this.notice = None;
                let shown = read.and_then(|(repo, log, line)| {
                    let location = Location {
                        path,
                        line: line.unwrap_or(0),
                        column: 0,
                    };
                    let (text, marks) = (Some(log.text), log.marks);
                    let id = this.keep_front(here, window, cx, |this, window, cx| {
                        this.show_text(repo, None, location, text, None, window, cx)
                    })?;
                    let view = this.code_view(id, cx)?;
                    view.update(cx, |view, cx| view.mark_log(marks, cx));
                    Ok(id)
                });
                if let Err(error) = shown {
                    let error = format!("could not read the log: {error}");
                    this.tell(&error, cx);
                    this.notice_more = Some((error, vec![NoticeMore::Page(page)]));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows the settings tab, adding one to the focused pane when the window has none
    /// (WORKSP-12), at `section` when it is given.
    pub fn show_settings(
        &mut self,
        section: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self.panes().into_iter().find_map(|pane| {
            let index = (pane.tabs.iter()).position(|t| matches!(t.view, View::Settings(_)))?;
            Some((pane.id, index))
        });
        let (pane, index) = match found {
            Some(at) => at,
            None => {
                let view = View::Settings(cx.new(|cx| SettingsView::new(window, cx)));
                match self.add_tab(self.focused, view) {
                    Ok((pane, index, _)) => (pane, index),
                    Err(error) => return self.tell(error, cx),
                }
            }
        };
        self.activate(pane, index, window, cx);
        if let (Some(section), Some(View::Settings(view))) = (section, self.active_view()) {
            view.clone()
                .update(cx, |view, cx| view.go_to(section, window, cx));
        }
    }

    /// Lists the commits of the shown repository's checked out branch in the palette, the newest
    /// 200 first, read off the UI thread (NAVIGA-12).
    pub fn show_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.shown_repo(cx) {
            Some(repo) => self.branch_history(repo, 0, window, cx),
            None => self.tell("no repository is shown", cx),
        }
    }

    /// Lists the commits of the branch checked out in `repo`, 200 after the newest `skip`.
    fn branch_history(
        &mut self,
        repo: Repo,
        skip: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = repo.root().to_path_buf();
        // One more than listed says whether there are older ones.
        self.palette_read(
            "Commits of the branch, newest first",
            "no commits match",
            move || (repo.history(skip, HISTORY_PAGE + 1)).map_err(|e| e.to_string()),
            move |mut commits| {
                if commits.is_empty() {
                    return Err("no commits yet".into());
                }
                let older = commits.len() > HISTORY_PAGE;
                commits.truncate(HISTORY_PAGE);
                let mut entries: Vec<_> = (commits.into_iter())
                    .map(|c| {
                        let title = format!("{} {}", c.hash, c.subject);
                        let doc = format!("{} {}", crate::code::history::date(c.time), c.author);
                        let (root, rev) = (root.clone(), c.hash);
                        let action = crate::ShowCommitDiff { root, rev };
                        crate::palette::Entry::new(action, title, Some(doc)).found_by_doc()
                    })
                    .collect();
                if older {
                    let skip = skip + HISTORY_PAGE;
                    let next = crate::MoreHistory { root, skip };
                    entries.push(crate::palette::Entry::new(next, "More...", None));
                }
                Ok((entries, None))
            },
            window,
            cx,
        );
    }

    /// Opens the shown code view's file as it was before the commit that last changed the
    /// cursor's line, with blame on and at that line (`BlameBefore`, NAVIGA-12). The line is
    /// blamed off the UI thread; says why when nothing is before it.
    pub fn blame_before(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(View::Code(code)) = self.active_view().cloned() else {
            self.tell("blame is of a file shown in a code view", cx);
            return;
        };
        let view = code.read(cx);
        let (repo, rev, path) = (
            view.repo().clone(),
            view.rev.clone(),
            view.location.path.clone(),
        );
        if path.is_absolute() {
            self.tell(outside_repository(&path), cx);
            return;
        }
        let editor = view.editor.read(cx);
        let line = editor.cursor_position().line as usize;
        // Unsaved edits move the lines, so the work tree's blame is of the text shown.
        let text = rev.is_none().then(|| editor.text().to_string());
        let (read, asked) = (repo.clone(), path.clone());
        let reading =
            cx.background_spawn(async move { read.blame(rev.as_deref(), &asked, text.as_deref()) });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let shown = matches!(this.active_view(), Some(View::Code(now)) if *now == code);
                if !shown || code.read(cx).location.path != path {
                    return;
                }
                let blamed = match read {
                    Ok(lines) => lines.into_iter().nth(line),
                    Err(error) => return this.tell(error.to_string(), cx),
                };
                let Some(blamed) = blamed else {
                    return this.tell("no commit has this line", cx);
                };
                if !blamed.committed() {
                    return this.tell("the line is not committed yet", cx);
                }
                if blamed.or_earlier {
                    return this.tell(crate::code::history::cut_at(&blamed.hash), cx);
                }
                let Some((before, path)) = blamed.previous else {
                    let added = crate::short_rev(&blamed.hash);
                    return this.tell(format!("nothing before {added}, which added the file"), cx);
                };
                // Where the commit that changed it has it: later ones moved the line.
                let location = Location {
                    path,
                    line: blamed.line,
                    column: 0,
                };
                let opened = this
                    .show(repo, Some(before), location, None, window, cx)
                    .and_then(|id| this.code_view(id, cx));
                match opened {
                    Ok(view) => view.update(cx, |view, cx| {
                        if !view.blaming {
                            view.toggle_blame(cx);
                        }
                    }),
                    Err(error) => this.tell(error, cx),
                }
            });
        })
        .detach();
    }

    /// Opens the pull request that the commit which last changed the cursor's line, or the first
    /// one selected, came from (`PullOfLine`, NAVIGA-12): of a removed line in a diff, the one
    /// that had written it.
    pub fn pull_of_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (repo, rev, path, lines) = match self.selected_place(cx) {
            Ok(place) => place,
            Err(error) => return self.tell(error, cx),
        };
        // Unsaved edits move the lines.
        let text = (self.active_view().and_then(View::code))
            .filter(|_| rev.is_none())
            .map(|code| code.read(cx).editor.read(cx).text().to_string());
        let read = repo.clone();
        let of = move || {
            let blamed = read.blame(rev.as_deref(), &path, text.as_deref());
            let line = blamed
                .map_err(|e| e.to_string())?
                .into_iter()
                .nth(lines.start.saturating_sub(1))
                .ok_or("no commit has this line")?;
            match line.committed() {
                true if line.or_earlier => Err(crate::code::history::cut_at(&line.hash)),
                true => Ok(line.hash),
                false => Err("the line is not committed yet".to_owned()),
            }
        };
        self.find_pull(repo, of, window, cx);
    }

    /// Opens the pull request that the commit of `repo` which `of` finds came from, asked of
    /// GitHub off the UI thread. What stops it is said with a link to the commit on GitHub.
    fn find_pull(
        &mut self,
        repo: Repo,
        of: impl FnOnce() -> Result<String, String> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let github = cx.default_global::<crate::diff::GitHub>().clone();
        let read = repo.clone();
        let (asked, here) = (self.next_show(), self.shown());
        let finding = crate::busy::read("Finding the pull request...", cx, async move {
            let sha = read.commit_hash(&of()?)?;
            let (_, repository) = read.github()?;
            let number = (github.0)(&repository.host)
                .and_then(|mut client| client.pull_of_commit(&repository, &sha));
            Ok((repository, sha, number))
        });
        cx.spawn_in(window, async move |this, cx| {
            let found = finding.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.shows_asked != asked {
                    return;
                }
                let (repository, sha, number) = match found {
                    Ok(found) => found,
                    Err(error) => return this.tell(error, cx),
                };
                let number = number.and_then(|number| {
                    let short = crate::short_rev(&sha);
                    number.ok_or(format!(
                        "no pull request of {repository} has commit {short}"
                    ))
                });
                let number = match number {
                    Ok(number) => number,
                    Err(error) => {
                        this.tell(&error, cx);
                        let page = detente_core::links::Link::Commit { repository, sha }.page();
                        let page = page.map(NoticeMore::Page);
                        this.notice_more = Some((error, page.into_iter().collect()));
                        return;
                    }
                };
                let shown = (this.active_view().and_then(View::diff))
                    .and_then(|diff| diff.read(cx).pull.as_ref())
                    .is_some_and(|pull| pull.number == number && pull.repository.same(&repository));
                if shown {
                    let short = crate::short_rev(&sha);
                    return this.tell(format!("{short} is of #{number}, shown here"), cx);
                }
                let link = detente_core::links::Link::Pull {
                    repository: Some(repository.clone()),
                    number,
                    comment: None,
                };
                let found = crate::links::Found::Pull(repo, repository, number);
                let opened = this.keep_front(here, window, cx, |this, window, cx| {
                    this.open_found(found, &link, None, window, cx)
                });
                if let Err(error) = opened {
                    this.tell(error, cx);
                }
            });
        })
        .detach();
    }

    /// Shows what commit `rev` of the repository at `root` changed, in file `path` when given, in
    /// a diff tab (NAVIGA-12), read off the UI thread: from its first parent, or from nothing for a
    /// first commit.
    pub fn show_commit(
        &mut self,
        root: std::path::PathBuf,
        rev: String,
        path: Option<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_diff_in(Repo::at(root), None, Some(rev), path, window, cx);
    }

    /// Shows in a diff tab what changed in `repo` from `base` to `rev` (the work tree when
    /// `None`), in `path` when given, read off the UI thread. Without `base`, from the first
    /// parent of `rev`, or from `HEAD`. As [`Self::show_place`], something asked for later
    /// replaces it.
    pub(crate) fn show_diff_in(
        &mut self,
        repo: Repo,
        base: Option<String>,
        rev: Option<String>,
        path: Option<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read = repo.clone();
        let scope = path.clone();
        let (asked, here) = (self.next_show(), self.shown());
        let reading = crate::busy::read(READING_CHANGES, cx, async move {
            let base = base.unwrap_or_else(|| match &rev {
                Some(rev) => read.parent_or_empty(rev),
                None => "HEAD".to_owned(),
            });
            let diff = crate::diff::Read::new(&read, &base, rev.as_deref(), scope.as_deref())?;
            Ok::<_, String>((base, rev, diff))
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.shows_asked != asked {
                    return;
                }
                let opened = read.and_then(|(base, rev, read)| {
                    this.keep_front(here, window, cx, |this, window, cx| {
                        this.open_diff_read(repo, path, base, rev, Some(read), None, window, cx)
                    })
                });
                if let Err(error) = opened {
                    this.tell(error, cx);
                }
            });
        })
        .detach();
    }

    /// Shows what changed in the shown repository's work tree from the revision `base` finds,
    /// read off the UI thread, and lists it in the activity list; says why when nothing
    /// changed.
    pub fn show_changes_from(
        &mut self,
        base: impl FnOnce(&Repo) -> Result<String, String> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_changes_then(None, base, |_, _, _| {}, window, cx)
    }

    /// Goes to the box the commit message is written in, showing the changes since `HEAD` first
    /// when they are not (`WriteCommit`).
    pub fn write_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.active_view().and_then(View::diff).cloned();
        let Some(diff) = shown.filter(|diff| diff.read(cx).stages()) else {
            let base = |_: &Repo| Ok("HEAD".to_owned());
            // Not again when something else came to the front meanwhile.
            let then = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                let shown = this.active_view().and_then(View::diff);
                if shown.is_some_and(|diff| diff.read(cx).stages()) {
                    this.write_commit(window, cx);
                }
            };
            return self.show_changes_then(None, base, then, window, cx);
        };
        // It is under the list of changed files.
        self.tree.hidden = false;
        self.tree.all_files = false;
        diff.update(cx, |diff, cx| diff.focus_commit(window, cx));
        cx.notify();
    }

    /// [`Self::show_changes_from`] for `of`, the shown repository without one, then `then`.
    fn show_changes_then(
        &mut self,
        of: Option<Repo>,
        base: impl FnOnce(&Repo) -> Result<String, String> + Send + 'static,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = of.or_else(|| self.shown_repo(cx)) else {
            self.tell("no repository is shown", cx);
            return;
        };
        let read = repo.clone();
        let (asked, here) = (self.next_show(), self.shown());
        let reading = crate::busy::read(READING_CHANGES, cx, async move {
            let base = base(&read)?;
            let diff = crate::diff::Read::new(&read, &base, None, None)?;
            Ok::<_, String>((base, diff))
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.shows_asked != asked {
                    return;
                }
                let opened = read.and_then(|(base, read)| {
                    let did = crate::activity::Did::Diffed {
                        base: base.clone(),
                        rev: None,
                    };
                    let view = this.keep_front(here, window, cx, |this, window, cx| {
                        this.open_diff_read(repo, None, base, None, Some(read), None, window, cx)
                    })?;
                    Ok((view, did))
                });
                match opened {
                    Ok((view, did)) => {
                        this.record(view, None, did, cx);
                        then(this, window, cx);
                    }
                    Err(error) => this.tell(error, cx),
                }
            });
        })
        .detach();
    }

    /// [`Workspace::open_diff`], with the changed files and the first one's diff when they
    /// were read already. `base` is as it was asked for ([`DiffView::asked`]).
    #[allow(clippy::too_many_arguments)]
    pub fn open_diff_read(
        &mut self,
        repo: Repo,
        scope: Option<std::path::PathBuf>,
        base: String,
        rev: Option<String>,
        read: Option<crate::diff::Read>,
        pane: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        // One since the last review is one also when the work tree was marked again.
        let since_reviewed = read.as_ref().is_some_and(|read| read.since_reviewed);
        let asked = (base.clone(), rev.clone());
        let existing = self.find_tab(pane, cx, |view, cx| {
            view.diff().is_some_and(|v| {
                let v = v.read(cx);
                v.pull.is_none()
                    && v.repo().root() == repo.root()
                    && v.scope == scope
                    && (v.asked() == asked || since_reviewed && v.since_reviewed && v.rev.is_none())
            })
        });
        let (pane, index, id) = match existing {
            Some((pane, index, id, view)) => {
                if let Some(view) = view.diff() {
                    view.update(cx, |view, cx| match read {
                        Some(read) => {
                            view.take_read(read, window, cx);
                            Ok(())
                        }
                        None => view.reload(window, cx),
                    })?;
                }
                (pane, index, id)
            }
            None => {
                let target = self.target_pane(pane)?;
                let read = match read {
                    Some(read) => read,
                    None => crate::diff::Read::new(&repo, &base, rev.as_deref(), scope.as_deref())?,
                };
                let asked = Reopen::Diff {
                    root: repo.root().to_path_buf(),
                    scope: scope.clone(),
                    base: base.clone(),
                    rev: rev.clone(),
                };
                let view = cx.new(|cx| DiffView::with_read(repo, scope, rev, read, window, cx));
                self.follow_diff(&view, window, cx);
                let view = View::Diff(view);
                match self.fill_waiting(pane, cx, |what| *what == asked, &view) {
                    Some(filled) => filled,
                    None => self.add_tab(target, view)?,
                }
            }
        };
        self.activate(pane, index, window, cx);
        Ok(id)
    }

    /// The tab showing pull request `pull` (in pane `pane`, else in any): its pane, index, id,
    /// and view.
    pub(crate) fn tab_of_pull(
        &self,
        pull: &PullRequest,
        pane: Option<u64>,
        cx: &gpui::App,
    ) -> Option<(u64, usize, u64, View)> {
        self.find_tab(pane, cx, |view, cx| {
            let shown = view.diff().and_then(|v| v.read(cx).pull.as_ref());
            shown.is_some_and(|p| p.repository.same(&pull.repository) && p.number == pull.number)
        })
    }

    /// Follows code view `view`: what it asks for.
    pub(crate) fn follow_code(
        &self,
        view: &Entity<CodeView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.observe(view, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(view, window, Self::preview_replace)
            .detach();
        cx.subscribe_in(view, window, |this, _, at: &RunTestAt, window, cx| {
            this.run_test_here(Some(at.0), window, cx);
        })
        .detach();
        cx.subscribe_in(view, window, Self::go_beside).detach();
        cx.subscribe_in(view, window, Self::leave_search).detach();
        cx.subscribe_in(view, window, Self::compare_with_disk)
            .detach();
    }

    /// Shows how the unsaved edits in `view` differ from the file on disk, as a diff read off the
    /// UI thread.
    fn compare_with_disk(
        &mut self,
        view: &Entity<CodeView>,
        _: &crate::code::on_disk::CompareWithDisk,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let code = view.read(cx);
        let (repo, path) = (code.repo().clone(), code.location.path.clone());
        let edited = code.text_to_save(cx);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let label = format!("{name}: on disk -> yours");
        let (asked, here) = (self.next_show(), self.shown());
        let read = repo.clone();
        let reading = crate::busy::read("Comparing", cx, async move {
            let (disk, yours) = read.trees_beside(&path, &edited)?;
            let diff = crate::diff::Read::new(&read, &disk, Some(&yours), None)?;
            Ok((disk, yours, diff))
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.shows_asked != asked {
                    return;
                }
                let shown = read.and_then(|(disk, yours, read)| {
                    this.keep_front(here, window, cx, |this, window, cx| {
                        let (yours, read) = (Some(yours), Some(read));
                        this.open_diff_read(repo, None, disk, yours, read, None, window, cx)
                    })
                });
                match shown.map(|view| this.diff(view).cloned()) {
                    Ok(Some(diff)) => diff.update(cx, |diff, cx| {
                        diff.label = Some(label);
                        cx.notify();
                    }),
                    Ok(None) => {}
                    Err(error) => this.tell(error, cx),
                }
            });
        })
        .detach();
    }

    /// Goes to a place asked for in `view` in the tab that keeps its file's unsaved edits.
    fn go_beside(
        &mut self,
        view: &Entity<CodeView>,
        asked: &GoBeside,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = view.read(cx).repo().root().to_path_buf();
        let kept = self.find_tab(None, cx, |view, cx| {
            view.code().is_some_and(|v| {
                let v = v.read(cx);
                v.rev.is_none() && v.repo().root() == root && v.keeps(&asked.to.path, cx)
            })
        });
        let Some((pane, index, _, view)) = kept else {
            return;
        };
        if let Some(view) = view.code() {
            view.update(cx, |view, cx| match asked.through {
                Some(last) => view.navigate_to(asked.to.clone(), last, window, cx),
                None => view.open_file(&asked.to.path, window, cx),
            });
        }
        self.activate(pane, index, window, cx);
    }

    /// Shows the tab of the work tree's file at `path` in pane `pane` (any when `None`), as it was
    /// left. False without one.
    pub(crate) fn show_open_file(
        &mut self,
        repo: &Repo,
        rev: Option<&str>,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((pane, index, _, view)) = self.tab_of(repo, rev, path, None, cx) else {
            return false;
        };
        if let Some(view) = view.code() {
            view.update(cx, |view, cx| view.open_file(path, window, cx));
        }
        self.activate(pane, index, window, cx);
        true
    }

    /// The tab in pane `pane` (in any when `None`) of the file at `path` of `repo` at `rev`: the one
    /// with its unsaved edits, also when it shows another now, else one that shows it.
    fn tab_of(
        &self,
        repo: &Repo,
        rev: Option<&str>,
        path: &std::path::Path,
        pane: Option<u64>,
        cx: &gpui::App,
    ) -> Option<(u64, usize, u64, View)> {
        let find = |matches: &dyn Fn(&CodeView, &gpui::App) -> bool| {
            self.find_tab(pane, cx, |view, cx| {
                view.code().is_some_and(|v| {
                    let v = v.read(cx);
                    v.repo().root() == repo.root() && v.rev.as_deref() == rev && matches(v, cx)
                })
            })
        };
        // While moves are held a tab stays on the file it shows.
        let edited = (!self.holding).then(|| find(&|v, cx| v.keeps(path, cx)));
        (edited.flatten()).or_else(|| find(&|v, _| v.location.path == path))
    }

    /// Follows diff view `view`: what it asks for, and what the user does in it.
    pub(crate) fn follow_diff(
        &self,
        view: &Entity<DiffView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.observe(view, |this, view, cx| {
            this.tell_tests_head(&view, cx);
            cx.notify();
        })
        .detach();
        cx.subscribe_in(view, window, Self::open_place_of_diff)
            .detach();
        cx.subscribe_in(view, window, Self::open_file_of_diff)
            .detach();
        cx.subscribe_in(view, window, Self::open_definition)
            .detach();
        cx.subscribe_in(view, window, Self::record_user_did)
            .detach();
        cx.subscribe_in(view, window, Self::notify_checks).detach();
        cx.subscribe_in(view, window, Self::queue_for_agent)
            .detach();
        cx.subscribe_in(view, window, Self::show_pull_conflicts)
            .detach();
        cx.subscribe_in(view, window, Self::review_sent).detach();
        cx.subscribe(view, Self::say_settled).detach();
        cx.subscribe_in(view, window, Self::choose_pull_base)
            .detach();
        cx.subscribe_in(view, window, Self::choose_changed).detach();
        cx.subscribe_in(view, window, Self::list_stack).detach();
        cx.subscribe_in(view, window, Self::list_pull_commits)
            .detach();
        cx.subscribe_in(view, window, Self::open_stacked).detach();
    }

    /// Says what came of a change of `diff`'s pull request once no tab shows it, in the notice bar.
    fn say_settled(
        &mut self,
        diff: Entity<DiffView>,
        settled: &crate::diff::ChangeSaid,
        cx: &mut Context<Self>,
    ) {
        let shown = self.tabs().any(|tab| tab.view.diff() == Some(&diff));
        let number = diff.read(cx).pull.as_ref().map(|pull| pull.number);
        if let Some(number) = number.filter(|_| !shown) {
            self.tell(format!("#{number}: {}", settled.0), cx);
        }
    }

    /// Lists the branches `diff`'s pull request can be opened into, in the palette.
    fn choose_pull_base(
        &mut self,
        diff: &Entity<DiffView>,
        choose: &crate::diff::ChooseBase,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = diff.read(cx).pull.as_ref().map(|p| p.base_ref.clone());
        let entries = (choose.0.iter())
            .map(|name| {
                let action = crate::diff::SetPullBase { name: name.clone() };
                let entry = crate::palette::Entry::new(action, name.clone(), None);
                entry.in_use(Some(name) == current.as_ref())
            })
            .collect();
        self.choosing_base = Some(diff.downgrade());
        self.palette_show(
            entries,
            "The branch to open it into",
            "no branch matches",
            window,
            cx,
        );
        self.palette_choose_in_use(cx);
    }

    /// Lists the declarations `diff` changes, in the palette, unless another tab is shown by now.
    fn choose_changed(
        &mut self,
        diff: &Entity<DiffView>,
        changed: &crate::diff::ListChanged,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.active_tab();
        let shown = shown.and_then(|id| self.diff(id)) == Some(diff);
        if shown {
            self.palette_show(
                changed.entries(),
                "Go to a changed declaration",
                "no declaration matches",
                window,
                cx,
            );
        }
    }

    /// Lists the stack of `diff`'s pull request, in the palette.
    fn list_stack(
        &mut self,
        diff: &Entity<DiffView>,
        _: &crate::diff::ListStack,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entries = diff.read(cx).stack_entries();
        self.palette_show(
            entries,
            "Go to a pull request of the stack",
            "no pull request matches",
            window,
            cx,
        );
        self.palette_choose_in_use(cx);
    }

    /// Shows a pull request of the stack of `diff`'s, at once with what the stack says of it.
    fn open_stacked(
        &mut self,
        diff: &Entity<DiffView>,
        open: &crate::diff::OpenStacked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = diff.read(cx);
        let Some(repository) = view.pull.as_ref().map(|p| p.repository.clone()) else {
            return;
        };
        let (repo, number) = (view.repo().clone(), open.0.number);
        let (pull, base) = match crate::diff::last_shown(repo.root(), &repository, number, cx) {
            Some((pull, base)) => (pull, Some(base)),
            None => {
                let mut pull = PullRequest::unread(repository, number);
                pull.title = open.0.title.clone();
                pull.author = open.0.author.clone();
                pull.draft = open.0.draft;
                (pull, None)
            }
        };
        if let Err(error) = self.start_pull(repo, pull, base, window, cx) {
            self.tell(error, cx);
        }
    }

    /// Shows the conflicts a pull request's base has with its branch, once they are merged in
    /// its work tree.
    fn show_pull_conflicts(
        &mut self,
        diff: &Entity<DiffView>,
        _: &crate::diff::ShowConflicts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let repo = diff.read(cx).repo().clone();
        self.show_conflicts_of(repo, window, cx);
    }

    /// Shows the conflicts the operation in progress in `repo` stopped for, read off the UI
    /// thread.
    pub(crate) fn show_conflicts_of(
        &mut self,
        repo: Repo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_conflicts_read(repo, |_| None, window, cx);
    }

    /// Shows the conflicts of the repository shown, or says that it has none and no operation is
    /// in progress in it.
    fn show_conflicts_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.tree_repository(cx) else {
            return self.tell("no repository is shown", cx);
        };
        let none = |(session, repo): &(detente_core::resolution::Session, Repo)| {
            let none = session.files.is_empty() && session.other.is_empty();
            (none && repo.operation().is_none()).then_some("nothing is in conflict")
        };
        self.show_conflicts_read(Repo::at(root), none, window, cx);
    }

    /// Shows the conflicts of `repo`, unless `refused` says why not once they are read, in the
    /// window that has them open already.
    fn show_conflicts_read(
        &mut self,
        repo: Repo,
        refused: fn(&(detente_core::resolution::Session, Repo)) -> Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (asked, here) = (self.next_show(), self.shown());
        let loading = cx.background_spawn(async move {
            let session = detente_core::resolution::Session::load(&repo);
            let loaded = (session.map_err(|e| e.to_string())?, repo);
            match refused(&loaded) {
                Some(why) => Err(why.to_owned()),
                None => Ok(loaded),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let loaded = loading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Ok((_, repo)) = &loaded
                    && this.conflicts_elsewhere(repo.root(), cx)
                {
                    return;
                }
                // Something asked for since stays in front.
                let here = here.filter(|_| this.shows_asked == asked);
                let shown = loaded.and_then(|(session, repo)| {
                    this.keep_front(here, window, cx, |this, window, cx| {
                        this.open_conflicts(session, Some(repo), window, cx)
                    })
                });
                match shown {
                    // One open before the merge reads its files now, not when it next looks.
                    Ok((_, view)) => view.update(cx, |view, cx| {
                        if let Some(reading) = view.check_index(cx) {
                            reading.detach();
                        }
                    }),
                    Err(error) => this.tell(error, cx),
                }
            });
        })
        .detach();
    }

    /// Shows pull request `pull`, whose commits are in `repo`, diffed from `base` to its head
    /// as `read` read it: in the tab showing it (in any pane, unless `pane` is given), updated,
    /// else in a new tab of pane `pane`. Returns the tab's view id.
    #[allow(clippy::too_many_arguments)]
    pub fn open_pull(
        &mut self,
        repo: Repo,
        pull: PullRequest,
        base: String,
        read: crate::diff::Read,
        pane: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let (pane, index, id) = match self.tab_of_pull(&pull, pane, cx) {
            Some((pane, index, id, view)) => {
                if let Some(view) = view.diff() {
                    view.update(cx, |view, cx| view.reopen(pull, base, read, window, cx))?;
                }
                (pane, index, id)
            }
            None => {
                let target = self.target_pane(pane)?;
                let rev = Some(pull.head_oid.clone());
                crate::diff::keep_copy(&pull, &base, cx);
                // The conversation opens on the description when there is one.
                let described = !pull.body.trim().is_empty();
                let (repository, number) = (pull.repository.clone(), pull.number);
                let view = cx.new(|cx| {
                    let mut view = DiffView::with_read(repo, None, rev, read, window, cx);
                    view.set_pull(pull, window, cx);
                    view.pr.conversation = described;
                    view.recall(window, cx);
                    view
                });
                self.follow_diff(&view, window, cx);
                let view = View::Diff(view);
                match self.fill_waiting(pane, cx, is_pull(&repository, number), &view) {
                    Some(filled) => filled,
                    None => self.add_tab(target, view)?,
                }
            }
        };
        self.activate(pane, index, window, cx);
        Ok(id)
    }

    /// Shows pull request `pull` at once, before it is read (see [`DiffView::for_pull`]): in
    /// the tab showing it, which reads it again, else in a new tab of the focused pane. Its
    /// conversation, or its threads when the tab has those open, comes forward in the side
    /// panel. Returns the tab's view id.
    pub fn start_pull(
        &mut self,
        repo: Repo,
        pull: PullRequest,
        base: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let mut side = SideTab::Conversation;
        let (pane, index, id) = match self.tab_of_pull(&pull, None, cx) {
            Some((pane, index, id, view)) => {
                if let Some(view) = view.diff() {
                    view.update(cx, |view, cx| {
                        match view.pr.threads_open {
                            true => side = SideTab::Threads,
                            false => view.pr.conversation = true,
                        }
                        view.catch_up(window, cx);
                    });
                }
                (pane, index, id)
            }
            None => {
                let target = self.target_pane(None)?;
                let (repository, number) = (pull.repository.clone(), pull.number);
                let view = cx.new(|cx| DiffView::for_pull(repo, pull, base, window, cx));
                self.follow_diff(&view, window, cx);
                let view = View::Diff(view);
                match self.fill_waiting(None, cx, is_pull(&repository, number), &view) {
                    Some(filled) => filled,
                    None => self.add_tab(target, view)?,
                }
            }
        };
        self.activate(pane, index, window, cx);
        // Not asked for by itself: a panel the user hid stays so.
        self.side_tab = Some(side);
        cx.notify();
        Ok(id)
    }

    /// Brings another window forward that has the conflicts of the repository at `root` open,
    /// reading its files again: whether there is one.
    pub(crate) fn conflicts_elsewhere(
        &self,
        root: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = crate::conflicts::view_of(root, cx) else {
            return false;
        };
        let has = |ws: &Self| ws.tabs().any(|tab| tab.view.conflicts() == Some(&view));
        if has(self) {
            return false;
        }
        let own = cx.entity_id();
        let windows = &cx.global::<crate::instance::Instance>().windows;
        let mut others = windows.iter().filter(|w| w.workspace.entity_id() != own);
        let Some(window) = others.find(|w| has(w.workspace.read(cx))).cloned() else {
            return false;
        };
        let shown = window.handle.update(cx, |_, handle, cx| {
            window.workspace.update(cx, |ws, cx| {
                let of_view = |tab: &&Tab| tab.view.conflicts() == Some(&view);
                let tab = ws.tabs().find(of_view).map(|tab| tab.id);
                if let Some(id) = tab {
                    let _ = ws.focus_view(Some(id), None, handle, cx);
                }
            });
            handle.activate_window();
            cx.activate(true);
        });
        if let Some(reading) = view.update(cx, |view, cx| view.check_index(cx)) {
            reading.detach();
        }
        shown.is_ok()
    }

    /// Shows `session`'s conflicts, which are in `repo`: in the tab showing that repository's
    /// conflicts, else in a new tab of the focused pane. Returns the tab's view id and view.
    pub fn open_conflicts(
        &mut self,
        session: detente_core::resolution::Session,
        repo: Option<Repo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(u64, Entity<ConflictView>), String> {
        let root = repo.as_ref().map(|r| r.root().to_path_buf());
        let existing = root.as_ref().and_then(|root| {
            self.find_tab(None, cx, |view, cx| {
                view.conflicts()
                    .is_some_and(|v| v.read(cx).repo().is_some_and(|r| r.root() == root))
            })
        });
        if let Some((pane, index, id, view)) = existing
            && let Some(conflicts) = view.conflicts().cloned()
        {
            self.activate(pane, index, window, cx);
            return Ok((id, conflicts));
        }
        let target = self.target_pane(None)?;
        let view = cx.new(|cx| ConflictView::new(session, repo, window, cx));
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&view, window, Self::show_conflict_definitions)
            .detach();
        let stepped =
            |this: &mut Self, _, _: &crate::conflicts::Stepped, cx: &mut Context<Self>| {
                this.read_marks_now(cx);
            };
        cx.subscribe(&view, stepped).detach();
        let (pane, index, id) = self.add_tab(target, View::Conflicts(view.clone()))?;
        self.activate(pane, index, window, cx);
        Ok((id, view))
    }

    /// Shows the definitions a conflict view found in a code view tab of the focused pane, with
    /// the picker when there are several (CONFLI-6). Back from it returns to the conflicts.
    fn show_conflict_definitions(
        &mut self,
        conflicts: &Entity<ConflictView>,
        event: &crate::conflicts::ShowDefinitions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(first) = event.found.first().cloned() else {
            return;
        };
        let shown = self.show(
            event.repo.clone(),
            event.rev.clone(),
            first,
            None,
            window,
            cx,
        );
        match shown {
            Ok(view) => {
                if (event.found.len() > 1 || event.listed)
                    && let Some(code) = self.view(view).cloned()
                {
                    let found = event.found.clone();
                    code.update(cx, |code, cx| code.choose(found, &event.what, window, cx));
                }
            }
            Err(error) => conflicts.update(cx, |conflicts, cx| {
                conflicts.status = error;
                cx.notify();
            }),
        }
    }

    /// The tab showing the pull request `place` is in, when its file is one the pull request
    /// changes: its pane, index, id, and view.
    fn pull_tab(
        &self,
        place: &command::Place,
        cx: &gpui::App,
    ) -> Result<(u64, usize, u64, View), String> {
        let number = place.pull.ok_or("not a place in a pull request")?;
        // Pull requests of two repositories can share a number: the place's repository picks.
        let root = Repo::discover(&place.repo).ok();
        let pull_of = |view: &View, cx: &gpui::App| {
            let view = view.diff()?.read(cx);
            let same = root.as_ref().is_none_or(|r| view.repo().root() == r.root());
            view.pull.as_ref().filter(|_| same).map(|p| p.number)
        };
        let tab = self
            .find_tab(None, cx, |view, cx| pull_of(view, cx) == Some(number))
            .ok_or(format!(
                "pull request #{number} is not shown in the window; open it with open_pr"
            ))?;
        let pr = |v: &gpui::Entity<crate::diff::DiffView>| {
            let pr = &v.read(cx).pr;
            pr.opening.is_some() || (pr.partial && pr.refreshing)
        };
        if tab.3.diff().is_some_and(pr) {
            return Err(format!("pull request #{number} is still being opened"));
        }
        let changes = tab.3.diff().is_some_and(|v| {
            let path = place.path.display().to_string();
            let view = v.read(cx);
            view.pull
                .as_ref()
                .is_some_and(|p| p.files.iter().any(|f| f.path == path))
        });
        if !changes {
            return Err(format!(
                "{} is not a file of pull request #{number}",
                place.path.display()
            ));
        }
        Ok(tab)
    }

    /// Why `place` cannot be shown in the window: only a place in a pull request can fail, when
    /// the window does not show the pull request or it does not change the file.
    pub fn check_shown(&self, place: &command::Place, cx: &gpui::App) -> Result<(), String> {
        match place.pull {
            Some(_) => self.pull_tab(place, cx).map(|_| ()),
            None => Ok(()),
        }
    }

    /// Shows `place` (a tour step's or a finding's): its file as for [`Self::open`], or for a
    /// diff the changes from its base with the file selected at its first line, once git has
    /// read it off the UI thread. `then` takes the view's id, or why there is none; it is not
    /// called when something asked for later replaces this. A place in a pull request is
    /// shown at once.
    pub fn show_place(
        &mut self,
        place: command::Place,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<u64, String>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let asked = self.next_show();
        if place.pull.is_some() {
            return self.keep_box(self.of_agent, window, cx, |this, window, cx| {
                let shown = this.show_pull_place(&place, window, cx);
                then(this, shown, window, cx);
            });
        }
        // Held now, so held when it shows.
        let (holding, of_agent) = (self.holding, self.of_agent);
        let reading =
            cx.background_spawn(async move { PlaceRead::new(&place).map(|read| (place, read)) });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.shows_asked != asked {
                    return;
                }
                this.resume(holding, window, cx, |this, window, cx| {
                    this.keep_box(of_agent, window, cx, |this, window, cx| {
                        let shown =
                            read.and_then(|(place, read)| this.open_place(place, read, window, cx));
                        then(this, shown, window, cx);
                    });
                });
            });
        })
        .detach();
    }

    /// Runs `open` for something asked for when the view `here` was shown. When the user went on
    /// to another since, that one stays in front with the keys, and what opened is named.
    pub(crate) fn keep_front<R>(
        &mut self,
        here: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
        open: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) -> R,
    ) -> R {
        let front = self.shown().filter(|front| Some(*front) != here);
        let (visited, revisit) = (self.visited.clone(), self.revisit.clone());
        let (keys, side) = (self.keys(window, cx), (self.side_tab, self.side_hidden));
        let opened = open(self, window, cx);
        let Some((front, title)) = front
            .filter(|front| self.shown() != Some(*front))
            .zip(self.active_view().map(|view| view.label(cx)))
        else {
            return opened;
        };
        if let Some((pane, index)) = self.place_of(front) {
            self.show_tab(pane, index, window, cx);
            (self.visited, self.revisit) = (visited, revisit);
            (self.side_tab, self.side_hidden) = side;
            self.give_keys(keys, window, cx);
            // A pull request not read yet has only its number.
            let title = title.trim_end();
            self.tell(format!("{title} is open in another tab"), cx);
        }
        opened
    }

    /// What has the keys, and what the palette gives them back to.
    fn keys(
        &self,
        window: &Window,
        cx: &gpui::App,
    ) -> (Option<gpui::FocusHandle>, Option<gpui::FocusHandle>) {
        let under = self.palette.as_ref().and_then(|palette| palette.under());
        // The window itself has them when nothing in it does.
        let focused = window.focused(cx);
        (
            focused.filter(|focus| self.focus.as_ref() != Some(focus)),
            under,
        )
    }

    /// Gives the keys back to what [`Self::keys`] said had them.
    fn give_keys(
        &mut self,
        (focus, under): (Option<gpui::FocusHandle>, Option<gpui::FocusHandle>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((palette, under)) = self.palette.as_mut().zip(under) {
            palette.gives_back(under, window, cx);
        }
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
    }

    /// Counts one more thing asked to be shown, replacing what is still being read.
    pub(crate) fn next_show(&mut self) -> u64 {
        self.shows_asked += 1;
        self.shows_asked
    }

    /// Shows a place of a pull request the window shows.
    fn show_pull_place(
        &mut self,
        place: &command::Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let (pane, index, id, view) = self.pull_tab(place, cx)?;
        self.activate(pane, index, window, cx);
        if self.holding {
            self.pend_place(id, &place.path, place.lines);
        } else if let Some(diff) = view.diff() {
            let line = place.lines.map(|l| l.start);
            let number = place.pull.unwrap_or_default();
            diff.update(cx, |diff, cx| diff.show_file(&place.path, line, window, cx))
                .map_err(|e| format!("#{number}: {e}"))?;
            self.mark_place(id, &place.path, place.lines, cx);
        }
        Ok(id)
    }

    /// [`Self::show_place`], with what it reads from git read already.
    fn open_place(
        &mut self,
        place: command::Place,
        read: PlaceRead,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let read = match read {
            PlaceRead::Conflicts(repo, text, session) => {
                // Those another window has open are settled there.
                let open = crate::conflicts::view_of(repo.root(), cx);
                let here = |view| self.tabs().any(|tab| tab.view.conflicts() == Some(view));
                if open.as_ref().is_none_or(here) {
                    return self.open_conflict_place(repo, *session, &place, window, cx);
                }
                PlaceRead::File(repo, text)
            }
            read => read,
        };
        let (repo, base, read) = match read {
            PlaceRead::Conflicts(..) => return Err("the conflicts are open elsewhere".into()),
            PlaceRead::File(repo, text) => {
                return self
                    .open_text(
                        repo,
                        place.rev,
                        place.path,
                        text,
                        place.lines,
                        None,
                        window,
                        cx,
                    )
                    .map(|(view, _)| view);
            }
            PlaceRead::Diff(repo, base, read) => (repo, base, read),
        };
        let view = self.open_diff_read(
            repo,
            None,
            base,
            place.rev.clone(),
            Some(*read),
            None,
            window,
            cx,
        )?;
        let line = place.lines.map(|l| l.start);
        if self.holding {
            self.pend_place(view, &place.path, place.lines);
        } else if let Some(diff) = self.diff(view).cloned() {
            diff.update(cx, |diff, cx| diff.show_file(&place.path, line, window, cx))?;
            self.mark_place(view, &place.path, place.lines, cx);
        }
        Ok(view)
    }

    /// Shows `place`, of a file with conflicts, in the conflict tab: at the conflict that has its
    /// first line, counted in the file's result as `get_conflicts` does (AGENT-8).
    fn open_conflict_place(
        &mut self,
        repo: Repo,
        session: detente_core::resolution::Session,
        place: &command::Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let (view, conflicts) = self.open_conflicts(session, Some(repo), window, cx)?;
        if self.holding {
            self.pend_place(view, &place.path, place.lines);
        } else {
            let line = place.lines.map(|lines| lines.start);
            conflicts.update(cx, |view, cx| view.go_to_place(Some(&place.path), line, cx))?;
        }
        Ok(view)
    }

    /// Goes to `lines` of changed file `path` in diff view `view`, once the user follows when
    /// moves are held, and highlights them. Returns the highlight's id.
    pub(crate) fn go_in_diff(
        &mut self,
        view: u64,
        path: &std::path::Path,
        lines: Lines,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<u64>, String> {
        if self.holding {
            self.pend_place(view, path, Some(lines));
        } else if let Some(diff) = self.diff(view).cloned() {
            let line = Some(lines.start);
            diff.update(cx, |diff, cx| diff.show_file(path, line, window, cx))?;
        }
        Ok(self.mark_place(view, path, Some(lines), cx))
    }

    /// Highlights `lines` of `path`, shown in diff view `view`, in place of those of the last
    /// place there, as [`Self::open_text`] does in a file.
    fn mark_place(
        &mut self,
        view: u64,
        path: &std::path::Path,
        lines: Option<Lines>,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        if let Some(old) = self.opened_at.remove(&view) {
            self.clear_mark(view, old, cx);
        }
        let mark = crate::diff::Mark {
            id: 0,
            path: path.to_path_buf(),
            lines: lines?,
            columns: None,
            style: Style::Focus,
            owner: Owner::Agent,
            note: None,
            bookmark: None,
        };
        let id = self.mark_diff(view, mark, cx).ok()?;
        self.opened_at.insert(view, id);
        Some(id)
    }

    /// The first tab (in pane `pane`, else in the focused one, then in any) whose view `matches`:
    /// its pane, index, id, and view.
    pub(crate) fn find_tab(
        &self,
        pane: Option<u64>,
        cx: &gpui::App,
        matches: impl Fn(&View, &gpui::App) -> bool,
    ) -> Option<(u64, usize, u64, View)> {
        let mut panes = self.panes();
        panes.sort_by_key(|p| p.id != self.focused);
        (panes.into_iter())
            .filter(|p| pane.is_none_or(|id| p.id == id))
            .find_map(|p| {
                let index = p.tabs.iter().position(|tab| matches(&tab.view, cx))?;
                let tab = &p.tabs[index];
                Some((p.id, index, tab.id, tab.view.clone()))
            })
    }

    /// Pane `pane`, else the focused one, if it exists.
    fn target_pane(&mut self, pane: Option<u64>) -> Result<u64, String> {
        let target = pane.unwrap_or(self.focused);
        match self.pane_mut(target) {
            Some(_) => Ok(target),
            None => Err(format!("no pane {target}")),
        }
    }

    /// Adds `view` as a new tab of pane `pane`: its pane, index, and id.
    pub(crate) fn add_tab(&mut self, pane: u64, view: View) -> Result<(u64, usize, u64), String> {
        let id = self.next_view;
        let Some(p) = self.pane_mut(pane) else {
            return Err(format!("no pane {pane}"));
        };
        p.tabs.push(Tab { id, view });
        let index = p.tabs.len() - 1;
        self.next_view += 1;
        Ok((pane, index, id))
    }

    /// Shows tab `index` of pane `pane`, focuses the pane, and focuses its editor. The view
    /// shown before is remembered to go back to.
    pub fn activate(
        &mut self,
        pane: u64,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.holding {
            // The focused pane is gone (closed, or replaced by a layout): `pane` is focused at
            // once, as nothing may name a pane that is not there, but the keys stay where the
            // user has them.
            if !self.panes().iter().any(|p| p.id == self.focused) {
                if let Some(p) = self.pane_mut(pane)
                    && index < p.tabs.len()
                {
                    p.active = index;
                    self.focused = pane;
                    self.choose_patch_in_front();
                    self.refresh_title(window, cx);
                    cx.notify();
                }
                return;
            }
            let tab = self
                .panes()
                .into_iter()
                .find(|p| p.id == pane)
                .and_then(|p| p.tabs.get(index))
                .map(|tab| tab.id);
            if let Some(tab) = tab.filter(|tab| Some(*tab) != self.shown()) {
                self.pend(tab);
            }
            return;
        }
        // The tab a click went through to another of its pane was not visited.
        let through = self.clicked_into.take();
        let before = self.shown().filter(|before| Some(*before) != through);
        self.show_tab(pane, index, window, cx);
        self.left(before);
    }

    /// The pane view `id` is in, and its index there.
    pub(crate) fn place_of(&self, id: u64) -> Option<(u64, usize)> {
        let at = |p: &Pane| p.tabs.iter().position(|tab| tab.id == id);
        (self.panes().into_iter()).find_map(|p| Some((p.id, at(p)?)))
    }

    /// Remembers `before`, which was shown, to go back to.
    fn left(&mut self, before: Option<u64>) {
        if let Some(before) = before.filter(|before| self.shown() != Some(*before)) {
            self.visited.push(before);
            self.revisit.clear();
        }
    }

    /// The id of the view shown in the focused pane.
    pub fn shown(&self) -> Option<u64> {
        let pane = self.panes().into_iter().find(|p| p.id == self.focused)?;
        pane.tabs.get(pane.active).map(|tab| tab.id)
    }

    /// Shows the view shown before (`back`) or the one gone back from, skipping closed ones.
    /// Returns whether there was one.
    pub fn go_view(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        loop {
            let next = if back {
                self.visited.pop()
            } else {
                self.revisit.pop()
            };
            let Some(id) = next else {
                return false;
            };
            let Some((pane, index)) = self.place_of(id) else {
                continue;
            };
            let here = self.shown();
            if here == Some(id) {
                continue;
            }
            if let Some(here) = here {
                if back {
                    self.revisit.push(here);
                } else {
                    self.visited.push(here);
                }
            }
            self.show_tab(pane, index, window, cx);
            return true;
        }
    }

    /// Notes the box the keys are in each time they leave `view`, the one of id `id`, for when it
    /// is shown again. A code view's are its find bar's and the like: its text gets the keys then.
    fn note_keys(&mut self, id: u64, view: &View, window: &mut Window, cx: &mut Context<Self>) {
        let own = view.focus_handle(cx);
        let noted = self.keys_in.get(&id).is_some_and(|keys| keys.own == own);
        if noted || view.code().is_some() {
            return;
        }
        let left = cx.on_focus_out(&own, window, move |this, left, _, _| {
            if let Some(keys) = this.keys_in.get_mut(&id) {
                keys.last = Some(left.blurred).filter(|last| *last != keys.own);
            }
        });
        let keys = KeysIn {
            own,
            last: None,
            _left: left,
        };
        self.keys_in.insert(id, keys);
    }

    /// [`Self::activate`] without remembering the view shown before. The keys go to the box of
    /// the view they were in when it was left, else to the view; with the palette or a question
    /// over the window, once that is closed.
    fn show_tab(&mut self, pane: u64, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.pane_mut(pane) else {
            return;
        };
        if index < p.tabs.len() {
            p.active = index;
        }
        self.focused = pane;
        self.choose_patch_in_front();
        self.refresh_title(window, cx);
        if let Some((id, view)) = self.shown().zip(self.active_view().cloned()) {
            self.note_keys(id, &view, window, cx);
            let last = self.keys_in.get_mut(&id).and_then(|keys| keys.last.take());
            let focus = last.and_then(|last| last.upgrade());
            let focus = focus.unwrap_or_else(|| view.focus_handle(cx));
            match &mut self.palette {
                // What is over the window keeps the keys until it is closed. The cursor put in a
                // file just opened takes them.
                Some(palette) => palette.gives_back(focus, window, cx),
                None if window.has_active_prompt() => {}
                None => window.focus(&focus, cx),
            }
            // A view behind another was not polled: what changed meanwhile shows at once.
            match &view {
                View::Code(v) if !v.read(cx).in_front.replace(true) => {
                    v.update(cx, |v, cx| v.check_disk(window, cx));
                }
                View::Diff(v) if !v.read(cx).in_front.replace(true) => {
                    v.update(cx, |v, cx| v.check_work_tree(window, cx));
                }
                View::Issue(tab) => self.come_to_issue(tab, cx),
                _ => {}
            }
        }
        cx.notify();
    }

    /// Closes `which` tabs of the pane holding view `view`, as `close_asking` does. Returns the
    /// errors of views not found.
    pub fn close_tabs(
        &mut self,
        view: u64,
        which: crate::TabsToClose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<String> {
        use crate::TabsToClose::*;
        let Some(ids) = self.panes().into_iter().find_map(|p| {
            let at = p.tabs.iter().position(|t| t.id == view)?;
            let ids = p.tabs.iter().enumerate().map(|(i, t)| (i, t.id));
            Some(
                ids.filter(|&(i, _)| match which {
                    This => i == at,
                    Others => i != at,
                    ToTheRight => i > at,
                    All => true,
                })
                .map(|(_, id)| id)
                .collect::<Vec<u64>>(),
            )
        }) else {
            return vec![format!("no view {view}")];
        };
        self.close_asking(ids, window, cx)
    }

    /// Closes views `ids` at the user's request: those with unsaved edits or text not sent
    /// after asking once whether to discard it. Returns the errors of views not found.
    pub fn close_asking(
        &mut self,
        ids: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<String> {
        let mut errors = Vec::new();
        let mut kept = Vec::new();
        for id in ids {
            self.write_settings(Some(id), window, cx);
            let modified = self
                .tabs()
                .find(|t| t.id == id)
                .map(|t| t.view.modified(cx));
            match modified {
                Some(true) => kept.push(id),
                _ => errors.extend(self.close(id, window, cx).err()),
            }
        }
        if !kept.is_empty() {
            let this = cx.entity().downgrade();
            let code: Vec<_> = self
                .tabs()
                .filter(|t| kept.contains(&t.id))
                .filter_map(|t| t.view.code().cloned())
                .collect();
            let kept_conflicts: Vec<_> = (self.tabs())
                .filter(|t| kept.contains(&t.id))
                .filter_map(|t| t.view.conflicts().cloned())
                .collect();
            let graphs = (self.tabs())
                .filter(|t| kept.contains(&t.id) && matches!(t.view, View::Graph(_)))
                .count();
            let loss = Loss {
                commits: graphs > 0,
                files: (code.iter())
                    .flat_map(|v| v.read(cx).all_unsaved(cx))
                    .collect(),
                conflicts: (kept_conflicts.iter())
                    .flat_map(|v| v.read(cx).unwritten())
                    .collect(),
                text: kept.len() > code.len() + kept_conflicts.len() + graphs
                    || kept_conflicts.iter().any(|v| v.read(cx).editing.is_some()),
                findings: false,
            };
            let save = (!code.is_empty()).then(|| {
                let this = this.clone();
                Box::new(move |window: &mut Window, cx: &mut gpui::App| {
                    this.update(cx, |this, cx| this.save_views(&code, true, window, cx))
                        .map_or(Ok(()), |saved| saved.map(|_| ()))
                }) as crate::guard::Save
            });
            crate::guard::confirm_discard(window, cx, save, loss, move |window, cx| {
                let _ = this.update(cx, |this, cx| {
                    for id in kept {
                        if let Err(error) = this.close_view(id, true, window, cx) {
                            this.tell(error, cx);
                        }
                    }
                });
            });
        }
        errors
    }

    /// Closes view `view`, unless it has unsaved edits or text not sent. A pane left without
    /// tabs closes too, unless it is the only one.
    pub fn close(
        &mut self,
        view: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.close_view(view, false, window, cx)
    }

    /// `close`, dropping unsaved edits and text not sent when `discard`.
    fn close_view(
        &mut self,
        view: u64,
        discard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !discard {
            self.write_settings(Some(view), window, cx);
        }
        let (pane, index) = self
            .panes()
            .into_iter()
            .find_map(|p| Some((p.id, p.tabs.iter().position(|t| t.id == view)?)))
            .ok_or_else(|| self.no_view(view, cx))?;
        let visited = self.visited.clone();
        let Some(p) = self.pane_mut(pane) else {
            return Err(format!("no view {view}"));
        };
        let had_focus = p.tabs[index]
            .view
            .focus_handle(cx)
            .contains_focused(window, cx);
        if !discard && p.tabs[index].view.modified(cx) {
            return Err(match p.tabs[index].view {
                // It is never modified.
                View::Issue(_) => format!("view {view} shows an issue"),
                View::Settings(_) => {
                    format!("view {view} has settings that are not written; correct them first")
                }
                View::Graph(_) => {
                    format!("view {view} has an edited list of commits; rebase or cancel it first")
                }
                View::TestRun(_) => format!("view {view} shows a run of tests"),
                View::Run(_) => format!("view {view} shows an Actions run"),
                View::Waiting(_) => format!("view {view} is not read yet"),
                View::Code(_) => format!("view {view} has unsaved edits; save them first"),
                View::Diff(_) => format!("view {view} has text not sent; send or clear it first"),
                View::Conflicts(_) => {
                    format!(
                        "view {view} has settled conflicts not marked resolved; mark them first"
                    )
                }
            });
        }
        let was_shown = index == p.active;
        let what = crate::reopen::Kept::of(&p.tabs[index].view, cx);
        p.tabs.remove(index);
        // Closing the shown tab goes back to the pane's tab used last, else to its neighbor.
        let used = was_shown
            .then(|| (visited.iter().rev()).find_map(|id| p.tabs.iter().position(|t| t.id == *id)));
        match used.flatten() {
            Some(used) => p.active = used,
            None if index < p.active || p.active >= p.tabs.len() => {
                p.active = p.active.saturating_sub(1);
            }
            None => {}
        }
        let emptied = p.tabs.is_empty();
        if let Some(what) = what {
            self.keep_closed(pane, index, what);
        }
        self.opened_at.remove(&view);
        self.keys_in.remove(&view);
        if emptied && matches!(self.root, Node::Split { .. }) {
            let root = std::mem::replace(&mut self.root, empty_pane(0));
            self.root = self.prune(root).unwrap_or_else(|| empty_pane(pane));
        }
        // With the focused pane gone, the one the user was in before has the keys.
        let before = || {
            let place = |id: &u64| self.place_of(*id).map(|(pane, _)| pane);
            visited.iter().rev().find_map(place)
        };
        let focused = self
            .panes()
            .iter()
            .find(|p| p.id == self.focused)
            .or(self.panes().iter().find(|p| Some(p.id) == before()))
            .or(self.panes().first())
            .map(|p| (p.id, p.active));
        if let Some((pane, index)) = focused {
            // A view the user is not in closes without moving them; one they are in hands the
            // focus on, even while an agent's moves are held.
            let holding = self.holding;
            self.holding &= !had_focus;
            self.refocused |= holding && had_focus;
            let keys = (!had_focus).then(|| self.keys(window, cx));
            self.activate(pane, index, window, cx);
            if let Some(keys) = keys {
                self.give_keys(keys, window, cx);
            }
            self.holding = holding;
        }
        // With no tab left to take the keys, the workspace does, not the closed view.
        if had_focus && self.tabs().next().is_none() {
            let focus = self.focus.get_or_insert_with(|| cx.focus_handle()).clone();
            window.focus(&focus, cx);
        }
        cx.notify();
        Ok(())
    }

    /// `node` without empty panes, splits of one child replaced by the child; `None` when
    /// nothing is left. A split that lost children gets a new id, so its sizes start even.
    fn prune(&mut self, node: Node) -> Option<Node> {
        match node {
            Node::Pane(pane) if pane.tabs.is_empty() => None,
            Node::Pane(pane) => Some(Node::Pane(pane)),
            Node::Split {
                id,
                direction,
                children,
            } => {
                let count = children.len();
                let mut children: Vec<Node> =
                    children.into_iter().filter_map(|c| self.prune(c)).collect();
                match children.len() {
                    0 => None,
                    1 => children.pop(),
                    n => Some(Node::Split {
                        id: if n == count { id } else { self.split_id() },
                        direction,
                        children,
                    }),
                }
            }
        }
    }

    pub(crate) fn split_id(&mut self) -> u64 {
        self.next_split += 1;
        self.next_split - 1
    }

    pub(crate) fn take_pane_id(&mut self) -> u64 {
        self.next_pane += 1;
        self.next_pane - 1
    }

    pub(crate) fn take_view_id(&mut self) -> u64 {
        self.next_view += 1;
        self.next_view - 1
    }

    /// Puts `view` in the tab waiting to show what `matches`, if one is (in pane `pane`, when
    /// given): its pane, index, and id.
    fn fill_waiting(
        &mut self,
        pane: Option<u64>,
        cx: &gpui::App,
        matches: impl Fn(&Reopen) -> bool,
        view: &View,
    ) -> Option<(u64, usize, u64)> {
        let (pane, index, id, _) = self.find_tab(pane, cx, |tab, cx| match tab {
            View::Waiting(waiting) => matches(&waiting.read(cx).what),
            _ => false,
        })?;
        self.pane_mut(pane)?.tabs[index].view = view.clone();
        Some((pane, index, id))
    }

    /// Moves the focused pane's shown tab into a new pane beside it: to the right for
    /// [`Direction::Row`], below for [`Direction::Column`]. The file of a pane's only tab is shown
    /// in both; another view has nowhere to go.
    pub fn split(&mut self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.focused;
        let Some(p) = self.pane_mut(focused) else {
            return;
        };
        match p.tabs.len() {
            0 => return,
            1 => {
                match p.tabs[p.active].view.code().cloned() {
                    Some(code) => self.split_file(&code, direction, window, cx),
                    None => self.tell("the pane has one tab; open another to split", cx),
                }
                return;
            }
            _ => {}
        }
        let tab = p.tabs.remove(p.active);
        p.active = p.active.min(p.tabs.len() - 1);
        let id = self.next_pane;
        self.next_pane += 1;
        let mut new = Some(Pane::new(id, vec![tab], 0));
        let root = std::mem::replace(&mut self.root, empty_pane(0));
        self.root = self.insert_beside(root, focused, direction, &mut new);
        self.activate(id, 0, window, cx);
    }

    /// Shows the focused pane's file in a new pane beside it too, however many tabs it has;
    /// another view is moved there ([`Self::split`]).
    pub fn split_same(
        &mut self,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.active_view().and_then(|view| view.code().cloned()) {
            Some(code) => self.split_file(&code, direction, window, cx),
            None => self.split(direction, window, cx),
        }
    }

    /// Shows the file of `code` in a new pane beside the focused one too, at the same lines.
    fn split_file(
        &mut self,
        code: &Entity<CodeView>,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = code.read(cx);
        // The new view would show the file as it is on disk, and either's save be over the other's.
        if view.modified(cx) {
            self.tell("save the file first to show it in two panes", cx);
            return;
        }
        let mut at = view.here(cx);
        if let Some(lines) = view.visible_lines(cx)
            && !(lines.start..=lines.end).contains(&(at.line + 1))
        {
            (at.line, at.column) = (lines.start - 1, 0);
        }
        let (repo, rev) = (view.repo().clone(), view.rev.clone());
        let text = (view.unreadable.is_none()).then(|| view.editor.read(cx).value().to_string());
        let shown = self.in_new_pane(direction, cx, |this, pane, cx| {
            this.show_text(repo, rev, at, text, pane, window, cx)
                .map(|_| ())
        });
        if let Err(error) = shown {
            self.tell(error, cx);
        }
    }

    /// Opens the tree's file `path` in a new pane to the right of the focused one, or in the
    /// focused pane when it has no tabs. A tab of it elsewhere stays.
    pub fn open_beside(
        &mut self,
        path: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_tree_file(path, None, Some(Direction::Row), None, window, cx);
    }

    /// Runs `open` with a new pane to the right of the focused one, or below it for
    /// [`Direction::Column`], or with none when the focused pane has no tabs; the new pane goes
    /// again when `open` fails.
    pub(crate) fn in_new_pane(
        &mut self,
        side: Direction,
        cx: &mut Context<Self>,
        open: impl FnOnce(&mut Self, Option<u64>, &mut Context<Self>) -> Result<(), String>,
    ) -> Result<(), String> {
        let focused = self.focused;
        let empty = (self.panes().into_iter())
            .find(|p| p.id == focused)
            .is_none_or(|p| p.tabs.is_empty());
        if empty {
            return open(self, None, cx);
        }
        let id = self.next_pane;
        self.next_pane += 1;
        let mut new = Some(Pane::new(id, Vec::new(), 0));
        let root = std::mem::replace(&mut self.root, empty_pane(0));
        self.root = self.insert_beside(root, focused, side, &mut new);
        let opened = open(self, Some(id), cx);
        if opened.is_err() {
            let root = std::mem::replace(&mut self.root, empty_pane(0));
            self.root = self.prune(root).unwrap_or_else(|| empty_pane(focused));
            self.focused = focused;
        }
        cx.notify();
        opened
    }

    /// `node` with `new` after pane `pane`: in its parent split when that runs in `direction`,
    /// else in a new split of the two.
    fn insert_beside(
        &mut self,
        node: Node,
        pane: u64,
        direction: Direction,
        new: &mut Option<Pane>,
    ) -> Node {
        match node {
            Node::Pane(p) if p.id == pane => match new.take() {
                Some(n) => Node::Split {
                    id: self.split_id(),
                    direction,
                    children: vec![Node::Pane(p), Node::Pane(n)],
                },
                None => Node::Pane(p),
            },
            Node::Pane(p) => Node::Pane(p),
            Node::Split {
                id,
                direction: d,
                mut children,
            } => {
                let at = children
                    .iter()
                    .position(|c| matches!(c, Node::Pane(p) if p.id == pane));
                match (at, new.take()) {
                    (Some(at), Some(n)) if d == direction => {
                        children.insert(at + 1, Node::Pane(n));
                        Node::Split {
                            id: self.split_id(),
                            direction,
                            children,
                        }
                    }
                    (_, taken) => {
                        *new = taken;
                        Node::Split {
                            id,
                            direction: d,
                            children: children
                                .into_iter()
                                .map(|c| self.insert_beside(c, pane, direction, new))
                                .collect(),
                        }
                    }
                }
            }
        }
    }

    /// Moves view `view` into pane `to`, before its tab `at` (last when `None` or past the
    /// end), and shows it there. A pane left without tabs closes.
    pub fn move_tab(
        &mut self,
        view: u64,
        to: u64,
        at: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (from, index) = self
            .panes()
            .into_iter()
            .find_map(|p| Some((p.id, p.tabs.iter().position(|t| t.id == view)?)))
            .ok_or(format!("no view {view}"))?;
        if self.pane_mut(to).is_none() {
            return Err(format!("no pane {to}"));
        }
        let Some(p) = self.pane_mut(from) else {
            return Err(format!("no pane {from}"));
        };
        let tab = p.tabs.remove(index);
        if index < p.active || p.active >= p.tabs.len() {
            p.active = p.active.saturating_sub(1);
        }
        let emptied = p.tabs.is_empty();
        let Some(p) = self.pane_mut(to) else {
            return Err(format!("no pane {to}"));
        };
        // A move within a pane counts places without the tab moved.
        let at = at
            .map(|at| if from == to && at > index { at - 1 } else { at })
            .unwrap_or(p.tabs.len())
            .min(p.tabs.len());
        p.tabs.insert(at, tab);
        if emptied {
            let root = std::mem::replace(&mut self.root, empty_pane(0));
            self.root = self.prune(root).unwrap_or_else(|| empty_pane(to));
        }
        self.show_tab(to, at, window, cx);
        Ok(())
    }

    /// Moves view `view` into a new pane beside pane `beside`: to its right for
    /// [`Direction::Row`], below it for [`Direction::Column`]. A pane's only tab stays when the
    /// pane is its own.
    pub fn split_off(
        &mut self,
        view: u64,
        beside: u64,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.tabs().all(|t| t.id != view) {
            return Err(format!("no view {view}"));
        }
        if self.pane_mut(beside).is_none() {
            return Err(format!("no pane {beside}"));
        }
        if self.only_tab(beside, view) {
            return Ok(());
        }
        let id = self.next_pane;
        self.next_pane += 1;
        let mut new = Some(Pane::new(id, Vec::new(), 0));
        let root = std::mem::replace(&mut self.root, empty_pane(0));
        self.root = self.insert_beside(root, beside, direction, &mut new);
        self.move_tab(view, id, None, window, cx)
    }

    /// Whether view `view` is the one tab of pane `pane`.
    fn only_tab(&self, pane: u64, view: u64) -> bool {
        (self.panes().into_iter())
            .find(|p| p.id == pane)
            .is_some_and(|p| matches!(p.tabs.as_slice(), [tab] if tab.id == view))
    }

    /// Notes where a tab dragged over pane `pane`'s view would split it.
    fn aim_split(
        &mut self,
        pane: u64,
        event: &gpui::DragMoveEvent<DraggedTab>,
        cx: &mut Context<Self>,
    ) {
        let view = event.drag(cx).view;
        let side = split_side(event.bounds, event.event.position);
        let aimed = match side.filter(|_| !self.only_tab(pane, view)) {
            Some(direction) => Some((pane, direction)),
            None => self.split_drop.filter(|(at, _)| *at != pane),
        };
        if aimed != self.split_drop {
            self.split_drop = aimed;
            cx.notify();
        }
    }

    /// Moves the focused pane's shown tab to the pane `by` panes after it, in depth-first
    /// order, wrapping. With one pane, nothing moves.
    pub fn move_tab_by(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let panes = self.panes();
        let Some(at) = panes.iter().position(|p| p.id == self.focused) else {
            return;
        };
        let Some(view) = panes[at].tabs.get(panes[at].active).map(|t| t.id) else {
            return;
        };
        let to = panes[(at as isize + by).rem_euclid(panes.len() as isize) as usize].id;
        if to != self.focused
            && let Err(error) = self.move_tab(view, to, None, window, cx)
        {
            self.tell(error, cx);
        }
    }

    /// Shows the focused pane's tab `by` tabs after the shown one, wrapping.
    pub fn cycle_tab(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.panes().into_iter().find(|p| p.id == self.focused) else {
            return;
        };
        let (id, len) = (pane.id, pane.tabs.len() as isize);
        if len > 0 {
            let index = (pane.active as isize + by).rem_euclid(len) as usize;
            self.activate(id, index, window, cx);
        }
    }

    /// Shows the focused pane's tab `index` (from 0), or its last when `None` or past it.
    pub fn show_nth_tab(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pane) = self.panes().into_iter().find(|p| p.id == self.focused) else {
            return;
        };
        let (id, len) = (pane.id, pane.tabs.len());
        if len > 0 {
            let index = index.map_or(len - 1, |i| i.min(len - 1));
            self.activate(id, index, window, cx);
        }
    }

    /// Focuses the pane `by` panes after the focused one, in depth-first order, wrapping.
    pub fn focus_pane(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let panes = self.panes();
        let Some(at) = panes.iter().position(|p| p.id == self.focused) else {
            return;
        };
        let next = panes[(at as isize + by).rem_euclid(panes.len() as isize) as usize];
        let (pane, index) = (next.id, next.active);
        self.activate(pane, index, window, cx);
    }

    /// The view shown in the focused pane.
    pub fn active_view(&self) -> Option<&View> {
        let pane = self.panes().into_iter().find(|p| p.id == self.focused)?;
        pane.tabs.get(pane.active).map(|tab| &tab.view)
    }

    /// Has the sizes of each split's children, dropping those of splits that are gone.
    fn hold_splits(&mut self, cx: &mut Context<Self>) {
        fn ids(node: &Node, out: &mut Vec<u64>) {
            if let Node::Split { id, children, .. } = node {
                out.push(*id);
                children.iter().for_each(|child| ids(child, out));
            }
        }
        let mut shown = Vec::new();
        ids(&self.root, &mut shown);
        self.splits.retain(|id, _| shown.contains(id));
        for id in shown {
            (self.splits.entry(id)).or_insert_with(|| cx.new(|_| ResizableState::default()));
        }
    }

    fn render_node(&self, node: &Node, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        match node {
            Node::Pane(pane) => self.render_pane(pane, window, cx),
            Node::Split {
                id,
                direction,
                children,
            } => {
                let group = match direction {
                    Direction::Row => h_resizable(("split", *id)),
                    Direction::Column => v_resizable(("split", *id)),
                };
                group
                    .map(|group| match self.splits.get(id) {
                        Some(sizes) => group.with_state(sizes),
                        None => group,
                    })
                    .children(
                        children.iter().map(|child| {
                            resizable_panel().child(self.render_node(child, window, cx))
                        }),
                    )
                    .into_any_element()
            }
        }
    }

    fn render_pane(&self, pane: &Pane, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (border, muted, active, primary, fg, info) = (
            theme.border,
            theme.muted_foreground,
            theme.list_active,
            theme.primary,
            theme.foreground,
            theme.info,
        );
        let split = matches!(self.root, Node::Split { .. });
        let id = pane.id;
        let (tab_bar, tab_bg, tab_fg) = (theme.tab_bar, theme.background, theme.tab_foreground);
        // Code views of files with the same name show their directories, and repositories.
        let labels: Vec<String> = pane.tabs.iter().map(|t| label(&t.view, cx)).collect();
        let files: Vec<_> = (pane.tabs.iter())
            .map(|t| {
                let code = t.view.code()?.read(cx);
                let root = code.repo().root().to_path_buf();
                Some((root, code.location.path.clone()))
            })
            .collect();
        let pulls: Vec<_> = (pane.tabs.iter())
            .map(|t| Some(t.view.diff()?.read(cx).pull.as_ref()?.repository.clone()))
            .collect();
        let hints = tab_hints(&labels, &files).into_iter();
        let hints: Vec<_> = (hints.zip(pull_hints(&pulls)))
            .map(|(file, pull)| file.or(pull))
            .collect();
        for (i, tab) in pane.tabs.iter().enumerate() {
            tab.view.set_in_front(i == pane.active, cx);
        }
        // Only when another tab is shown, so a strip scrolled by hand stays put.
        let shown_tab = pane.tabs.get(pane.active).map(|tab| tab.id);
        if pane.revealed.replace(shown_tab) != shown_tab {
            pane.scroll.scroll_to_item(pane.active);
        }
        let tabs = pane.tabs.iter().enumerate().map(|(i, tab)| {
            let shown = i == pane.active;
            let view = tab.id;
            // A long title is cut first when the tabs do not fit, to what a few of them can have.
            let long = labels[i].chars().count() > SHORT_LABEL;
            let group = gpui::SharedString::from(format!("tab-{view}"));
            h_flex()
                .id(("tab", view))
                .debug_selector(move || format!("tab-{view}"))
                .map(|d| match long {
                    true => d.flex_shrink(1.).min_w(px(LONG_TAB)),
                    false => d.flex_none(),
                })
                .group(group.clone())
                .relative()
                .h(px(TAB_HEIGHT))
                .gap_1p5()
                .pl_3()
                .pr_1()
                .border_r_1()
                .border_color(border)
                .when(shown, |d| {
                    // The shown tab joins the view under it, marked by a line along its top.
                    d.bg(tab_bg).text_color(fg).child(
                        div().absolute().top_0().left_0().right_0().h(px(2.)).bg(
                            if pane.id == self.focused {
                                info
                            } else {
                                muted.opacity(0.5)
                            },
                        ),
                    )
                })
                .when(!shown, |d| {
                    d.text_color(tab_fg.opacity(0.7))
                        .hover(|d| d.text_color(tab_fg).bg(active.opacity(0.5)))
                })
                .child(
                    Icon::from(tab_icon(&tab.view, cx))
                        .xsmall()
                        .text_color(tab_icon_color(&tab.view, cx).unwrap_or(muted)),
                )
                .when(self.by_agent(view), |d| {
                    d.child(
                        div()
                            .id(("agent", view))
                            .size_2()
                            .flex_none()
                            .rounded_full()
                            .bg(info)
                            .tooltip(|window, cx| {
                                gpui::component::tooltip::Tooltip::new("Opened by the agent")
                                    .build(window, cx)
                            }),
                    )
                })
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .when(tab.view.gone(cx), |d| d.line_through())
                        .child(labels[i].clone()),
                )
                .children(hints[i].clone().map(|hint| {
                    div()
                        .max_w(px(160.))
                        .truncate_path()
                        .text_xs()
                        .text_color(muted)
                        .child(hint)
                }))
                .tooltip({
                    let title = tab.view.tooltip(cx);
                    move |window, cx| {
                        gpui::component::tooltip::Tooltip::new(title.clone()).build(window, cx)
                    }
                })
                .on_mouse_down(MouseButton::Right, {
                    let pull = (tab.view.diff())
                        .and_then(|d| d.read(cx).pull.as_ref())
                        .map(|p| {
                            let branch =
                                (!p.head_ref.is_empty()).then(|| crate::diff::checkout_branch(p));
                            let web = crate::settings::settings(cx).web.link(&p.url);
                            (p.url.clone(), p.number, branch, web)
                        });
                    let file = tab.view.code().map(|c| {
                        let c = c.read(cx);
                        (c.repo().root().to_path_buf(), c.location.path.clone())
                    });
                    move |event, window, cx| {
                        use crate::TabsToClose::*;
                        let close = |which| Box::new(crate::CloseTabs { view, which });
                        let mut menu = gpui::component::native_menu::NativeMenu::new()
                            .menu("Close", close(This))
                            .menu("Close Others", close(Others))
                            .menu("Close to the Right", close(ToTheRight))
                            .menu("Close All", close(All));
                        if let Some((root, relative)) = &file {
                            let text = |path: &std::path::Path| crate::CopyText {
                                text: path.to_string_lossy().into_owned(),
                            };
                            let absolute = root.join(relative);
                            let reveal = crate::RevealPath {
                                root: root.clone(),
                                path: relative.clone(),
                                dir: false,
                            };
                            menu = menu
                                .separator()
                                .menu("Copy Path", Box::new(text(&absolute)))
                                .menu("Copy Relative Path", Box::new(text(relative)))
                                .menu("Reveal in File Tree", Box::new(reveal));
                        }
                        if let Some((url, number, branch, web)) = &pull {
                            let text = |text: String| Box::new(crate::CopyText { text });
                            menu = menu.separator().menu("Copy Link", text(url.clone()));
                            // The same pull request in the web app.
                            if let Some(web) = web {
                                menu = menu.menu("Copy Web App Link", text(web.clone()));
                            }
                            menu = menu.menu("Copy Number", text(format!("#{number}")));
                            if let Some(branch) = branch {
                                menu = menu.menu("Copy Branch", text(branch.clone()));
                            }
                        }
                        menu.show(event.position, window, cx);
                        cx.stop_propagation();
                    }
                })
                // A middle click closes it, as in browsers and editors: pressed and released on
                // it.
                .on_mouse_down(
                    gpui::MouseButton::Middle,
                    cx.listener(move |this, _, _, _| this.middle_pressed = Some(view)),
                )
                .on_mouse_up(
                    gpui::MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| {
                        if this.middle_pressed.take() != Some(view) {
                            return;
                        }
                        this.close_asking(vec![view], window, cx);
                    }),
                )
                .on_drag(
                    DraggedTab {
                        view,
                        label: crate::truncate(&labels[i], SHORT_LABEL),
                    },
                    |tab, _, _, cx| cx.new(|_| tab.clone()),
                )
                .drag_over::<DraggedTab>(move |style, _, _, _| {
                    style.border_l_2().border_color(primary)
                })
                .on_drop(cx.listener(move |this, tab: &DraggedTab, window, cx| {
                    if let Err(error) = this.move_tab(tab.view, id, Some(i), window, cx) {
                        this.tell(error, cx);
                    }
                }))
                .child(
                    div()
                        .id(("close", view))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_none()
                        .size(px(18.))
                        .rounded_sm()
                        .text_color(muted)
                        .hover(|d| d.text_color(fg).bg(active))
                        // Only the shown tab, or the one under the mouse, shows its close button.
                        .when(!shown, |d| {
                            d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.))
                        })
                        .child(Icon::from(IconName::X).xsmall())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close_asking(vec![view], window, cx);
                        })),
                )
                .on_click(cx.listener(move |this, _, window, cx| this.activate(id, i, window, cx)))
        });
        let drop_target = theme.drop_target;
        // Where the tab being dragged would go: the half of the view it would take.
        let aimed = self
            .split_drop
            .filter(|(at, _)| *at == id && cx.has_active_drag())
            .map(|(_, direction)| {
                let half = div().absolute().bottom_0().right_0().bg(drop_target);
                match direction {
                    Direction::Row => half.top_0().w(gpui::relative(0.5)),
                    Direction::Column => half.left_0().h(gpui::relative(0.5)),
                }
            });
        let body = match pane.tabs.get(pane.active) {
            Some(tab) => div().flex_1().min_h_0().child(tab.view.element()),
            None => v_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_center()
                .px_4()
                .text_color(muted)
                .child(crate::welcome::page(self.shown_repo(cx), window, cx)),
        };
        v_flex()
            .id(("pane", id))
            .size_full()
            .min_w_0()
            .min_h_0()
            // A click focuses the pane. A left click in a view gives it the keys itself; any
            // other button (a tab's menu, a middle click) gives them to the pane's shown view,
            // so the keys and the focused pane stay together.
            .capture_any_mouse_down(cx.listener(
                move |this, event: &gpui::MouseDownEvent, window, cx| {
                    this.clicked_into = None;
                    if this.focused == id {
                        return;
                    }
                    let before = this.shown();
                    this.focused = id;
                    this.left(before);
                    this.clicked_into = this.shown();
                    this.choose_patch_in_front();
                    this.refresh_title(window, cx);
                    let shown = (this.panes().into_iter())
                        .find(|p| p.id == id)
                        .map(|p| p.active);
                    if event.button != gpui::MouseButton::Left
                        && let Some(index) = shown
                    {
                        this.activate(id, index, window, cx);
                    }
                    cx.notify();
                },
            ))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, _| this.clicked_into = None),
            )
            .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(primary.opacity(0.08)))
            .on_drop(cx.listener(move |this, tab: &DraggedTab, window, cx| {
                let aimed = this.split_drop.take().filter(|(at, _)| *at == id);
                let moved = match aimed {
                    Some((_, direction)) => this.split_off(tab.view, id, direction, window, cx),
                    None => this.move_tab(tab.view, id, None, window, cx),
                };
                if let Err(error) = moved {
                    this.tell(error, cx);
                }
            }))
            .when(split, |d| {
                // As high over every pane, or their text would move as the focus does.
                let focused = pane.id == self.focused;
                let color = if focused { primary } else { tab_bar };
                d.child(div().flex_none().h(px(2.)).bg(color))
            })
            .when(!pane.tabs.is_empty(), |d| {
                d.child(
                    h_flex()
                        .id(("tabs", id))
                        .debug_selector(|| format!("tabs-{id}"))
                        // A left click on the strip, outside the views, gives the pane's shown
                        // view the keys, as the pane is now the focused one, rather than leaving
                        // them with the workspace.
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                let Some(pane) = this.panes().into_iter().find(|p| p.id == id)
                                else {
                                    return;
                                };
                                let index = pane.active;
                                let has_keys = (pane.tabs.get(index)).is_some_and(|t| {
                                    t.view.focus_handle(cx).contains_focused(window, cx)
                                });
                                // It was not gone to: a click on another tab goes past it.
                                if !has_keys {
                                    this.show_tab(id, index, window, cx);
                                }
                                // Not the workspace's, which takes the focus on a click
                                // that nothing in it took.
                                window.prevent_default();
                            }),
                        )
                        .overflow_x_scroll()
                        .track_scroll(&pane.scroll)
                        .bg(tab_bar)
                        .border_b_1()
                        .border_color(border)
                        .children(tabs),
                )
            })
            .child(
                v_flex()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .on_drag_move(cx.listener(
                        move |this, event: &gpui::DragMoveEvent<DraggedTab>, _, cx| {
                            this.aim_split(id, event, cx)
                        },
                    ))
                    .child(body)
                    .children(aimed),
            )
            .into_any_element()
    }
}

/// Which way a tab dropped at `at` in a view of `bounds` splits its pane: in the right quarter
/// to the right, in the bottom one below, and nowhere elsewhere. `insert_beside` only puts a
/// pane after another, so there is no left or top.
fn split_side(
    bounds: gpui::Bounds<gpui::Pixels>,
    at: gpui::Point<gpui::Pixels>,
) -> Option<Direction> {
    if !bounds.contains(&at) {
        return None;
    }
    let right = (at.x - bounds.left()) / bounds.size.width;
    let down = (at.y - bounds.top()) / bounds.size.height;
    (right.max(down) >= 0.75).then_some(match right >= down {
        true => Direction::Row,
        false => Direction::Column,
    })
}

/// A tab's height.
const TAB_HEIGHT: f32 = 30.;

/// How many characters of a title a tab's label has at most.
const LABEL: usize = 72;

/// The most a label has in a tab that keeps its width, and the least width of one with more.
const SHORT_LABEL: usize = 30;
const LONG_TAB: f32 = 250.;

/// Why git, GitHub, and history have nothing on `path`, a library's file.
fn outside_repository(path: &std::path::Path) -> String {
    format!("{} is outside the repository", path.display())
}

/// The icon a tab shows: its file's kind for a code view, else one for what it shows.
fn tab_icon(view: &View, cx: &gpui::App) -> IconName {
    match view {
        View::Code(code) => {
            let path = &code.read(cx).location.path;
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy())
                .unwrap_or_default();
            crate::tree::file_icon(&name)
        }
        View::Diff(diff) if diff.read(cx).pull.is_some() => IconName::GitPullRequest,
        View::Diff(_) => IconName::GitCompare,
        View::Conflicts(_) => IconName::GitMerge,
        View::Issue(_) => IconName::CircleDot,
        View::Settings(_) => IconName::Settings,
        View::Graph(_) => IconName::GitGraph,
        View::TestRun(_) => IconName::FlaskConical,
        View::Run(_) => IconName::Play,
        View::Waiting(waiting) => match &waiting.read(cx).what {
            Reopen::Code { path, .. } => {
                let name = path.file_name().map(|n| n.to_string_lossy());
                crate::tree::file_icon(&name.unwrap_or_default())
            }
            Reopen::Diff { .. } => IconName::GitCompare,
            Reopen::Pull { .. } => IconName::GitPullRequest,
            Reopen::Issue { .. } => IconName::CircleDot,
            Reopen::Run { .. } => IconName::Play,
        },
    }
}

/// The color of a tab's icon, when it says how what it shows went.
fn tab_icon_color(view: &View, cx: &gpui::App) -> Option<gpui::Hsla> {
    match view {
        View::TestRun(run) => run.read(cx).color(cx),
        _ => None,
    }
}

/// A tab being dragged to another place in its pane or to another pane.
#[derive(Clone)]
pub struct DraggedTab {
    pub view: u64,
    pub label: String,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_3()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.list_active)
            .text_color(theme.foreground)
            .child(self.label.clone())
    }
}

/// Checks `layout` against the window's `views` and `panes`, collecting the views `placed` and
/// the pane ids `named`.
fn check(
    layout: &Layout,
    views: &HashSet<u64>,
    panes: &HashSet<u64>,
    placed: &mut HashSet<u64>,
    named: &mut HashSet<u64>,
) -> Result<(), String> {
    match layout {
        Layout::Pane(pane) => {
            if let Some(id) = pane.pane {
                if !panes.contains(&id) {
                    return Err(format!("no pane {id}"));
                }
                if !named.insert(id) {
                    return Err(format!("pane {id} is placed twice"));
                }
            }
            if pane.views.is_empty() && !views.is_empty() {
                return Err("a pane needs at least one view".into());
            }
            for view in &pane.views {
                if !views.contains(view) {
                    return Err(format!("no view {view}"));
                }
                if !placed.insert(*view) {
                    return Err(format!("view {view} is placed twice"));
                }
            }
            match pane.active {
                Some(active) if !pane.views.contains(&active) => {
                    Err(format!("view {active} is not in its pane"))
                }
                _ => Ok(()),
            }
        }
        Layout::Split(split) => {
            if split.children.is_empty() {
                return Err("a split needs at least one child".into());
            }
            split
                .children
                .iter()
                .try_for_each(|c| check(c, views, panes, placed, named))
        }
    }
}

impl Workspace {
    /// The id the next view opened gets.
    pub fn next_view(&self) -> u64 {
        self.next_view
    }

    /// Marks the open views with id `from` or later as opened by an agent (WORKSP-7).
    pub fn mark_agent_views(&mut self, from: u64, cx: &mut Context<Self>) {
        let made: Vec<u64> = self.tabs().map(|t| t.id).filter(|id| *id >= from).collect();
        if !made.is_empty() {
            self.agent_views.extend(made);
            cx.notify();
        }
    }

    /// Whether an agent opened view `view`.
    pub fn by_agent(&self, view: u64) -> bool {
        self.agent_views.contains(&view)
    }

    /// What `tab` shows, and whether that has unsaved edits, which is read from disk.
    fn told(&self, tab: &Tab, cx: &gpui::App) -> ViewInfo {
        ViewInfo {
            edits: tab.view.edits(cx),
            ..self.info(tab, cx)
        }
    }

    pub(crate) fn info(&self, tab: &Tab, cx: &gpui::App) -> ViewInfo {
        let of = |shows, repo: &std::path::Path, path| ViewInfo {
            view: tab.id,
            shows,
            repo: repo.to_path_buf(),
            path,
            rev: None,
            base: None,
            agent: self.agent_views.contains(&tab.id),
            edits: Default::default(),
        };
        let issue = |number| std::path::PathBuf::from(format!("issue #{number}"));
        let run = |id| std::path::PathBuf::from(format!("run {id}"));
        match &tab.view {
            View::Waiting(waiting) => match &waiting.read(cx).what {
                Reopen::Code {
                    root, rev, path, ..
                } => ViewInfo {
                    rev: rev.clone(),
                    ..of(None, root, path.clone())
                },
                Reopen::Diff {
                    root,
                    scope,
                    base,
                    rev,
                } => ViewInfo {
                    rev: rev.clone(),
                    base: Some(base.clone()),
                    ..of(None, root, scope.clone().unwrap_or_default())
                },
                Reopen::Pull { root, .. } => of(None, root, Default::default()),
                Reopen::Issue { root, number } => of(Some(Shows::Issue), root, issue(*number)),
                Reopen::Run { root, id, .. } => of(Some(Shows::Run), root, run(*id)),
            },
            View::Code(view) => {
                let view = view.read(cx);
                ViewInfo {
                    rev: view.rev.clone(),
                    ..of(None, view.repo().root(), view.location.path.clone())
                }
            }
            View::Diff(view) => {
                let view = view.read(cx);
                ViewInfo {
                    rev: view.rev.clone(),
                    base: Some(view.base.clone()),
                    ..of(None, view.repo().root(), view.path().to_path_buf())
                }
            }
            View::TestRun(view) => of(
                Some(Shows::Tests),
                view.read(cx).repo().root(),
                "tests".into(),
            ),
            View::Run(view) => {
                let view = view.read(cx);
                of(Some(Shows::Run), view.repo().root(), run(view.id))
            }
            View::Graph(view) => of(
                Some(Shows::Graph),
                view.read(cx).repo().root(),
                "commit graph".into(),
            ),
            View::Settings(_) => of(
                Some(Shows::Settings),
                std::path::Path::new(""),
                "settings".into(),
            ),
            View::Issue(view) => {
                let view = view.read(cx);
                of(Some(Shows::Issue), view.root(), issue(view.number()))
            }
            View::Conflicts(view) => {
                let view = view.read(cx);
                let root = view.repo().map(|repo| repo.root());
                of(
                    Some(Shows::Conflicts),
                    root.unwrap_or(std::path::Path::new("")),
                    view.path(),
                )
            }
        }
    }
}

fn empty_pane(id: u64) -> Node {
    Node::Pane(Pane::new(id, Vec::new(), 0))
}

fn take_tabs(node: Node, out: &mut HashMap<u64, Tab>) {
    match node {
        Node::Pane(pane) => out.extend(pane.tabs.into_iter().map(|t| (t.id, t))),
        Node::Split { children, .. } => children.into_iter().for_each(|c| take_tabs(c, out)),
    }
}

/// What tells apart tabs whose `labels` are the same: the directory of each one's file in
/// `files` (a repository's root, and a path from it), from the repository root (`.` at the root),
/// after the repository's name when they are of more than one. Others get none.
pub fn tab_hints(
    labels: &[String],
    files: &[Option<(std::path::PathBuf, std::path::PathBuf)>],
) -> Vec<Option<String>> {
    // The ` *` of unsaved edits does not tell two tabs apart.
    let bare: Vec<&str> = labels
        .iter()
        .map(|l| l.strip_suffix(" *").unwrap_or(l))
        .collect();
    (bare.iter().zip(files))
        .map(|(l, file)| {
            let same = || (bare.iter().zip(files)).filter(|(other, _)| *other == l);
            let (root, path) = file.as_ref()?;
            if same().count() < 2 {
                return None;
            }
            let dir = path_text(path.parent()?);
            let elsewhere = |other: &Option<(std::path::PathBuf, _)>| {
                other.as_ref().is_some_and(|(other, _)| other != root)
            };
            let repository = (root.file_name())
                .filter(|_| same().any(|(_, other)| elsewhere(other)))
                .map(|name| name.to_string_lossy().into_owned());
            Some(match (repository, dir.is_empty()) {
                (Some(repository), true) => repository,
                (Some(repository), false) => format!("{repository}/{dir}"),
                (None, true) => ".".into(),
                (None, false) => dir,
            })
        })
        .collect()
}

/// The repository each of `pulls` is of, when they are of more than one, as two may have the same
/// number: its name, with its owner where another has the name too. Others get none.
pub fn pull_hints(pulls: &[Option<detente_core::github::Repository>]) -> Vec<Option<String>> {
    use detente_core::github::Repository;
    let others = |of: &Repository| {
        let of = of.clone();
        (pulls.iter().flatten()).filter(move |other| !other.same(&of))
    };
    (pulls.iter())
        .map(|pull| {
            let pull = pull.as_ref()?;
            others(pull).next()?;
            Some(
                match others(pull).any(|other| other.name.eq_ignore_ascii_case(&pull.name)) {
                    true => pull.to_string(),
                    false => pull.name.clone(),
                },
            )
        })
        .collect()
}

/// Says that a link's commit is on no branch of `remote`.
fn not_pushed(remote: String) -> String {
    format!("This commit is on no branch of {remote}: GitHub may not have it.")
}

fn label(view: &View, cx: &gpui::App) -> String {
    match view {
        View::Code(view) => {
            let view = view.read(cx);
            let rev = view
                .rev
                .as_deref()
                .map(|rev| format!(" @ {}", crate::short_rev(rev)))
                .unwrap_or_default();
            let modified = if view.has_unsaved(cx) { " *" } else { "" };
            format!("{}{rev}{modified}", name_text(&view.location.path))
        }
        View::Diff(view) => {
            let view = view.read(cx);
            if let Some(pull) = &view.pull {
                return format!(
                    "#{} {}",
                    pull.number,
                    crate::truncate(&crate::chrome::plain_title(&pull.title), LABEL)
                );
            }
            if view.label.is_none()
                && let Some(commit) = view.own_commit()
                && view.scope.is_none()
            {
                return format!(
                    "{} {}",
                    commit.hash,
                    crate::truncate(&crate::chrome::plain_title(commit.subject()), LABEL)
                );
            }
            let scope = name_text(view.scope.as_deref().unwrap_or(view.repo().root()));
            // What the diff is opened for most.
            if view.label.is_none() && view.base == "HEAD" && view.rev.is_none() {
                return format!("Changes ({scope})");
            }
            if view.since_reviewed {
                return format!("Since review ({scope})");
            }
            // What it is of first: that is what tells its tab from another.
            format!("{} ({scope})", view.whole_revs())
        }
        View::Conflicts(view) => view.read(cx).label(),
        View::Issue(view) => {
            crate::truncate(&crate::chrome::plain_title(&view.read(cx).title), LABEL)
        }
        View::Settings(_) => "Settings".to_owned(),
        View::Graph(view) => view.read(cx).title(),
        View::TestRun(view) => view.read(cx).title(),
        View::Run(view) => {
            crate::truncate(&crate::chrome::plain_title(&view.read(cx).title()), LABEL)
        }
        View::Waiting(view) => view.read(cx).title.clone(),
    }
}

/// Whether what a tab waits to show is pull request `number` of `repository`.
fn is_pull(repository: &Repository, number: u64) -> impl Fn(&Reopen) -> bool {
    move |what| {
        matches!(what, Reopen::Pull { repository: r, number: n, .. }
            if r.same(repository) && *n == number)
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Views title the window with their own title as they change; the session's label
        // goes back in front.
        self.refresh_title(window, cx);
        self.hold_splits(cx);
        self.note_used(cx);
        self.keep_tabs(cx);
        self.give_back_edits(window, cx);
        self.keep_unsent(window, cx);
        if self.panes().iter().any(|pane| pane.tabs.is_empty()) {
            crate::first_run::prepare(cx);
            crate::requests::prepare(cx);
        }
        let theme = cx.theme();
        let (bg, fg, border, sidebar) = (
            theme.background,
            theme.foreground,
            theme.border,
            theme.sidebar,
        );
        // The active pull request's conversation or threads, which are open until closed.
        let conversation = match self.active_view() {
            Some(View::Diff(diff)) => diff.clone().update(cx, |diff, cx| {
                diff.conversation_panel(cx)
                    .map(|panel| (SideTab::Conversation, panel))
                    .or_else(|| diff.threads_panel(cx).map(|p| (SideTab::Threads, p)))
            }),
            _ => None,
        };
        let open = conversation.is_some();
        self.sync_bookmarks(cx);
        let mut sections: Vec<(SideTab, AnyElement)> = [
            self.question_panel(window, cx)
                .map(|p| (SideTab::Question, p)),
            self.proposal_panel(cx).map(|p| (SideTab::Patch, p)),
            self.tour_panel(cx).map(|p| (SideTab::Tour, p)),
            self.finding_panel(cx).map(|p| (SideTab::Findings, p)),
            self.message_panel(cx).map(|p| (SideTab::Messages, p)),
            conversation,
            self.pull_list_panel(window, cx)
                .map(|p| (SideTab::PullRequests, p)),
            self.activity_panel(cx).map(|p| (SideTab::Activity, p)),
        ]
        .into_iter()
        .flatten()
        .collect();
        let present: Vec<SideTab> = sections.iter().map(|(tab, _)| *tab).collect();
        let waiting: Vec<SideTab> = (present.iter().copied())
            .filter(|&tab| self.side_waits(tab))
            .collect();
        let attention = !waiting.is_empty();
        // A section that comes takes the front, as does one the agent adds to; the activity's
        // entries do not.
        let seen = [
            self.questions.last().map_or(0, |asked| asked.id),
            self.proposals.last().map_or(0, |patch| patch.id),
            self.tours.last().map_or(0, |tour| tour.id),
            self.findings.last().map_or(0, |found| found.id),
        ];
        let added = [
            SideTab::Question,
            SideTab::Patch,
            SideTab::Tour,
            SideTab::Findings,
        ]
        .into_iter()
        .zip(seen.iter().zip(self.side_seen))
        .filter(|(_, (now, then))| *now > then)
        .map(|(tab, _)| tab);
        let came = present
            .iter()
            .copied()
            .filter(|tab| *tab != SideTab::Activity && !self.side_present.contains(tab));
        // Not over a box of the panel being written in: the section's tab is marked.
        let comes = added.chain(came).find(|tab| present.contains(tab));
        if let Some(tab) = comes.filter(|_| !self.writes_beside(window, cx)) {
            self.side_tab = Some(tab);
            if waiting.contains(&tab) {
                self.side_put_away = false;
            }
        }
        self.side_seen = seen;
        self.side_present = present;
        let front = self.side_front();
        self.sync_file_tree(cx);
        self.follow_new_pull(window, cx);
        let hidden = self.side_panel_hidden() && (!attention || self.side_put_away) && !open;
        let side = match (self.side_present.is_empty(), hidden) {
            (true, _) => 0.,
            (_, true) => STRIP_WIDTH,
            _ => self.side_width,
        };
        let (tree_width, side_width) = self.fitted_widths(side, window);
        let tree = self.file_tree_panel(tree_width, window, cx);
        self.side_folded = hidden;
        let muted = cx.theme().muted_foreground;
        // An open conversation keeps the panel shown until it is closed in its own header.
        let hide = (!open).then(|| {
            Button::new("hide-side")
                .ghost()
                .xsmall()
                .icon(IconName::PanelRightClose)
                .tooltip_with_action(
                    "Hide the side panel",
                    &crate::ToggleSidePanel,
                    Some(WORKSPACE_CONTEXT),
                )
                .debug_selector(|| "hide-side".into())
                .on_click(cx.listener(|this, _, _, cx| this.toggle_side_panel(cx)))
        });
        // Tabs over the sections when there is more than one, after the button that hides them; a
        // waiting one behind another is marked. With one section the button has a strip down the
        // panel's edge, where the show button is when it is hidden, so it does not take a line of
        // its own.
        let tabbed = self.side_present.len() > 1;
        let (in_tabs, in_strip) = match tabbed {
            true => (hide, None),
            false => (None, hide),
        };
        let tabs = tabbed.then(|| {
            let theme = cx.theme();
            let (active, warning) = (theme.list_active, theme.warning);
            h_flex()
                .id("side-tabs")
                .flex_none()
                .flex_wrap()
                .gap_1()
                .p_1()
                .border_b_1()
                .border_color(border)
                .children(in_tabs)
                .children(self.side_present.iter().map(|&tab| {
                    let shown = front == Some(tab);
                    h_flex()
                        .id(tab.label())
                        .gap_1()
                        .px_2()
                        .py(px(2.))
                        .rounded_md()
                        .text_xs()
                        .cursor_pointer()
                        .text_color(if shown { fg } else { muted })
                        .when(shown, |d| d.bg(active))
                        .hover(|d| d.bg(active))
                        .child(tab.label())
                        .when(waiting.contains(&tab) && !shown, |d| {
                            d.child(div().size(px(6.)).rounded_full().bg(warning))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| this.show_side_tab(tab, cx)))
                }))
        });
        let panels: Vec<AnyElement> = sections
            .drain(..)
            .filter(|(tab, _)| front == Some(*tab))
            .map(|(_, panel)| panel)
            .collect();
        let side = (!panels.is_empty()).then(|| {
            let mut column = v_flex()
                .id("side")
                .debug_selector(|| "side".into())
                .relative()
                .w(px(side_width))
                .h_full()
                .flex_none()
                .bg(sidebar)
                .border_l_1()
                .border_color(border);
            if hidden {
                let tip = match attention {
                    true => "Show the side panel, where something waits for you",
                    false => "Show the side panel",
                };
                let dot = attention.then(|| {
                    div()
                        .debug_selector(|| "side-waits".into())
                        .size(px(6.))
                        .rounded_full()
                        .bg(cx.theme().warning)
                });
                return column
                    .pt_2()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new("show-side")
                            .ghost()
                            .xsmall()
                            .icon(IconName::PanelRightOpen)
                            .tooltip(tip)
                            .debug_selector(|| "show-side".into())
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_side_panel(cx))),
                    )
                    .children(dot);
            }
            column = column.child(
                div()
                    .id("side-resize")
                    .absolute()
                    .top_0()
                    .left(px(-3.))
                    .h_full()
                    .w(px(6.))
                    .cursor_col_resize()
                    .hover(|d| d.bg(muted.opacity(0.3)))
                    .on_drag(DraggedSide, |side, _, _, cx| cx.new(|_| side.clone())),
            );
            let stack = v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .children(tabs)
                .child(v_flex().flex_1().min_h_0().children(panels));
            let strip = in_strip.map(|hide| {
                v_flex()
                    .debug_selector(|| "side-strip".into())
                    .flex_none()
                    .w(px(27.))
                    .h_full()
                    .pt_2()
                    .child(hide)
            });
            column.child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .children(strip)
                    .child(stack),
            )
        });
        let palette = self.render_palette(window, cx);
        let sign_in = self.render_sign_in(window, cx);
        let update = self.render_update(window, cx);
        if self.pending_keys.is_none() {
            self.pending_keys = Some(cx.observe_pending_input(window, |this, window, cx| {
                this.update_key_hint(window, cx)
            }));
        }
        let key_hint = self.render_key_hint(window, cx);
        let bar = self.disconnected_bar(cx);
        let said = self.said_bars(cx);
        let settings_error = self.settings_bar(cx);
        let missing_server = self.missing_server_bar(cx);
        let body = h_flex().flex_1().min_h_0().w_full();
        let diff_shown = matches!(self.active_view(), Some(View::Diff(_)));
        let focus = self.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        let menus = self.show_menus(focus.clone(), window, cx);
        // With nothing else focused (an empty window), the workspace takes the keys, so its
        // bindings and actions work there too.
        if window.focused(cx).is_none() {
            window.focus(&focus, cx);
        }
        // The commit box says so itself, where the sign would be over it.
        let commit_said = (self.active_view().and_then(View::diff))
            .map(|diff| diff.read(cx))
            .filter(|diff| diff.stages() && !self.tree.hidden && !self.tree.all_files)
            .and_then(|diff| diff.staging.committing);
        let mut context = gpui::KeyContext::default();
        context.add(WORKSPACE_CONTEXT);
        if crate::settings::settings(cx).vim {
            context.add(crate::vim::VIM_CONTEXT);
        }
        if self.updating.is_some() {
            context.add(crate::UPDATE_CONTEXT);
        }
        v_flex()
            .key_context(context)
            .track_focus(&focus)
            .relative()
            .size_full()
            .bg(bg)
            .text_color(fg)
            // What is being waited for from GitHub or git, over the views (WORKSP-15).
            .children(crate::busy::indicator(commit_said, cx))
            .children(menus)
            .children(bar)
            .children(settings_error)
            .children(missing_server)
            .children(said)
            .capture_any_mouse_down(cx.listener(|this, _, _, _| this.touched()))
            .on_action(cx.listener(|this, _: &crate::GoToAgent, window, cx| {
                if let Err(error) = this.go_to_pending(window, cx) {
                    this.tell(error, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &crate::OpenFile, window, cx| {
                this.choose_and_open(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::OpenInEditor, _, cx| this.edit_elsewhere(cx)))
            .on_action(cx.listener(|this, edit: &crate::EditPath, _, cx| {
                this.edit_path(&edit.path, 1, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::OpenTerminal, _, cx| {
                match this.tree_repository(cx) {
                    Some(root) => this.open_terminal(&root, cx),
                    None => this.tell("no repository is shown", cx),
                }
            }))
            .on_action(cx.listener(|this, at: &crate::TerminalAt, _, cx| {
                this.open_terminal(&at.path, cx);
            }))
            .on_action(cx.listener(|this, open: &crate::OpenPath, window, cx| {
                this.open_path(&open.path, window, cx)
            }))
            .on_action(cx.listener(|this, open: &crate::OpenFromTree, window, cx| {
                let side = open.beside.then_some(match open.down {
                    true => Direction::Column,
                    false => Direction::Row,
                });
                this.open_tree_file(
                    open.path.clone(),
                    open.of.clone(),
                    side,
                    open.at,
                    window,
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &crate::NewFile, window, cx| {
                this.ask_files(crate::files::Ask::File, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::NewFolder, window, cx| {
                this.ask_files(crate::files::Ask::Folder, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::RenameFile, window, cx| {
                this.ask_files(crate::files::Ask::Rename, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::DuplicateFile, window, cx| {
                this.ask_files(crate::files::Ask::Copy, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::TrashFile, window, cx| {
                this.ask_files(crate::files::Ask::Trash, window, cx)
            }))
            .on_action(
                cx.listener(|this, files: &crate::files::ChangeFiles, window, cx| {
                    this.change_files(files.root.clone(), files.change.clone(), window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &crate::OpenFolder, window, cx| {
                this.choose_and_open(true, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::OpenLink, window, cx| this.ask_for_link(window, cx)),
            )
            .on_action(
                cx.listener(|this, follow: &crate::links::FollowLink, window, cx| {
                    this.follow_link(&follow.link, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, page: &crate::links::OpenPage, window, cx| {
                    this.open_page(&page.url, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &ReopenTab, window, cx| this.reopen_closed(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &crate::GoToRecent, window, cx| this.list_used(window, cx)),
            )
            .on_action(
                cx.listener(|this, chosen: &crate::used::ShowUsed, window, cx| {
                    this.show_used(&chosen.0, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &crate::SaveAll, window, cx| {
                let all = crate::AllFiles {
                    write: true,
                    quit: false,
                    force: false,
                };
                this.all_files(&all, window, cx)
            }))
            .on_action(cx.listener(|this, all: &crate::AllFiles, window, cx| {
                this.all_files(all, window, cx)
            }))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                let shown = this.panes().into_iter().find(|p| p.id == this.focused);
                if let Some(view) = shown.and_then(|p| p.tabs.get(p.active)).map(|t| t.id) {
                    this.close_asking(vec![view], window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SplitRight, window, cx| {
                this.split(Direction::Row, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SplitDown, window, cx| {
                this.split(Direction::Column, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::SplitFileRight, window, cx| {
                this.split_same(Direction::Row, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::SplitFileDown, window, cx| {
                this.split_same(Direction::Column, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::FocusPaneLeft, window, cx| {
                this.focus_beside(Beside::Left, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::FocusPaneRight, window, cx| {
                this.focus_beside(Beside::Right, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::FocusPaneAbove, window, cx| {
                this.focus_beside(Beside::Above, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::FocusPaneBelow, window, cx| {
                this.focus_beside(Beside::Below, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::ShowPrevious, window, cx| {
                this.show_previous(window, cx)
            }))
            .on_action(cx.listener(|this, _: &NextPane, window, cx| this.focus_pane(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousPane, window, cx| this.focus_pane(-1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &crate::ToggleFileTree, window, cx| {
                this.toggle_file_tree(window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::RevealInTree, window, cx| {
                this.reveal_in_tree(None, false, window, cx)
            }))
            .on_action(cx.listener(|this, close: &crate::CloseTabs, window, cx| {
                for error in this.close_tabs(close.view, close.which, window, cx) {
                    this.tell(error, cx);
                }
            }))
            .on_action(cx.listener(|this, reveal: &crate::RevealPath, window, cx| {
                this.reveal_path(reveal, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::FocusFileTree, window, cx| {
                this.focus_file_tree(window, cx)
            }))
            .on_action(crate::chrome::do_named)
            // A code view handles these itself.
            .on_action(cx.listener(|this, _: &crate::FindEverywhere, window, cx| {
                this.find_anywhere(crate::code::Search::Text, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::GoToSymbol, window, cx| {
                this.find_anywhere(crate::code::Search::Symbols, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::ReplaceEverywhere, window, cx| {
                    this.find_anywhere(crate::code::Search::Replace, window, cx)
                }),
            )
            // A code view handles this itself; from a diff, a code view opens first.
            .when(diff_shown, |d| {
                d.on_action(cx.listener(|this, _: &crate::Problems, window, cx| {
                    this.show_problems(window, cx)
                }))
                .on_action(cx.listener(
                    |this, _: &crate::FilterFiles, window, cx| this.filter_files(window, cx),
                ))
            })
            .on_drag_move(cx.listener(
                |this, event: &DragMoveEvent<crate::tree::DraggedTree>, window, cx| {
                    this.set_tree_width(f32::from(event.event.position.x), window, cx);
                },
            ))
            .on_action(
                cx.listener(|this, _: &crate::NextTab, window, cx| this.cycle_tab(1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &crate::PreviousTab, window, cx| {
                this.cycle_tab(-1, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::ShowTab1, window, cx| {
                this.show_nth_tab(Some(0), window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::ShowTab2, window, cx| {
                this.show_nth_tab(Some(1), window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::ShowTab3, window, cx| {
                this.show_nth_tab(Some(2), window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::ShowTab4, window, cx| {
                this.show_nth_tab(Some(3), window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::ShowTab5, window, cx| {
                this.show_nth_tab(Some(4), window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::ShowTab6, window, cx| {
                this.show_nth_tab(Some(5), window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::ShowTab7, window, cx| {
                this.show_nth_tab(Some(6), window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::ShowTab8, window, cx| {
                this.show_nth_tab(Some(7), window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::ShowLastTab, window, cx| {
                this.show_nth_tab(None, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::CommandPalette, window, cx| {
                this.palette_open(window, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveTabToNextPane, window, cx| {
                this.move_tab_by(1, window, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveTabToPreviousPane, window, cx| {
                this.move_tab_by(-1, window, cx)
            }))
            .on_action(cx.listener(|this, _: &GoBack, window, cx| {
                this.go_view(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &GoForward, window, cx| {
                this.go_view(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::NextResult, window, cx| {
                this.step_result(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::PreviousResult, window, cx| {
                this.step_result(false, window, cx);
            }))
            // Mouse buttons 4 and 5 go back and forward in the focused view first, as the keys do.
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                |_, window, cx| window.dispatch_action(Box::new(GoBack), cx),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                |_, window, cx| window.dispatch_action(Box::new(GoForward), cx),
            )
            // A tour's, a finding's, and a question's commands only while there is one, so
            // the palette lists them only then.
            .when(self.open_tour().is_some(), |root| {
                root.on_action(
                    cx.listener(|this, _: &NextStep, window, cx| this.step_tour(1, window, cx)),
                )
                .on_action(
                    cx.listener(|this, _: &PreviousStep, window, cx| {
                        this.step_tour(-1, window, cx)
                    }),
                )
            })
            .when(!self.findings.is_empty(), |root| {
                root.on_action(
                    cx.listener(|this, _: &NextFinding, window, cx| {
                        this.step_finding(1, window, cx)
                    }),
                )
                .on_action(cx.listener(|this, _: &PreviousFinding, window, cx| {
                    this.step_finding(-1, window, cx)
                }))
            })
            .when(
                !self.findings.is_empty() || self.open_tour().is_some(),
                |root| {
                    root.on_action(cx.listener(|this, _: &AcceptFinding, _, cx| {
                        this.triage_selected(Triage::Accepted, cx)
                    }))
                    .on_action(cx.listener(
                        |this, _: &DismissFinding, _, cx| {
                            this.triage_selected(Triage::Dismissed, cx)
                        },
                    ))
                },
            )
            .on_action(
                cx.listener(|this, _: &MessageAgent, window, cx| this.compose_message(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &crate::StartAgent, window, cx| this.start_agent(window, cx)),
            )
            .on_action(cx.listener(|this, _: &crate::SignIn, window, cx| this.sign_in(window, cx)))
            .on_action(
                cx.listener(|this, _: &crate::SignOut, window, cx| this.sign_out(window, cx)),
            )
            .on_action(cx.listener(|this, _: &crate::CheckForUpdates, window, cx| {
                this.check_for_updates(window, cx)
            }))
            // The panel of a release found by the daily check has not the keys.
            .on_action(cx.listener(|this, _: &crate::Cancel, window, cx| {
                match this.updating.is_some() {
                    true => this.close_update(window, cx),
                    false => cx.propagate(),
                }
            }))
            .on_action(cx.listener(|this, _: &crate::DismissNotice, _, cx| {
                match this.notice.take().is_some() {
                    true => cx.notify(),
                    false => cx.propagate(),
                }
            }))
            .on_action(cx.listener(|this, _: &crate::ShowConflicts, window, cx| {
                this.show_conflicts_here(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::NextReview, window, cx| this.next_review(window, cx)),
            )
            .when(
                (self.pull_list.as_ref()).is_some_and(|list| list.across().is_some()),
                |root| {
                    root.on_action(
                        cx.listener(|this, _: &crate::KeepSearch, _, cx| this.keep_search(cx)),
                    )
                },
            )
            .on_action(cx.listener(|this, _: &crate::ListPulls, window, cx| {
                match this.pull_list.is_some() {
                    true if this.list_in_front() => this.close_pull_list(window, cx),
                    true => this.focus_pull_list(window, cx),
                    false => match this.toggle_list(None, window, cx) {
                        Ok(()) => this.focus_pull_list(window, cx),
                        Err(error) => this.tell(error, cx),
                    },
                }
            }))
            .on_action(cx.listener(|this, _: &crate::ListIssues, window, cx| {
                let issues = Some(crate::pulls::ListTab::Issues);
                match this.toggle_list(issues, window, cx) {
                    Ok(()) => this.focus_pull_list(window, cx),
                    Err(error) => this.tell(error, cx),
                }
            }))
            .on_action(cx.listener(
                |this, _: &crate::ListRuns, window, cx| match this.toggle_list(
                    Some(crate::pulls::ListTab::Runs),
                    window,
                    cx,
                ) {
                    Ok(()) => this.focus_pull_list(window, cx),
                    Err(error) => this.tell(error, cx),
                },
            ))
            .on_action(cx.listener(|this, _: &crate::NewIssue, window, cx| {
                if let Err(error) = this.start_new_issue(window, cx) {
                    this.tell(error, cx);
                }
            }))
            .on_action(
                cx.listener(|this, from: &crate::QuoteInNewIssue, window, cx| {
                    this.quote_in_new_issue(from, window, cx)
                }),
            )
            .when(self.reads_issue(cx), |root| {
                root.on_action(cx.listener(|this, _: &crate::CopyCommentLink, _, cx| {
                    if let Some(comment) = this.issue_comment(cx) {
                        let copied = crate::comments::copy_link(&comment, cx);
                        this.tell_done(copied, cx);
                    }
                }))
                .on_action(cx.listener(
                    |this, _: &crate::NewIssueFromComment, window, cx| {
                        if let Some(comment) = this.issue_comment(cx) {
                            window.dispatch_action(Box::new(comment), cx);
                        }
                    },
                ))
            })
            .on_action(cx.listener(|this, _: &crate::NewPull, window, cx| {
                if let Err(error) = this.start_new_pull(window, cx) {
                    this.tell(error, cx);
                }
            }))
            .on_action(cx.listener(
                |this, chosen: &crate::new_pull::SetNewPullBase, window, cx| {
                    this.set_new_pull_base(&chosen.name, window, cx)
                },
            ))
            .on_action(
                cx.listener(|this, chosen: &crate::diff::SetPullBase, _, cx| {
                    if let Some(diff) = this.choosing_base.take().and_then(|d| d.upgrade()) {
                        diff.update(cx, |d, cx| d.ask_base(Some(chosen.name.clone()), cx));
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &crate::OpenInGitHub, _, cx| {
                if let Some(View::Run(run)) = this.active_view() {
                    let url = run.read(cx).url();
                    return cx.open_url(&url);
                }
                let link = this.github_link(cx);
                this.follow_permalink(link, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::CopyGitHubLink, _, cx| {
                let copied = match this.active_view() {
                    Some(View::Run(run)) => Ok((run.read(cx).url(), None)),
                    _ => (this.github_link(cx)).map(|link| (link.url, link.unpushed)),
                };
                match copied {
                    Ok((url, unpushed)) => {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(url));
                        match unpushed.map(not_pushed) {
                            Some(said) => this.tell(said, cx),
                            None => this.tell_done("copied the link to GitHub", cx),
                        }
                    }
                    Err(error) => this.tell(error, cx),
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::ToggleHighlight, _, cx| {
                if let Err(error) = this.toggle_highlight(cx) {
                    this.tell(error, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &crate::NoteLines, window, cx| {
                if let Err(error) = this.ask_note(window, cx) {
                    this.tell(error, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &crate::GoToHighlight, window, cx| {
                if let Err(error) = this.choose_bookmark(window, cx) {
                    this.tell(error, cx);
                }
            }))
            .on_action(
                cx.listener(|this, to: &crate::bookmarks::ShowBookmark, window, cx| {
                    if let Err(error) = this.show_bookmark(to.id, &to.root, window, cx) {
                        this.tell(error, cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, note: &crate::bookmarks::WriteNote, _, cx| {
                    if let Err(error) = this.write_note(note, cx) {
                        this.tell(error, cx);
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &crate::MarkReviewed, window, cx| {
                if let Err(error) = this.mark_reviewed(window, cx) {
                    this.tell(error, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &crate::FetchBranch, window, cx| {
                this.sync(Sync::Fetch, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::PullBranch, window, cx| {
                this.sync(Sync::Pull(None), window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::PushBranch, window, cx| {
                this.sync(Sync::Push(Push::Plain), window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::ForcePush, window, cx| {
                    this.ask_force_push(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::PushStack, window, cx| {
                    this.ask_push_stack(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::RunTests, window, cx| this.run_tests(window, cx)),
            )
            .on_action(cx.listener(|this, _: &crate::RunTestHere, window, cx| {
                this.run_test_here(None, window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::ShowGraph, window, cx| {
                this.show_graph(window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &crate::InteractiveRebase, window, cx| {
                    let from = match this.active_view() {
                        Some(View::Graph(graph)) => graph.read(cx).rebased_from(),
                        _ => None,
                    };
                    this.edit_commits(from, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &crate::MergeBranch, window, cx| {
                this.pick_branch(Pick::Merge, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::RebaseBranch, window, cx| {
                this.pick_branch(Pick::Rebase, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::SwitchBranch, window, cx| {
                this.pick_branch(Pick::Switch, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::NewBranch, window, cx| {
                this.name_branch(None, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::RenameBranch, window, cx| {
                this.pick_branch(Pick::Rename, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::DeleteBranch, window, cx| {
                this.pick_branch(Pick::Delete, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::StashChanges, window, cx| this.ask_stash(window, cx)),
            )
            .on_action(cx.listener(|this, _: &crate::UndoCommit, window, cx| {
                this.ask_undo_commit(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::ListStashes, window, cx| {
                    this.list_stashes(window, cx)
                }),
            )
            .on_action(cx.listener(|this, chosen: &GitChoice, window, cx| {
                this.git_choice(chosen.0.clone(), chosen.1.clone(), window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::ShowChanges, window, cx| {
                this.show_changes(Some("HEAD".into()), window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::WriteCommit, window, cx| {
                    this.write_commit(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::ChangesSinceReviewed, window, cx| {
                    this.show_changes(Some("reviewed".into()), window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, since: &crate::ShowChangesSince, window, cx| {
                    let (of, since) = (Some(Repo::at(since.root.clone())), since.base);
                    let base = move |repo: &Repo| {
                        crate::instance::diff_base(repo, Some(since.into()), None)
                    };
                    this.show_changes_then(of, base, |_, _, _| {}, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::CompareWith, window, cx| {
                    this.compare_with(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::ChooseTheme, window, cx| {
                    this.choose_theme(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::ChooseSyntaxColors, window, cx| {
                    let dark = cx.theme().mode.is_dark();
                    this.choose_syntax_scheme(dark, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, of: &crate::ChooseSyntaxColorsOf, window, cx| {
                    this.choose_syntax_scheme(of.dark, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &crate::ChooseCodeFont, window, cx| {
                this.choose_font(true, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::ChooseCodeFontSize, window, cx| {
                    this.choose_font_size(true, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::ChooseWindowFont, window, cx| {
                    this.choose_font(false, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::ChooseWindowFontSize, window, cx| {
                    this.choose_font_size(false, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, set: &crate::appearance::SetSetting, _, cx| {
                    match crate::settings::choose(&set.choice, cx) {
                        Err(error) => {
                            this.tell(format!("could not change the setting: {error}"), cx)
                        }
                        Ok(()) if set.choice.is_of_token() => crate::sign_in::everywhere(cx),
                        Ok(()) => {}
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::FileHistory, window, cx| {
                    this.file_history(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, of: &crate::PathInGitHub, _, cx| this.path_in_github(of, cx)),
            )
            .on_action(cx.listener(|this, of: &crate::FindInFolder, window, cx| {
                let search = crate::code::Search::Within(of.path.clone());
                this.find_anywhere(search, window, cx)
            }))
            .on_action(cx.listener(|this, of: &crate::PathHistory, window, cx| {
                this.path_history(of, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::BlameBefore, window, cx| {
                    this.blame_before(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::PullOfLine, window, cx| {
                    this.pull_of_line(window, cx)
                }),
            )
            .on_action(cx.listener(|this, of: &crate::CheckOutLinked, window, cx| {
                this.check_out_linked(of.clone(), window, cx)
            }))
            .on_action(cx.listener(|this, of: &crate::PullOfCommit, window, cx| {
                let crate::PullOfCommit { root, rev } = of.clone();
                this.find_pull(Repo::at(root), move || Ok(rev), window, cx)
            }))
            .on_action(
                cx.listener(|this, shown: &crate::ShowFileChanges, window, cx| {
                    let crate::ShowFileChanges { root, path } = shown.clone();
                    this.show_diff_in(Repo::at(root), None, None, Some(path), window, cx);
                }),
            )
            .on_action(cx.listener(|this, shown: &crate::ShowCommit, window, cx| {
                let crate::ShowCommit { root, rev, path } = shown.clone();
                this.show_commit(root, rev, Some(path), window, cx)
            }))
            .on_action(
                cx.listener(|this, shown: &crate::ShowCommitDiff, window, cx| {
                    this.show_commit(shown.root.clone(), shown.rev.clone(), None, window, cx)
                }),
            )
            .on_action(cx.listener(|this, run: &crate::OpenRun, window, cx| {
                let crate::OpenRun {
                    root,
                    repository,
                    id,
                } = run.clone();
                let opened = Repo::discover(&root)
                    .map_err(|e| e.to_string())
                    .and_then(|repo| this.open_run(repo, repository, id, window, cx));
                if let Err(error) = opened {
                    this.tell(error, cx);
                }
            }))
            .on_action(cx.listener(|this, show: &crate::ShowCheckLog, window, cx| {
                this.show_check_log(show, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::ShowSettings, window, cx| {
                this.show_settings(None, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::FindSetting, window, cx| {
                this.show_settings(None, window, cx);
                if let Some(View::Settings(view)) = this.active_view() {
                    view.clone().update(cx, |view, cx| view.find(window, cx));
                }
            }))
            .on_action(cx.listener(
                |this, find: &crate::settings_view::FindSettings, window, cx| {
                    this.show_settings(None, window, cx);
                    if let Some(View::Settings(view)) = this.active_view() {
                        let view = view.clone();
                        view.update(cx, |view, cx| view.find_text(&find.text, window, cx));
                    }
                },
            ))
            .on_action(
                cx.listener(|this, _: &crate::ShowGitHubSettings, window, cx| {
                    this.show_settings(Some(crate::settings_view::GITHUB), window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::ShowHistory, window, cx| {
                    this.show_history(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, more: &crate::MoreFileHistory, window, cx| {
                    let crate::MoreFileHistory {
                        root,
                        rev,
                        path,
                        skip,
                    } = more.clone();
                    this.history_of(Repo::at(root), rev, path, skip, window, cx)
                }),
            )
            .on_action(cx.listener(|this, more: &crate::MoreHistory, window, cx| {
                this.branch_history(Repo::at(more.root.clone()), more.skip, window, cx)
            }))
            .on_action(
                cx.listener(|this, chosen: &crate::LimitToCommit, window, cx| {
                    this.limit_shown(chosen.oid.as_deref(), window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, chosen: &crate::CompareWithRevision, window, cx| {
                    let crate::CompareWithRevision { root, rev } = chosen.clone();
                    let base = move |_: &Repo| Ok(format!("{rev}..."));
                    let of = Some(Repo::at(root));
                    this.show_changes_then(of, base, |_, _, _| {}, window, cx)
                }),
            )
            .when(self.open_question().is_some(), |root| {
                self.question_keys(root, cx)
            })
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedSide>, window, cx| {
                    let width = window.viewport_size().width - event.event.position.x;
                    this.set_side_width(f32::from(width), window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::ToggleSidePanel, _, cx| this.toggle_side_panel(cx)),
            )
            .on_action(cx.listener(|this, _: &NextActivity, window, cx| {
                if let Err(error) = this.step_activity(true, window, cx) {
                    this.tell(error, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &PreviousActivity, window, cx| {
                if let Err(error) = this.step_activity(false, window, cx) {
                    this.tell(error, cx);
                }
            }))
            .child(
                body.child(tree)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.render_node(&self.root, window, cx)),
                    )
                    .children(side),
            )
            .children(palette)
            .children(update)
            .children(sign_in)
            .children(key_hint)
    }
}
