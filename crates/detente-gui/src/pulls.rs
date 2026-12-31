//! The pull request list of a workspace window (REVIEW-1): the open pull requests of a
//! repository that ask for the user's review, the user's own, and those viewed lately, and those
//! of any repository that ask for their review, each opened from the list.

mod everywhere;
mod inbox;
mod queue;
mod runs;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use detente_core::git::Repo;
use detente_core::github::{
    self, Concern, Item, Kind, Label, Open, Page, PullLists, PullRequest, PullState, PullSummary,
    Repository,
};
use detente_core::saved;
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::component::menu::{DropdownMenu, PopupMenuItem};
use gpui::component::spinner::Spinner;
use gpui::component::{ActiveTheme, Icon, Selectable, Sizable, StyledExt, h_flex, v_flex};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, Global, ScrollHandle, Task, Window,
    div, prelude::*, px,
};

use crate::chrome::PathText;
use crate::diff::GitHub;
use crate::start::RecentFolders;
use crate::workspace::Workspace;

pub use inbox::Inbox;

pub use queue::NextUp;
pub use runs::RunList;

/// The file the pull requests viewed lately are kept in (`detente_core::recent`); an app global
/// so tests name their own.
#[derive(Clone)]
pub struct Recent(pub Option<PathBuf>);

impl Global for Recent {}

impl Default for Recent {
    fn default() -> Self {
        Recent(detente_core::recent::path())
    }
}

/// When each pull request was viewed last, in seconds since 1970, by its repository (in
/// lowercase) and number. An app global.
#[derive(Default)]
struct Seen(HashMap<(String, u64), u64>);

impl Global for Seen {}

impl Seen {
    fn note(&mut self, repository: &str, number: u64, at: u64) {
        let seen = (self.0)
            .entry((repository.to_ascii_lowercase(), number))
            .or_default();
        *seen = at.max(*seen);
    }
}

/// Notes that pull request `number` of `repository` is viewed now.
pub(crate) fn note_viewed(repository: &Repository, number: u64, cx: &mut App) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    cx.default_global::<Seen>()
        .note(&repository.to_string(), number, now);
}

/// Whether pull request `number` of `repository` changed, at `updated_at` (RFC 3339), since it
/// was viewed last; not one never viewed.
fn unseen(repository: &Repository, number: u64, updated_at: &str, cx: &App) -> bool {
    let key = (repository.to_string().to_ascii_lowercase(), number);
    let seen = cx.try_global::<Seen>().and_then(|seen| seen.0.get(&key));
    let updated = updated_at.parse::<jiff::Timestamp>().ok();
    (seen.zip(updated)).is_some_and(|(seen, updated)| updated.as_second() > *seen as i64)
}

/// The mark of a row whose pull request changed since it was viewed.
fn unseen_mark(number: u64, cx: &App) -> AnyElement {
    div()
        .id("unseen")
        .debug_selector(move || format!("unseen-{number}"))
        .flex_none()
        .self_center()
        .size(px(6.))
        .rounded_full()
        .bg(cx.theme().primary)
        .tooltip(|window, cx| {
            gpui::component::tooltip::Tooltip::new("Changed since you viewed it").build(window, cx)
        })
        .into_any_element()
}

/// `text` with the search term `term` added, or without it when it was there.
fn toggled(text: &str, term: &str) -> String {
    let padded = format!(" {} ", text.trim());
    let spaced = format!(" {term} ");
    match padded.contains(&spaced) {
        true => padded.replacen(&spaced, " ", 1).trim().to_string(),
        false => format!("{} {term}", text.trim()).trim().to_string(),
    }
}

/// The pull requests read ahead of the user opening them since the app started, each by its
/// work tree, number, and when it last changed: one is tried once until it changes, also when
/// it failed. An app global.
#[derive(Default)]
struct ReadAhead(HashSet<(PathBuf, u64, String)>);

impl Global for ReadAhead {}

/// How many of the pull requests asking for review are read ahead, from the first listed.
const AHEAD: usize = 10;
/// How many results a search of pull requests or issues lists.
const ITEM_LIMIT: usize = 50;
/// How often the lists are read again while the app is in front, as a number of `LIST_TICK`s:
/// coming back to the app after longer reads them within one.
const LIST_TICKS: u32 = 12;
const LIST_TICK: std::time::Duration = std::time::Duration::from_secs(15);
/// How long typing pauses before a search runs.
const SEARCH_DELAY: std::time::Duration = std::time::Duration::from_millis(300);

/// What the list panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ListTab {
    /// The viewer's pull requests: those asking for review, their own, and those viewed lately.
    #[default]
    Yours,
    /// The pull requests of every repository that ask for the viewer's review, are assigned to
    /// them, or mention them, or that a search finds.
    ForYou,
    /// All pull requests, searched.
    Pulls,
    /// All issues, searched.
    Issues,
    /// The GitHub Actions runs.
    Runs,
}

impl ListTab {
    /// Whether the tab searches the listed repository, with a box to type in.
    pub fn searched(self) -> bool {
        matches!(self, ListTab::Pulls | ListTab::Issues)
    }
}

/// The list panel's tab shown last, which a list opens on; an app global.
#[derive(Clone, Copy, Default)]
pub struct LastTab(pub ListTab);

impl Global for LastTab {}

/// A search of a repository's pull requests or issues, in the list panel.
pub struct ItemSearch {
    /// The box the search is typed in.
    pub input: Entity<InputState>,
    pub open: Open,
    pub items: Vec<Item>,
    /// How many matched in all; more than `items` when GitHub has more.
    pub total: u64,
    /// Whether a search is waiting to run or running.
    pub searching: bool,
    /// Where GitHub's next page of results starts, when it has more.
    pub next: Option<String>,
    /// Whether that page is being read.
    pub more: bool,
    /// Why the search failed.
    pub error: Option<String>,
    /// Whether the labels to filter by show.
    pub picking: bool,
    /// The repository's labels, once asked for.
    pub labels: Option<Result<Vec<Label>, String>>,
    /// The box that narrows them.
    label_typed: Entity<InputState>,
    id: u64,
}

impl ItemSearch {
    /// The repository's labels whose name has what is typed in their box.
    fn labels_left(&self, cx: &App) -> Vec<&Label> {
        let typed = self.label_typed.read(cx).value().trim().to_lowercase();
        let labels = self.labels.iter().flatten().flatten();
        (labels.filter(|label| label.name.to_lowercase().contains(&typed))).collect()
    }
}

/// The search term that keeps to label `name`.
fn label_term(name: &str) -> String {
    format!("label:\"{name}\"")
}

/// Under this many rems the panel is too narrow for its tabs' whole names.
const NARROW_TABS: f32 = 21.;

/// The orders of a search's results: the name of each, and the term that asks for it.
const SORTS: [(&str, &str); 5] = [
    ("Recently updated", ""),
    ("Newest", "sort:created-desc"),
    ("Oldest", "sort:created-asc"),
    ("Most commented", "sort:comments-desc"),
    ("Most reactions", "sort:reactions-desc"),
];

/// Whether `word` of a search says how to order the results.
fn sorts(word: &str) -> bool {
    word.to_ascii_lowercase().starts_with("sort:")
}

/// What a search for `typed` that found nothing says: that there are no such issues (or pull
/// requests) when only their state was asked for, else that none matches.
pub fn none_found(issues: bool, open: Open, typed: &str) -> String {
    let state = match open {
        Open::Open => "open ",
        Open::Closed => "closed ",
        Open::All => "",
    };
    let what = if issues { "issue" } else { "pull request" };
    match typed.split_whitespace().all(sorts) {
        true => format!("No {state}{what}s"),
        false => format!("No {state}{what} matches"),
    }
}

/// The pull requests of every repository that concern the viewer (the For You tab): those that
/// ask for their review, or as they chose. While something is searched for, those it finds.
#[derive(Default)]
pub struct ForYou {
    pub concern: Concern,
    /// The box a search is typed in, once the tab was shown.
    typed: Option<Entity<InputState>>,
    /// The search listed, blank for none.
    pub search: String,
    /// Where they are read from: the host of the repository listed.
    pub host: String,
    /// Each with its repository.
    pub requests: Vec<(Repository, Item)>,
    /// While those that ask for a review are listed, those reviewed, and the other way around:
    /// [`Workspace::next_review`] goes through both.
    beside: Vec<(Repository, Item)>,
    /// How many there are in all; more than `requests` when GitHub has more.
    pub total: u64,
    pub loading: bool,
    /// Why they could not be read.
    pub error: Option<String>,
    /// The pull request chosen whose repository no folder is known of.
    pub unfound: Option<Unfound>,
    id: u64,
}

/// A pull request whose repository is in no folder known, which can be cloned to open it.
#[derive(Clone)]
pub struct Unfound {
    pub repository: Repository,
    pub item: Item,
    pub cloning: bool,
    /// Why it could not be cloned.
    pub error: Option<String>,
}

/// The pull requests listed in a window.
pub struct PullList {
    pub tab: ListTab,
    /// The search of the `Pulls` and `Issues` tabs, once either was shown.
    pub search: Option<ItemSearch>,
    pub for_you: ForYou,
    /// The For You tab's other half, shown in place of those pull requests.
    pub inbox: Inbox,
    /// What the Runs tab lists.
    pub runs: RunList,
    /// The issue read in the panel in place of the lists.
    pub issue: Option<crate::issue::ShownIssue>,
    /// Whether the form opening a pull request shows in place of the lists
    /// ([`Workspace::start_new_pull`]).
    pub creating: bool,
    /// Whether the form opening an issue shows in place of the lists
    /// ([`Workspace::start_new_issue`]).
    pub writing_issue: bool,
    /// The work tree whose GitHub repository is listed.
    pub repo: Repo,
    /// That repository, once read.
    pub repository: Option<Repository>,
    pub lists: PullLists,
    /// Whether the lists are being read.
    pub loading: bool,
    /// Why the lists could not be read, or a pull request not opened.
    pub error: Option<String>,
    /// The row the keys are at, in [`PullList::rows`].
    pub cursor: Option<usize>,
    pub focus: FocusHandle,
    scroll: ScrollHandle,
    /// Set when the cursor moves: its row scrolls into view when next drawn.
    reveal: Rc<Cell<bool>>,
    /// Where the pull request last reviewed was among those asking for review, and its branches.
    reviewed: (usize, Option<github::Branches>),
    /// Reads pull requests ahead ([`Workspace::read_ahead`]), until the list closes or is read
    /// again.
    ahead: Option<Task<()>>,
    /// Reads the lists again now and then ([`Workspace::reread_lists`]), until the list closes.
    _poll: Task<()>,
}

/// A pull request by its repository and number.
type Numbered = (Repository, u64);

/// What a row of the list opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listed {
    Pull(u64),
    Issue(u64),
    /// A row of the For You tab, by where it is in [`ForYou::requests`].
    Request(usize),
    /// A notification of the inbox, by where it is in [`Inbox::notices`].
    Notice(usize),
    /// A GitHub Actions run, by its id.
    Run(u64),
}

impl PullList {
    /// Why the lists could not be read, unless what the shown tab lists says the same under it.
    fn error_over(&self) -> Option<&String> {
        let own = match self.tab {
            ListTab::Yours => None,
            ListTab::ForYou if self.inbox.shown => self.inbox.error.as_ref(),
            ListTab::ForYou => self.for_you.error.as_ref(),
            ListTab::Pulls | ListTab::Issues => self.search.as_ref().and_then(|s| s.error.as_ref()),
            ListTab::Runs => self.runs.error.as_ref(),
        };
        self.error.as_ref().filter(|error| own != Some(error))
    }

    /// Whether the lists show, not an issue, or a new one or pull request, in their place.
    fn listing(&self) -> bool {
        self.issue.is_none() && !self.creating && !self.writing_issue
    }

    /// The box of the shown tab's search.
    fn typed(&self) -> Option<&Entity<InputState>> {
        match self.tab {
            ListTab::Pulls | ListTab::Issues => self.search.as_ref().map(|search| &search.input),
            ListTab::ForYou => self.for_you.typed.as_ref(),
            ListTab::Yours | ListTab::Runs => None,
        }
    }

    /// The rows of the shown tab, in order.
    pub fn rows(&self) -> Vec<Listed> {
        let lists = &self.lists;
        match (self.tab, &self.search) {
            (ListTab::Yours, _) => (lists.groups().into_iter())
                .flatten()
                .map(|pull| Listed::Pull(pull.number))
                .collect(),
            (ListTab::ForYou, _) if self.inbox.shown => {
                (0..self.inbox.notices.len()).map(Listed::Notice).collect()
            }
            (ListTab::ForYou, _) => (0..self.for_you.requests.len())
                .map(Listed::Request)
                .collect(),
            (ListTab::Runs, _) => (self.runs.runs.iter().map(|run| Listed::Run(run.id))).collect(),
            (ListTab::Pulls, Some(search)) => search
                .items
                .iter()
                .map(|i| Listed::Pull(i.number))
                .collect(),
            (ListTab::Issues, Some(search)) => search
                .items
                .iter()
                .map(|i| Listed::Issue(i.number))
                .collect(),
            (_, None) => Vec::new(),
        }
    }

    /// The number and title of the row the keys are at, as the row says them.
    pub fn row_at_keys(&self) -> Option<String> {
        let lists = &self.lists;
        let found = || self.search.iter().flat_map(|s| &s.items);
        let said = |number: u64, title: &str| format!("#{number} {title}");
        match *self.rows().get(self.cursor?)? {
            Listed::Pull(number) if self.tab == ListTab::Yours => {
                let mut all = lists.groups().into_iter().flatten();
                let pull = all.find(|p| p.number == number)?;
                Some(said(number, &pull.title))
            }
            Listed::Pull(number) | Listed::Issue(number) => {
                let item = found().find(|i| i.number == number)?;
                Some(said(number, &item.title))
            }
            Listed::Run(id) => {
                let run = self.runs.runs.iter().find(|run| run.id == id)?;
                Some(format!("{} #{} {}", run.workflow, run.number, run.title))
            }
            Listed::Request(at) => {
                let (_, item) = self.for_you.requests.get(at)?;
                Some(said(item.number, &item.title))
            }
            Listed::Notice(at) => {
                let notice = self.inbox.notices.get(at)?;
                Some(match notice.number {
                    Some(number) => said(number, &notice.title),
                    None => notice.title.clone(),
                })
            }
        }
    }

    /// Takes the lists just read, the keys staying at the row they were at.
    fn take(&mut self, lists: PullLists) {
        let at = self.cursor.and_then(|at| Some((at, *self.rows().get(at)?)));
        self.lists = lists;
        if let (ListTab::Yours, Some((at, row))) = (self.tab, at) {
            let rows = self.rows();
            // A pull request can be in two groups: the row nearest to where it was.
            self.cursor = (rows.iter().enumerate())
                .filter(|(_, r)| **r == row)
                .map(|(i, _)| i)
                .min_by_key(|i| i.abs_diff(at))
                .or((!rows.is_empty()).then(|| at.min(rows.len() - 1)));
        }
    }

    /// Takes `lists`, and the `recent` ones the disk has, those read before as they were then.
    fn take_with(&mut self, lists: PullLists, mut recent: Vec<PullSummary>) {
        for pull in &mut recent {
            let known = self.lists.recent.iter();
            if let Some(read) = known.into_iter().find(|p| p.number == pull.number) {
                *pull = read.clone();
            }
        }
        self.take(PullLists { recent, ..lists });
    }

    /// Keeps the listed and found pull requests and issues for `#` to complete.
    fn offer_listed(&self, cx: &mut App) {
        let Some(repository) = &self.repository else {
            return;
        };
        let pulls = self.lists.groups().into_iter().flatten();
        let pulls = pulls.map(|p| (p.number, p.title.as_str()));
        let found = (self.search.iter())
            .flat_map(|search| &search.items)
            .map(|item| (item.number, item.title.as_str()));
        crate::complete::listed(repository, pulls.chain(found), cx);
    }

    /// The list's focus handle.
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// Pull request `number` of `repository` as the lists have it, not read yet.
    fn unread(&self, repository: Repository, number: u64) -> PullRequest {
        let mut pull = PullRequest::unread(repository, number);
        let mut listed = self.lists.groups().into_iter().flatten();
        if let Some(listed) = listed.find(|p| p.number == number) {
            pull.title = listed.title.clone();
            pull.author = listed.author.clone();
            pull.draft = listed.draft;
            return pull;
        }
        let items = (self.search.as_ref())
            .filter(|_| self.tab == ListTab::Pulls)
            .map_or(&[][..], |search| &search.items);
        if let Some(item) = items.iter().find(|i| i.number == number) {
            pull.title = item.title.clone();
            pull.author = item.author.clone();
            pull.draft = item.draft;
            pull.state = match item.state.as_str() {
                "merged" => PullState::Merged,
                "closed" => PullState::Closed,
                _ => PullState::Open,
            };
        }
        pull
    }
}

impl Workspace {
    /// The work tree the file tree is of, else that of the first view of one, else the window's
    /// own.
    pub(crate) fn shown_repo(&self, cx: &gpui::App) -> Option<Repo> {
        (self.view_repo(cx)).or_else(|| self.repository().map(Repo::at))
    }

    /// The work tree the file tree is of (the shown view's, or the last one's when the view is of
    /// none, as the settings are), else that of the first view of one.
    fn view_repo(&self, cx: &gpui::App) -> Option<Repo> {
        let of = |tab: &crate::workspace::Tab| {
            let root = self.info(tab, cx).repo;
            let repo = (!root.as_os_str().is_empty()).then(|| Repo::at(root))?;
            // An issue or a run of a repository not on disk is of none.
            (!detente_core::stand_in::is(&repo)).then_some(repo)
        };
        self.tree_repository(cx)
            .map(Repo::at)
            .or_else(|| self.tabs().find_map(of))
    }

    /// Lists the pull requests of the shown view's repository in the side panel, reading them
    /// again when they are listed already.
    pub fn list_pulls(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let listed = || self.pull_list.as_ref().map(|list| list.repo.clone());
        let repo = (self.view_repo(cx).or_else(listed)).or_else(|| self.shown_repo(cx));
        self.list_pulls_of(repo.ok_or("no repository is shown")?, cx);
        Ok(())
    }

    /// [`Self::list_pulls`] for `repo`'s repository, shown or not.
    pub(crate) fn list_pulls_of(&mut self, repo: Repo, cx: &mut Context<Self>) {
        crate::account::ensure(cx);
        // A list of another work tree goes, with its issue.
        if self
            .pull_list
            .as_ref()
            .is_some_and(|list| list.repo.root() != repo.root())
        {
            self.keep_issue_draft(cx);
        }
        let mut old = self.pull_list.take();
        // The requests of every repository are of no work tree, so they stay with their tab
        // when another work tree is listed.
        let (for_you, inbox) = (old.as_mut())
            .map(|list| {
                (
                    std::mem::take(&mut list.for_you),
                    std::mem::take(&mut list.inbox),
                )
            })
            .unwrap_or_default();
        let first_tab = match old.as_ref().map(|list| list.tab) {
            Some(ListTab::ForYou) => ListTab::ForYou,
            _ => ListTab::Yours,
        };
        let kept = old.filter(|list| list.repo.root() == repo.root());
        // The keys stay where they were.
        let (cursor, focus, scroll, reveal) = match &kept {
            Some(list) => (
                list.cursor,
                list.focus.clone(),
                list.scroll.clone(),
                list.reveal.clone(),
            ),
            None => (None, cx.focus_handle(), ScrollHandle::new(), Rc::default()),
        };
        let reviewed = (kept.as_ref()).map_or((0, None), |list| list.reviewed.clone());
        let writing_issue = kept.as_ref().is_some_and(|list| list.writing_issue);
        let mut kept = kept;
        let runs = (kept.as_mut())
            .map(|list| std::mem::take(&mut list.runs))
            .unwrap_or_default();
        let (tab, search, issue, creating, repository, lists) = kept.map_or(
            (first_tab, None, None, false, None, PullLists::default()),
            |list| {
                (
                    list.tab,
                    list.search,
                    list.issue,
                    list.creating,
                    list.repository,
                    list.lists,
                )
            },
        );
        self.pull_list = Some(PullList {
            tab,
            search,
            for_you,
            inbox,
            runs,
            issue,
            creating,
            writing_issue,
            repo: repo.clone(),
            repository,
            lists,
            loading: true,
            error: None,
            cursor,
            focus,
            scroll,
            reveal,
            reviewed,
            ahead: None,
            _poll: cx.spawn(async move |this, cx| {
                let mut ticks = 0;
                loop {
                    cx.background_executor().timer(LIST_TICK).await;
                    ticks += 1;
                    let alive = this.update(cx, |this, cx| {
                        if ticks >= LIST_TICKS && cx.active_window().is_some() {
                            ticks = 0;
                            this.reread_lists(cx);
                        }
                    });
                    if alive.is_err() {
                        return;
                    }
                }
            }),
        });
        cx.notify();
        self.read_lists(repo, false, cx);
    }

    /// Reads the lists again without showing that they are being read, nor why they could not
    /// be, unless they are being read already.
    pub(crate) fn reread_lists(&mut self, cx: &mut Context<Self>) {
        if let Some(list) = self.pull_list.as_ref().filter(|list| !list.loading) {
            let tab = list.tab;
            self.read_lists(list.repo.clone(), true, cx);
            match tab {
                ListTab::ForYou => self.read_for_viewer(true, cx),
                ListTab::Runs => self.read_runs(true, cx),
                _ => {}
            }
        }
    }

    /// Lists the pull requests that concern the viewer as `concern` says in the For You tab, in
    /// place of a search or the inbox.
    pub fn set_concern(&mut self, concern: Concern, window: &mut Window, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        let from_inbox = std::mem::take(&mut list.inbox.shown);
        let searched = !list.for_you.search.is_empty();
        if list.for_you.concern == concern && !from_inbox && !searched {
            return;
        }
        list.for_you.start(concern);
        list.cursor = None;
        if searched {
            self.type_search("", window, cx);
        }
        self.read_for_you(false, cx);
    }

    /// Reads what the For You tab shows: the inbox, or its pull requests.
    fn read_for_viewer(&mut self, quiet: bool, cx: &mut Context<Self>) {
        match self.pull_list.as_ref().is_some_and(|l| l.inbox.shown) {
            true => self.read_inbox(quiet, cx),
            false => {
                self.read_for_you(quiet, cx);
                // For how many it has.
                self.read_inbox(true, cx);
            }
        }
    }

    /// Reads the pull requests of every repository that concern the viewer, or that the search
    /// finds, off the UI thread. A `quiet` read shows nothing of itself, and one that fails leaves them as they
    /// were.
    fn read_for_you(&mut self, quiet: bool, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        if quiet && list.for_you.loading {
            return;
        }
        let id = next_read();
        list.for_you.id = id;
        if !quiet {
            list.for_you.loading = true;
            cx.notify();
        }
        let connect = cx.default_global::<GitHub>().clone();
        let root = list.repo.root().to_path_buf();
        // Those of the listed repository's host; github.com's when it has none.
        let concern = list.for_you.concern;
        let search = list.for_you.search.clone();
        let searches = !search.is_empty();
        let reading = match concern {
            _ if searches => "Searching GitHub...",
            Concern::Review => "Reading review requests...",
            _ => "Reading pull requests...",
        };
        // The one shown, then what is kept beside it.
        let concerns = match concern {
            Concern::Review => vec![concern, Concern::Reviewed],
            Concern::Reviewed => vec![concern, Concern::Review],
            _ => vec![concern],
        };
        let read = crate::busy::read_when(!quiet, reading, cx, async move {
            let host = github::repo_host(&root).unwrap_or_else(|_| github::GITHUB.into());
            let read = connect.0(&host).and_then(|mut client| match searches {
                true => Ok(vec![client.pulls_matching(&search, ITEM_LIMIT)?]),
                false => client.concerning(&concerns, ITEM_LIMIT),
            });
            Ok((host, read))
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                let list = this.pull_list.as_mut().filter(|l| l.for_you.id == id);
                let Some(list) = list else {
                    return;
                };
                list.for_you.loading = false;
                let read = read.and_then(|(host, read)| {
                    list.for_you.host = host;
                    read
                });
                // The keys stay at the pull request they were at.
                let at = (list.cursor)
                    .filter(|_| list.tab == ListTab::ForYou && !list.inbox.shown)
                    .and_then(|at| {
                        let (repository, item) = list.for_you.requests.get(at)?;
                        Some((at, repository.clone(), item.number))
                    });
                match read {
                    Ok(read) => {
                        for (repository, item) in read.iter().flat_map(|found| &found.pulls) {
                            let item = (item.number, item.title.as_str());
                            crate::complete::listed(repository, [item], cx);
                        }
                        let mut read = read.into_iter();
                        let shown = read.next().unwrap_or_default();
                        list.for_you.requests = shown.pulls;
                        list.for_you.total = shown.total;
                        list.for_you.beside = read.next().unwrap_or_default().pulls;
                        list.for_you.error = None;
                    }
                    Err(error) if !quiet => {
                        if searches {
                            // Those listed are of the text searched for before.
                            list.for_you.requests.clear();
                        }
                        list.for_you.error = Some(error);
                    }
                    Err(_) => return,
                }
                if let Some((at, repository, number)) = at {
                    let requests = &list.for_you.requests;
                    let same =
                        |(r, i): &(Repository, Item)| i.number == number && r.same(&repository);
                    list.cursor = (requests.iter().position(same))
                        .or((!requests.is_empty()).then(|| at.min(requests.len() - 1)));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the lists of `repo`'s repository off the UI thread. A `quiet` read that fails
    /// leaves the list as it was.
    fn read_lists(&mut self, repo: Repo, quiet: bool, cx: &mut Context<Self>) {
        let connect = cx.default_global::<GitHub>().clone();
        let recent = cx.default_global::<Recent>().0.clone();
        let root = repo.root().to_path_buf();
        let reading = "Reading pull requests...";
        let read = crate::busy::read_when(!quiet, reading, cx, async move {
            // The recently viewed are kept here, so they list without GitHub (offline, or
            // without a token).
            let (_, repository) = repo.github()?;
            let viewed = recent
                .map(|recent| detente_core::recent::load(&recent))
                .unwrap_or_default();
            let seen: Vec<(String, u64, u64)> = (viewed.iter())
                .map(|v| (v.repository.clone(), v.pull.number, v.viewed_at))
                .filter(|(_, _, at)| *at > 0)
                .collect();
            let name = repository.to_string();
            let recent: Vec<PullSummary> = (viewed.into_iter())
                .filter(|v| v.repository.eq_ignore_ascii_case(&name))
                .map(|v| v.pull)
                .collect();
            let read = connect.0(&repository.host).and_then(|mut client| client.pulls(&repository));
            Ok::<_, String>((repository, recent, seen, read))
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok((_, _, seen, _)) = &read {
                    let known = cx.default_global::<Seen>();
                    for (repository, number, at) in seen {
                        known.note(repository, *number, *at);
                    }
                }
                // A list of another repository since then is not this read's.
                let list = this.pull_list.as_mut().filter(|l| l.repo.root() == root);
                let Some(list) = list else {
                    return;
                };
                if quiet {
                    if let Ok((repository, recent, _, Ok(lists))) = read {
                        list.repository = Some(repository);
                        list.error = None;
                        list.take_with(lists, recent);
                        list.offer_listed(cx);
                        this.read_viewed(cx);
                        let Some(list) = this.pull_list.as_ref() else {
                            return;
                        };
                        // Those still being read ahead go on; the next read takes up the rest.
                        if list.ahead.as_ref().is_none_or(Task::is_ready) {
                            this.read_ahead(cx);
                        }
                        cx.notify();
                    }
                    return;
                }
                list.loading = false;
                match read {
                    Ok((repository, recent, _, read)) => {
                        list.repository = Some(repository);
                        match read {
                            Ok(lists) => {
                                list.take_with(lists, recent);
                                list.offer_listed(cx);
                                this.read_viewed(cx);
                                this.read_ahead(cx);
                            }
                            Err(error) => {
                                list.error = Some(error);
                                list.lists.recent = recent;
                            }
                        }
                    }
                    Err(error) => list.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads how the pull requests viewed lately are now, off the UI thread.
    fn read_viewed(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_ref() else {
            return;
        };
        let (Some(repository), viewed) = (list.repository.clone(), list.lists.recent.clone())
        else {
            return;
        };
        if viewed.is_empty() {
            return;
        }
        let connect = cx.default_global::<GitHub>().clone();
        let root = list.repo.root().to_path_buf();
        let reading = cx.background_spawn(async move {
            let mut client = connect.0(&repository.host).ok()?;
            Some(client.viewed(&repository, viewed))
        });
        cx.spawn(async move |this, cx| {
            let Some(read) = reading.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let list = this.pull_list.as_mut().filter(|l| l.repo.root() == root);
                let Some(list) = list else {
                    return;
                };
                // One viewed since stays listed.
                for pull in &mut list.lists.recent {
                    if let Some(read) = read.iter().find(|p| p.number == pull.number) {
                        *pull = read.clone();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the first pull requests listed as asking for the user's review, then those of the
    /// user's own with a copy, one after the other, and keeps copies of them on disk with their commits fetched, so each opens at
    /// once. Those open in a tab, and those whose copy is as new as the list, are passed over,
    /// and one that fails ends it, as the next would likely fail too.
    fn read_ahead(&mut self, cx: &mut Context<Self>) {
        let dir = cx.default_global::<crate::diff::PullCopies>().0.clone();
        if let (Some(dir), Some(list)) = (dir.clone(), self.pull_list.as_ref()) {
            // The commits of pull requests closed long ago are no longer kept.
            let repo = list.repo.clone();
            cx.background_spawn(async move {
                let pruned = saved::prune(&dir, &repo);
                if pruned > 0 {
                    log::info!("{pruned} pull requests' commits are no longer kept");
                }
            })
            .detach();
        }
        let wanted = crate::settings::settings(cx).github.read_ahead;
        let connect = cx.default_global::<GitHub>().clone();
        let (Some(dir), Some(list), true) = (dir, self.pull_list.as_mut(), wanted) else {
            return;
        };
        let Some(repository) = list.repository.clone() else {
            return;
        };
        let repo = list.repo.clone();
        let mut pulls = list.lists.review_requested.clone();
        pulls.truncate(AHEAD);
        // The user's own that they opened before, and that changed since.
        let mine = list.lists.mine.iter().take(AHEAD).cloned();
        let opened = |pull: &PullSummary| saved::kept(&dir, &repository, pull.number);
        pulls.extend(mine.filter(opened));
        list.ahead = Some(cx.spawn(async move |this, cx| {
            for listed in pulls {
                let pull = PullRequest::unread(repository.clone(), listed.number);
                let root = repo.root().to_path_buf();
                let key = (root, listed.number, listed.updated_at.clone());
                let wanted = this.update(cx, |this, cx| {
                    this.tab_of_pull(&pull, None, cx).is_none()
                        && cx.default_global::<ReadAhead>().0.insert(key)
                });
                match wanted {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(_) => return,
                }
                let (dir, repo, repository) = (dir.clone(), repo.clone(), repository.clone());
                let connect = connect.clone();
                let read = cx.background_spawn(async move {
                    if saved::current(&dir, &repo, &repository, &listed) {
                        return Ok(());
                    }
                    let mut client = connect.0(&repository.host)?;
                    saved::read_ahead(&dir, &repo, &repository, listed.number, &mut client)
                });
                if let Err(error) = read.await {
                    log::info!("reading #{} ahead: {error}", pull.number);
                    return;
                }
            }
        }));
    }

    /// Reads the list panel's lists again, and the search of the shown tab.
    pub fn refresh_list(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.list_pulls(cx)?;
        self.read_shown_tab(window, cx);
        Ok(())
    }

    /// [`Self::refresh_list`] of the repository listed, which need not be the one in front.
    fn refresh_listed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let listed = (self.pull_list.as_ref()).filter(|list| list.tab != ListTab::ForYou);
        let Some(repo) = listed.map(|list| list.repo.clone()) else {
            return self.refresh_list(window, cx);
        };
        self.list_pulls_of(repo, cx);
        self.read_shown_tab(window, cx);
        Ok(())
    }

    fn read_shown_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_item_search(window, cx);
        match self.pull_list.as_ref().map(|list| list.tab) {
            Some(ListTab::ForYou) => self.read_for_viewer(false, cx),
            Some(ListTab::Runs) => self.read_runs(false, cx),
            _ => {}
        }
    }

    /// Closes the pull request list, focusing the shown view so keys reach the window when the
    /// focus was in the list's boxes.
    pub fn close_pull_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_issue_draft(cx);
        self.pull_list = None;
        if let Some(view) = self.active_view() {
            window.focus(&view.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Whether the list panel is the section shown in the side panel, not behind another or in
    /// a hidden panel.
    pub fn list_in_front(&self) -> bool {
        self.side_front() == Some(crate::workspace::SideTab::PullRequests)
            && !self.side_panel_hidden()
    }

    /// Opens the list panel on `tab`, else on the tab shown last; closes it when it is open
    /// and in front on that tab already.
    pub fn toggle_list(
        &mut self,
        tab: Option<ListTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let tab = tab.unwrap_or(cx.default_global::<LastTab>().0);
        let behind = !self.list_in_front();
        if behind && self.pull_list.is_some() {
            self.show_side_tab(crate::workspace::SideTab::PullRequests, cx);
        }
        match &self.pull_list {
            Some(list) if list.tab == tab && list.listing() && !behind => {
                self.close_pull_list(window, cx);
                Ok(())
            }
            Some(_) => {
                self.keep_issue_draft(cx);
                if let Some(list) = self.pull_list.as_mut() {
                    list.issue = None;
                    list.creating = false;
                    list.writing_issue = false;
                }
                self.set_list_tab(tab, window, cx);
                Ok(())
            }
            None => {
                self.list_pulls(cx)?;
                self.set_list_tab(tab, window, cx);
                Ok(())
            }
        }
    }

    /// Shows `tab` of the list panel; the searched tabs search at once, for what is typed in
    /// their box (kept between them). Lists open on it next.
    pub fn set_list_tab(&mut self, tab: ListTab, window: &mut Window, cx: &mut Context<Self>) {
        cx.set_global(LastTab(tab));
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        if list.tab != tab {
            list.cursor = None;
            let typed_in = (list.typed())
                .is_some_and(|typed| typed.read(cx).focus_handle(cx).is_focused(window));
            // A box goes with its tab, but for the one the searched tabs share; the keys go to the
            // rows.
            if typed_in && !(list.tab.searched() && tab.searched()) {
                window.focus(&list.focus, cx);
            }
            if let Some(search) = list.search.as_mut() {
                search.items.clear();
                search.next = None;
            }
        }
        list.tab = tab;
        if tab == ListTab::ForYou && list.for_you.typed.is_none() {
            list.for_you.typed = Some(Self::search_box(window, cx));
        }
        if tab.searched() && list.search.is_none() {
            let input =
                cx.new(|cx| InputState::new(window, cx).placeholder("Search, e.g. label:bug"));
            cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change | InputEvent::PressEnter { .. }) {
                    this.run_item_search(window, cx);
                }
            })
            .detach();
            let label_typed = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
            let typed = |this: &mut Self,
                         _: &_,
                         event: &InputEvent,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
                match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => {
                        let list = this.pull_list.as_ref();
                        let search = list.and_then(|list| list.search.as_ref());
                        let first = search.and_then(|search| {
                            let typed = search.label_typed.read(cx).value();
                            let first = (!typed.trim().is_empty()).then(|| search.labels_left(cx));
                            Some(label_term(&first?.first()?.name))
                        });
                        if let Some(term) = first {
                            this.filter_search(&term, window, cx);
                        }
                    }
                    _ => {}
                }
            };
            cx.subscribe_in(&label_typed, window, typed).detach();
            list.search = Some(ItemSearch {
                input,
                open: Open::Open,
                items: Vec::new(),
                total: 0,
                searching: false,
                next: None,
                more: false,
                error: None,
                picking: false,
                labels: None,
                label_typed,
                id: 0,
            });
        }
        if tab.searched() {
            self.run_item_search(window, cx);
        }
        match tab {
            ListTab::ForYou => self.read_for_viewer(false, cx),
            ListTab::Runs => self.read_runs(false, cx),
            _ => {}
        }
        cx.notify();
    }

    /// Lists the open, closed, or all items of the searched tabs, and searches again.
    pub fn set_list_open(&mut self, open: Open, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(search) = self.pull_list.as_mut().and_then(|l| l.search.as_mut()) {
            search.open = open;
            self.run_item_search(window, cx);
        }
    }

    /// Changes what the search box says with `change`, which searches for it, the box keeping
    /// the keys.
    fn retype_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&str) -> String,
    ) {
        let Some(search) = self.pull_list.as_ref().and_then(|l| l.search.as_ref()) else {
            return;
        };
        let input = search.input.clone();
        let text = change(&input.read(cx).value());
        input.update(cx, |input, cx| {
            input.replace_all(text, window, cx);
            input.focus(window, cx);
        });
    }

    /// Adds the search term `term` to what the searched tabs' box says, or takes it out.
    pub fn filter_search(&mut self, term: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.retype_search(window, cx, |text| toggled(text, term));
    }

    /// Orders the results as search term `term` says, in place of how they are; blank for the
    /// usual order.
    pub fn sort_search(&mut self, term: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.retype_search(window, cx, |text| {
            let others = text.split_whitespace().filter(|word| !sorts(word));
            let term = (!term.is_empty()).then_some(term);
            others.chain(term).collect::<Vec<_>>().join(" ")
        });
    }

    /// Puts `author:` at the end of the search box, in place of the author it names, for a
    /// login to be typed.
    pub fn filter_by_author(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.retype_search(window, cx, |text| {
            let others = text
                .split_whitespace()
                .filter(|word| !word.to_ascii_lowercase().starts_with("author:"));
            others.chain(["author:"]).collect::<Vec<_>>().join(" ")
        });
    }

    /// Shows the repository's labels to filter the search by, reading them the first time, or
    /// hides them.
    pub fn toggle_label_filter(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        let repo = list.repo.clone();
        let Some(search) = list.search.as_mut() else {
            return;
        };
        search.picking = !search.picking;
        cx.notify();
        // One that could not be read is tried again.
        if !search.picking || matches!(search.labels, Some(Ok(_))) {
            return;
        }
        search.labels = None;
        let input = search.input.entity_id();
        let connect = cx.default_global::<GitHub>().clone();
        let read = crate::busy::read("Reading the labels...", cx, async move {
            let (_, repository) = repo.github()?;
            connect.0(&repository.host)?.repo_labels(&repository)
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                let search = this.pull_list.as_mut().and_then(|l| l.search.as_mut());
                // Another repository's list since then has its own box.
                if let Some(search) = search.filter(|s| s.input.entity_id() == input) {
                    search.labels = Some(read);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Searches the listed repository's pull requests or issues (by the shown tab) for what is
    /// typed, off the UI thread once typing pauses; a search another one replaced is dropped.
    pub fn run_item_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        let kind = match list.tab {
            ListTab::Pulls => Kind::Pulls,
            ListTab::Issues => Kind::Issues,
            ListTab::Yours | ListTab::ForYou | ListTab::Runs => return,
        };
        let Some(search) = list.search.as_mut() else {
            return;
        };
        search.id = next_read();
        search.searching = true;
        // A page still being read is of the search this one replaces.
        search.more = false;
        let (id, open) = (search.id, search.open);
        let text = search.input.read(cx).value().to_string();
        let root = list.repo.root().to_path_buf();
        let connect = cx.default_global::<GitHub>().clone();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SEARCH_DELAY).await;
            if this.update(cx, |this, _| stale(this, id)).unwrap_or(true) {
                return;
            }
            let search = async move {
                let page = Page::first(ITEM_LIMIT);
                let mut client = connect.0(&github::repo_host(&root)?)?;
                github::search(&root, kind, open, &text, page, &mut client)
            };
            let found = cx.update(|_, cx| crate::busy::read("Searching GitHub...", cx, search));
            let Ok(found) = found else {
                return;
            };
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                if stale(this, id) {
                    return;
                }
                if let Some(list) = this.pull_list.as_mut()
                    && let Some(search) = list.search.as_mut()
                {
                    let shown = match kind {
                        Kind::Pulls => ListTab::Pulls,
                        Kind::Issues => ListTab::Issues,
                    };
                    list.cursor = list.cursor.filter(|_| list.tab != shown);
                    search.searching = false;
                    match found {
                        Ok(found) => {
                            (search.items, search.total, search.next, search.error) =
                                (found.items, found.total, found.next, None)
                        }
                        // More of those listed would be of the search before.
                        Err(error) => (search.next, search.error) = (None, Some(error)),
                    }
                    list.offer_listed(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads GitHub's next page of the shown search, off the UI thread, adding its results
    /// below those listed; dropped when another search replaces it.
    pub fn load_more_items(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        let kind = match list.tab {
            ListTab::Pulls => Kind::Pulls,
            ListTab::Issues => Kind::Issues,
            ListTab::Yours | ListTab::ForYou | ListTab::Runs => return,
        };
        let Some(search) = list.search.as_mut().filter(|s| !s.searching && !s.more) else {
            return;
        };
        let Some(after) = search.next.clone() else {
            return;
        };
        search.more = true;
        let (id, open) = (search.id, search.open);
        let text = search.input.read(cx).value().to_string();
        let root = list.repo.root().to_path_buf();
        let connect = cx.default_global::<GitHub>().clone();
        cx.notify();
        let found = crate::busy::read("Reading more from GitHub...", cx, async move {
            let page = Page {
                limit: ITEM_LIMIT,
                after: Some(after),
            };
            let mut client = connect.0(&github::repo_host(&root)?)?;
            github::search(&root, kind, open, &text, page, &mut client)
        });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                if stale(this, id) {
                    return;
                }
                if let Some(search) = this.pull_list.as_mut().and_then(|l| l.search.as_mut()) {
                    search.more = false;
                    match found {
                        Ok(found) => {
                            // An item updated since the first page can come again.
                            let new = found.items.into_iter().filter(|item| {
                                !search.items.iter().any(|i| i.number == item.number)
                            });
                            let new: Vec<Item> = new.collect();
                            search.items.extend(new);
                            (search.total, search.next, search.error) =
                                (found.total, found.next, None);
                        }
                        Err(error) => search.error = Some(error),
                    }
                }
                if let Some(list) = &this.pull_list {
                    list.offer_listed(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows pull request `number` of the listed repository in the focused pane at once, as it
    /// was shown last, else with what the list has of it, and reads it there
    /// ([`Workspace::start_pull`]). Several can be read at a time.
    pub fn open_listed(
        &mut self,
        number: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let list = self
            .pull_list
            .as_mut()
            .ok_or("no pull requests are listed")?;
        list.error = None;
        let repo = list.repo.clone();
        let repository = match &list.repository {
            Some(repository) => repository.clone(),
            None => repo.github()?.1,
        };
        let (pull, base) = match crate::diff::last_shown(repo.root(), &repository, number, cx) {
            Some((pull, base)) => (pull, Some(base)),
            None => (list.unread(repository, number), None),
        };
        self.start_pull(repo, pull, base, window, cx)?;
        Ok(())
    }

    /// Opens the pull request at `at` of the For You tab ([`Self::open_across`]).
    pub fn open_request(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.pull_list.as_ref();
        if let Some((repository, item)) = list.and_then(|l| l.for_you.requests.get(at)).cloned() {
            self.open_across(repository, item, window, cx);
        }
    }

    /// Opens pull request `item` of `repository` in the focused pane, from the listed work tree, a
    /// folder shown lately, or a clone made of it, whichever has that repository. With no such
    /// folder, the For You tab says so and offers to clone it ([`Self::clone_unfound`]) or to open
    /// its page.
    fn open_across(
        &mut self,
        repository: Repository,
        item: Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        list.error = None;
        list.for_you.unfound = None;
        let mut folders = vec![list.repo.root().to_path_buf()];
        if let Some(recent) = cx.try_global::<RecentFolders>() {
            folders.extend(recent.folders.iter().cloned());
        }
        folders.extend((crate::settings::settings(cx).clone).folder_of(&repository));
        let wanted = repository.clone();
        let connect = cx.default_global::<GitHub>().clone();
        let found = cx.background_spawn(async move {
            let mut others = Vec::new();
            for folder in &folders {
                let Ok(repo) = Repo::discover(folder) else {
                    continue;
                };
                match repo.github() {
                    Ok((_, of)) if of.same(&wanted) => return Some(repo),
                    Ok((_, of)) if of.host.eq_ignore_ascii_case(&wanted.host) => {
                        others.push((repo, of));
                    }
                    _ => {}
                }
            }
            // Its remote can have the name from before it was renamed.
            let (repos, names): (Vec<_>, Vec<_>) = others.into_iter().unzip();
            let now = connect.0(&wanted.host).ok()?.names_now(&names);
            let is = |now: Option<Repository>| now.is_some_and(|now| now.same(&wanted));
            let at = now.into_iter().position(is)?;
            repos.into_iter().nth(at)
        });
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            let _ = this.update_in(cx, |this, window, cx| match found {
                Some(repo) => {
                    let result = this.open_request_of(repo, repository, item, window, cx);
                    this.list_failed(result, cx);
                }
                None => {
                    if let Some(list) = this.pull_list.as_mut() {
                        list.for_you.unfound = Some(Unfound {
                            repository,
                            item,
                            cloning: false,
                            error: None,
                        });
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn draw_unfound(&self, unfound: &Unfound, cx: &Context<Self>) -> impl IntoElement + use<> {
        let to = (crate::settings::settings(cx).clone).folder_of(&unfound.repository);
        let url = unfound.item.url.clone();
        let error = (unfound.error.clone()).or(to.as_ref().err().cloned());
        let theme = cx.theme();
        v_flex()
            .items_start()
            .gap_1()
            .text_xs()
            .child(format!(
                "{} is in no folder opened here",
                unfound.repository
            ))
            .children(error.map(|error| div().text_color(theme.danger).child(error)))
            .children(to.ok().map(|to| {
                Button::new("clone-unfound")
                    .primary()
                    .xsmall()
                    .loading(unfound.cloning)
                    .label(format!("Clone to {}", crate::start::home_relative(&to)))
                    .debug_selector(|| "clone-unfound".into())
                    .on_click(cx.listener(|this, _, window, cx| this.clone_unfound(window, cx)))
            }))
            .child(
                Button::new("open-unfound")
                    .outline()
                    .xsmall()
                    .label("Open in Browser")
                    .debug_selector(|| "open-unfound".into())
                    .on_click(move |_, _, cx| cx.open_url(&url)),
            )
    }

    /// Clones the repository of the pull request no folder was found for (REVIEW-11), then
    /// opens it.
    pub fn clone_unfound(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let unfound = (self.pull_list.as_mut()).and_then(|list| list.for_you.unfound.as_mut());
        let Some(unfound) = unfound.filter(|unfound| !unfound.cloning) else {
            return;
        };
        (unfound.cloning, unfound.error) = (true, None);
        let (repository, item) = (unfound.repository.clone(), unfound.item.clone());
        let cloned = crate::links::clone(&repository, cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let cloned = cloned.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Another may have been chosen since, which is not to be covered.
                let Some(list) = this.pull_list.as_mut() else {
                    return;
                };
                let waited = (list.for_you.unfound.as_mut()).filter(|unfound| {
                    unfound.item.number == item.number && unfound.repository.same(&repository)
                });
                let Some(unfound) = waited else { return };
                match cloned {
                    Ok(repo) => {
                        list.for_you.unfound = None;
                        let result = this.open_request_of(repo, repository, item, window, cx);
                        this.list_failed(result, cx);
                    }
                    Err(error) => (unfound.cloning, unfound.error) = (false, Some(error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows `item` of `repository` from the work tree `repo`, as [`Self::open_listed`] does.
    fn open_request_of(
        &mut self,
        repo: Repo,
        repository: Repository,
        item: Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let shown = crate::diff::last_shown(repo.root(), &repository, item.number, cx);
        let (pull, base) = match shown {
            Some((pull, base)) => (pull, Some(base)),
            None => {
                let mut pull = PullRequest::unread(repository, item.number);
                pull.title = item.title;
                pull.author = item.author;
                pull.draft = item.draft;
                (pull, None)
            }
        };
        self.start_pull(repo, pull, base, window, cx)?;
        Ok(())
    }

    /// The numbers of the listed repository's pull requests being read in this window's tabs,
    /// and of the one shown in the focused pane.
    pub fn listed_shown(&self, cx: &App) -> (Vec<u64>, Option<u64>) {
        let Some(list) = &self.pull_list else {
            return (Vec::new(), None);
        };
        let here = |r: &Repository| (list.repository.as_ref()).is_none_or(|listed| listed.same(r));
        let (reading, shown) = self.pulls_in_tabs(cx);
        (
            (reading.into_iter())
                .filter_map(|(r, number)| here(&r).then_some(number))
                .collect(),
            shown.and_then(|(r, number)| here(&r).then_some(number)),
        )
    }

    /// The pull requests being read in this window's tabs, and the one shown in the focused
    /// pane.
    fn pulls_in_tabs(&self, cx: &App) -> (Vec<Numbered>, Option<Numbered>) {
        // Which it is, and whether it is being read.
        let of = |view: &crate::workspace::View| {
            let diff = view.diff()?.read(cx);
            let pull = diff.pull.as_ref()?;
            Some(((pull.repository.clone(), pull.number), diff.pr.refreshing))
        };
        let reading = (self.tabs().filter_map(|tab| of(&tab.view)))
            .filter_map(|(pull, reading)| reading.then_some(pull))
            .collect();
        (reading, self.active_view().and_then(of).map(|(p, _)| p))
    }

    /// Shows why the list could not do what was asked.
    fn list_failed(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        if let (Err(error), Some(list)) = (result, self.pull_list.as_mut()) {
            list.error = Some(error);
            cx.notify();
        }
    }

    /// Gives the list the keys, in front in the side panel: its search box on the searched
    /// tabs, else its rows.
    pub fn focus_pull_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pull_list.is_some() {
            self.show_side_tab(crate::workspace::SideTab::PullRequests, cx);
        }
        let Some(list) = self.pull_list.as_ref().filter(|l| l.listing()) else {
            return;
        };
        match (list.tab, list.search.as_ref()) {
            (ListTab::Pulls | ListTab::Issues, Some(search)) => {
                search.input.update(cx, |input, cx| input.focus(window, cx))
            }
            _ => window.focus(&list.focus, cx),
        }
    }

    /// Moves the list's cursor `by` rows, stopping at the ends, and gives the rows the keys;
    /// with no cursor yet it goes to the first row. Up from the first row goes to the search
    /// box, on the tabs that have one, and down from the last reads more results when GitHub
    /// has them.
    pub fn list_move(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut().filter(|l| l.listing()) else {
            return;
        };
        let count = list.rows().len();
        let searched = list.tab.searched();
        // For You's rows have the keys from the start: only up leaves them for its box.
        let typed = list.typed().filter(|_| searched || by < 0).cloned();
        let more = (list.search.as_ref()).is_some_and(|s| searched && s.next.is_some());
        if more && by > 0 && list.cursor == Some(count.saturating_sub(1)) {
            self.load_more_items(cx);
            return;
        }
        let at = match list.cursor {
            _ if count == 0 => None,
            Some(0) if by < 0 && typed.is_some() => None,
            Some(at) => Some((at.min(count - 1) as isize + by).clamp(0, count as isize - 1)),
            None => Some(0),
        };
        list.cursor = at.map(|at| at as usize);
        if list.cursor.is_some() {
            list.reveal.set(true);
            window.focus(&list.focus, cx);
        } else if let Some(typed) = typed {
            typed.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    /// Opens the row at the list's cursor: a pull request in the focused pane, an issue in
    /// the panel.
    pub fn list_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_ref() else {
            return;
        };
        if crate::chrome::on_button(&list.focus, window) || !list.listing() {
            return cx.propagate();
        }
        match list.cursor.and_then(|at| list.rows().get(at).copied()) {
            Some(Listed::Pull(number)) => {
                let result = self.open_listed(number, window, cx);
                self.list_failed(result, cx);
            }
            Some(Listed::Issue(number)) => self.open_issue(number, window, cx),
            Some(Listed::Request(at)) => self.open_request(at, window, cx),
            Some(Listed::Notice(at)) => self.open_notice(at, window, cx),
            Some(Listed::Run(id)) => {
                let result = self.open_listed_run(id, window, cx);
                self.list_failed(result, cx);
            }
            None => {}
        }
    }

    /// Escape in the list: back from an issue, or a new one or pull request, to the list, else
    /// to the focused pane. A list of what to add to the issue goes first.
    pub fn list_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pull_list.as_ref().is_some_and(|l| l.writing_issue) {
            self.leave_new_issue(window, cx);
        } else if self.pull_list.as_ref().is_some_and(|l| l.creating) {
            self.leave_new_pull(window, cx);
        } else if self.pull_list.as_ref().is_some_and(|l| l.issue.is_some()) {
            if !self.hide_issue_picker(cx) {
                self.close_issue(window, cx);
            }
        } else {
            self.focus_pane(0, window, cx);
        }
    }

    /// The panel listing pull requests, while they are listed.
    pub(crate) fn pull_list_panel(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let list = self.pull_list.as_ref()?;
        let list_repository = &list.repository;
        let focused = list.focus.is_focused(window);
        let cursor_at = |at: usize| focused && list.cursor == Some(at);
        let reveal =
            |at: usize| cursor_at(at).then(|| reveal_row(list.reveal.clone(), list.scroll.clone()));
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let (segment_bg, segment_border, fg) = (theme.muted, theme.border, theme.foreground);
        let name = list.repository.as_ref().map_or_else(
            || "Pull requests".to_string(),
            |repository| repository.to_string(),
        );
        let github = (list.repository.as_ref()).is_none_or(|r| r.host == github::GITHUB);
        // The list on GitHub, for when it cannot be read here.
        let page = |issues: bool| {
            let list = if issues { "issues" } else { "pulls" };
            (list_repository.as_ref()).map(|repository| format!("{}/{list}", repository.url()))
        };
        let header = h_flex()
            .gap_2()
            .text_sm()
            .child(
                Icon::from(IconName::GitPullRequest)
                    .small()
                    .text_color(muted),
            )
            .child(div().flex_1().min_w_0().truncate().child(name))
            .children(github.then(|| crate::account::chip(cx)).flatten())
            .child(
                h_flex()
                    .gap_1()
                    .child({
                        // The issues tab's makes an issue.
                        let issues = list.tab == ListTab::Issues;
                        let button = Button::new("new-pull")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Plus)
                            .tooltip(if issues {
                                "Open a new issue"
                            } else {
                                "Open a pull request from the branch checked out"
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let started = match issues {
                                    true => this.start_new_issue(window, cx),
                                    false => this.start_new_pull(window, cx),
                                };
                                if let Err(error) = started {
                                    this.tell(error, cx);
                                }
                            }));
                        div().debug_selector(|| "list-new".into()).child(button)
                    })
                    .child(
                        Button::new("refresh-pulls")
                            .debug_selector(|| "refresh-pulls".into())
                            .ghost()
                            .xsmall()
                            .icon(IconName::RefreshCw)
                            .loading(list.loading)
                            .tooltip("Read the lists again")
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Err(error) = this.refresh_listed(window, cx) {
                                    this.tell(error, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("close-pulls")
                            .ghost()
                            .xsmall()
                            .icon(IconName::X)
                            .tooltip("Close the list")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.close_pull_list(window, cx)),
                            ),
                    ),
            );
        let (reading, shown) = self.listed_shown(cx);
        // Narrow, the long one would cut the others short.
        let width = self.fitted_widths(self.side_width, window).1;
        let all = match px(width) < window.rem_size() * NARROW_TABS {
            true => "Pulls",
            false => "All pull requests",
        };
        // A segmented control: the tabs in one rounded track.
        let tabs = h_flex()
            .p(px(2.))
            .gap(px(2.))
            .rounded_md()
            .border_1()
            .border_color(segment_border)
            .text_xs()
            .children(
                [
                    (ListTab::Yours, "tab-yours", "Yours"),
                    (ListTab::ForYou, "tab-for-you", "For You"),
                    (ListTab::Pulls, "tab-pulls", all),
                    (ListTab::Issues, "tab-issues", "Issues"),
                    (ListTab::Runs, "tab-runs", "Runs"),
                ]
                .map(|(tab, id, label)| {
                    // The chosen one is filled, the others muted until the mouse is over them.
                    let chosen = list.tab == tab;
                    div()
                        .id(id)
                        .flex_auto()
                        .min_w_0()
                        .truncate()
                        .debug_selector(move || id.into())
                        .py(px(3.))
                        .rounded_sm()
                        .text_center()
                        .cursor_pointer()
                        .when(chosen, |d| d.bg(segment_bg).text_color(fg).font_semibold())
                        .when(!chosen, |d| {
                            d.text_color(muted).hover(move |d| d.text_color(fg))
                        })
                        .child(label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set_list_tab(tab, window, cx)
                        }))
                }),
            );
        let mut body = v_flex().gap_2();
        let searched = list.tab.searched();
        let yours = list.tab == ListTab::Yours;
        let empty = list.lists.groups().iter().all(|pulls| pulls.is_empty());
        if yours && empty && list.error.is_none() {
            // Said once, in place of under each heading.
            body = body.child(
                v_flex()
                    .debug_selector(|| "no-pulls".into())
                    .items_center()
                    .gap_2()
                    .py_4()
                    .text_xs()
                    .text_color(muted)
                    .map(|d| match list.loading {
                        true => d.child(crate::busy::placeholder("pulls-reading", 6)),
                        false => d
                            .child(
                                div()
                                    .text_center()
                                    .child("No open pull request is yours or asks for your review"),
                            )
                            .child(
                                Button::new("all-pulls")
                                    .outline()
                                    .small()
                                    .icon(IconName::GitPullRequest)
                                    .label("All pull requests")
                                    .debug_selector(|| "all-pulls".into())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.set_list_tab(ListTab::Pulls, window, cx)
                                    })),
                            ),
                    }),
            );
        }
        // Each heading, its key, and what it says with none; without one it is left out then.
        let headings = [
            (
                "Review requested",
                "requested",
                Some("No open pull request asks for your review"),
            ),
            ("Pushed since your review", "pushed", None),
            ("Mine", "mine", Some("You have no open pull request here")),
            (
                "Recently viewed",
                "recent",
                Some("Those you open are listed here"),
            ),
        ];
        let sections = (headings.into_iter().zip(list.lists.groups()))
            .filter(|((_, _, none), pulls)| none.is_some() || !pulls.is_empty())
            .filter(|_| yours && !empty);
        if let (true, Some(search)) = (searched, &list.search) {
            let issues = list.tab == ListTab::Issues;
            let states = crate::chrome::group(cx).children(
                [
                    (Open::Open, "state-open", "Open"),
                    (Open::Closed, "state-closed", "Closed"),
                    (Open::All, "state-all", "All"),
                ]
                .map(|(open, id, label)| {
                    Button::new(id)
                        .ghost()
                        .xsmall()
                        .label(label)
                        .selected(search.open == open)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set_list_open(open, window, cx)
                        }))
                }),
            );
            let typed = search.input.read(cx).value().to_string();
            let has = |term: &str| format!(" {typed} ").contains(&format!(" {term} "));
            let filters = h_flex()
                .gap_1()
                .child(
                    Button::new("filter-author")
                        .outline()
                        .xsmall()
                        .label("Author")
                        .debug_selector(|| "filter-author".into())
                        .tooltip("Search by author: type a login, or @me")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.filter_by_author(window, cx)),
                        ),
                )
                .child(
                    Button::new("filter-label")
                        .outline()
                        .xsmall()
                        .label("Label")
                        .debug_selector(|| "filter-label".into())
                        .selected(search.picking)
                        .tooltip("Search by label")
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_label_filter(cx))),
                )
                .child(
                    Button::new("filter-assigned")
                        .outline()
                        .xsmall()
                        .label("Assigned")
                        .debug_selector(|| "filter-assigned".into())
                        .selected(has("assignee:@me"))
                        .tooltip("Search those assigned to you")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.filter_search("assignee:@me", window, cx)
                        })),
                )
                .when(!issues, |d| {
                    d.child(
                        Button::new("filter-draft")
                            .outline()
                            .xsmall()
                            .label("Draft")
                            .debug_selector(|| "filter-draft".into())
                            .selected(has("draft:true"))
                            .tooltip("Search drafts only")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.filter_search("draft:true", window, cx)
                            })),
                    )
                });
            let picker = search.picking.then(|| {
                let note = |text: String, color| div().text_xs().text_color(color).child(text);
                match &search.labels {
                    None => note("reading labels...".into(), muted).into_any_element(),
                    Some(Err(error)) => note(error.clone(), danger).into_any_element(),
                    Some(Ok(labels)) if labels.is_empty() => {
                        note("the repository has no labels".into(), muted).into_any_element()
                    }
                    Some(Ok(_)) => {
                        let left = search.labels_left(cx);
                        let none =
                            (left.is_empty()).then(|| note("no label matches".into(), muted));
                        let labels = left.into_iter().enumerate().map(|(at, label)| {
                            let term = label_term(&label.name);
                            crate::chrome::label(label.name.clone(), &label.color, cx)
                                .id(("filter-by-label", at))
                                .debug_selector(move || format!("filter-by-label-{at}"))
                                .cursor_pointer()
                                .hover(|d| d.opacity(0.8))
                                .when(has(&term), |d| {
                                    d.child(Icon::from(IconName::Check).xsmall())
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.filter_search(&term, window, cx)
                                }))
                        });
                        let labels = h_flex()
                            .id("labels-to-filter-by")
                            .max_h(px(200.))
                            .overflow_y_scroll()
                            .flex_wrap()
                            .gap_1()
                            .children(labels)
                            .children(none);
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .debug_selector(|| "label-typed".into())
                                    .child(Input::new(&search.label_typed).xsmall()),
                            )
                            .child(labels)
                            .into_any_element()
                    }
                }
            });
            let term = typed.split_whitespace().find(|word| sorts(word));
            let term = term.unwrap_or_default().to_ascii_lowercase();
            let sorted = SORTS.iter().find(|(_, of)| *of == term);
            let view = cx.entity().downgrade();
            let sort = Button::new("sort-search")
                .debug_selector(|| "sort-search".into())
                .outline()
                .xsmall()
                .icon(IconName::ArrowDownUp)
                .label(sorted.map_or("Sorted", |(name, _)| name))
                .tooltip("Order the results")
                .dropdown_menu(move |menu, _, _| {
                    SORTS.iter().fold(menu, |menu, (name, of)| {
                        let view = view.clone();
                        let item = PopupMenuItem::new(*name).checked(*of == term);
                        menu.item(item.on_click(move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| this.sort_search(of, window, cx));
                        }))
                    })
                });
            let layers: Vec<Layer> = (search.items.iter())
                .map(|item| Layer::of(None, item))
                .collect();
            let rows = search.items.iter().enumerate().map(|(at, item)| {
                let number = item.number;
                let below = stacked_on(&layers, at);
                let (icon, color) = item_icon(item, issues, cx);
                let mark = (!issues && shown != Some(number))
                    .then_some(list.repository.as_ref())
                    .flatten()
                    .filter(|repository| unseen(repository, number, &item.updated_at, cx))
                    .map(|_| unseen_mark(number, cx));
                let details =
                    item_details(mark, format!("#{number}"), author(item), item, below, cx);
                entry(
                    (if issues { "issue" } else { "item" }, number as usize),
                    icon,
                    color,
                    item.title.clone(),
                    &item.updated_at,
                    details,
                    !issues && shown == Some(number),
                    !issues && reading.contains(&number),
                    cursor_at(at),
                    cx,
                )
                .children(below.and_then(|below| stack_line(below, number, cx)))
                .children(reveal(at))
                .on_click(cx.listener(move |this, _, window, cx| {
                    // A pull request opens in a pane; an issue in this panel.
                    if issues {
                        this.open_issue(number, window, cx);
                    } else {
                        let result = this.open_listed(number, window, cx);
                        this.list_failed(result, cx);
                    }
                }))
            });
            body = body
                .child(
                    h_flex()
                        .flex_wrap()
                        .justify_between()
                        .gap_1()
                        .child(states)
                        .child(filters),
                )
                .children(picker)
                .child(
                    div().key_context(crate::PULL_SEARCH_CONTEXT).child(
                        Input::new(&search.input)
                            .small()
                            .cleanable(true)
                            .prefix(Icon::from(IconName::Search).xsmall().text_color(muted)),
                    ),
                )
                .children((search.error.as_ref()).map(|error| {
                    crate::sign_in::error_line("search-sign-in", error, page(issues), cx)
                }))
                .child(
                    h_flex()
                        .justify_between()
                        .text_xs()
                        .text_color(muted)
                        .child(if search.searching {
                            "searching...".to_string()
                        } else if search.error.is_some() {
                            String::new()
                        } else if search.items.is_empty() {
                            none_found(issues, search.open, &typed)
                        } else {
                            github::results(search.items.len(), search.total)
                        })
                        .children((!search.items.is_empty() || search.searching).then_some(sort)),
                )
                .child(v_flex().gap_0p5().children(rows))
                .when(search.searching && search.items.is_empty(), |d| {
                    d.child(crate::busy::placeholder("search-reading", 6))
                })
                .when(search.next.is_some() && !search.searching, |d| {
                    d.child(
                        Button::new("load-more")
                            .ghost()
                            .small()
                            .w_full()
                            .label("Load more")
                            .loading(search.more)
                            .tooltip(format!("The next {ITEM_LIMIT} results"))
                            .on_click(cx.listener(|this, _, _, cx| this.load_more_items(cx))),
                    )
                });
        }
        if list.tab == ListTab::ForYou {
            let for_you = &list.for_you;
            let searching = !for_you.search.is_empty();
            let (reading, shown) = self.pulls_in_tabs(cx);
            let layers: Vec<Layer> = (for_you.requests.iter())
                .map(|(repository, item)| Layer::of(Some(repository), item))
                .collect();
            let rows = (for_you.requests.iter().enumerate()).map(|(at, (repository, item))| {
                let below = stacked_on(&layers, at);
                let is = |(r, number): &Numbered| *number == item.number && r.same(repository);
                let (icon, color) = item_icon(item, false, cx);
                let shown = shown.as_ref().is_some_and(is);
                let changed = unseen(repository, item.number, &item.updated_at, cx);
                let mark = (changed && !shown).then(|| unseen_mark(item.number, cx));
                let name = format!("{repository}#{}", item.number);
                let by = match (for_you.concern, &item.branches) {
                    (Concern::Opened, Some(branches)) if !searching => Some(branches.head.clone()),
                    _ => author(item),
                };
                let details = item_details(mark, name, by, item, below, cx);
                entry(
                    ("request", at),
                    icon,
                    color,
                    item.title.clone(),
                    &item.updated_at,
                    details,
                    shown,
                    reading.iter().any(is),
                    cursor_at(at),
                    cx,
                )
                .children(below.and_then(|below| stack_line(below, item.number, cx)))
                .children(reveal(at))
                .on_click(cx.listener(move |this, _, window, cx| this.open_request(at, window, cx)))
            });
            let status = match (for_you.requests.is_empty(), for_you.loading) {
                (_, true) if searching => Some("searching...".to_string()),
                (true, true) => None,
                (true, false) if for_you.error.is_none() => Some(for_you.none_found().to_string()),
                (true, false) => None,
                (false, _) => Some(github::results(for_you.requests.len(), for_you.total)),
            };
            let inbox = list.inbox.shown;
            let choices =
                [
                    (Concern::Review, "concern-review", "To review"),
                    (Concern::Reviewed, "concern-reviewed", "Reviewed"),
                    (Concern::Opened, "concern-opened", "Created"),
                    (Concern::Assigned, "concern-assigned", "Assigned"),
                    (Concern::Mentioned, "concern-mentioned", "Mentioned"),
                ]
                .map(|(concern, id, label)| {
                    Button::new(id)
                        .xsmall()
                        .map(
                            |b| match for_you.concern == concern && !inbox && !searching {
                                true => b.secondary().border_1().selected(true),
                                false => b.outline(),
                            },
                        )
                        .label(label)
                        .debug_selector(move || id.into())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set_concern(concern, window, cx)
                        }))
                });
            let choices = h_flex().flex_wrap().gap_1().children(choices).child(
                Button::new("show-inbox")
                    .xsmall()
                    .map(|b| match inbox {
                        true => b.secondary().border_1().selected(true),
                        false => b.outline(),
                    })
                    .label(list.inbox.label())
                    .tooltip("Your unread notifications on GitHub")
                    .debug_selector(|| "show-inbox".into())
                    .on_click(cx.listener(|this, _, window, cx| this.show_inbox(window, cx))),
            );
            body = body
                .children(self.draw_search(list, cx))
                .child(choices.children(self.draw_kept(list, cx)));
            if inbox {
                body = body.child(self.draw_inbox(list, cursor_at, reveal, cx));
            } else {
                body = body
                    .children((for_you.error.as_ref()).map(|error| {
                        let page = Some(for_you.page());
                        crate::sign_in::error_line("for-you-sign-in", error, page, cx)
                    }))
                    .children(
                        (for_you.unfound.as_ref()).map(|unfound| self.draw_unfound(unfound, cx)),
                    )
                    .children(status.map(|status| div().text_xs().text_color(muted).child(status)))
                    .when(for_you.requests.is_empty() && for_you.loading, |d| {
                        d.child(crate::busy::placeholder("requests-reading", 6))
                    })
                    .child(v_flex().gap_0p5().children(rows));
            }
        }
        if list.tab == ListTab::Runs {
            body = body.child(self.draw_runs(list, cursor_at, reveal, cx));
        }
        let mut first = 0;
        for ((heading, key, none), pulls) in sections {
            let layers: Vec<Layer> = (pulls.iter())
                .map(|pull| Layer {
                    repository: None,
                    // One merged or closed is not what another waits for.
                    branches: (pull.branches.as_ref())
                        .filter(|_| pull.state == Some(PullState::Open)),
                    number: pull.number,
                })
                .collect();
            let rows = (pulls.iter().enumerate().zip(first..)).map(|((index, pull), at)| {
                let below = stacked_on(&layers, index);
                let number = pull.number;
                // Until they are read, the recently viewed have no state: their icon is muted.
                let (icon, color) = match (pull.state, key) {
                    (None, "recent") if !pull.draft => (IconName::GitPullRequest, muted),
                    (state, _) => {
                        crate::chrome::pull_icon(state.unwrap_or(PullState::Open), pull.draft, cx)
                    }
                };
                let changed = (list.repository.as_ref())
                    .is_some_and(|r| unseen(r, number, &pull.updated_at, cx));
                let mark = (changed && shown != Some(number)).then(|| unseen_mark(number, cx));
                let details =
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .children(mark)
                        .child(div().flex_none().child(format!("#{number}")))
                        .child(
                            // The viewer's own are told apart by their branches.
                            div().flex_1().min_w_0().truncate().children(
                                match (&pull.branches, key) {
                                    (Some(branches), "mine") => Some(branches.head.clone()),
                                    _ => (pull.author.as_deref())
                                        .map(|a| crate::chrome::login(a).to_owned()),
                                },
                            ),
                        )
                        .children(below.and_then(stacked_text))
                        .when(pull.draft, |d| d.child(crate::chrome::chip("draft", muted)))
                        .child(marks(
                            pull.conflicts,
                            pull.comments,
                            pull.stack,
                            pull.reviews,
                            pull.checks_state.as_deref(),
                            pull.lines,
                            cx,
                        ));
                entry(
                    (key, number as usize),
                    icon,
                    color,
                    pull.title.clone(),
                    &pull.updated_at,
                    details,
                    shown == Some(number),
                    reading.contains(&number),
                    cursor_at(at),
                    cx,
                )
                .children(below.and_then(|below| stack_line(below, number, cx)))
                .children(reveal(at))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let result = this.open_listed(number, window, cx);
                    this.list_failed(result, cx);
                }))
            });
            let count = pulls.len();
            first += count;
            // The error over the lists says why these are empty.
            if count == 0 && list.error.is_some() {
                continue;
            }
            body = body.child(
                v_flex()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_2()
                            .px_2()
                            .pb_0p5()
                            .text_xs()
                            .text_color(muted)
                            .child(heading)
                            .child(
                                div()
                                    .text_color(muted.opacity(0.7))
                                    .child(count.to_string()),
                            ),
                    )
                    .children(rows)
                    .when(pulls.is_empty(), |d| {
                        d.child(
                            (div().px_2().text_xs())
                                .text_color(muted.opacity(0.7))
                                .children(none),
                        )
                    }),
            );
        }
        let panel = v_flex()
            .id("pull-list")
            .track_focus(&list.focus)
            .key_context({
                let mut keys = gpui::KeyContext::default();
                keys.add(crate::PULL_LIST_CONTEXT);
                // Letters are keys only while no box in it is typed in.
                if crate::settings::settings(cx).vim && focused {
                    keys.add(crate::vim::LIST_CONTEXT);
                }
                if focused && list.tab == ListTab::ForYou && list.inbox.shown && list.listing() {
                    keys.add(crate::INBOX_CONTEXT);
                }
                keys
            })
            .on_action(
                cx.listener(|this, _: &crate::FinishNotice, _, cx| this.finish_notice_at_keys(cx)),
            )
            .on_action(
                cx.listener(|this, _: &crate::SelectNext, window, cx| {
                    this.list_move(1, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &crate::SelectPrevious, window, cx| {
                this.list_move(-1, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::vim::FileStart, window, cx| {
                this.list_move(isize::MIN / 2, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::vim::FileEnd, window, cx| {
                this.list_move(isize::MAX / 2, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::Confirm, window, cx| this.list_confirm(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &crate::Cancel, window, cx| this.list_cancel(window, cx)),
            )
            .flex_shrink(1.)
            .min_h_0();
        let issue = (list.issue.as_ref()).filter(|_| !list.writing_issue && !list.creating);
        if let Some(shown) = issue {
            let shows = self.issue_panel(shown, false, cx);
            let page = div()
                .id("pull-list-issue")
                .flex_shrink(1.)
                .min_h_0()
                .track_scroll(&shown.scroll)
                .overflow_y_scroll()
                .p_3()
                .child(shows.page);
            return Some(panel.child(page).children(shows.foot).into_any_element());
        }
        let panel = (panel.track_scroll(&list.scroll).overflow_y_scroll())
            .gap_2()
            .p_3();
        if list.writing_issue {
            let root = list.repo.root().to_path_buf();
            return Some(
                panel
                    .child(self.new_issue_panel(&root, cx))
                    .into_any_element(),
            );
        }
        if list.creating {
            let root = list.repo.root().to_path_buf();
            return Some(
                panel
                    .child(self.new_pull_panel(&root, cx))
                    .into_any_element(),
            );
        }
        Some(
            panel
                .child(header)
                .child(tabs)
                .children(list.error_over().map(|error| {
                    crate::sign_in::error_line("list-sign-in", error, page(false), cx)
                }))
                .child(body)
                .into_any_element(),
        )
    }
}

/// A row of the lists, by which one is stacked on another.
struct Layer<'a> {
    /// None when all are of one.
    repository: Option<&'a Repository>,
    branches: Option<&'a github::Branches>,
    number: u64,
}

impl<'a> Layer<'a> {
    fn of(repository: Option<&'a Repository>, item: &'a Item) -> Layer<'a> {
        Layer {
            repository,
            // One merged or closed is not what another waits for.
            branches: item.branches.as_ref().filter(|_| item.state == "open"),
            number: item.number,
        }
    }
}

/// The listed pull request that another is stacked on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Below {
    /// In the next row.
    Next,
    /// Elsewhere in the list, by its number.
    Listed(u64),
}

/// What the pull request at `at` of `rows` is stacked on, when that is listed too.
fn stacked_on(rows: &[Layer], at: usize) -> Option<Below> {
    let of = rows[at].branches?;
    let found = rows.iter().position(|row| {
        row.branches.is_some_and(|branches| of.on(branches))
            && match (rows[at].repository, row.repository) {
                (Some(a), Some(b)) => a.same(b),
                _ => true,
            }
    })?;
    Some(match found == at + 1 {
        true => Below::Next,
        false => Below::Listed(rows[found].number),
    })
}

/// Says in a row what it is stacked on, when no [`stack_line`] does.
fn stacked_text(below: Below) -> Option<impl IntoElement> {
    let Below::Listed(number) = below else {
        return None;
    };
    Some(div().flex_none().child(format!("on #{number}")))
}

/// The line from the icon of pull request `number` to that of the next row, which it is on.
fn stack_line(below: Below, number: u64, cx: &App) -> Option<impl IntoElement + use<>> {
    (below == Below::Next).then(|| {
        div()
            .debug_selector(move || format!("stack-line-{number}"))
            .absolute()
            .left(px(13.))
            .top(px(22.))
            .bottom(px(-8.))
            .w(px(1.))
            .bg(cx.theme().muted_foreground.opacity(0.5))
    })
}

/// The row of `item`, a pull request of `repository`, outside the list.
pub(crate) fn request_row(
    id: impl Into<gpui::ElementId>,
    repository: &Repository,
    item: &Item,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let (icon, color) = item_icon(item, false, cx);
    let changed = unseen(repository, item.number, &item.updated_at, cx);
    let mark = changed.then(|| unseen_mark(item.number, cx));
    let name = format!("{repository}#{}", item.number);
    let details = item_details(mark, name, author(item), item, None, cx);
    let (title, updated) = (item.title.clone(), &item.updated_at);
    entry(
        id, icon, color, title, updated, details, false, false, false, cx,
    )
}

/// The login of who opened `item`.
fn author(item: &Item) -> Option<String> {
    (item.author.as_deref()).map(|author| crate::chrome::login(author).to_owned())
}

/// What the second line of a searched pull request or issue shows, `name` first, then who it is
/// `by`: its author, or for the viewer's own its branch. The chip of one pushed to since the
/// viewer's review takes the room of what matters less.
fn item_details(
    mark: Option<AnyElement>,
    name: String,
    by: Option<String>,
    item: &Item,
    below: Option<Below>,
    cx: &App,
) -> gpui::Div {
    let number = item.number;
    let (name, by, comments, lines) = match item.pushed {
        true => (div().min_w_0().truncate_path().child(name), None, 0, None),
        false => {
            let name = div().flex_none().child(name);
            (name, by, item.comments, item.lines)
        }
    };
    h_flex()
        .flex_1()
        .min_w_0()
        .gap_2()
        .children(mark)
        .child(name)
        .when(item.pushed, |d| {
            let chip = crate::chrome::chip("pushed since your review", cx.theme().primary);
            d.child(chip.debug_selector(move || format!("pushed-{number}")))
        })
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .overflow_hidden()
                .children(by.map(|by| div().min_w_0().truncate().child(by)))
                .when(!item.labels.is_empty(), |d| {
                    let labels = item.labels.iter().enumerate().map(|(i, name)| {
                        let color = item.label_colors.get(i).cloned().unwrap_or_default();
                        (name.clone(), color)
                    });
                    d.child(crate::chrome::labels(labels.collect(), cx))
                }),
        )
        .children(below.and_then(stacked_text))
        .child(marks(
            item.conflicts,
            comments,
            item.stack,
            item.reviews,
            item.checks_state.as_deref(),
            lines,
            cx,
        ))
}

/// How a listed pull request or issue stands, at the right end of its row's second line: whether
/// it conflicts, its comments, its place in a stack, its reviews, its checks, and its lines.
fn marks(
    conflicts: bool,
    comments: u64,
    stack: Option<github::StackPlace>,
    reviews: github::Reviews,
    checks: Option<&str>,
    lines: Option<(u64, u64)>,
    cx: &App,
) -> gpui::Div {
    let theme = cx.theme();
    h_flex()
        .flex_none()
        .gap_2()
        .when(conflicts, |d| {
            d.child(crate::chrome::chip("conflicts", theme.red))
        })
        .when(comments > 0, |d| {
            d.child(
                h_flex()
                    .gap_0p5()
                    .child(Icon::from(IconName::MessageSquare).xsmall())
                    .child(comments.to_string()),
            )
        })
        .children(crate::chrome::stack_mark(stack, cx))
        .children(crate::chrome::review_counts(reviews, cx))
        .children(crate::chrome::checks_mark(checks, cx))
        .children(lines.map(|(added, deleted)| crate::chrome::line_counts(added, deleted, cx)))
}

/// A search result's icon and its color, by its kind and state.
fn item_icon(item: &Item, issue: bool, cx: &App) -> (IconName, gpui::Hsla) {
    let theme = cx.theme();
    match (issue, item.state.as_str(), item.draft) {
        (true, state, _) => {
            crate::chrome::issue_icon(state != "closed", item.state_reason.as_deref(), cx)
        }
        (false, "merged", _) => (IconName::GitMerge, theme.info),
        (false, "closed", _) => (IconName::GitPullRequestClosed, theme.red),
        (false, _, true) => (IconName::GitPullRequestDraft, theme.muted_foreground),
        (false, _, false) => (IconName::GitPullRequest, theme.success),
    }
}

/// A row of the list: an icon, then the title, with how long ago it was `updated` at the right,
/// over a muted line of details; filled under the mouse, and while `selected`; its icon a
/// spinner while it is `reading`; ringed while the keys are `at_cursor`.
#[allow(clippy::too_many_arguments)]
fn entry(
    id: impl Into<gpui::ElementId>,
    icon: IconName,
    color: gpui::Hsla,
    title: String,
    updated: &str,
    details: impl IntoElement,
    selected: bool,
    reading: bool,
    at_cursor: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let theme = cx.theme();
    let (hover, active, muted) = (theme.list_hover, theme.list_active, theme.muted_foreground);
    let ring = theme.ring;
    let age = crate::chrome::since(updated, jiff::Timestamp::now()).map(|age| {
        let when = format!("Updated {}", crate::chrome::moment(updated));
        div()
            .id("updated")
            .flex_none()
            .text_xs()
            .text_color(muted)
            .child(age)
            .tooltip(move |window, cx| {
                gpui::component::tooltip::Tooltip::new(when.clone()).build(window, cx)
            })
    });
    h_flex()
        .id(id)
        .relative()
        .w_full()
        .items_start()
        .gap_2()
        .px_2()
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(gpui::transparent_black())
        .cursor_pointer()
        .hover(move |d| d.bg(hover))
        .when(selected, |d| d.bg(active))
        .when(at_cursor, |d| d.border_color(ring))
        .child(
            div().pt(px(3.)).child(match reading {
                true => Spinner::new().xsmall().color(muted).into_any_element(),
                false => Icon::from(icon)
                    .xsmall()
                    .text_color(color)
                    .into_any_element(),
            }),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    h_flex()
                        .min_w_0()
                        .gap_2()
                        .child(crate::chrome::title_line(&title, cx))
                        .children(age),
                )
                .child(
                    h_flex()
                        .min_w_0()
                        .gap_2()
                        .text_xs()
                        .text_color(muted)
                        .child(details),
                ),
        )
}

/// Drawn over the row at the cursor: once `reveal` asks, scrolls the list (`scroll`) the least
/// that shows the row whole.
fn reveal_row(reveal: Rc<Cell<bool>>, scroll: ScrollHandle) -> impl IntoElement {
    gpui::canvas(
        move |row, window, cx| {
            if !reveal.replace(false) {
                return;
            }
            // The list's bounds are this frame's: they are set before its rows are placed. The
            // row stays clear of its padding.
            let (shown, margin) = (scroll.bounds(), px(12.));
            let mut offset = scroll.offset();
            if row.top() < shown.top() + margin {
                offset.y += shown.top() + margin - row.top();
            } else if row.bottom() > shown.bottom() - margin {
                offset.y -= row.bottom() - (shown.bottom() - margin);
            } else {
                return;
            }
            scroll.set_offset(offset);
            // Asked for while drawing, it would not be drawn again.
            window.defer(cx, |window, _| window.refresh());
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

/// A search result's line: `#N TITLE (AUTHOR)`, then its labels in brackets, its comment
/// count, and `closed`, `merged`, or `draft` when so.
pub fn item_label(item: &Item) -> String {
    item.line()
}

/// A pull request's line in the list: `#N TITLE (AUTHOR)`, with its reviews, checks, and
/// `draft` marked.
pub fn row_label(pull: &PullSummary) -> String {
    pull.line()
}

/// Whether search `id` was replaced by another, or its list closed.
fn stale(this: &Workspace, id: u64) -> bool {
    (this.pull_list.as_ref())
        .and_then(|l| l.search.as_ref())
        .is_none_or(|s| s.id != id)
}

/// A new id for a read of the list panel: ids are not reused by another list, so an answer
/// for one repository's list is never taken for another's.
pub(crate) fn next_read() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}
