//! Opening a pull request from the branch checked out (REVIEW-9): a form in the list panel with
//! its base, title, and description, and the commits it would have.

use std::path::{Path, PathBuf};

use detente_core::git::{Commit, Repo};
use detente_core::github::{
    self, Brings, Client, HeadBranch, OpenBranch, PullRequest, PullState, PullTarget, PullTemplate,
};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::checkbox::Checkbox;
use gpui::component::input::{Input, InputEvent, InputState, TextareaState};
use gpui::component::{ActiveTheme, Disableable, Icon, Sizable, StyledExt, h_flex, v_flex};
use gpui::{AnyElement, App, Context, Entity, Window, div, prelude::*};

use crate::diff::GitHub;
use crate::picker::{self, Choice, Choose, Chosen, Pick, Picking, Toggle};
use crate::sign_in;
use crate::templates::Start;
use crate::tree::Checkout;
use crate::workspace::Workspace;

/// How many of the branch's commits the form names.
const LISTED: usize = 8;

/// Open the new pull request into branch `name`: the base button's choice.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct SetNewPullBase {
    pub name: String,
}

/// Adds what is `chosen` to the pull request with node id `pull`, each kind whatever the others
/// do. Returns what could not be added, and why.
fn add_chosen(chosen: &Chosen, client: &mut Client, pull: &str) -> Vec<String> {
    let mut failed = Vec::new();
    let labels = chosen.ids(Pick::Label);
    if !labels.is_empty()
        && let Err(error) = client.set_labels(pull, &labels, true)
    {
        failed.push(format!("the labels: {error}"));
    }
    let assignees = chosen.ids(Pick::Assignee);
    if !assignees.is_empty()
        && let Err(error) = client.set_assignees(pull, &assignees, true)
    {
        failed.push(format!("the assignees: {error}"));
    }
    for reviewer in &chosen.reviewers {
        if let Err(error) = client.request_review(pull, &reviewer.id) {
            failed.push(format!("{} as reviewer: {error}", reviewer.name));
        }
    }
    failed
}

/// A pull request being written for a work tree's branch.
pub struct NewPullForm {
    /// The branch, once read.
    pub head: Option<HeadBranch>,
    /// What GitHub says of the repository, once read.
    pub target: Option<PullTarget>,
    /// The branch it is opened into.
    pub base: String,
    /// Whether the user chose `base`: a read keeps it then.
    chosen: bool,
    /// The nearest open pull request the branch is on top of, when it is not opened into it.
    pub near: Option<OpenBranch>,
    /// Whether the user wants it stacked on the one it is opened into; `None` before they say.
    stack: Option<bool>,
    /// The commits it would have, newest first.
    pub commits: Vec<Commit>,
    /// Whether all of them are listed.
    all_commits: bool,
    /// What it would change in the base, once read.
    pub brings: Option<Brings>,
    pub title: Entity<InputState>,
    pub body: Entity<TextareaState>,
    pub draft: bool,
    /// Whom and what to add once it is opened.
    pub chosen_people: Chosen,
    /// The list of what can be added, while it is open.
    picking: Option<Picking>,
    /// Whether the branch is being read.
    pub loading: bool,
    /// Whether it is being opened.
    pub sending: bool,
    /// Why the branch could not be read, or the pull request not opened.
    pub error: Option<String>,
    /// Why the pull request was not opened, which reading the branch again does not take away.
    pub failed: Option<String>,
    /// What the user chose for the description to start from: a template by its name, or
    /// `None` for the commits.
    start: Option<Option<String>>,
    /// What was asked about, by its place among them, as choosing it would replace what is
    /// written.
    replacing: Option<usize>,
    /// The title and description last suggested: replaced by the next suggestion while the
    /// boxes hold them.
    suggested: (String, String),
    /// The title and description an agent last filled in, which another draft replaces.
    drafted: (String, String),
    /// What was checked out, and whether changes were not committed, when it was last drawn.
    seen: Option<(Checkout, bool)>,
    /// Counts reads, so a read another one replaced is dropped.
    read_id: u64,
}

/// A pull request as an agent drafts it ([`Workspace::draft_pull`]).
pub(crate) struct Drafted {
    pub title: String,
    /// Empty for what the form suggests.
    pub body: String,
    pub base: Option<String>,
    pub draft: bool,
}

/// What a read of the branch found.
struct Read {
    head: HeadBranch,
    target: Result<PullTarget, String>,
    base: String,
    near: Option<OpenBranch>,
    commits: Result<Vec<Commit>, String>,
    brings: Option<Brings>,
}

impl NewPullForm {
    /// Whether the boxes hold something the form did not suggest: typed, or drafted by an
    /// agent.
    pub(crate) fn written(&self, cx: &App) -> bool {
        let (title, body) = (self.title.read(cx).value(), self.body.read(cx).value());
        differs(&title, &self.suggested.0) || differs(&body, &self.suggested.1)
    }

    /// Whether the boxes hold something the user typed.
    fn typed(&self, cx: &App) -> bool {
        let (title, body) = (self.title.read(cx).value(), self.body.read(cx).value());
        let typed = |text: &str, suggested: &str, drafted: &str| {
            differs(text, suggested) && differs(text, drafted)
        };
        typed(&title, &self.suggested.0, &self.drafted.0)
            || typed(&body, &self.suggested.1, &self.drafted.1)
    }

    /// The template the description starts from; `None` for the commits.
    fn template(&self) -> Option<&PullTemplate> {
        let target = self.target.as_ref()?;
        match &self.start {
            None => target.usual_template(),
            Some(name) => {
                let name = name.as_ref()?;
                target.templates.iter().find(|t| t.name == *name)
            }
        }
    }

    /// The title and description to start from.
    fn suggestion(&self) -> (String, String) {
        github::suggest(&self.commits, self.template().map(|t| &*t.body))
    }

    /// The open pull request whose branch it is opened into.
    pub fn under(&self) -> Option<&OpenBranch> {
        let pulls = &self.target.as_ref()?.pulls;
        pulls.iter().find(|pull| pull.branch == self.base)
    }

    /// Whether GitHub can link it with the one it is opened into as a stack.
    fn stackable(&self) -> bool {
        let own = |head: &HeadBranch| head.push_repository.same(&head.repository);
        self.head.as_ref().is_some_and(own)
            && self.target.as_ref().is_some_and(|target| target.stacks)
            && self.under().is_some_and(OpenBranch::is_top)
    }

    /// Whether it is stacked on the one it is opened into once it is opened: as the user says,
    /// else when that one is in a stack already.
    pub fn stacks(&self) -> bool {
        let linked = self.under().is_some_and(|under| under.place.is_some());
        self.stackable() && self.stack.unwrap_or(linked)
    }

    /// Why it cannot be opened yet, once the branch is read.
    fn obstacle(&self) -> Option<String> {
        let head = self.head.as_ref()?;
        let own = head.push_repository.same(&head.repository);
        if own && head.branch == self.base {
            return Some(format!(
                "{} is the base itself: switch to a branch with your commits",
                head.branch
            ));
        }
        self.commits
            .is_empty()
            .then(|| format!("{} has no commits that {} lacks", head.branch, self.base))
    }
}

/// The page a description of a pull request being written links `#N` from.
fn forms_page(head: &Option<HeadBranch>) -> String {
    head.as_ref().map_or_else(String::new, |head| {
        format!("{}/pull/new", head.repository.url())
    })
}

/// The first `count` of `names`, and how many more there are.
fn first_of(names: &[String], count: usize) -> String {
    let shown = names[..names.len().min(count)].join(", ");
    match names.len().saturating_sub(count) {
        0 => shown,
        more => format!("{shown}, and {more} more"),
    }
}

/// The commits the pull request would have, each showing its changes when clicked, under how
/// many there are and what they change together.
fn new_pull_commits(form: &NewPullForm, cx: &Context<Workspace>) -> AnyElement {
    let theme = cx.theme();
    let (muted, hover, border) = (theme.muted_foreground, theme.list_hover, theme.border);
    let count = form.commits.len();
    let listed = if form.all_commits { count } else { LISTED };
    let changes = form.brings.as_ref().filter(|brings| brings.files > 0);
    let changes = changes.map(|brings| {
        let (added, deleted) = (theme.success, theme.red);
        h_flex()
            .gap_2()
            .child(crate::activity::counted(brings.files, "file"))
            .child(
                div()
                    .text_color(added)
                    .child(format!("+{}", brings.additions)),
            )
            .child(
                div()
                    .text_color(deleted)
                    .child(format!("-{}", brings.deletions)),
            )
    });
    let show = changes.is_some().then(|| {
        let button = Button::new("new-pull-changes")
            .ghost()
            .xsmall()
            .icon(IconName::GitCompare)
            .label("Changes")
            .tooltip("Show what it changes")
            .on_click(
                cx.listener(|this, _, window, cx| this.show_new_pull_changes(None, window, cx)),
            );
        div()
            .debug_selector(|| "new-pull-changes".into())
            .child(button)
    });
    let summary = h_flex()
        .flex_wrap()
        .justify_between()
        .child(
            h_flex()
                .gap_2()
                .text_color(muted)
                .child(crate::activity::counted(count, "commit"))
                .children(changes),
        )
        .children(show);
    let rows = form.commits.iter().take(listed).enumerate().map(|(i, c)| {
        let (id, selector) = (c.id.clone(), format!("new-pull-commit-{i}"));
        h_flex()
            .id(("new-pull-commit", i))
            .debug_selector(move || selector)
            .gap_2()
            .min_w_0()
            .rounded_sm()
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.show_new_pull_changes(Some(id.clone()), window, cx)
            }))
            .child(
                div()
                    .flex_none()
                    .text_color(muted)
                    .font_family(theme.mono_font_family.clone())
                    .child(c.hash.clone()),
            )
            .child(crate::chrome::title_line(c.subject(), cx))
    });
    let more = (count > listed).then(|| {
        let button = Button::new("new-pull-more")
            .ghost()
            .xsmall()
            .label(format!("Show {} more", count - listed))
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some((_, form)) = this.new_pull_shown() {
                    form.all_commits = true;
                    cx.notify();
                }
            }));
        let named = div().debug_selector(|| "new-pull-more".into());
        h_flex().child(named.child(button))
    });
    v_flex()
        .debug_selector(|| "new-pull-commits".into())
        .px_2()
        .py_1()
        .gap_0p5()
        .border_1()
        .border_color(border)
        .rounded_md()
        .text_xs()
        .child(summary)
        .children(rows)
        .children(more)
        .into_any_element()
}

/// Whether a box holds text other than `other`.
pub(crate) fn differs(text: &str, other: &str) -> bool {
    !text.trim().is_empty() && text.trim() != other.trim()
}

/// Reads the branch checked out in `repo`, and what GitHub says of its repository. The base is
/// `wanted`, else the repository's default branch, else one named as default branches are.
fn read(repo: &Repo, wanted: Option<String>, connect: &GitHub) -> Result<Read, String> {
    let head = repo.head_branch()?;
    let target =
        (connect.0(&head.repository.host)).and_then(|mut client| client.pull_target(&head));
    let default = target.as_ref().ok().and_then(|t| t.default_branch.clone());
    let usual = ["main", "master"].map(str::to_owned);
    let base = (wanted.or(default).into_iter())
        .chain(usual)
        .find(|name| head.bases.contains(name))
        .or_else(|| head.bases.first().cloned())
        .ok_or_else(|| format!("no branch of {} is fetched: fetch it first", head.remote))?;
    let commits = repo.commits_over(&head, &base);
    // A fork's pull request cannot be opened into the branch of another's.
    let pulls = (target.as_ref().ok()).filter(|_| head.push_repository.same(&head.repository));
    let near = pulls
        .and_then(|target| repo.pull_under(&head, &base, &target.pulls))
        .cloned();
    // The commits say why when the base cannot be compared with.
    let brings = repo.brings(&head, &base).ok();
    Ok(Read {
        near,
        brings,
        head,
        target,
        base,
        commits,
    })
}

impl Workspace {
    /// Shows the form for a pull request from the branch checked out in the listed repository
    /// (the shown view's when none is listed) in the list panel, as it was left, and reads the
    /// branch.
    pub fn start_new_pull(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.pull_list.is_none() {
            self.list_pulls(cx)?;
        }
        self.show_side_tab(crate::workspace::SideTab::PullRequests, cx);
        self.keep_issue_draft(cx);
        let list = self
            .pull_list
            .as_mut()
            .ok_or("no pull requests are listed")?;
        list.issue = None;
        list.writing_issue = false;
        list.creating = true;
        let root = list.repo.root().to_path_buf();
        self.make_new_pull(&root, window, cx);
        if let Some(form) = self.new_pulls.get(&root) {
            let title = form.title.clone();
            title.update(cx, |title, cx| title.focus(window, cx));
        }
        self.read_new_pull(window, cx);
        Ok(())
    }

    /// Fills the form for a pull request from the branch checked out in `repo` as an agent
    /// drafted it, and shows it for the user to open. Refused while it holds text the user
    /// typed.
    pub(crate) fn draft_pull(
        &mut self,
        repo: Repo,
        drafted: Drafted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let root = repo.root().to_path_buf();
        // Made first, as it may hold what the user wrote before a crash.
        self.make_new_pull(&root, window, cx);
        if let Some(form) = self.new_pulls.get(&root) {
            if form.sending {
                return Err("a pull request is being opened".into());
            }
            if form.typed(cx) {
                return Err("the user is writing a pull request".into());
            }
        }
        if (self.pull_list.as_ref()).is_none_or(|list| list.repo.root() != repo.root()) {
            self.list_pulls_of(repo, cx);
        }
        if let Some(form) = self.new_pulls.get_mut(&root) {
            let Drafted {
                title,
                body,
                base,
                draft,
            } = drafted;
            form.chosen = base.is_some();
            form.base = base.unwrap_or_default();
            form.draft = draft;
            form.drafted = (title.clone(), body.clone());
            let body = match body.is_empty() {
                true => form.suggested.1.clone(),
                false => body,
            };
            let (title_box, body_box) = (form.title.clone(), form.body.clone());
            title_box.update(cx, |state, cx| state.set_value(title, window, cx));
            body_box.update(cx, |state, cx| state.set_value(body, window, cx));
        }
        (self.side_hidden, self.side_shown) = (false, true);
        self.start_new_pull(window, cx)
    }

    /// Makes the form for the work tree at `root`, unless there is one.
    fn make_new_pull(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if !self.new_pulls.contains_key(root) {
            let title = cx.new(|cx| InputState::new(window, cx).placeholder("Title"));
            let body = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(6, 20)
                    .placeholder("Description, in Markdown")
            });
            if let Some((left_title, left_body)) = crate::unsent::take_new_pull(root, cx) {
                title.update(cx, |state, cx| state.set_value(left_title, window, cx));
                body.update(cx, |state, cx| state.set_value(left_body, window, cx));
            }
            cx.observe(&title, |_, _, cx| cx.notify()).detach();
            cx.observe(&body, |_, _, cx| cx.notify()).detach();
            // secondary-enter in either box opens it.
            let sent = |event: &InputEvent| {
                matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: true,
                        ..
                    }
                )
            };
            cx.subscribe_in(&title, window, move |this, _, event, window, cx| {
                if sent(event) {
                    this.create_pull(window, cx);
                }
            })
            .detach();
            cx.subscribe_in(&body, window, move |this, _, event, window, cx| {
                if sent(event) {
                    this.create_pull(window, cx);
                }
            })
            .detach();
            let form = NewPullForm {
                head: None,
                target: None,
                base: String::new(),
                chosen: false,
                near: None,
                stack: None,
                commits: Vec::new(),
                all_commits: false,
                brings: None,
                title,
                body,
                draft: false,
                chosen_people: Chosen::default(),
                picking: None,
                loading: false,
                sending: false,
                error: None,
                failed: None,
                start: None,
                replacing: None,
                suggested: Default::default(),
                drafted: Default::default(),
                seen: None,
                read_id: 0,
            };
            self.new_pulls.insert(root.to_path_buf(), form);
        }
    }

    /// The listed work tree's root and the form shown for it.
    fn new_pull_shown(&mut self) -> Option<(Repo, &mut NewPullForm)> {
        let list = self.pull_list.as_ref().filter(|l| l.creating)?;
        let repo = list.repo.clone();
        let form = self.new_pulls.get_mut(repo.root())?;
        Some((repo, form))
    }

    /// Reads the branch again off the UI thread, keeping the base chosen.
    pub fn read_new_pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let connect = cx.default_global::<GitHub>().clone();
        let Some((repo, form)) = self.new_pull_shown() else {
            return;
        };
        form.loading = true;
        form.error = None;
        form.read_id = crate::pulls::next_read();
        let read_id = form.read_id;
        let wanted = form.chosen.then(|| form.base.clone());
        let root = repo.root().to_path_buf();
        let reading = crate::busy::read("Reading the branch...", cx, async move {
            read(&repo, wanted, &connect)
        });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // A read another one replaced is dropped.
                let form = this.new_pulls.get_mut(&root);
                let Some(form) = form.filter(|f| f.read_id == read_id) else {
                    return;
                };
                form.loading = false;
                match read {
                    Ok(read) => {
                        // What was chosen for one branch is not for the next.
                        let other = (form.head.as_ref())
                            .is_some_and(|head| head.branch != read.head.branch);
                        if other {
                            (form.draft, form.stack) = (false, None);
                            form.chosen_people = Chosen::default();
                            if std::mem::take(&mut form.chosen) {
                                form.head = Some(read.head);
                                return this.read_new_pull(window, cx);
                            }
                        }
                        form.head = Some(read.head);
                        form.base = read.base;
                        form.near = read.near;
                        form.brings = read.brings;
                        (form.target, form.error) = match read.target {
                            Ok(target) => (Some(target), None),
                            Err(error) => (None, Some(error)),
                        };
                        match read.commits {
                            Ok(commits) => form.commits = commits,
                            Err(error) => {
                                form.commits.clear();
                                form.error = Some(error);
                            }
                        }
                        this.suggest_new_pull(&root, window, cx);
                    }
                    Err(error) => {
                        (form.head, form.target, form.brings) = (None, None, None);
                        form.commits.clear();
                        form.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the branch of the form shown again when another is checked out, it has moved, or its
    /// changes were committed.
    pub(crate) fn follow_new_pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((repo, form)) = self.new_pull_shown() else {
            return;
        };
        if form.loading || form.sending {
            return;
        }
        let root = repo.root().to_path_buf();
        let Some(now) = self.standing(&root) else {
            return;
        };
        let Some((_, form)) = self.new_pull_shown() else {
            return;
        };
        let seen = form.seen.replace(now.clone());
        if seen.is_some_and(|seen| seen != now) {
            cx.defer_in(window, |this, window, cx| this.read_new_pull(window, cx));
        }
    }

    /// Starts the description from the commits, `at` 0, or from one of the repository's templates
    /// after them, asking first when that would replace what is written; `replace` is the answer
    /// to having been asked.
    pub fn use_pull_template(
        &mut self,
        at: usize,
        replace: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, form)) = self.new_pull_shown() else {
            return;
        };
        let templates = form.target.as_ref().map_or(&[][..], |t| &t.templates[..]);
        let name = at.checked_sub(1).map(|at| templates.get(at));
        let name = match name {
            Some(None) => return,
            Some(Some(template)) => Some(template.name.clone()),
            None => None,
        };
        if form.sending {
            return;
        }
        cx.notify();
        let last = form.start.replace(name);
        let next = form.suggestion().1;
        let body = form.body.read(cx).value();
        if !replace && differs(&body, &form.suggested.1) && body.trim() != next.trim() {
            form.start = last;
            form.replacing = Some(at);
            return;
        }
        form.replacing = None;
        form.suggested.1 = next.clone();
        let body_box = form.body.clone();
        body_box.update(cx, |state, cx| state.set_value(next, window, cx));
    }

    /// Drops the question whether to replace the description.
    pub fn keep_pull_text(&mut self, cx: &mut Context<Self>) {
        if let Some((_, form)) = self.new_pull_shown() {
            form.replacing = None;
            cx.notify();
        }
    }

    /// What the description can start from, when the repository has templates.
    fn new_pull_starts(&self, form: &NewPullForm, cx: &Context<Self>) -> Option<AnyElement> {
        let templates = &form.target.as_ref()?.templates;
        if templates.is_empty() {
            return None;
        }
        let commits = Start {
            name: "Commits".into(),
            about: "Describe it by its commits".into(),
        };
        let named = templates.iter().map(|template| Start {
            name: template.name.clone().into(),
            about: "Start from this template".into(),
        });
        let starts: Vec<Start> = std::iter::once(commits).chain(named).collect();
        let used = form.template();
        let used = used.and_then(|used| templates.iter().position(|t| t == used));
        crate::templates::choices(
            "new-pull",
            &starts,
            Some(used.map_or(0, |at| at + 1)),
            form.replacing,
            form.sending,
            (Self::use_pull_template, Self::keep_pull_text),
            cx,
        )
    }

    /// Fills the form's boxes with what the commits or the repository's template suggest, where
    /// nothing else was typed.
    fn suggest_new_pull(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.new_pulls.get_mut(root) else {
            return;
        };
        let (title, body) = form.suggestion();
        let (old_title, old_body) =
            std::mem::replace(&mut form.suggested, (title.clone(), body.clone()));
        let (title_box, body_box) = (form.title.clone(), form.body.clone());
        let untouched = |text: &str, old: &str| text.trim().is_empty() || text == old;
        title_box.update(cx, |state, cx| {
            if untouched(&state.value(), &old_title) {
                state.set_value(title, window, cx);
            }
        });
        body_box.update(cx, |state, cx| {
            if untouched(&state.value(), &old_body) {
                state.set_value(body, window, cx);
            }
        });
    }

    /// Lists the branches the pull request can be opened into, in the palette.
    pub fn choose_new_pull_base(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, form)) = self.new_pull_shown() else {
            return;
        };
        let Some(head) = &form.head else {
            return;
        };
        let own = head.push_repository.same(&head.repository);
        let entries = (head.bases.iter())
            .filter(|name| !own || **name != head.branch)
            .map(|name| {
                let action = SetNewPullBase { name: name.clone() };
                crate::palette::Entry::new(action, name.clone(), None).in_use(*name == form.base)
            })
            .collect();
        self.palette_show(
            entries,
            "The branch to open it into",
            "no branch matches",
            window,
            cx,
        );
        self.palette_choose_in_use(cx);
    }

    /// Opens the pull request into branch `name`, reading the commits it would have.
    pub fn set_new_pull_base(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, form)) = self.new_pull_shown() {
            form.base = name.to_owned();
            form.chosen = true;
            form.stack = None;
            self.read_new_pull(window, cx);
        }
    }

    /// Stacks it on the pull request it is opened into, or not.
    pub fn set_new_pull_stacked(&mut self, stack: bool, cx: &mut Context<Self>) {
        if let Some((_, form)) = self.new_pull_shown() {
            form.stack = Some(stack);
            cx.notify();
        }
    }

    /// Opens it as a draft, or not.
    pub fn set_new_pull_draft(&mut self, draft: bool, cx: &mut Context<Self>) {
        if let Some((_, form)) = self.new_pull_shown() {
            form.draft = draft;
            cx.notify();
        }
    }

    /// Lists what can be added of `of` to the pull request being written, or hides the list
    /// when it is the one shown.
    pub fn pick_for_new_pull(&mut self, of: Pick, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, form)) = self.new_pull_shown() else {
            return;
        };
        let shown = form.picking.take().map(|picking| picking.of);
        cx.notify();
        if shown == Some(of) || form.sending || form.head.is_none() {
            return;
        }
        form.picking = Some(Picking::new(of, Self::read_new_pull_picker, window, cx));
        self.read_new_pull_picker(cx);
    }

    /// Reads what the form's open list offers, off the UI thread.
    fn read_new_pull_picker(&mut self, cx: &mut Context<Self>) {
        let Some((repo, form)) = self.new_pull_shown() else {
            return;
        };
        let (Some(head), Some(picking)) = (&form.head, form.picking.as_mut()) else {
            return;
        };
        let (read_id, read) = picking.read(head.repository.clone(), cx);
        let root = repo.root().to_path_buf();
        cx.spawn(async move |this, cx| {
            let found = read.await;
            let _ = this.update(cx, |this, cx| {
                let form = this.new_pulls.get_mut(&root);
                if let Some(picking) = form.and_then(|form| form.picking.as_mut()) {
                    picking.take(read_id, found);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Adds `choice` to what the new pull request gets of `of`, or takes it back.
    fn choose_for_new_pull(&mut self, of: Pick, choice: Choice, add: bool, cx: &mut Context<Self>) {
        if let Some((_, form)) = self.new_pull_shown()
            && !form.sending
        {
            form.chosen_people.choose(of, choice, add);
            cx.notify();
        }
    }

    /// Shows what the pull request would change in a diff tab, or what its commit `commit` does.
    pub fn show_new_pull_changes(
        &mut self,
        commit: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((repo, form)) = self.new_pull_shown() else {
            return;
        };
        let (Some(head), Some(brings)) = (&form.head, &form.brings) else {
            return;
        };
        let (base, rev) = match commit {
            Some(commit) => (None, commit),
            None => (Some(brings.from.clone()), head.oid.clone()),
        };
        self.show_diff_in(repo, base, Some(rev), None, window, cx);
    }

    /// Goes back from the form to the list, keeping what is written.
    pub fn leave_new_pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(list) = self.pull_list.as_mut() {
            list.creating = false;
        }
        self.focus_pull_list(window, cx);
        cx.notify();
    }

    /// Pushes the branch when its remote does not have it as it is, opens the pull request as
    /// the form has it, then shows it in a tab. A failure shows in the form, which keeps its
    /// text.
    pub fn create_pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let connect = cx.default_global::<GitHub>().clone();
        let Some((repo, form)) = self.new_pull_shown() else {
            return;
        };
        if form.sending || form.loading || form.obstacle().is_some() {
            return;
        }
        let (Some(head), Some(target)) = (form.head.clone(), form.target.clone()) else {
            return;
        };
        let title = form.title.read(cx).value().trim().to_owned();
        let body = form.body.read(cx).value().trim().to_owned();
        if title.is_empty() {
            form.error = Some("it needs a title".into());
            cx.notify();
            return;
        }
        form.sending = true;
        form.error = None;
        form.failed = None;
        form.picking = None;
        let (base, draft) = (form.base.clone(), form.draft);
        let under = form.under().filter(|_| form.stacks()).map(|p| p.number);
        let chosen = form.chosen_people.clone();
        let mut pull = PullRequest::unread(head.repository.clone(), 0);
        pull.title = title.clone();
        pull.draft = draft;
        pull.state = PullState::Open;
        let (sent, at) = (repo.clone(), head.clone());
        let created = crate::busy::change("Opening the pull request...", cx, async move {
            // The form shows the commits of the branch as it was read.
            let now = sent.head_branch()?;
            if (&now.branch, &now.oid) != (&at.branch, &at.oid) {
                return Err(format!("{} has moved: read it again", at.branch));
            }
            // A token that is missing fails before anything is pushed.
            let mut client = connect.0(&at.repository.host)?;
            if !now.pushed {
                sent.push_head(&at)?;
            }
            let (number, id) = client.create_pull(&target, &at, &base, &title, &body, draft)?;
            let mut failed = add_chosen(&chosen, &mut client, &id);
            if let Some(under) = under
                && let Err(error) = client.stack_opened(&at, &base, number)
            {
                failed.push(format!("it to a stack with #{under}: {error}"));
            }
            Ok((number, failed))
        });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let created = created.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pull_created(repo, pull, created, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows the pull request just opened, `pull` with the number in `created`, or why it was
    /// not. `created` also says what could not be added to it.
    fn pull_created(
        &mut self,
        repo: Repo,
        mut pull: PullRequest,
        created: Result<(u64, Vec<String>), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (number, failed) = match created {
            Ok(created) => created,
            Err(error) => {
                let lost =
                    detente_core::outbox::lost("the pull request may have been opened", &error);
                let shown = self.new_pulls.get_mut(repo.root()).map(|form| {
                    form.sending = false;
                    match &lost {
                        Some(lost) => form.failed = Some(lost.clone()),
                        None => form.error = Some(error),
                    }
                });
                // The branch is read again, which shows a pull request GitHub has for it.
                if shown.is_some() && lost.is_some() {
                    self.read_new_pull(window, cx);
                }
                return;
            }
        };
        self.new_pulls.remove(repo.root());
        pull.number = number;
        self.reread_lists(cx);
        let list = self.pull_list.as_mut();
        let waiting = list.filter(|l| l.creating && l.repo.root() == repo.root());
        let failed = (!failed.is_empty()).then(|| {
            let failed = failed.join("; ");
            format!("Opened pull request #{number}, but could not add {failed}")
        });
        let Some(list) = waiting else {
            match failed {
                Some(failed) => self.tell(failed, cx),
                None => self.tell_done(format!("Opened pull request #{number}."), cx),
            }
            return;
        };
        list.creating = false;
        if let Err(error) = self.start_pull(repo, pull, None, window, cx) {
            self.tell(error, cx);
        }
        if let Some(failed) = failed {
            self.tell(failed, cx);
        }
    }

    /// Whom and what the new pull request gets, each kind with its button and list; nothing for
    /// a viewer GitHub would not let add them.
    fn new_pull_people(&self, form: &NewPullForm, cx: &Context<Self>) -> Option<AnyElement> {
        let target = form.target.as_ref().filter(|t| t.may_triage())?;
        let kinds = [
            (Pick::Reviewer, "Reviewers"),
            (Pick::Assignee, "Assignees"),
            (Pick::Label, "Labels"),
        ];
        let (open, viewer) = (form.picking.as_ref(), target.viewer.as_ref());
        let does: (Toggle<Self>, Choose<Self>) =
            (Self::pick_for_new_pull, Self::choose_for_new_pull);
        let rows =
            kinds.map(|kind| picker::chosen_row(kind, &form.chosen_people, open, viewer, cx, does));
        Some(v_flex().gap_1().children(rows).into_any_element())
    }

    /// The form, drawn in the list panel.
    pub(crate) fn new_pull_panel(&self, root: &PathBuf, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, warning) = (theme.muted_foreground, theme.warning);
        let Some(form) = self.new_pulls.get(root) else {
            return div().into_any_element();
        };
        // GitHub's own page for it, once GitHub has the branch.
        let there = form.head.as_ref().filter(|head| head.pushed).map(|head| {
            let url = head.compare_url(&form.base);
            let button = Button::new("new-pull-on-github")
                .ghost()
                .xsmall()
                .icon(IconName::ExternalLink)
                .tooltip("Compare the branches on GitHub, and open it there")
                .on_click(move |_, _, cx| cx.open_url(&url));
            div()
                .debug_selector(|| "new-pull-on-github".into())
                .child(button)
        });
        let header = h_flex()
            .justify_between()
            .child(
                Button::new("new-pull-back")
                    .ghost()
                    .xsmall()
                    .icon(IconName::ChevronLeft)
                    .label("Pull requests")
                    .tooltip("Back to the list, keeping what is written")
                    .on_click(cx.listener(|this, _, window, cx| this.leave_new_pull(window, cx))),
            )
            .child(
                h_flex().children(there).child(
                    Button::new("new-pull-refresh")
                        .ghost()
                        .xsmall()
                        .icon(IconName::RefreshCw)
                        .loading(form.loading)
                        .tooltip("Read the branch again")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.read_new_pull(window, cx)),
                        ),
                ),
            );
        let small = |text: String| div().text_xs().text_color(muted).child(text);
        let mut panel =
            v_flex()
                .gap_2()
                .child(header)
                .child(div().text_sm().font_semibold().child(match &form.head {
                    Some(head) => format!("New pull request on {}", head.repository),
                    None => "New pull request".into(),
                }));
        if let Some(head) = &form.head {
            let branches =
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .items_center()
                    .child(crate::chrome::chip(head.head_ref(), muted))
                    .child(Icon::from(IconName::ArrowRight).xsmall().text_color(muted))
                    .child(
                        Button::new("new-pull-base")
                            .outline()
                            .xsmall()
                            .label(form.base.clone())
                            .icon(IconName::ChevronDown)
                            .tooltip("Choose the branch to open it into")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.choose_new_pull_base(window, cx)
                            })),
                    );
            // What it stands on, or could.
            let named = |pull: &OpenBranch| {
                let title = crate::chrome::title(&pull.title, cx);
                div().min_w_0().truncate().text_color(muted).child(title)
            };
            let line = || h_flex().min_w_0().gap_2().text_xs();
            let stacked = match (form.under(), &form.near) {
                (Some(under), _) if form.stackable() => {
                    let stack = Checkbox::new("new-pull-stack")
                        .label(format!("Stack it on #{}", under.number))
                        .checked(form.stacks())
                        .disabled(form.sending)
                        .on_click(cx.listener(|this, stack: &bool, _, cx| {
                            this.set_new_pull_stacked(*stack, cx)
                        }));
                    let stack = div()
                        .flex_none()
                        .debug_selector(|| "new-pull-stack".into())
                        .child(stack);
                    Some(line().child(stack).child(named(under)))
                }
                (Some(under), _) => {
                    let text = format!("On top of #{}", under.number);
                    Some(
                        line()
                            .child(div().flex_none().child(text))
                            .child(named(under)),
                    )
                }
                (None, Some(near)) => {
                    let branch = near.branch.clone();
                    let button = Button::new("new-pull-near")
                        .outline()
                        .xsmall()
                        .label(format!("Open it into #{}", near.number))
                        .tooltip(format!("Its commits are on top of {branch}'s"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set_new_pull_base(&branch, window, cx)
                        }));
                    let button = div()
                        .flex_none()
                        .debug_selector(|| "new-pull-near".into())
                        .child(button);
                    Some(line().child(button).child(named(near)))
                }
                (None, None) => None,
            };
            let noted = |text: String| div().text_xs().text_color(warning).child(text);
            let conflicts = (form.brings.as_ref())
                .filter(|brings| !form.loading && !brings.conflicts.is_empty())
                .map(|brings| {
                    let files = first_of(&brings.conflicts, 3);
                    format!("Conflicts with {} in {files}.", form.base)
                });
            panel = panel
                .child(branches)
                .children(stacked.filter(|_| !form.loading))
                .children((!form.commits.is_empty()).then(|| new_pull_commits(form, cx)))
                .when(!form.loading, |d| d.children(form.obstacle().map(noted)))
                .children(
                    conflicts
                        .map(|text| noted(text).debug_selector(|| "new-pull-conflicts".into())),
                )
                .when(head.uncommitted, |d| {
                    let show = Button::new("new-pull-uncommitted")
                        .outline()
                        .xsmall()
                        .label("Show them")
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some((repo, _)) = this.new_pull_shown() {
                                this.show_diff_in(repo, None, None, None, window, cx);
                            }
                        }));
                    let show = div()
                        .debug_selector(|| "new-pull-uncommitted".into())
                        .child(show);
                    let said = noted("Changes not committed are left out.".into());
                    d.child(h_flex().flex_wrap().gap_2().child(said).child(show))
                });
        }
        if let Some(number) = form.target.as_ref().and_then(|t| t.open) {
            panel = panel.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .text_color(warning)
                    .child(format!("#{number} is open from this branch."))
                    .child(
                        Button::new("new-pull-open")
                            .outline()
                            .xsmall()
                            .label(format!("Show #{number}"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.leave_new_pull(window, cx);
                                if let Err(error) = this.open_listed(number, window, cx) {
                                    this.tell(error, cx);
                                }
                            })),
                    ),
            );
        }
        let ready = !form.sending
            && !form.loading
            && form.target.is_some()
            && form.head.is_some()
            && form.obstacle().is_none();
        let push = form.head.as_ref().filter(|head| !head.pushed);
        let label = match (form.sending, push) {
            (true, _) => "Opening...",
            (false, Some(_)) => "Push and open",
            (false, None) => "Open",
        };
        let people = (form.head.as_ref()).and_then(|_| self.new_pull_people(form, cx));
        let starts = (form.head.as_ref()).and_then(|_| self.new_pull_starts(form, cx));
        panel
            .children(starts)
            .child(Input::new(&form.title).disabled(form.sending))
            .child(
                crate::comments::markdown_box("new-pull", &form.body, forms_page(&form.head))
                    .disabled(form.sending),
            )
            .child(
                Checkbox::new("new-pull-draft")
                    .label("Draft")
                    .checked(form.draft)
                    .on_click(
                        cx.listener(|this, draft: &bool, _, cx| {
                            this.set_new_pull_draft(*draft, cx)
                        }),
                    ),
            )
            .children(people)
            .children(
                push.map(|head| small(format!("Pushes {} to {}.", head.branch, head.push_remote))),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("new-pull-create")
                            .debug_selector(|| "new-pull-create".into())
                            .primary()
                            .small()
                            .label(label)
                            .loading(form.sending)
                            .disabled(!ready)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.create_pull(window, cx)),
                            ),
                    )
                    .child(crate::chrome::send_hint(cx)),
            )
            .children(
                (form.failed.as_deref())
                    .map(|error| sign_in::error_line("new-pull-failed", error, None, cx)),
            )
            .children(
                (form.error.as_deref())
                    .map(|error| sign_in::error_line("new-pull-sign-in", error, None, cx)),
            )
            .into_any_element()
    }
}
