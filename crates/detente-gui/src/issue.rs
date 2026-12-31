//! An issue read in the list panel (REVIEW-1): its description and comments as Markdown, and a
//! box to comment, so it needs no browser.

use detente_core::git::Repo;
use detente_core::github::{
    self, CloseReason, CommentKind, Described, Edited, Event, Hiding, Issue, Reaction, Repository,
    Saved, Task, Texts, TimelineItem, has_marks, same_text,
};
use detente_core::links::Link;
use detente_core::outbox::{self, Sending, Write};
use detente_core::unsent::{CommentEdit, TextsEdit, Unsent};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{Input, InputEvent, InputState, TextareaState};
use gpui::component::{ActiveTheme, Disableable, Sizable, StyledExt, h_flex, v_flex};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Pixels, ScrollHandle, WeakEntity, Window, div,
    prelude::*, px,
};

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::QuoteInNewIssue;
use crate::chrome::Answers as _;
use crate::comments::{self, Act, Comments, Found, Host, Open, Said, flip};
use crate::diff::GitHub;
use crate::edits::{self, MARKED};
use crate::picker::{self, Changes, Choice, PeopleChange, Pick, Picking};
use crate::sign_in;
use crate::workspace::{View, Workspace};

/// The repository an issue is read in, and its number.
type IssueKey = (PathBuf, u64);

/// An issue shown in the list panel, or in a tab.
pub struct ShownIssue {
    pub number: u64,
    /// The work tree its repository is of.
    root: PathBuf,
    repository: Option<Repository>,
    /// Whether the repository is not on disk: the tab then says which it is.
    apart: bool,
    /// What takes the keys back when an edit of a comment closes.
    focus: FocusHandle,
    /// The number of the tab showing it, when one does.
    tab: Option<(u64, WeakEntity<IssueTab>)>,
    /// The issue, once read.
    pub issue: Option<Issue>,
    /// Whether it is being read.
    pub loading: bool,
    /// When it was last read, or could not be.
    read_at: Option<Instant>,
    /// Whether a comment is being posted.
    pub posting: bool,
    /// Why it could not be read, or a comment not posted.
    pub error: Option<String>,
    /// The box a comment is written in.
    pub reply: Entity<TextareaState>,
    /// Whether the issue is being closed, reopened, or labeled.
    pub changing: bool,
    /// What is asked before it is closed.
    pub closing: Option<Closing>,
    /// What was asked of the closing that is being sent, to ask again when it is refused.
    asked: Option<Closing>,
    /// The boxes its title and description are edited in, while they are.
    pub texts: Option<(Entity<InputState>, Entity<TextareaState>)>,
    /// The title and description those boxes opened with: GitHub's may change while they are
    /// open.
    texts_from: Texts,
    /// The list of the labels to add or of who can be assigned, while one is open.
    picking: Option<Picking>,
    /// The changes of labels and assignees to send after the one being sent, while one is.
    people: Option<Changes>,
    /// Counts reads, so a read another one replaced is dropped.
    pub read_id: u64,
    /// Comments posted while it was read: the read may be from before them.
    posted: Vec<TimelineItem>,
    /// The node id of the comment being edited.
    pub editing: Option<String>,
    /// The box it is edited in.
    pub edit: Entity<TextareaState>,
    /// The comment's text as that opened.
    edit_from: String,
    /// The text of an edit whose comment was deleted, to go in the box to comment in.
    give_back: Option<String>,
    /// Whether the edit is being sent.
    pub saving: bool,
    /// The node id of the comment asked about deleting.
    pub deleting: Option<String>,
    /// The node id of the comment whose reactions to choose from are listed.
    pub reacting: Option<String>,
    /// The node id of the comment whose reasons to hide it are listed.
    pub hiding: Option<String>,
    /// Its milestone, links, and notifications (REVIEW-15).
    pub about: Option<Entity<crate::about_card::AboutCard>>,
    /// A comment's node id and why it was not changed, shown under it.
    pub comment_error: Option<(String, String)>,
    /// The comment to go to once it is read, as a link names it.
    wanted: Option<String>,
    /// The comment a link led to.
    led_to: Option<comments::LedTo>,
    /// Where it is scrolled to.
    pub(crate) scroll: ScrollHandle,
}

/// What an issue shows.
pub(crate) struct IssuePage {
    /// What it says, to scroll through.
    pub(crate) page: AnyElement,
    /// Who it is assigned to, its labels, and its details, in a tab with room for them beside it.
    aside: Option<AnyElement>,
    /// The box to comment in, which stays in view under it.
    pub(crate) foot: Option<AnyElement>,
}

/// How old what was read of an issue is when it is read again as it is come back to.
const READ_AGAIN: Duration = Duration::from_secs(60);

/// What is said of the text of an edit whose comment was deleted.
const GIVEN_BACK: &str = "what you wrote is in the box to comment in";

/// Why a change to an issue is not sent.
const CHANGING: &str = "a change to the issue is being sent";

/// What is asked before an issue is closed.
pub enum Closing {
    /// Why.
    Why,
    /// The box for the issue it says the same as.
    Duplicate(Entity<InputState>),
}

/// What an issue is made: closed or open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ending {
    Close(CloseReason),
    /// Closed as saying the same as this one.
    Duplicate(Repository, u64),
    Reopen,
}

impl Ending {
    /// Makes the issue with node id `issue` this.
    fn send(&self, client: &mut github::Client, issue: &str) -> Result<(), String> {
        match self {
            Ending::Close(reason) => client.close_issue(issue, *reason),
            Ending::Duplicate(repository, number) => {
                client.close_as_duplicate(issue, repository, *number)
            }
            Ending::Reopen => client.reopen_issue(issue),
        }
    }
}

impl ShownIssue {
    /// Asks what a refused closing asked, again.
    fn ask_again(&mut self) {
        self.closing = self.closing.take().or(self.asked.take());
    }

    /// Goes to the comment wanted when it was read. Returns whether it was.
    fn go_to_wanted(&mut self) -> bool {
        let comments = self.issue.as_ref().map_or(&[][..], |i| &i.comments[..]);
        let wanted = self.wanted.as_deref();
        let found = wanted.and_then(|wanted| comments::LedTo::find(comments, wanted));
        if found.is_none() {
            return false;
        }
        (self.led_to, self.wanted) = (found, None);
        true
    }

    /// The badge of `name`, an account on the issue's host.
    fn badge(&self, name: &str) -> crate::avatars::Badge {
        let badge = crate::avatars::badge(name);
        match &self.repository {
            Some(repository) => badge.on(&repository.host),
            None => badge,
        }
    }

    /// What is open on its comments.
    fn open_comments(&self) -> Open<'_> {
        Open {
            host: Host::Of(self.root.clone()),
            page: self.issue.as_ref().map_or("", |issue| &issue.url),
            editing: self.editing.as_deref().map(|id| (id, true)),
            edit: &self.edit,
            saving: self.saving,
            deleting: self.deleting.as_deref(),
            reacting: self.reacting.as_deref(),
            hiding: self.hiding.as_deref(),
        }
    }

    /// Comment `id`, or the description when `id` is the issue's, which is only reacted to.
    fn comment(&mut self, id: &str) -> Option<Found<'_>> {
        let issue = self.issue.as_mut()?;
        if issue.id != id {
            return comments::find(&mut issue.comments, id);
        }
        Some(Found {
            kind: CommentKind::Issue,
            body: &mut issue.body,
            reactions: &mut issue.reactions,
            can_edit: false,
            can_delete: false,
            hiding: None,
        })
    }

    /// Its description as another issue quotes it, once it is read.
    fn description(&self) -> Option<QuoteInNewIssue> {
        let issue = self.issue.as_ref()?;
        Some(QuoteInNewIssue {
            root: self.root.clone(),
            repository: self.repository.clone(),
            author: issue.author.clone(),
            url: issue.url.clone(),
            body: issue.body.clone(),
        })
    }

    /// The title and description in the boxes editing them, while they are not what those opened
    /// with nor the issue's.
    fn unsaved_texts(&self, cx: &App) -> Option<Texts> {
        let (written, from) = (self.written_texts(cx)?, &self.texts_from);
        let issue = self.issue.as_ref()?;
        let changed = edits::changed(&written.title, &from.title, &issue.title)
            || edits::changed(&written.body, &from.body, &issue.body);
        changed.then_some(written)
    }

    /// Shows `written`, an edit of `from`, which GitHub has by now, and closes the boxes unless
    /// more was typed in them.
    fn take_saved(&mut self, from: &Texts, written: Texts, cx: &App) {
        let Some(issue) = self.issue.as_mut() else {
            return;
        };
        if !same_text(&written.title, &from.title) {
            issue.title.clone_from(&written.title);
        }
        if !same_text(&written.body, &from.body) {
            issue.body.clone_from(&written.body);
        }
        self.texts_from = written;
        if self.unsaved_texts(cx).is_none() {
            self.texts = None;
        }
    }

    /// The title and description in the boxes editing them.
    fn written_texts(&self, cx: &App) -> Option<Texts> {
        let (title, body) = self.texts.as_ref()?;
        Some(Texts::new(title.read(cx).value(), body.read(cx).value()))
    }

    /// What is written and not sent.
    fn kept(&self, cx: &App) -> Kept {
        let written = match self.issue {
            Some(_) => self.unsaved_texts(cx),
            // Not read yet: what was given back to the boxes stays kept.
            None => self.written_texts(cx),
        };
        let from = self.texts_from.clone();
        let texts = written.map(|written| TextsEdit { from, written });
        Kept {
            reply: self.reply.read(cx).value().to_string(),
            texts,
            edit: self.unsaved_edit(cx),
        }
    }

    /// Whether something about it is being sent.
    fn sending(&self) -> bool {
        self.changing || self.posting || self.saving
    }

    /// Whether a comment is written in its box.
    fn writes_comment(&self, cx: &App) -> bool {
        !self.reply.read(cx).value().trim().is_empty()
    }

    /// Whether something is written and not sent.
    fn unsent(&self, cx: &App) -> bool {
        self.writes_comment(cx)
            || self.unsaved_edit(cx).is_some()
            || self.unsaved_texts(cx).is_some()
    }

    /// The comment being edited and the text in its box, while that is not the comment's.
    fn unsaved_edit(&self, cx: &App) -> Option<CommentEdit> {
        let (id, from) = (self.editing.as_ref()?, &self.edit_from);
        let text = self.edit.read(cx).value().to_string();
        let now = (self.issue.iter())
            .flat_map(|issue| &issue.comments)
            .find(|c| comment_id(c) == Some(id))
            .and_then(TimelineItem::body);
        edits::changed(&text, from, now.unwrap_or(from)).then(|| CommentEdit {
            id: id.clone(),
            from: from.clone(),
            text,
            panel: true,
        })
    }
}

/// A tab showing an issue (WORKSP-3). What it shows is the workspace's, in
/// `Workspace::issue_tabs`.
pub struct IssueTab {
    root: PathBuf,
    number: u64,
    /// Its own number, telling it from another tab of the same issue.
    serial: u64,
    pub(crate) title: String,
    pub(crate) focus: FocusHandle,
    workspace: WeakEntity<Workspace>,
}

impl IssueTab {
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn number(&self) -> u64 {
        self.number
    }

    /// What its issue is kept by.
    fn key(&self) -> IssueKey {
        (self.root.clone(), self.number)
    }
}

/// The widest an issue is drawn in its tab.
const TEXT: Pixels = px(760.);

/// The width of what is beside it, and the narrowest tab with room for both.
const ASIDE: Pixels = px(300.);
const WITH_ASIDE: Pixels = px(960.);

impl Render for IssueTab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let key = (self.root.clone(), self.number);
        let workspace = self.workspace.clone();
        let page = gpui::container_query(move |size, _, cx| {
            let wide = size.width >= WITH_ASIDE;
            let read = workspace.update(cx, |workspace, cx| {
                let shown = workspace.issue_tabs.get(&key)?;
                Some((workspace.issue_panel(shown, wide, cx), shown.scroll.clone()))
            });
            let Some((shown, scroll)) = read.ok().flatten() else {
                return div().into_any_element();
            };
            let IssuePage { page, aside, foot } = shown;
            let page = div()
                .id("issue-tab")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scroll()
                .track_scroll(&scroll)
                .child(div().max_w(TEXT).p_3().child(page));
            h_flex()
                .size_full()
                .items_start()
                .child(
                    v_flex()
                        .h_full()
                        .flex_1()
                        .min_w_0()
                        .when(aside.is_some(), |d| d.max_w(TEXT))
                        .child(page)
                        .children(foot.map(|foot| div().max_w(TEXT).child(foot))),
                )
                .children(aside.map(|aside| {
                    // It stays in view as the comments scroll.
                    div()
                        .id("issue-aside")
                        .debug_selector(|| "issue-aside".into())
                        .h_full()
                        .w(ASIDE)
                        .flex_none()
                        .overflow_y_scroll()
                        .py_3()
                        .pr_3()
                        .child(aside)
                }))
                .into_any_element()
        });
        div().size_full().track_focus(&self.focus).child(page)
    }
}

/// What is written on an issue and not sent, kept while it is not shown.
#[derive(Default)]
struct Kept {
    reply: String,
    texts: Option<TextsEdit>,
    edit: Option<CommentEdit>,
}

/// The issue that `typed` names, by its number in repository `here` or a link.
fn duplicate_of(typed: &str, here: &Repository) -> Option<(Repository, u64)> {
    match detente_core::links::parse(typed)? {
        Link::Pull {
            repository, number, ..
        } => Some((repository.unwrap_or_else(|| here.clone()), number)),
        Link::Issue {
            repository, number, ..
        } => Some((repository, number)),
        _ => None,
    }
}

/// The id of `item` when it is a comment.
fn comment_id(item: &TimelineItem) -> Option<&str> {
    match &item.event {
        Event::Comment { id, .. } => Some(id),
        _ => None,
    }
}

/// Whether `comments` has the comment `item`.
fn has_comment(comments: &[TimelineItem], item: &TimelineItem) -> bool {
    let id = comment_id(item);
    id.is_some() && comments.iter().any(|c| comment_id(c) == id)
}

impl Comments for Workspace {
    fn act(&mut self, act: Act, _panel: bool, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Edit(id) => self.edit_issue_comment(Some(&id), window, cx),
            Act::CancelEdit => self.edit_issue_comment(None, window, cx),
            Act::SaveEdit => self.save_issue_edit(window, cx),
            Act::Delete(id) => self.delete_issue_comment(&id, window, cx),
            Act::React(id, content) => self.react_to_issue_comment(&id, &content, window, cx),
            Act::Hide(id, reason) => self.hide_issue_comment(&id, reason, window, cx),
            Act::AskHide(id) => {
                if let Some(shown) = self.acted_issue_mut() {
                    let open = shown.hiding.as_ref() == Some(&id);
                    shown.hiding = (!open).then_some(id);
                }
            }
            Act::AskDelete(id) => {
                if let Some(shown) = self.acted_issue_mut() {
                    shown.deleting = id;
                }
            }
            Act::Pick(id) => {
                if let Some(shown) = self.acted_issue_mut() {
                    let open = shown.reacting.as_ref() == Some(&id);
                    shown.reacting = (!open).then_some(id);
                }
            }
        }
        cx.notify();
    }
}

impl Workspace {
    /// Shows issue `number` of the listed repository in the list panel, reading it; in its
    /// tab, when one shows it.
    pub fn open_issue(&mut self, number: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_issue_draft(cx);
        self.issue_at = None;
        let Some(list) = self.pull_list.as_ref() else {
            return;
        };
        let root = list.repo.root().to_path_buf();
        let repository = list.repository.clone();
        let focus = list.focus_handle().clone();
        if (self.show_issue_tab_of(&(root.clone(), number), window, cx)).is_some() {
            return;
        }
        let shown = self.new_shown_issue(root.clone(), repository, number, focus, window, cx);
        let boxes = self.issue_texts.remove(&(root.clone(), number));
        if let Some(list) = self.pull_list.as_mut() {
            list.issue = Some(shown);
            // The panel shows a form before an issue. What is written in one is kept.
            (list.creating, list.writing_issue) = (false, false);
        }
        self.read_issue_at(&root, number, cx);
        if let Some(kept) = boxes {
            self.make_issue_boxes(kept, window, cx);
        }
    }

    /// An issue to be read, its boxes holding what was kept of it but the title and
    /// description.
    pub(crate) fn new_shown_issue(
        &mut self,
        root: PathBuf,
        repository: Option<Repository>,
        number: u64,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ShownIssue {
        // The box holds the draft while the issue is shown.
        let key = (root.clone(), number);
        if let Some((reply, texts, edit)) = crate::unsent::take_issue(&root, number, cx) {
            self.keep(key.clone(), Kept { reply, texts, edit });
        }
        let draft = self.issue_drafts.remove(&key);
        let (editing, edit_from, edited) = match self.issue_edits.remove(&key) {
            Some(edit) => (Some(edit.id), edit.from, Some(edit.text)),
            None => (None, String::new(), None),
        };
        let mut text_box = |placeholder: &'static str, text: Option<String>| {
            let state = cx.new(|cx| {
                let mut state = TextareaState::new(window, cx)
                    .auto_grow(2, 8)
                    .placeholder(placeholder);
                if let Some(text) = text {
                    state.set_value(text, window, cx);
                }
                state
            });
            cx.observe(&state, |_, _, cx| cx.notify()).detach();
            state
        };
        let reply = text_box("Comment", draft);
        let edit = text_box("", edited);
        // The box takes secondary-enter: it posts the comment.
        let at = key.clone();
        cx.subscribe_in(
            &reply,
            window,
            move |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter {
                    secondary: true, ..
                } = event
                {
                    this.issue_at = Some(at.clone());
                    this.post_issue_comment(window, cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &edit,
            window,
            move |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter {
                    secondary: true, ..
                } = event
                {
                    this.issue_at = Some(key.clone());
                    this.save_issue_edit(window, cx);
                }
            },
        )
        .detach();
        ShownIssue {
            number,
            apart: detente_core::stand_in::is(&Repo::at(&root)),
            root,
            repository,
            focus,
            tab: None,
            issue: None,
            loading: false,
            read_at: None,
            posting: false,
            error: None,
            reply,
            changing: false,
            closing: None,
            asked: None,
            texts: None,
            texts_from: Texts::default(),
            picking: None,
            people: None,
            read_id: 0,
            posted: Vec::new(),
            editing,
            edit,
            edit_from,
            give_back: None,
            saving: false,
            deleting: None,
            reacting: None,
            hiding: None,
            about: None,
            comment_error: None,
            wanted: None,
            led_to: None,
            scroll: ScrollHandle::new(),
        }
    }

    /// Moves the issue shown in the list panel to a tab of the focused pane.
    pub fn open_issue_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.pull_list.as_mut().and_then(|l| l.issue.take()) else {
            return;
        };
        if let Err(error) = self.add_issue_tab(shown, window, cx) {
            self.tell(error, cx);
        }
    }

    /// A tab of the focused pane showing `shown`, and its view id.
    fn add_issue_tab(
        &mut self,
        shown: ShownIssue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let key = (shown.root.clone(), shown.number);
        let tab = self.issue_view(shown, cx);
        let (pane, index, view) = self.add_tab(self.focused, View::Issue(tab))?;
        self.issue_at = Some(key);
        self.activate(pane, index, window, cx);
        Ok(view)
    }

    /// The view of a tab showing `shown`, not in any pane yet.
    pub(crate) fn issue_view(
        &mut self,
        mut shown: ShownIssue,
        cx: &mut Context<Self>,
    ) -> Entity<IssueTab> {
        let key = (shown.root.clone(), shown.number);
        let focus = cx.focus_handle();
        let serial = crate::pulls::next_read();
        let title = match &shown.issue {
            Some(issue) => format!("#{} {}", issue.number, issue.title),
            None => format!("#{}", shown.number),
        };
        let workspace = cx.entity().downgrade();
        let tab = cx.new(|_| IssueTab {
            root: key.0.clone(),
            number: key.1,
            serial,
            title,
            focus: focus.clone(),
            workspace,
        });
        cx.observe_release(&tab, |this, tab: &mut IssueTab, cx| {
            this.release_issue_tab(&(tab.root.clone(), tab.number), tab.serial, cx);
        })
        .detach();
        shown.tab = Some((serial, tab.downgrade()));
        shown.focus = focus;
        self.issue_tabs.insert(key, shown);
        tab
    }

    /// Shows the tab of issue `key`, when one shows it. Returns its view.
    fn show_issue_tab_of(
        &mut self,
        key: &IssueKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let tab = self
            .issue_tabs
            .get(key)
            .and_then(|shown| shown.tab.as_ref());
        let tab = tab.map(|(_, tab)| tab.entity_id())?;
        let found = self.panes().into_iter().find_map(|pane| {
            let is = |t: &crate::workspace::Tab| match &t.view {
                View::Issue(view) => view.entity_id() == tab,
                _ => false,
            };
            let index = pane.tabs.iter().position(is)?;
            Some((pane.id, index, pane.tabs[index].id))
        });
        let (pane, index, view) = found?;
        self.issue_at = Some(key.clone());
        self.activate(pane, index, window, cx);
        Some(view)
    }

    /// Shows issue `number` of the work tree `repo` in a tab, reading it: what a closed tab is
    /// reopened as. Returns the view.
    pub(crate) fn reopen_issue_tab(
        &mut self,
        repo: &Repo,
        number: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let root = repo.root().to_path_buf();
        let key = (root.clone(), number);
        let listed = |l: &&crate::pulls::PullList| {
            l.repo.root() == root && l.issue.as_ref().is_some_and(|s| s.number == number)
        };
        if self.pull_list.as_ref().filter(listed).is_some() {
            self.keep_issue_draft(cx);
            if let Some(list) = self.pull_list.as_mut() {
                list.issue = None;
            }
        }
        if let Some(view) = self.show_issue_tab_of(&key, window, cx) {
            return Ok(view);
        }
        {
            let repository = repo.github().ok().map(|(_, repository)| repository);
            let focus = cx.focus_handle();
            let shown = self.new_shown_issue(root.clone(), repository, number, focus, window, cx);
            let boxes = self.issue_texts.remove(&key);
            let view = self.add_issue_tab(shown, window, cx)?;
            self.read_issue_at(&root, number, cx);
            if let Some(kept) = boxes {
                self.make_issue_boxes(kept, window, cx);
            }
            Ok(view)
        }
    }

    /// Goes to `comment` (as a link names it) of issue `number` in its tab, once it is read when it
    /// is not among those shown.
    pub(crate) fn go_to_issue_comment(
        &mut self,
        root: &Path,
        number: u64,
        comment: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(shown) = self.shown_issue(root, number) else {
            return;
        };
        shown.wanted = Some(comment.to_owned());
        if !shown.go_to_wanted() && !shown.loading {
            self.read_issue_at(root, number, cx);
        }
        cx.notify();
    }

    /// Keeps what is written in a tab that is gone, and drops what it showed.
    fn release_issue_tab(&mut self, key: &IssueKey, serial: u64, cx: &mut Context<Self>) {
        let is = |shown: &ShownIssue| shown.tab.as_ref().is_some_and(|(s, _)| *s == serial);
        if !self.issue_tabs.get(key).is_some_and(is) {
            return;
        }
        if let Some(shown) = self.issue_tabs.remove(key) {
            let kept = shown.kept(cx);
            self.keep(key.clone(), kept);
        }
    }

    /// The issue in front, which the window's own actions are about: that of the shown tab, or the
    /// list panel's, whichever the user was in last.
    fn issue_in_front(&self, cx: &App) -> Option<&ShownIssue> {
        let listed = self.pull_list.as_ref().and_then(|list| list.issue.as_ref());
        let tab = match self.active_view() {
            Some(View::Issue(tab)) => self.issue_tabs.get(&tab.read(cx).key()),
            _ => None,
        };
        match self.issue_at {
            Some(_) => tab.or(listed),
            None => listed.or(tab),
        }
    }

    /// Has what is done next be about the issue of `tab`, now shown, and reads it again when that
    /// was a while ago.
    pub(crate) fn come_to_issue(&mut self, tab: &Entity<IssueTab>, cx: &mut Context<Self>) {
        let key = tab.read(cx).key();
        self.issue_at = Some(key.clone());
        self.refresh_issue(&key, cx);
    }

    /// Reads the issues in view again, once the window is come back to.
    pub(crate) fn refresh_issues(&mut self, cx: &mut Context<Self>) {
        let listed = self.pull_list.as_ref().and_then(|list| list.issue.as_ref());
        let mut keys: Vec<IssueKey> = (listed.iter())
            .map(|shown| (shown.root.clone(), shown.number))
            .collect();
        for pane in self.panes() {
            if let Some(View::Issue(tab)) = pane.tabs.get(pane.active).map(|tab| &tab.view) {
                keys.push(tab.read(cx).key());
            }
        }
        for key in keys {
            self.refresh_issue(&key, cx);
        }
    }

    /// Reads issue `key` again when it was read a while ago. Not while something is sent: the
    /// answer to that is newer.
    fn refresh_issue(&mut self, key: &IssueKey, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let old = |at: Instant| now.duration_since(at) >= READ_AGAIN;
        let Some(shown) = self.shown_issue(&key.0, key.1) else {
            return;
        };
        if shown.read_at.is_some_and(old) && !shown.loading && !shown.sending() {
            let quiet = shown.issue.is_some();
            self.read_issue_of(&key.0, key.1, quiet, cx);
        }
    }

    /// The issue being acted on: the one of the tab the user is in, else the list panel's.
    fn acted_issue(&self) -> Option<&ShownIssue> {
        (self.issue_at.as_ref())
            .and_then(|key| self.issue_tabs.get(key))
            .or_else(|| self.pull_list.as_ref()?.issue.as_ref())
    }

    fn acted_issue_mut(&mut self) -> Option<&mut ShownIssue> {
        let tab = self.issue_at.clone();
        match tab.filter(|key| self.issue_tabs.contains_key(key)) {
            Some(key) => self.issue_tabs.get_mut(&key),
            None => self.pull_list.as_mut()?.issue.as_mut(),
        }
    }

    /// Reads the milestone, links, and notifications of the shown issue `number`, which has just
    /// been read of `repository`.
    fn read_about_issue(
        &mut self,
        root: &Path,
        number: u64,
        repository: Repository,
        cx: &mut Context<Self>,
    ) {
        let Some(shown) = self.shown_issue(root, number) else {
            return;
        };
        let card = (shown.about).get_or_insert_with(|| {
            let here = (!shown.apart).then(|| root.to_path_buf());
            cx.new(|_| crate::about_card::AboutCard::new(repository, number).in_folder(here))
        });
        card.update(cx, |card, cx| card.read(cx));
    }

    /// Reads the shown issue again, off the UI thread.
    pub fn read_issue(&mut self, cx: &mut Context<Self>) {
        if let Some((root, number)) = self.shown_key() {
            self.read_issue_at(&root, number, cx);
        }
    }

    /// Reads issue `number` of the work tree at `root` again, while it is shown.
    pub(crate) fn read_issue_at(&mut self, root: &Path, number: u64, cx: &mut Context<Self>) {
        self.read_issue_of(root, number, false, cx);
    }

    /// As [`Self::read_issue_at`]. A `quiet` read shows nothing of itself but what is new, and one
    /// that fails leaves the issue as it was.
    fn read_issue_of(&mut self, root: &Path, number: u64, quiet: bool, cx: &mut Context<Self>) {
        let root = root.to_path_buf();
        let Some(shown) = self.shown_issue(&root, number) else {
            return;
        };
        shown.loading = true;
        if !quiet {
            shown.error = None;
        }
        shown.read_id = crate::pulls::next_read();
        let read_id = shown.read_id;
        let connect = cx.default_global::<GitHub>().clone();
        let at = root.clone();
        let reading = format!("Reading issue #{number} from GitHub...");
        let read = crate::busy::read_when(!quiet, reading, cx, async move {
            let repo = Repo::discover(&at).map_err(|e| e.to_string())?;
            let (_, repository) = repo.github()?;
            let mut client = connect.0(&repository.host)?;
            let issue = client.issue(&repository, number)?;
            Ok::<_, String>((issue, repository))
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                // A read another one replaced is dropped.
                let Some(shown) =
                    (this.shown_issue(&root, number)).filter(|s| s.read_id == read_id)
                else {
                    return;
                };
                shown.loading = false;
                shown.read_at = Some(cx.background_executor().now());
                match read {
                    // It may be from before what is sent, which is read again after.
                    _ if quiet && shown.sending() => {}
                    Ok((issue, repository)) => {
                        // The issue's row in the search results shows it as now read.
                        if let Some(row) = this.issue_row(&root, number) {
                            row.state = issue.state.clone();
                            row.state_reason = issue.state_reason.clone();
                            row.title = issue.title.clone();
                            row.labels = issue.labels.clone();
                            row.label_colors = issue.label_colors.clone();
                        }
                        if let Some(shown) = this.shown_issue(&root, number) {
                            let mut issue = issue;
                            // Read from before a comment was posted: it still shows.
                            for item in shown.posted.drain(..) {
                                if !has_comment(&issue.comments, &item) {
                                    issue.comments.push(item);
                                }
                            }
                            let comments = issue.comments.len() as u64;
                            let has = |id: &String| {
                                (issue.comments.iter()).any(|c| comment_id(c) == Some(id))
                            };
                            if shown.editing.as_ref().is_some_and(|id| !has(id)) {
                                shown.give_back = shown.unsaved_edit(cx).map(|edit| edit.text);
                                shown.editing = None;
                                let deleted = "the comment being edited was deleted";
                                shown.error = Some(match &shown.give_back {
                                    Some(_) => format!("{deleted}: {GIVEN_BACK}"),
                                    None => deleted.into(),
                                });
                            }
                            if let Some(tab) = shown.tab.as_ref().and_then(|t| t.1.upgrade()) {
                                let title = format!("#{number} {}", issue.title);
                                tab.update(cx, |tab, _| tab.title = title);
                            }
                            crate::complete::shown_issue(&issue, cx);
                            shown.issue = Some(issue);
                            shown.repository = Some(repository.clone());
                            if !shown.go_to_wanted() && shown.wanted.take().is_some() {
                                let why = "the comment the link is to was deleted, or is not \
                                           among those read";
                                shown.error = Some(why.into());
                            }
                            this.set_row_comments(&root, number, comments);
                            this.read_about_issue(&root, number, repository, cx);
                        }
                    }
                    Err(error) if quiet => log::info!("reading issue #{number} again: {error}"),
                    // Not over what is said of a comment.
                    Err(error) => {
                        shown.error.get_or_insert(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads again the shown issues that could not be read or changed for want of a token.
    pub(crate) fn issues_signed_in(&mut self, cx: &mut Context<Self>) {
        let listed = self.pull_list.as_ref().and_then(|list| list.issue.as_ref());
        let shown: Vec<&ShownIssue> = self.issue_tabs.values().chain(listed).collect();
        let cards: Vec<_> = shown.iter().filter_map(|s| s.about.clone()).collect();
        let failed =
            |shown: &&&ShownIssue| (shown.error.as_deref()).is_some_and(crate::sign_in::of_token);
        let failed: Vec<IssueKey> = (shown.iter().filter(failed))
            .map(|shown| (shown.root.clone(), shown.number))
            .collect();
        for card in cards {
            card.update(cx, |card, cx| card.signed_in(cx));
        }
        for (root, number) in failed {
            self.read_issue_at(&root, number, cx);
        }
    }

    /// Asks why to close the shown issue, or stops asking.
    pub fn ask_issue_close(&mut self, ask: bool, cx: &mut Context<Self>) {
        if let Some(shown) = self.acted_issue_mut() {
            shown.closing = ask.then_some(Closing::Why);
        }
        cx.notify();
    }

    /// Asks which issue the shown one says the same as.
    pub fn ask_issue_duplicate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("The issue it repeats: its number or link")
        });
        cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.end_as_duplicate(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        input.update(cx, |input, cx| input.focus(window, cx));
        if let Some(shown) = self.acted_issue_mut() {
            shown.closing = Some(Closing::Duplicate(input));
        }
        cx.notify();
    }

    /// Closes the shown issue as saying the same as the one typed.
    pub fn end_as_duplicate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.acted_issue_mut() else {
            return;
        };
        let (Some(Closing::Duplicate(input)), Some(repository)) =
            (&shown.closing, &shown.repository)
        else {
            return;
        };
        let typed = input.read(cx).value().trim().to_owned();
        match duplicate_of(&typed, repository) {
            Some((repository, number)) => {
                self.end_issue(Ending::Duplicate(repository, number), window, cx);
            }
            None => {
                shown.error = Some("that is not an issue's number or link".into());
                cx.notify();
            }
        }
    }

    /// Closes the shown issue or opens it again, after posting what is written in its comment
    /// box, then reads it again.
    pub fn end_issue(&mut self, to: Ending, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.acted_issue_mut() else {
            return;
        };
        if shown.changing || shown.posting {
            return;
        }
        // The box for the issue it repeats is back when GitHub does not take that one.
        let asked = shown.closing.take();
        shown.asked = asked.filter(|asked| matches!(asked, Closing::Duplicate(_)));
        if shown.writes_comment(cx) {
            self.post_issue_comment_and(Some(to), window, cx);
        } else {
            self.change_issue(cx, move |client, id| to.send(client, id));
        }
    }

    /// Puts `written` in boxes over the shown issue's title and description, to edit those.
    fn make_issue_boxes(
        &mut self,
        TextsEdit { from, written }: TextsEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.shown_key() else {
            return;
        };
        let Some(shown) = self.acted_issue_mut() else {
            return;
        };
        let title_box = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("Title");
            state.set_value(written.title, window, cx);
            state
        });
        let body_box = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .auto_grow(4, 16)
                .placeholder("Description, in Markdown");
            state.set_value(written.body, window, cx);
            state
        });
        cx.observe(&title_box, |_, _, cx| cx.notify()).detach();
        cx.observe(&body_box, |_, _, cx| cx.notify()).detach();
        // secondary-enter in either box saves.
        let sent = |event: &InputEvent| {
            matches!(
                event,
                InputEvent::PressEnter {
                    secondary: true,
                    ..
                }
            )
        };
        // What the boxes save is theirs, whichever issue was last clicked in, and also once it went
        // from the panel to a tab.
        let save = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.issue_at = Some(at.clone()).filter(|at| this.issue_tabs.contains_key(at));
            if this.shown_key().as_ref() == Some(&at) {
                this.save_issue_texts(window, cx);
            }
        };
        let of_title = save.clone();
        cx.subscribe_in(&title_box, window, move |this, _, event, window, cx| {
            if sent(event) {
                of_title(this, window, cx);
            }
        })
        .detach();
        cx.subscribe_in(&body_box, window, move |this, _, event, window, cx| {
            if sent(event) {
                save(this, window, cx);
            }
        })
        .detach();
        shown.texts = Some((title_box, body_box));
        shown.texts_from = from;
        cx.notify();
    }

    /// Opens boxes editing the shown issue's title and description, when the viewer may.
    pub fn edit_issue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.acted_issue();
        let Some(issue) = (shown.filter(|s| s.texts.is_none()))
            .and_then(|s| s.issue.as_ref())
            .filter(|i| i.can_edit)
        else {
            return;
        };
        let from = Texts::new(&issue.title, &issue.body);
        let written = from.clone();
        self.make_issue_boxes(TextsEdit { from, written }, window, cx);
        let boxes = self.acted_issue().and_then(|shown| shown.texts.clone());
        if let Some((title, _)) = boxes {
            title.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    /// Closes the boxes editing the shown issue's title and description, dropping their text.
    pub fn cancel_issue_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(shown) = self.acted_issue_mut() {
            shown.texts = None;
            // What was said of saving them goes with them.
            shown.error = None;
        }
        cx.notify();
    }

    /// Saves the title and description in the boxes: each that was changed. Once GitHub has them
    /// the boxes close, unless more was typed meanwhile. What was changed there too is not written
    /// over: it goes in the boxes, to be saved again.
    pub fn save_issue_texts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.acted_issue_mut().filter(|s| s.issue.is_some()) else {
            return;
        };
        let Some(written) = shown.written_texts(cx) else {
            return;
        };
        let wrong = match written {
            _ if written.title.trim().is_empty() => Some("it needs a title"),
            _ if has_marks(&written.body) => Some(MARKED),
            _ => None,
        };
        if let Some(wrong) = wrong {
            shown.error = Some(wrong.into());
            cx.notify();
            return;
        }
        if shown.unsaved_texts(cx).is_none() {
            return self.cancel_issue_edit(cx);
        }
        let written = Texts::new(written.title.trim(), written.body.trim());
        let from = shown.texts_from.clone();
        let (sent_from, sent) = (from.clone(), written.clone());
        let Some(((root, number), saved)) = self.begin_issue_change(cx, move |client, id| {
            client.save_texts(Edited::Issue, id, &sent_from, &sent)
        }) else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let saved = saved.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(shown) = this.shown_issue(&root, number) else {
                    // Kept to be saved when the issue was left: saved, it is no longer that.
                    let key = (root, number);
                    let same = |kept: &TextsEdit| {
                        Texts::new(kept.written.title.trim(), kept.written.body.trim()) == written
                    };
                    if matches!(saved, Ok(Saved::Done))
                        && this.issue_texts.get(&key).is_some_and(same)
                    {
                        this.issue_texts.remove(&key);
                    }
                    return;
                };
                shown.changing = false;
                cx.notify();
                let now = match saved {
                    Err(error) => {
                        let may = "the title and description may have been saved";
                        return this.say_failed(&(root, number), "not changed", may, &error, cx);
                    }
                    Ok(Saved::Meanwhile(now)) => now,
                    Ok(Saved::Done) => {
                        shown.take_saved(&from, written, cx);
                        return this.read_issue_at(&root, number, cx);
                    }
                };
                if let Some((title, body)) = &shown.texts {
                    let texts = (&from, &now);
                    let said = edits::take_in(Some(title), body, texts, "description", window, cx);
                    shown.error = Some(said);
                }
                if let Some(issue) = shown.issue.as_mut() {
                    issue.title.clone_from(&now.title);
                    issue.body.clone_from(&now.body);
                }
                shown.texts_from = now;
            });
        })
        .detach();
    }

    /// Ticks the `nth` task of the shown issue's description ([`Task`]), or takes its tick off.
    /// It shows at once, and is put back with an error when GitHub refuses.
    pub fn tick_issue_task(&mut self, nth: usize, ticked: bool, cx: &mut Context<Self>) {
        let Some((root, number)) = self.shown_key() else {
            return;
        };
        let shown = self.acted_issue_mut();
        let Some(shown) = shown.filter(|s| s.issue.as_ref().is_some_and(|i| i.can_edit)) else {
            return;
        };
        let Some(issue) = shown.issue.as_mut() else {
            return;
        };
        let task = Task::new(&issue.body, nth);
        let Some((task, body)) = task.and_then(|t| Some((t.clone(), t.tick(&issue.body, ticked)?)))
        else {
            return;
        };
        issue.body = body;
        shown.error = None;
        let (id, undone) = (issue.id.clone(), task.clone());
        let connect = cx.default_global::<GitHub>().clone();
        let at = root.clone();
        let sent = crate::busy::spawn("Saving to GitHub...", cx, async move {
            (connect.0(&github::repo_host(&at)?)?).tick(Described::Issue, &id, &task, ticked)
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let Err(error) = sent.await else { return };
            let _ = this.update(cx, |this, cx| {
                let Some(shown) = this.shown_issue(&root, number) else {
                    return;
                };
                if let Some(issue) = shown.issue.as_mut()
                    && let Some(body) = undone.tick(&issue.body, !ticked)
                {
                    issue.body = body;
                }
                let (not, may) = (
                    "could not change the task",
                    "the task may have been changed",
                );
                this.say_failed(&(root, number), not, may, &error, cx);
            });
        })
        .detach();
    }

    /// Lists the labels to add to the shown issue (`of`) or who can be assigned to it, or hides
    /// the list.
    pub fn pick_for_issue(&mut self, of: Pick, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.acted_issue_mut() else {
            return;
        };
        cx.notify();
        let open = shown.picking.take().map(|picking| picking.of);
        if open == Some(of) || !shown.issue.as_ref().is_some_and(Issue::may_triage) {
            return;
        }
        shown.picking = Some(Picking::new(of, Self::read_issue_picker, window, cx));
        self.read_issue_picker(cx);
    }

    /// Hides the list of what to add to the issue in the panel. Returns whether there was one.
    pub(crate) fn hide_issue_picker(&mut self, cx: &mut Context<Self>) -> bool {
        let shown = self.pull_list.as_mut().and_then(|l| l.issue.as_mut());
        let hidden = shown.is_some_and(|issue| issue.picking.take().is_some());
        if hidden {
            cx.notify();
        }
        hidden
    }

    /// Reads what the open list offers, off the UI thread.
    fn read_issue_picker(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = self.acted_issue_mut() else {
            return;
        };
        let (root, number) = (shown.root.clone(), shown.number);
        let (Some(repository), Some(picking)) = (&shown.repository, shown.picking.as_mut()) else {
            return;
        };
        let repository = repository.clone();
        let (read_id, read) = picking.read(repository, cx);
        cx.spawn(async move |this, cx| {
            let found = read.await;
            let _ = this.update(cx, |this, cx| {
                let shown = this.shown_issue(&root, number);
                if let Some(picking) = shown.and_then(|s| s.picking.as_mut()) {
                    picking.take(read_id, found);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Labels or assigns the shown issue on GitHub, or takes that off, then reads it again. It
    /// shows at once, and the list of those to add stays open, to add another: one made while
    /// another is sent is sent after it.
    pub fn change_issue_people(&mut self, change: PeopleChange, cx: &mut Context<Self>) {
        let Some((root, number)) = self.shown_key() else {
            return;
        };
        let Some(shown) = self.shown_issue(&root, number) else {
            return;
        };
        let Some(issue) = shown.issue.as_mut() else {
            return;
        };
        if shown.changing && shown.people.is_none() {
            shown.error = Some(CHANGING.into());
            cx.notify();
            return;
        }
        change.show_on_issue(issue);
        cx.notify();
        if let Some(changes) = &shown.people {
            changes.add(change);
            return;
        }
        let changes = Changes::default();
        changes.add(change);
        shown.people = Some(changes.clone());
        shown.changing = true;
        shown.error = None;
        let id = issue.id.clone();
        let connect = cx.default_global::<GitHub>().clone();
        let at = root.clone();
        let client = move || connect.0(&github::repo_host(&at)?);
        cx.spawn(async move |this, cx| {
            let (_, sent) = changes.send(id, client, cx).await;
            let _ = this.update(cx, |this, cx| {
                let Some(shown) = this.shown_issue(&root, number) else {
                    return;
                };
                shown.people = None;
                shown.changing = false;
                // Also when one was refused, as it shows here. After it, as it clears the error.
                this.read_issue_at(&root, number, cx);
                if let (Err(error), Some(shown)) = (sent, this.shown_issue(&root, number)) {
                    shown.error = Some(error);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether an issue is shown whose comments can be linked to and quoted.
    pub(crate) fn reads_issue(&self, cx: &App) -> bool {
        self.issue_in_front(cx)
            .is_some_and(|shown| shown.issue.is_some())
    }

    /// The comment of the shown issue that a link led to, else its description.
    pub(crate) fn issue_comment(&self, cx: &App) -> Option<QuoteInNewIssue> {
        let shown = self.issue_in_front(cx)?;
        let led_to = shown.led_to.as_ref();
        (shown.issue.iter())
            .flat_map(|issue| &issue.comments)
            .find(|item| comments::LedTo::is(led_to, item))
            .and_then(|item| comments::quoted(&shown.root, shown.repository.as_ref(), item))
            .or_else(|| shown.description())
    }

    /// Adds `body` to the shown issue's comment box quoted, and focuses the box.
    pub fn quote_in_issue(&mut self, body: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.acted_issue() else {
            return;
        };
        let reply = shown.reply.clone();
        let text = comments::quoting(&reply.read(cx).value(), body);
        comments::fill(&reply, text, window, cx);
        reply.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// Runs `change` on the shown issue's node id off the UI thread, then reads it again; a
    /// failure shows in the panel.
    fn change_issue(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut github::Client, &str) -> Result<(), String> + Send + 'static,
    ) {
        let Some(((root, number), changed)) = self.begin_issue_change(cx, change) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let changed = changed.await;
            let _ = this.update(cx, |this, cx| {
                let Some(shown) = this.shown_issue(&root, number) else {
                    return;
                };
                shown.changing = false;
                match changed {
                    Ok(()) => {
                        shown.asked = None;
                        this.read_issue_at(&root, number, cx)
                    }
                    Err(error) => {
                        shown.ask_again();
                        let may = "the issue may have been changed";
                        this.say_failed(&(root, number), "not changed", may, &error, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Says in the issue `key` what was `not` done, for `error`, or, when GitHub's answer was lost,
    /// that it `may` have been, and reads the issue again to show it.
    fn say_failed(
        &mut self,
        key: &IssueKey,
        not: &str,
        may: &str,
        error: &str,
        cx: &mut Context<Self>,
    ) {
        let lost = outbox::lost(may, error);
        if lost.is_some() {
            self.read_issue_at(&key.0, key.1, cx);
        }
        if let Some(shown) = self.shown_issue(&key.0, key.1) {
            shown.error = Some(lost.unwrap_or_else(|| format!("{not}: {error}")));
        }
        cx.notify();
    }

    /// Runs `change` on the shown issue's node id off the UI thread. Returns which issue it is and
    /// what comes of it, or nothing, saying so, while another change is being sent.
    fn begin_issue_change<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut github::Client, &str) -> Result<T, String> + Send + 'static,
    ) -> Option<(IssueKey, gpui::Task<Result<T, String>>)> {
        let (root, number) = self.shown_key()?;
        let shown = self.shown_issue(&root, number)?;
        let id = shown.issue.as_ref()?.id.clone();
        cx.notify();
        if shown.changing {
            shown.error = Some(CHANGING.into());
            return None;
        }
        shown.changing = true;
        shown.error = None;
        let connect = cx.default_global::<GitHub>().clone();
        let at = root.clone();
        let changed = crate::busy::spawn("Saving to GitHub...", cx, async move {
            change(&mut connect.0(&github::repo_host(&at)?)?, &id)
        });
        Some(((root, number), changed))
    }

    /// Goes back from the shown issue to the list.
    /// The focus moves to the list's search box (else the shown view), as the comment box it
    /// may have been in goes away.
    pub fn close_issue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_issue_draft(cx);
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        list.issue = None;
        match list.search.as_ref().map(|s| s.input.clone()) {
            Some(input) => input.update(cx, |input, cx| input.focus(window, cx)),
            None => {
                if let Some(view) = self.active_view() {
                    window.focus(&view.focus_handle(cx), cx);
                }
            }
        }
        cx.notify();
    }

    /// Posts what is written in the shown issue's box as a comment, adding it below the others
    /// and emptying the box once GitHub has it.
    pub fn post_issue_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.post_issue_comment_and(None, window, cx);
    }

    /// As [`Workspace::post_issue_comment`], then makes the issue `ending`. It stays as it is when
    /// the comment is refused.
    fn post_issue_comment_and(
        &mut self,
        ending: Option<Ending>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((root, number)) = self.shown_key() else {
            return;
        };
        let Some(shown) = self.shown_issue(&root, number) else {
            return;
        };
        let body = shown.reply.read(cx).value().trim().to_owned();
        let Some(issue) = shown.issue.as_ref() else {
            return;
        };
        if body.is_empty() || shown.posting {
            return;
        }
        shown.posting = true;
        shown.error = None;
        let id = issue.id.clone();
        let connect = cx.default_global::<GitHub>().clone();
        let sent = body.clone();
        let sending = Sending::new(Write::Comment { body: body.clone() }, &id);
        let at = root.clone();
        let posted = crate::busy::let_finish(
            crate::busy::changing("Posting comment...", cx),
            cx,
            async move {
                let mut client = connect.0(&github::repo_host(&at)?)?;
                let comment = client.add_comment(&id, &sent);
                let comment = sending.made(comment, &mut client)?;
                let ended = ending.map(|ending| ending.send(&mut client, &id));
                Ok::<_, String>((comment, ended))
            },
            |sent| matches!(sent, Ok((_, None | Some(Ok(()))))),
        );
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let posted = posted.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(shown) = this.shown_issue(&root, number) else {
                    // Kept as a draft when the issue was left: posted, it is not kept to be
                    // posted again.
                    let key = (root, number);
                    let draft = this.issue_drafts.get(&key).filter(|_| posted.is_ok());
                    let rest = draft.and_then(|draft| comments::typed_since(draft, &body));
                    match rest.map(str::to_owned) {
                        Some(rest) if rest.is_empty() => {
                            this.issue_drafts.remove(&key);
                        }
                        Some(rest) => {
                            this.issue_drafts.insert(key, rest);
                        }
                        None => {}
                    }
                    return;
                };
                shown.posting = false;
                match posted {
                    Ok((comment, ended)) => {
                        // GitHub's answer to the comment was lost: a read shows it.
                        let read = comment.is_none() || matches!(ended, Some(Ok(())));
                        // A read running now, or the one after closing, may be from before it.
                        if shown.loading || ended.is_some() {
                            shown.posted.extend(comment.clone());
                        }
                        // A read that ended meanwhile may have it already.
                        let comments = shown.issue.as_mut().map(|issue| {
                            let new = comment.filter(|c| !has_comment(&issue.comments, c));
                            issue.comments.extend(new);
                            issue.comments.len() as u64
                        });
                        // What was typed since stays.
                        comments::take_sent(&shown.reply.clone(), &body, window, cx);
                        if let Some(comments) = comments {
                            this.set_row_comments(&root, number, comments);
                        }
                        match read {
                            true => this.read_issue_at(&root, number, cx),
                            // Others may have answered since it was read.
                            false => this.refresh_issue(&(root.clone(), number), cx),
                        }
                        if let Some(Err(error)) = ended {
                            if let Some(shown) = this.shown_issue(&root, number) {
                                shown.ask_again();
                            }
                            let not = "commented, but not changed";
                            let may = "commented; the issue may have been changed";
                            this.say_failed(&(root, number), not, may, &error, cx);
                        }
                    }
                    Err(error) => {
                        let lost = outbox::lost("the comment may have been posted", &error);
                        if lost.is_some() {
                            this.read_issue_at(&root, number, cx);
                        }
                        if let Some(shown) = this.shown_issue(&root, number) {
                            let why = lost.unwrap_or_else(|| format!("not posted: {error}"));
                            shown.ask_again();
                            shown.error = Some(why);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows `comments` as the count of comments of issue `number`'s row in the search results,
    /// while they are of the work tree at `root`.
    fn set_row_comments(&mut self, root: &Path, number: u64, comments: u64) {
        if let Some(row) = self.issue_row(root, number) {
            row.comments = comments;
        }
    }

    /// Issue `number`'s row in the search results, while they are of the work tree at `root`.
    fn issue_row(&mut self, root: &Path, number: u64) -> Option<&mut github::Item> {
        (self.pull_list.as_mut())
            .filter(|l| l.repo.root() == root)
            .and_then(|l| l.search.as_mut())
            .and_then(|s| s.items.iter_mut().find(|i| i.number == number))
    }

    /// The work tree's root and the shown issue's number, naming the issue.
    fn shown_key(&self) -> Option<IssueKey> {
        let shown = self.acted_issue()?;
        Some((shown.root.clone(), shown.number))
    }

    /// Keeps what is written in the list panel's issue, to give it back when the issue is
    /// shown again: called before its boxes go away.
    pub(crate) fn keep_issue_draft(&mut self, cx: &Context<Self>) {
        let Some(shown) = self.pull_list.as_ref().and_then(|l| l.issue.as_ref()) else {
            return;
        };
        let (key, kept) = ((shown.root.clone(), shown.number), shown.kept(cx));
        self.keep(key, kept);
    }

    /// Puts what was written in edits whose comments were deleted in the boxes to comment in.
    pub(crate) fn give_back_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let listed = self.pull_list.as_mut().and_then(|l| l.issue.as_mut());
        for shown in self.issue_tabs.values_mut().chain(listed) {
            if let Some(text) = shown.give_back.take() {
                let reply = shown.reply.clone();
                window.defer(cx, move |window, cx| {
                    comments::add(&reply, &text, window, cx);
                });
            }
        }
    }

    fn keep(&mut self, key: IssueKey, kept: Kept) {
        match kept.texts {
            Some(texts) => self.issue_texts.insert(key.clone(), texts),
            None => self.issue_texts.remove(&key),
        };
        match kept.edit {
            Some(edit) => self.issue_edits.insert(key.clone(), edit),
            None => self.issue_edits.remove(&key),
        };
        if kept.reply.trim().is_empty() {
            self.issue_drafts.remove(&key);
        } else {
            self.issue_drafts.insert(key, kept.reply);
        }
    }

    /// What is written on issues and not sent: comments, and edits.
    pub(crate) fn unposted(&self, cx: &App) -> Vec<Unsent> {
        let mut unposted: BTreeMap<IssueKey, Kept> = BTreeMap::new();
        for (key, text) in &self.issue_drafts {
            unposted.entry(key.clone()).or_default().reply = text.clone();
        }
        for (key, texts) in &self.issue_texts {
            unposted.entry(key.clone()).or_default().texts = Some(texts.clone());
        }
        for (key, edit) in &self.issue_edits {
            unposted.entry(key.clone()).or_default().edit = Some(edit.clone());
        }
        let shown = self.pull_list.as_ref().and_then(|l| l.issue.as_ref());
        for shown in shown.into_iter().chain(self.issue_tabs.values()) {
            unposted.insert((shown.root.clone(), shown.number), shown.kept(cx));
        }
        unposted.retain(|_, kept| {
            let edited = kept.texts.is_some() || kept.edit.is_some();
            edited || !kept.reply.trim().is_empty()
        });
        (unposted.into_iter())
            .map(|((root, number), kept)| Unsent::Issue {
                root,
                number,
                text: kept.reply,
                texts: kept.texts,
                edit: kept.edit,
            })
            .collect()
    }

    /// Whether a comment is written on an issue and not posted, or edited and not saved: in a
    /// shown issue's boxes, or kept from one shown before.
    pub(crate) fn has_unposted(&self, cx: &App) -> bool {
        let shown = self.pull_list.as_ref().and_then(|l| l.issue.as_ref());
        !self.issue_drafts.is_empty()
            || !self.issue_edits.is_empty()
            || !self.issue_texts.is_empty()
            || (shown.into_iter().chain(self.issue_tabs.values())).any(|s| s.unsent(cx))
    }

    /// Opens the box editing the shown issue's comment `id`, holding its text; `None` closes
    /// it. Not while it holds another comment's text, changed and not saved; for the comment it
    /// is open on, it gets the keys.
    pub fn edit_issue_comment(
        &mut self,
        id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shown) = self.acted_issue_mut() else {
            return;
        };
        let focus = shown.focus.clone();
        shown.comment_error = None;
        cx.notify();
        let Some(id) = id else {
            shown.editing = None;
            window.focus(&focus, cx);
            return;
        };
        let Some(body) = (shown.comment(id).filter(|c| c.can_edit)).map(|c| c.body.clone()) else {
            return;
        };
        if let Some(open) = shown.unsaved_edit(cx) {
            if open.id == id {
                return shown.edit.update(cx, |state, cx| state.focus(window, cx));
            }
            if shown.comment(&open.id).is_some() {
                return self.tell(crate::diff::OTHER_EDIT, cx);
            }
        }
        shown.editing = Some(id.to_owned());
        shown.edit_from.clone_from(&body);
        shown.edit.update(cx, |state, cx| {
            state.set_value(body, window, cx);
            state.focus(window, cx);
        });
    }

    /// Sends the edit box's text as its comment's. Once GitHub has it the comment shows it and,
    /// unless more was typed meanwhile, the box closes. A comment that was changed there too is
    /// not written over: that goes in the box, to be saved again.
    pub fn save_issue_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.acted_issue_mut() else {
            return;
        };
        let Some(id) = shown.editing.clone().filter(|_| !shown.saving) else {
            return;
        };
        let body = shown.edit.read(cx).value().trim().to_owned();
        let wrong = match () {
            _ if body.is_empty() => Some("the comment is empty: delete it instead"),
            _ if has_marks(&body) => Some(MARKED),
            _ => None,
        };
        if let Some(wrong) = wrong {
            shown.comment_error = Some((id, wrong.into()));
            cx.notify();
            return;
        }
        if shown.unsaved_edit(cx).is_none() {
            return self.edit_issue_comment(None, window, cx);
        }
        shown.saving = true;
        let from = Texts::new("", &shown.edit_from);
        let (sent_id, sent_from, sent) = (id.clone(), from.clone(), Texts::new("", &body));
        self.change_comment(
            &id,
            "edit the comment",
            move |client| {
                let of = Edited::Comment(CommentKind::Issue);
                client.save_texts(of, &sent_id, &sent_from, &sent)
            },
            move |this, key, id, saved, window, cx| {
                let Some(shown) = this.shown_issue(&key.0, key.1) else {
                    // Kept when the issue was left: saved, it is not kept to be saved again.
                    let kept = this.issue_edits.get(key);
                    let same = kept.is_some_and(|e| e.id == id && e.text.trim() == body);
                    if same && saved == Some(Saved::Done) {
                        this.issue_edits.remove(key);
                    }
                    return;
                };
                shown.saving = false;
                let Some(saved) = saved else {
                    return;
                };
                let open = shown.editing.as_deref() == Some(id);
                let done = saved == Saved::Done;
                let now = match saved {
                    Saved::Done => body.clone(),
                    Saved::Meanwhile(now) => {
                        if open {
                            let texts = (&from, &now);
                            let said =
                                edits::take_in(None, &shown.edit, texts, "comment", window, cx);
                            shown.comment_error = Some((id.to_owned(), said));
                        }
                        now.body
                    }
                };
                if let Some(found) = shown.comment(id) {
                    found.body.clone_from(&now);
                }
                if open {
                    shown.edit_from = now;
                }
                if done && open && shown.edit.read(cx).value().trim() == body {
                    this.edit_issue_comment(None, window, cx);
                }
            },
            window,
            cx,
        );
    }

    /// Deletes the shown issue's comment `id` on GitHub, then takes it out here.
    pub fn delete_issue_comment(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.acted_issue_mut() else {
            return;
        };
        shown.deleting = None;
        if !shown.comment(id).is_some_and(|c| c.can_delete) {
            return;
        }
        let sent = id.to_owned();
        self.change_comment(
            id,
            "delete the comment",
            move |client| client.delete_comment(CommentKind::Issue, &sent),
            |this, key, id, ok, _, _| {
                let Some(shown) = this.shown_issue(&key.0, key.1).filter(|_| ok.is_some()) else {
                    return;
                };
                if shown.editing.as_deref() == Some(id) {
                    shown.editing = None;
                }
                shown.posted.retain(|c| comment_id(c) != Some(id));
                if let Some(issue) = shown.issue.as_mut() {
                    issue.comments.retain(|c| comment_id(c) != Some(id));
                    let comments = issue.comments.len() as u64;
                    this.set_row_comments(&key.0, key.1, comments);
                }
            },
            window,
            cx,
        );
    }

    /// Hides the shown issue's comment `id` for everyone on GitHub for `reason`, or shows it
    /// again, then folds it here.
    pub fn hide_issue_comment(
        &mut self,
        id: &str,
        reason: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shown) = self.acted_issue_mut() else {
            return;
        };
        shown.hiding = None;
        let found = shown.comment(id).and_then(|c| c.hiding);
        if !found.is_some_and(|hiding| hiding.allowed) {
            return;
        }
        let sent = id.to_owned();
        self.change_comment(
            id,
            match reason {
                Some(_) => "hide the comment",
                None => "unhide the comment",
            },
            move |client| client.hide_comment(&sent, reason),
            move |this, key, id, ok, _, _| {
                let shown = this.shown_issue(&key.0, key.1).filter(|_| ok.is_some());
                if let Some(found) = shown.and_then(|s| s.comment(id)) {
                    found.hide(reason);
                }
            },
            window,
            cx,
        );
    }

    /// Adds the user's reaction `content` to the shown issue's comment `id`, or takes it away
    /// when they have it, here and then on GitHub; when GitHub refuses, it goes back.
    pub fn react_to_issue_comment(
        &mut self,
        id: &str,
        content: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shown) = self.acted_issue_mut() else {
            return;
        };
        shown.reacting = None;
        let Some(found) = shown.comment(id) else {
            return;
        };
        let has = |r: &Reaction| r.content == content && r.viewer;
        let add = !found.reactions.iter().any(has);
        flip(found.reactions, content, add);
        let (sent_id, sent) = (id.to_owned(), content.to_owned());
        let content = content.to_owned();
        self.change_comment(
            id,
            if add {
                "react"
            } else {
                "take the reaction away"
            },
            move |client| client.react(&sent_id, &sent, add),
            move |this, key, id, ok, _, _| {
                // Also when it went: the issue may have been read meanwhile, from before it.
                let shown = this.shown_issue(&key.0, key.1);
                if let Some(found) = shown.and_then(|s| s.comment(id)) {
                    flip(found.reactions, &content, add == ok.is_some());
                }
            },
            window,
            cx,
        );
    }

    /// Runs `change` about the shown issue's comment `id` off the UI thread, then `done` with
    /// the issue's key, the comment, and what came of it when GitHub took it. A failure shows
    /// under the comment as `could not {what}`.
    fn change_comment<T: Send + 'static>(
        &mut self,
        id: &str,
        what: &'static str,
        change: impl FnOnce(&mut github::Client) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, &IssueKey, &str, Option<T>, &mut Window, &mut Context<Self>)
        + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.shown_key() else {
            return;
        };
        if let Some(shown) = self.shown_issue(&key.0, key.1) {
            shown.comment_error = None;
        }
        let id = id.to_owned();
        let connect = cx.default_global::<GitHub>().clone();
        let at = key.0.clone();
        let changed = crate::busy::spawn("Saving to GitHub...", cx, async move {
            change(&mut connect.0(&github::repo_host(&at)?)?)
        });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let changed = changed.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let (done_with, error) = match changed {
                    Ok(done_with) => (Some(done_with), None),
                    Err(error) => (None, Some(error)),
                };
                let before = this.issue_at.replace(key.clone());
                done(this, &key, &id, done_with, window, cx);
                this.issue_at = before;
                if let Some(shown) = this.shown_issue(&key.0, key.1) {
                    match error {
                        // A read running now may be from before the change.
                        None if shown.loading => this.read_issue_at(&key.0, key.1, cx),
                        None => {}
                        Some(error) => {
                            shown.comment_error = Some((id, format!("could not {what}: {error}")));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The shown issue, while it is issue `number` of the work tree at `root`'s repository.
    fn shown_issue(&mut self, root: &Path, number: u64) -> Option<&mut ShownIssue> {
        let key = (root.to_path_buf(), number);
        if self.issue_tabs.contains_key(&key) {
            return self.issue_tabs.get_mut(&key);
        }
        (self.pull_list.as_mut())
            .and_then(|l| l.issue.as_mut())
            .filter(|shown| shown.root == root && shown.number == number)
    }

    /// The shown issue, in the list panel or its tab. When `wide`, who it is assigned to, its
    /// labels, and its details go beside it, else over what it says.
    pub(crate) fn issue_panel(
        &self,
        shown: &ShownIssue,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> IssuePage {
        let theme = cx.theme();
        let (muted, danger, tint, border, fg) = (
            theme.muted_foreground,
            theme.danger,
            theme.sidebar,
            theme.border,
            theme.foreground,
        );
        // One that could not be read has its page too.
        let page = |of: &Repository| format!("{}/issues/{}", of.url(), shown.number);
        let url = (shown.issue.as_ref().map(|issue| issue.url.clone()))
            .or_else(|| shown.repository.as_ref().map(page));
        let back = shown.tab.is_none().then(|| {
            Button::new("issue-back")
                .outline()
                .xsmall()
                .icon(IconName::ChevronLeft)
                .label("Issues")
                .tooltip("Back to the issues")
                .on_click(cx.listener(|this, _, window, cx| this.close_issue(window, cx)))
        });
        let buttons = h_flex()
            .flex_none()
            .gap_1()
            .text_sm()
            .text_color(muted)
            .children(shown.tab.is_none().then(|| {
                let button = Button::new("issue-open-tab")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Maximize)
                    .tooltip("Open in Tab")
                    .on_click(cx.listener(|this, _, window, cx| this.open_issue_tab(window, cx)));
                div()
                    .debug_selector(|| "issue-open-tab".into())
                    .child(button)
            }))
            .child(
                Button::new("issue-refresh")
                    .ghost()
                    .xsmall()
                    .icon(IconName::RefreshCw)
                    .loading(shown.loading)
                    .tooltip("Read the issue again")
                    .on_click(cx.listener(|this, _, _, cx| this.read_issue(cx))),
            )
            .children(url.map(|url| {
                Button::new("issue-github")
                    .ghost()
                    .xsmall()
                    .icon(IconName::ExternalLink)
                    .tooltip("Open it on GitHub")
                    .debug_selector(|| "issue-github".into())
                    .on_click(move |_, _, cx| cx.open_url(&url))
            }));
        // In a tab, beside the title once there is one.
        let (header, beside) = match shown.tab.is_some() && shown.issue.is_some() {
            true => (None, Some(buttons)),
            false => {
                let start = div().children(back);
                let header = h_flex().justify_between().child(start).child(buttons);
                (Some(header), None)
            }
        };
        // What the boxes and buttons under the click act on.
        let at = (shown.tab.is_some()).then(|| (shown.root.clone(), shown.number));
        let (here, under) = (at.clone(), at.clone());
        let mut body = v_flex()
            .gap_2()
            .capture_any_mouse_down(cx.listener(move |this, _, _, _| this.issue_at = at.clone()))
            .children(header);
        let (mut aside, mut foot) = (None, None);
        let error = shown.error.as_deref();
        if let Some(issue) = &shown.issue {
            let open = issue.state == "open";
            let (icon, color) = crate::chrome::issue_icon(open, issue.state_reason.as_deref(), cx);
            let state = match issue.state_reason.as_deref() {
                Some(reason @ ("not planned" | "duplicate")) => {
                    crate::chrome::state(icon, reason.to_owned(), color).into_any_element()
                }
                _ => crate::chrome::state(icon, issue.state.clone(), color).into_any_element(),
            };
            let author = issue.author.clone().unwrap_or("someone".into());
            let about = self.issue_assignees(shown, issue, cx);
            // Who wrote it and when, over what they wrote.
            let (led_to, scroll) = (shown.led_to.as_ref(), &shown.scroll);
            let card = |who: String, did: Option<&'static str>, at: &str, text: AnyElement| {
                v_flex()
                    .gap_1()
                    .p_2()
                    .bg(tint)
                    .border_1()
                    .border_color(border)
                    .rounded_md()
                    .child(
                        h_flex()
                            .gap_2()
                            .text_xs()
                            .child(shown.badge(&who))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_semibold()
                                    .text_color(fg)
                                    .child(who),
                            )
                            .child(
                                h_flex()
                                    .flex_none()
                                    .gap_1()
                                    .text_color(muted)
                                    .children(did)
                                    .child(crate::chrome::ago(at)),
                            ),
                    )
                    .child(div().pl(px(26.)).child(text))
            };
            let markdown = |id: (&'static str, usize), text: String| {
                crate::markdown::github(id, &text, &issue.url).into_any_element()
            };
            let labels = self.issue_labels(shown, issue, cx);
            let open_comments = shown.open_comments();
            let quote = |id: &str, body: &str| {
                let body = body.to_owned();
                Button::new(gpui::ElementId::Name(format!("quote-{id}").into()))
                    .ghost()
                    .xsmall()
                    .label("Quote")
                    .tooltip("Quote it in your comment")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.quote_in_issue(&body, window, cx)
                    }))
            };
            let edit = (issue.can_edit && shown.texts.is_none()).then(|| {
                Button::new("issue-edit")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Pencil)
                    .tooltip("Edit the title and description")
                    .on_click(cx.listener(|this, _, window, cx| this.edit_issue(window, cx)))
            });
            let title = match &shown.texts {
                Some((title, _)) => Input::new(title).small().into_any_element(),
                None => div()
                    .font_semibold()
                    .child(crate::chrome::title(
                        &format!("#{} {}", issue.number, issue.title),
                        cx,
                    ))
                    .into_any_element(),
            };
            let editing = shown.texts.as_ref().map(|(_, body)| {
                let save = Button::new("issue-save")
                    .primary()
                    .small()
                    .label(if shown.changing { "Saving..." } else { "Save" })
                    .loading(shown.changing)
                    .disabled(shown.changing)
                    .on_click(cx.listener(|this, _, window, cx| this.save_issue_texts(window, cx)));
                let cancel = Button::new("issue-cancel")
                    .ghost()
                    .small()
                    .label("Cancel")
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_issue_edit(cx)));
                let body = comments::markdown_box("issue-body", body, &*issue.url);
                v_flex().gap_2().child(body).child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(save)
                        .child(cancel)
                        .child(crate::chrome::send_hint(cx)),
                )
            });
            let read = v_flex()
                .gap_1()
                .child(match issue.can_edit && !issue.body.is_empty() {
                    true => {
                        let workspace = cx.weak_entity();
                        let id = ("issue-body", issue.number as usize);
                        let tick = move |nth, ticked, _: &mut Window, cx: &mut App| {
                            let _ = workspace
                                .update(cx, |this, cx| this.tick_issue_task(nth, ticked, cx));
                        };
                        crate::markdown::with_tasks(id, &issue.body, &issue.url, tick)
                            .into_any_element()
                    }
                    false => markdown(
                        ("issue-body", issue.number as usize),
                        if issue.body.is_empty() {
                            "_No description._".into()
                        } else {
                            issue.body.clone()
                        },
                    ),
                })
                .child(comments::footer(
                    &open_comments,
                    &Said {
                        id: &issue.id,
                        can_edit: false,
                        can_delete: false,
                        hiding: &Hiding::default(),
                        reactions: &issue.reactions,
                    },
                    true,
                    (!issue.body.trim().is_empty()).then(|| quote(&issue.id, &issue.body)),
                    cx,
                ));
            let said = editing.is_none().then(|| shown.description()).flatten();
            let description = match editing {
                Some(editing) => editing.into_any_element(),
                None => read.into_any_element(),
            };
            let description = card(author, Some("opened"), &issue.created_at, description);
            let (root, repository) = (&shown.root, shown.repository.as_ref());
            let draw_comment = |i: usize, item: &TimelineItem| {
                let Event::Comment {
                    id,
                    body,
                    can_edit,
                    can_delete,
                    hiding,
                    reactions,
                    ..
                } = &item.event
                else {
                    return None;
                };
                let who = item.actor.clone().unwrap_or("someone".into());
                let text = markdown(("issue-comment", i), body.clone());
                let quote = quote(id, body);
                let error = (shown.comment_error.as_ref())
                    .filter(|(at, _)| at == id)
                    .map(|(_, error)| error.clone());
                let hidden = hiding.hidden.as_deref();
                let text = comments::body(&open_comments, id, true, text, hidden, None, cx);
                let shown = v_flex()
                    .gap_1()
                    .child(text)
                    .child(comments::footer(
                        &open_comments,
                        &Said {
                            id,
                            can_edit: *can_edit,
                            can_delete: *can_delete,
                            hiding,
                            reactions,
                        },
                        true,
                        Some(quote),
                        cx,
                    ))
                    .children(error.map(|e| div().text_xs().text_color(danger).child(e)));
                let card = card(who, None, &item.at, shown.into_any_element());
                let card = comments::LedTo::mark(led_to, item, card, scroll, cx);
                // The box a comment is edited in has the keys, also out of view.
                let editing = open_comments.editing.is_some_and(|(at, _)| at == id);
                let said = comments::quoted(root, repository, item).filter(|_| !editing);
                let card = comments::with_menu(card, said)
                    .debug_selector(move || format!("issue-comment-{i}"));
                Some(match editing || comments::LedTo::is(led_to, item) {
                    true => card.into_any_element(),
                    false => crate::in_view::in_view(("in-view", i), (body, hidden), card)
                        .into_any_element(),
                })
            };
            let details = shown.about.clone();
            let people = (about.is_some() || labels.is_some()).then(|| {
                (v_flex()
                    .gap_1()
                    .p_2()
                    .rounded_md()
                    .bg(cx.theme().background))
                .border_1()
                .border_color(border)
                .children(about)
                .children(labels)
                .children(crate::links::tickets_row(&[&issue.title], cx))
            });
            let over = match wide {
                true => {
                    aside = Some(
                        v_flex()
                            .gap_3()
                            .capture_any_mouse_down(
                                cx.listener(move |this, _, _, _| this.issue_at = here.clone()),
                            )
                            .children(people)
                            .children(details)
                            .into_any_element(),
                    );
                    None
                }
                false => Some(v_flex().gap_2().children(people).children(details)),
            };
            let apart = shown.repository.as_ref().filter(|_| shown.apart);
            body = body
                .children(apart.map(|repository| {
                    div()
                        .debug_selector(|| "issue-apart".into())
                        .text_xs()
                        .text_color(muted)
                        .child(repository.to_string())
                }))
                .child(
                    h_flex()
                        .items_start()
                        .gap_2()
                        .child(div().pt(px(2.)).child(state))
                        .child(div().flex_1().min_w_0().child(title))
                        .children(edit)
                        .children(beside),
                )
                .children(over)
                .child(comments::with_menu(description, said))
                .children(issue.comments.iter().enumerate().flat_map(|(i, item)| {
                    // What happened since the last comment, then this one.
                    let since = i.checked_sub(1).map(|last| &*issue.comments[last].at);
                    let events = happened(issue, since, Some(&item.at), cx);
                    let comment = draw_comment(i, item);
                    events.into_iter().chain(comment)
                }))
                .children({
                    let since = issue.comments.last().map(|last| &*last.at);
                    happened(issue, since, None, cx)
                })
                .children(
                    (shown.comment_error.as_ref())
                        .filter(|(at, _)| *at == issue.id)
                        .map(|(_, error)| div().text_xs().text_color(danger).child(error.clone())),
                );
            let error = error.map(|error| {
                div()
                    .debug_selector(|| "issue-error".into())
                    .child(sign_in::error_line("issue-sign-in", error, None, cx))
            });
            foot = Some(
                v_flex()
                    .debug_selector(|| "issue-foot".into())
                    .flex_none()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(border)
                    .capture_any_mouse_down(
                        cx.listener(move |this, _, _, _| this.issue_at = under.clone()),
                    )
                    .children(error)
                    .child(comments::markdown_box(
                        "issue-reply",
                        &shown.reply,
                        &*issue.url,
                    ))
                    .child(self.issue_actions(shown, issue, open, cx))
                    .into_any_element(),
            );
        } else {
            let reading = shown
                .loading
                .then(|| crate::busy::placeholder("issue-reading", 3));
            body = body
                .children(error.map(|error| sign_in::error_line("issue-sign-in", error, None, cx)))
                .children(reading);
        }
        IssuePage {
            page: body.into_any_element(),
            aside,
            foot,
        }
    }
}

impl Workspace {
    /// The buttons under the shown issue's comment box: closing or reopening it, and posting.
    fn issue_actions(
        &self,
        shown: &ShownIssue,
        issue: &Issue,
        open: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let row = h_flex().flex_wrap().justify_end().items_center().gap_2();
        let sending = shown.changing || shown.posting;
        let asked = shown.closing.as_ref().filter(|_| open);
        let not_yet = asked.map(|_| {
            Button::new("issue-not-yet")
                .small()
                .ghost()
                .label("Not yet")
                .on_click(cx.listener(|this, _, _, cx| this.ask_issue_close(false, cx)))
        });
        match asked {
            Some(Closing::Why) => {
                let end = |id: &'static str, label: &'static str, reason: CloseReason| {
                    Button::new(id)
                        .small()
                        .label(label)
                        .disabled(sending)
                        .debug_selector(move || id.into())
                        .on_answer(cx.listener(move |this, _, window, cx| {
                            this.end_issue(Ending::Close(reason), window, cx)
                        }))
                };
                let duplicate = Button::new("issue-duplicate")
                    .small()
                    .label("Close as duplicate...")
                    .debug_selector(|| "issue-duplicate".into())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.ask_issue_duplicate(window, cx);
                    }));
                return row
                    .child(end(
                        "issue-completed",
                        "Close as completed",
                        CloseReason::Completed,
                    ))
                    .child(end(
                        "issue-not-planned",
                        "Close as not planned",
                        CloseReason::NotPlanned,
                    ))
                    .child(duplicate)
                    .children(not_yet)
                    .into_any_element();
            }
            Some(Closing::Duplicate(input)) => {
                let blank = input.read(cx).value().trim().is_empty();
                let close = Button::new("issue-close-duplicate")
                    .small()
                    .label("Close as duplicate")
                    .disabled(blank || sending)
                    .debug_selector(|| "issue-close-duplicate".into())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.end_as_duplicate(window, cx);
                    }));
                return row
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(180.))
                            .child(Input::new(input).small()),
                    )
                    .child(close)
                    .children(not_yet)
                    .into_any_element();
            }
            None => {}
        }
        let writes = shown.writes_comment(cx);
        // Its labels show as changed already, and a saved title at its own button.
        let changing = shown.changing && shown.people.is_none() && shown.texts.is_none();
        let state = issue.may_close().then(|| {
            let icon = if open {
                IconName::CircleX
            } else {
                IconName::CircleDot
            };
            Button::new("issue-state")
                .small()
                .ghost()
                .icon(icon)
                .loading(changing)
                .label(match (changing, open, writes) {
                    (true, true, _) => "Closing...",
                    (true, false, _) => "Reopening...",
                    (false, true, false) => "Close issue",
                    (false, true, true) => "Close with comment",
                    (false, false, false) => "Reopen issue",
                    (false, false, true) => "Reopen with comment",
                })
                .disabled(sending)
                .debug_selector(|| "issue-state".into())
                .on_click(cx.listener(move |this, _, window, cx| match open {
                    true => this.ask_issue_close(true, cx),
                    false => this.end_issue(Ending::Reopen, window, cx),
                }))
        });
        let comment = Button::new("issue-comment")
            .small()
            .primary()
            .label("Comment")
            .loading(shown.posting)
            .disabled(!writes || sending)
            .on_click(cx.listener(|this, _, window, cx| this.post_issue_comment(window, cx)));
        row.children(state)
            .child(comment)
            .child(crate::chrome::send_hint(cx))
            .into_any_element()
    }

    /// Who the shown issue is assigned to. A viewer who may assign it has them as pills that take
    /// them off, and a button listing who to add.
    fn issue_assignees(
        &self,
        shown: &ShownIssue,
        issue: &Issue,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let fg = cx.theme().foreground;
        let may = issue.may_triage();
        if issue.assignees.is_empty() && !may {
            return None;
        }
        let assigned = issue.assignees.iter().enumerate().map(|(i, name)| {
            let Some(id) = issue.assignee_ids.get(i).filter(|_| may).cloned() else {
                return h_flex()
                    .gap_1()
                    .child(shown.badge(name))
                    .child(div().text_color(fg).child(name.clone()))
                    .into_any_element();
            };
            let selector = format!("unassign-{id}");
            let user = Choice {
                id,
                name: name.clone(),
                color: None,
            };
            picker::pill(("issue-assignee", i), name, IconName::X, "Unassign", cx)
                .debug_selector(move || selector)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let (user, add) = (user.clone(), false);
                    this.change_issue_people(PeopleChange::Assignee { user, add }, cx)
                }))
                .into_any_element()
        });
        let mut assigned: Vec<AnyElement> = assigned.collect();
        let picking = shown.picking.as_ref();
        let picking = picking.filter(|picking| picking.of == Pick::Assignee);
        let add = may.then(|| {
            picker::add_button(Pick::Assignee, picking.is_some(), cx, |this, window, cx| {
                this.pick_for_issue(Pick::Assignee, window, cx)
            })
        });
        if assigned.is_empty() {
            let viewer = issue.viewer.clone().filter(|_| may).map(Choice::from);
            assigned.push(match viewer {
                Some(viewer) => picker::assign_yourself(cx, move |this: &mut Self, _, cx| {
                    let change = PeopleChange::adding(Pick::Assignee, viewer.clone());
                    this.change_issue_people(change, cx)
                }),
                None => crate::chrome::none(cx),
            });
        }
        let list = picking.map(|picking| {
            let applied = |id: &str, _: &str| issue.assignee_ids.iter().any(|a| a == id);
            let pick = |this: &mut Self, user, add, _: &mut Window, cx: &mut Context<Self>| {
                this.change_issue_people(PeopleChange::choosing(Pick::Assignee, user, add), cx)
            };
            picking.list(applied, cx, pick, |this, window, cx| {
                this.pick_for_issue(Pick::Assignee, window, cx)
            })
        });
        let row = crate::chrome::field("Assignees", assigned, cx).child(crate::chrome::field_end(
            add.map(|add| add.into_any_element()),
        ));
        Some(
            v_flex()
                .gap_1()
                .child(row)
                .children(list)
                .into_any_element(),
        )
    }

    /// The shown issue's labels, for a viewer who may label it each with a button that takes it
    /// off, and one listing those to add.
    fn issue_labels(
        &self,
        shown: &ShownIssue,
        issue: &Issue,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let may = issue.may_triage();
        if issue.labels.is_empty() && !may {
            return None;
        }
        let labels = issue.labels.iter().enumerate().map(|(i, name)| {
            let color = issue.label_colors.get(i).map_or("", String::as_str);
            let Some(id) = issue.label_ids.get(i).filter(|_| may).cloned() else {
                return crate::chrome::label(name.clone(), color, cx).into_any_element();
            };
            let selector = format!("remove-label-{id}");
            let label = Choice {
                id,
                name: name.clone(),
                color: Some(color.to_owned()),
            };
            let tip = "Remove the label";
            picker::label_pill(("issue-label", i), name, color, IconName::X, tip, cx)
                .debug_selector(move || selector)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let (label, add) = (label.clone(), false);
                    this.change_issue_people(PeopleChange::Label { label, add }, cx)
                }))
                .into_any_element()
        });
        let mut labels: Vec<AnyElement> = labels.collect();
        if labels.is_empty() {
            labels.push(crate::chrome::none(cx));
        }
        let picking = shown.picking.as_ref();
        let picking = picking.filter(|picking| picking.of == Pick::Label);
        let add = may.then(|| {
            picker::add_button(Pick::Label, picking.is_some(), cx, |this, window, cx| {
                this.pick_for_issue(Pick::Label, window, cx)
            })
        });
        let list = picking.map(|picking| {
            let applied = |id: &str, _: &str| issue.label_ids.iter().any(|label| label == id);
            let pick = |this: &mut Self, label, add, _: &mut Window, cx: &mut Context<Self>| {
                this.change_issue_people(PeopleChange::choosing(Pick::Label, label, add), cx)
            };
            picking.list(applied, cx, pick, |this, window, cx| {
                this.pick_for_issue(Pick::Label, window, cx)
            })
        });
        let row = crate::chrome::field("Labels", labels, cx).child(crate::chrome::field_end(
            add.map(|add| add.into_any_element()),
        ));
        Some(
            v_flex()
                .gap_1()
                .child(row)
                .children(list)
                .into_any_element(),
        )
    }
}

/// What happened to `issue` after `since` and until `until`, besides comments: a line each.
fn happened(issue: &Issue, since: Option<&str>, until: Option<&str>, cx: &App) -> Vec<AnyElement> {
    // The times are all as `2026-01-02T03:04:05Z`.
    let start = (issue.events).partition_point(|event| since.is_some_and(|at| *event.at <= *at));
    let end = (issue.events).partition_point(|event| until.is_none_or(|at| *event.at <= *at));
    let events = issue.events.get(start..end).unwrap_or_default();
    (github::rows(events))
        .map(|row| crate::happened::line(row, cx))
        .collect()
}

/// The local day of an RFC 3339 time: `2026-12-12`.
pub(crate) fn date(at: &str) -> String {
    date_in(at, &jiff::tz::TimeZone::system())
}

/// The day of an RFC 3339 time in `tz`; its first ten characters when it is not one.
fn date_in(at: &str, tz: &jiff::tz::TimeZone) -> String {
    match at.parse::<jiff::Timestamp>() {
        Ok(time) => time.to_zoned_datetime(tz.clone()).date().to_string(),
        Err(_) => at.get(..10).unwrap_or(at).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::tz::{Offset, TimeZone};

    #[test]
    fn dates_are_local() {
        let at = "2026-12-17T03:00:00Z";
        assert_eq!(date_in(at, &TimeZone::UTC), "2026-12-17");
        let west = TimeZone::fixed(Offset::constant(-8));
        assert_eq!(date_in(at, &west), "2026-12-16", "the evening before");
        assert_eq!(date_in("2026-12-17", &west), "2026-12-17");
    }
}
