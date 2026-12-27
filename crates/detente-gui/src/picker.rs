//! Choosing the labels and people of an issue or pull request: the pill that adds or removes
//! one, the list of those to add, those chosen for one still being written, and the changes sent
//! to one on GitHub.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use detente_core::github::{Client, Issue, Label, Person, PullRequest, Repository, Reviewer};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{Enter, Escape, Input, InputEvent, InputState};
use gpui::component::{ActiveTheme, Icon, Selectable, Sizable, h_flex, v_flex};
use gpui::{
    AnyElement, App, AppContext, AsyncApp, Context, Div, ElementId, Entity, InteractiveElement,
    MouseButton, SharedString, Stateful, Subscription, Task, Window, div, prelude::*, px,
};

use crate::diff::GitHub;

/// `name` as a pill with `icon` after it and `tip` saying what a click does; the caller adds the
/// click.
pub(crate) fn pill(
    id: impl Into<ElementId>,
    name: &str,
    icon: IconName,
    tip: &'static str,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let (muted, fg, hover) = (theme.muted_foreground, theme.foreground, theme.list_hover);
    h_flex()
        .id(id)
        .gap_1()
        .px(px(6.))
        .rounded_sm()
        .text_xs()
        .bg(muted.opacity(0.15))
        .text_color(fg)
        .cursor_pointer()
        .hover(move |d| d.bg(hover))
        // The keys stay in the box that narrows the list.
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .child(SharedString::from(name.to_owned()))
        .child(Icon::new(icon).xsmall().text_color(muted))
        .tooltip(move |window, cx| gpui::component::tooltip::Tooltip::new(tip).build(window, cx))
}

/// A [`pill`] of a label, in its color `hex`.
pub(crate) fn label_pill(
    id: impl Into<ElementId>,
    name: &str,
    hex: &str,
    icon: IconName,
    tip: &'static str,
    cx: &App,
) -> Stateful<Div> {
    let color = crate::chrome::label_color(hex, cx);
    pill(id, name, icon, tip, cx)
        .rounded_md()
        .border_1()
        .border_color(color)
        .bg(color.opacity(0.2))
}

/// What is being added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Label,
    Assignee,
    Reviewer,
}

impl Pick {
    /// The word for one, in a button and a selector.
    pub(crate) fn word(self) -> &'static str {
        match self {
            Pick::Label => "label",
            Pick::Assignee => "assignee",
            Pick::Reviewer => "reviewer",
        }
    }
}

/// The button that lists what can be added of `of`, or hides the list while it is `open`.
pub(crate) fn add_button<V: 'static>(
    of: Pick,
    open: bool,
    cx: &Context<V>,
    click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> AnyElement {
    let word = of.word();
    let button = Button::new(SharedString::from(format!("add-{word}")))
        .xsmall()
        .ghost()
        .icon(IconName::Plus)
        .selected(open)
        .tooltip(format!("Add a {word}"))
        .on_click(cx.listener(move |this, _, window, cx| click(this, window, cx)));
    let named = div().debug_selector(move || format!("add-{word}"));
    named.child(button).into_any_element()
}

/// The button that assigns the viewer, for where nobody is assigned.
pub(crate) fn assign_yourself<V: 'static>(
    cx: &Context<V>,
    click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> AnyElement {
    let button = Button::new("assign-yourself")
        .xsmall()
        .ghost()
        .label("Assign yourself")
        .on_click(cx.listener(move |this, _, window, cx| click(this, window, cx)));
    let named = div().debug_selector(|| "assign-yourself".into());
    named.child(button).into_any_element()
}

/// A change to the labels, assignees, or reviewers of an issue or pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeopleChange {
    /// Adds or removes the label.
    Label { label: Choice, add: bool },
    /// Assigns or unassigns the user.
    Assignee { user: Choice, add: bool },
    /// Requests the review of the user, the bot, or the team.
    Reviewer { user: Choice },
    /// Takes that back for pull request `number` of `repository`.
    Unrequested {
        user: Choice,
        repository: Repository,
        number: u64,
    },
}

impl PeopleChange {
    /// The change that adds `choice` of `of`.
    pub(crate) fn adding(of: Pick, choice: Choice) -> Self {
        match of {
            Pick::Label => PeopleChange::Label {
                label: choice,
                add: true,
            },
            Pick::Assignee => PeopleChange::Assignee {
                user: choice,
                add: true,
            },
            Pick::Reviewer => PeopleChange::Reviewer { user: choice },
        }
    }

    /// The change that adds `choice` of `of`, or with `add` false takes it back, for a label or
    /// an assignee: a request for a review is taken back by [`PeopleChange::Unrequested`].
    pub(crate) fn choosing(of: Pick, choice: Choice, add: bool) -> Self {
        match of {
            Pick::Label => PeopleChange::Label { label: choice, add },
            Pick::Assignee => PeopleChange::Assignee { user: choice, add },
            Pick::Reviewer => PeopleChange::Reviewer { user: choice },
        }
    }

    /// What it changes, after "could not change".
    pub(crate) fn what(&self) -> &'static str {
        match self {
            PeopleChange::Label { .. } => "the labels",
            PeopleChange::Assignee { .. } => "the assignees",
            PeopleChange::Reviewer { .. } | PeopleChange::Unrequested { .. } => "the reviewers",
        }
    }

    /// Shows it on `pull` before GitHub has it.
    pub(crate) fn show_on_pull(&self, pull: &mut PullRequest) {
        match self {
            PeopleChange::Label { label, add } => {
                pull.labels.retain(|l| l.id != label.id);
                if *add {
                    pull.labels.push(Label {
                        id: label.id.clone(),
                        name: label.name.clone(),
                        color: label.color.clone().unwrap_or_default(),
                    });
                }
            }
            PeopleChange::Assignee { user, add } => {
                pull.assignees.retain(|a| a.id != user.id);
                if *add {
                    pull.assignees.push(Person {
                        id: user.id.clone(),
                        login: user.name.clone(),
                    });
                }
            }
            PeopleChange::Reviewer { user } => {
                let of_user = |r: &Reviewer| r.user_id.as_ref() == Some(&user.id);
                let against = pull.reviewers.iter().any(|r| of_user(r) && r.against());
                pull.reviewers.retain(|r| !of_user(r));
                pull.reviewers.push(Reviewer {
                    name: user.name.clone(),
                    state: None,
                    user_id: Some(user.id.clone()),
                    still_against: against,
                });
            }
            // What they said before, if they did, is there once GitHub is read again.
            PeopleChange::Unrequested { user, .. } => {
                (pull.reviewers).retain(|r| r.user_id.as_ref() != Some(&user.id));
            }
        }
    }

    /// Shows it on `issue`, which has no reviewers, before GitHub has it.
    pub(crate) fn show_on_issue(&self, issue: &mut Issue) {
        match self {
            PeopleChange::Label { label, add } => {
                let color = label.color.clone().unwrap_or_default();
                let of = (&label.id, [&label.name, &color]);
                let lists = [&mut issue.labels, &mut issue.label_colors];
                change_lists(&mut issue.label_ids, lists, of, *add);
            }
            PeopleChange::Assignee { user, add } => {
                let of = (&user.id, [&user.name]);
                let lists = [&mut issue.assignees];
                change_lists(&mut issue.assignee_ids, lists, of, *add);
            }
            PeopleChange::Reviewer { .. } | PeopleChange::Unrequested { .. } => {}
        }
    }

    /// Makes it on GitHub, to the issue or pull request with node id `to`.
    fn send(self, client: &mut Client, to: &str) -> Result<(), String> {
        match self {
            PeopleChange::Label { label, add } => client.set_labels(to, &[label.id], add),
            PeopleChange::Assignee { user, add } => client.set_assignees(to, &[user.id], add),
            PeopleChange::Reviewer { user } => client.request_review(to, &user.id),
            PeopleChange::Unrequested {
                user,
                repository,
                number,
            } => {
                let named = user.id.contains('/') || user.id.ends_with("[bot]");
                let login = match named {
                    true => user.id.as_str(),
                    false => crate::chrome::login(&user.name),
                };
                client.unrequest_review(&repository, number, login)
            }
        }
    }
}

/// Adds the one with node id `id` to `ids` and its `values` to the `lists` that go with it, or
/// takes them out.
fn change_lists<const N: usize>(
    ids: &mut Vec<String>,
    lists: [&mut Vec<String>; N],
    (id, values): (&String, [&String; N]),
    add: bool,
) {
    let at = ids.iter().position(|i| i == id);
    if at.is_some() == add {
        return;
    }
    if let Some(at) = at {
        ids.remove(at);
    } else {
        ids.push(id.clone());
    }
    for (list, value) in lists.into_iter().zip(values) {
        match at {
            Some(at) if at < list.len() => drop(list.remove(at)),
            Some(_) => {}
            None => list.push(value.clone()),
        }
    }
}

/// The changes to one issue or pull request that wait for one being sent: several labels are
/// picked faster than GitHub takes them.
#[derive(Clone, Default)]
pub(crate) struct Changes(Rc<RefCell<VecDeque<PeopleChange>>>);

impl Changes {
    /// Sends `change` after those that wait.
    pub(crate) fn add(&self, change: PeopleChange) {
        self.0.borrow_mut().push_back(change);
    }

    /// Sends those that wait to the issue or pull request with node id `to`, one after another,
    /// also those added meanwhile. Gives those GitHub made, and why the first that it refused was,
    /// once the others are sent. Nothing is awaited once the last is.
    pub(crate) async fn send(
        &self,
        to: String,
        client: impl Fn() -> Result<Client, String> + Clone + Send + 'static,
        cx: &mut AsyncApp,
    ) -> (Vec<PeopleChange>, Result<(), String>) {
        let (mut made, mut result) = (Vec::new(), Ok(()));
        loop {
            let Some(change) = self.0.borrow_mut().pop_front() else {
                return (made, result);
            };
            let what = change.what();
            let (to, client, sending) = (to.clone(), client.clone(), change.clone());
            let sent = cx.update(|cx| {
                crate::busy::spawn(format!("Changing {what}..."), cx, async move {
                    sending.send(&mut client()?, &to)
                })
            });
            match sent.await {
                Ok(()) => made.push(change),
                Err(error) => {
                    result = result.and(Err(format!("could not change {what}: {error}")));
                }
            }
        }
    }
}

/// The labels, assignees, and reviewers chosen for an issue or a pull request being written.
#[derive(Debug, Clone, Default)]
pub struct Chosen {
    pub labels: Vec<Choice>,
    pub assignees: Vec<Choice>,
    pub reviewers: Vec<Choice>,
}

impl Chosen {
    pub(crate) fn of(&self, of: Pick) -> &[Choice] {
        match of {
            Pick::Label => &self.labels,
            Pick::Assignee => &self.assignees,
            Pick::Reviewer => &self.reviewers,
        }
    }

    /// The node ids of those chosen of `of`.
    pub(crate) fn ids(&self, of: Pick) -> Vec<String> {
        self.of(of).iter().map(|choice| choice.id.clone()).collect()
    }

    /// Adds `choice` to what is chosen of `of`, or takes it back.
    pub(crate) fn choose(&mut self, of: Pick, choice: Choice, add: bool) {
        let chosen = match of {
            Pick::Label => &mut self.labels,
            Pick::Assignee => &mut self.assignees,
            Pick::Reviewer => &mut self.reviewers,
        };
        chosen.retain(|c| c.id != choice.id);
        if add {
            chosen.push(choice);
        }
    }
}

/// Lists what can be added of a kind in view `V`, or hides the list.
pub(crate) type Toggle<V> = fn(&mut V, Pick, &mut Window, &mut Context<V>);

/// Adds a choice to what view `V` has chosen of a kind, or takes it back.
pub(crate) type Choose<V> = fn(&mut V, Pick, Choice, bool, &mut Context<V>);

/// A row for what is `chosen` of `of`: each a pill that takes it back, the button that lists
/// those to add, and the list `open`, when it is of `of`. `viewer` is who writes it, whom it can
/// be assigned to with one click and who is not offered as its reviewer.
pub(crate) fn chosen_row<V: 'static>(
    (of, title): (Pick, &'static str),
    chosen: &Chosen,
    open: Option<&Picking>,
    viewer: Option<&Person>,
    cx: &Context<V>,
    (toggle, choose): (Toggle<V>, Choose<V>),
) -> AnyElement {
    let chosen = chosen.of(of);
    let pills = chosen.iter().map(|choice| {
        let selector = format!("unpick-{}", choice.id);
        let id = SharedString::from(selector.clone());
        let taken = choice.clone();
        choice
            .pill(id, IconName::X, "Take it back", cx)
            .debug_selector(move || selector)
            .on_click(cx.listener(move |this, _, _, cx| choose(this, of, taken.clone(), false, cx)))
    });
    let open = open.filter(|picking| picking.of == of);
    let add = add_button(of, open.is_some(), cx, move |this, window, cx| {
        toggle(this, of, window, cx)
    });
    let yourself = viewer.filter(|_| of == Pick::Assignee && chosen.is_empty());
    let yourself = yourself.map(|viewer| {
        let viewer = Choice::from(viewer.clone());
        assign_yourself(cx, move |this, _, cx| {
            choose(this, of, viewer.clone(), true, cx)
        })
    });
    let list = open.map(|picking| {
        let own = |id: &str| of == Pick::Reviewer && viewer.is_some_and(|v| v.id == id);
        let applied = |id: &str, _: &str| match (own(id), chosen.iter().any(|c| c.id == id)) {
            (true, _) => Applied::Never,
            (false, chosen) => chosen.into(),
        };
        let pick = move |this: &mut V, choice, add, _: &mut Window, cx: &mut Context<V>| {
            choose(this, of, choice, add, cx)
        };
        picking.list(applied, cx, pick, move |this, window, cx| {
            toggle(this, of, window, cx)
        })
    });
    let muted = cx.theme().muted_foreground;
    let row = h_flex()
        .flex_wrap()
        .gap_1()
        .items_center()
        .child(div().text_xs().text_color(muted).child(title))
        .children(pills)
        .children(yourself)
        .child(add);
    v_flex()
        .gap_1()
        .child(row)
        .children(list)
        .into_any_element()
}

/// Where a choice of a list stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Applied {
    /// It can be added.
    Free,
    /// It is added: it stays in the list, marked, and a click takes it back.
    Chosen,
    /// It is not offered: a pull request's author as its reviewer.
    Never,
}

impl From<bool> for Applied {
    /// Whether it is chosen.
    fn from(chosen: bool) -> Self {
        match chosen {
            true => Applied::Chosen,
            false => Applied::Free,
        }
    }
}

/// The list of what can be added.
pub(crate) struct Picking {
    pub(crate) of: Pick,
    /// What is typed to narrow the list.
    filter: Entity<InputState>,
    /// The number of the pull request it is for, once that is opened.
    pub(crate) pull: Option<u64>,
    /// The reviewers GitHub suggests, once read.
    suggested: Option<Vec<Choice>>,
    /// The repository's labels, or the users matching what is typed, those suggested first.
    found: Vec<Choice>,
    loading: bool,
    error: Option<String>,
    /// Counts reads, so one another replaced is dropped.
    read_id: u64,
    _typed: Subscription,
}

/// What a read of the list finds: the reviewers GitHub suggests, and all there are for what was
/// typed.
pub(crate) type Found = Result<(Vec<Choice>, Vec<Choice>), String>;

/// The team `typed` names as `ORG/SLUG`. Listing the teams takes more access than asking one.
fn team_named(typed: &str) -> Option<Choice> {
    let plain = |part: &str| {
        let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
        !part.is_empty() && part.chars().all(allowed)
    };
    let (org, slug) = typed.split_once('/')?;
    (plain(org) && plain(slug)).then(|| Choice {
        id: typed.to_owned(),
        name: typed.to_owned(),
        color: None,
    })
}

/// One that can be added: its node id (for a reviewer, what
/// [`request_review`](Client::request_review) takes), its name, and a label's color.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
}

impl Choice {
    /// Whether its name has `typed`, which is in lowercase.
    fn matches(&self, typed: &str) -> bool {
        self.name.to_lowercase().contains(typed)
    }

    /// It as a pill: a label's in its color.
    fn pill(
        &self,
        id: impl Into<ElementId>,
        icon: IconName,
        tip: &'static str,
        cx: &App,
    ) -> Stateful<Div> {
        match &self.color {
            Some(color) => label_pill(id, &self.name, color, icon, tip, cx),
            None => pill(id, &self.name, icon, tip, cx),
        }
    }
}

impl From<Label> for Choice {
    fn from(label: Label) -> Self {
        Choice {
            id: label.id,
            name: label.name,
            color: Some(label.color),
        }
    }
}

impl From<Person> for Choice {
    fn from(person: Person) -> Self {
        Choice {
            id: person.id,
            name: person.login,
            color: None,
        }
    }
}

impl Picking {
    /// A list of `of`, its filter box focused. `ask` runs when what is typed asks GitHub again:
    /// for users, as the labels are all read at once.
    pub(crate) fn new<V: 'static>(
        of: Pick,
        ask: fn(&mut V, &mut Context<V>),
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let hint = match of {
            Pick::Reviewer => "Filter, or a team as org/team",
            Pick::Label | Pick::Assignee => "Filter",
        };
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let typed = cx.subscribe_in(&filter, window, move |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if of != Pick::Label {
                    ask(this, cx);
                }
                cx.notify();
            }
        });
        filter.update(cx, |state, cx| state.focus(window, cx));
        Picking {
            of,
            filter,
            pull: None,
            suggested: None,
            found: Vec::new(),
            loading: false,
            error: None,
            read_id: 0,
            _typed: typed,
        }
    }

    /// Starts reading what `repository` offers, off the UI thread: the read's number, for
    /// [`Picking::take`], and its result.
    pub(crate) fn read(&mut self, repository: Repository, cx: &mut App) -> (u64, Task<Found>) {
        self.loading = true;
        self.error = None;
        self.read_id = crate::pulls::next_read();
        let of = self.of;
        let typed = self.filter.read(cx).value().trim().to_owned();
        let (pull, suggested) = (self.pull, self.suggested.clone());
        let connect = cx.default_global::<GitHub>().clone();
        let read = crate::busy::read("Reading from GitHub...", cx, async move {
            let mut client = connect.0(&repository.host)?;
            let suggested = match (of, suggested) {
                (Pick::Reviewer, None) => {
                    // A GitHub Enterprise server may not have them, and the list does without.
                    let people = client.suggested_reviewers(&repository, pull);
                    let people = people.unwrap_or_default().into_iter();
                    people.map(Choice::from).collect()
                }
                (_, suggested) => suggested.unwrap_or_default(),
            };
            let all: Vec<Choice> = match of {
                Pick::Label => (client.repo_labels(&repository)?.into_iter())
                    .map(Choice::from)
                    .collect(),
                Pick::Assignee | Pick::Reviewer => {
                    let users = client.assignable_users(&repository, &typed)?;
                    users.into_iter().map(Choice::from).collect()
                }
            };
            let typed = typed.to_lowercase();
            let mut found = suggested.clone();
            found.retain(|c| c.matches(&typed));
            let others = all.into_iter().filter(|c| !found.contains(c));
            let others: Vec<Choice> = others.collect();
            found.extend(others);
            Ok((suggested, found))
        });
        (self.read_id, read)
    }

    /// Takes what read `read_id` found, unless a later one replaced it.
    pub(crate) fn take(&mut self, read_id: u64, found: Found) {
        if read_id != self.read_id {
            return;
        }
        self.loading = false;
        match found {
            Ok((suggested, found)) => {
                self.suggested = Some(suggested);
                self.found = found;
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// The filter box, and those found, each a pill that `pick`s it, with `true`, or takes it
    /// back, with `false`, when it is `applied` (by id and name): it stays where it was, marked.
    /// Those that are [`Applied::Never`] are left out. A team typed for a reviewer is offered as
    /// it is. In the box, enter picks the first match of what is typed that is not chosen, and
    /// escape is `close`.
    pub(crate) fn list<V: 'static, A: Into<Applied>>(
        &self,
        applied: impl Fn(&str, &str) -> A,
        cx: &Context<V>,
        pick: impl Fn(&mut V, Choice, bool, &mut Window, &mut Context<V>) + Clone + 'static,
        close: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let asked = self.filter.read(cx).value().trim().to_lowercase();
        let team = team_named(&asked).filter(|_| self.of == Pick::Reviewer);
        let listed = (team.into_iter().chain(self.found.iter().cloned()))
            .map(|c| (applied(&c.id, &c.name).into(), c))
            .filter(|(applied, _)| *applied != Applied::Never);
        let left: Vec<(Applied, Choice)> = listed.collect();
        let choices: Vec<&(Applied, Choice)> = (left.iter())
            .filter(|(_, c)| self.of != Pick::Label || c.matches(&asked))
            .collect();
        let none = match (&self.error, self.loading) {
            (Some(error), _) => Some(error.clone()),
            (None, true) if choices.is_empty() => Some("Reading...".into()),
            (None, false) if choices.is_empty() => Some(format!("no other {}", self.of.word())),
            _ => None,
        };
        let none = none.map(|why| div().text_xs().text_color(muted).child(why));
        let choices = choices
            .into_iter()
            .enumerate()
            .map(|(i, (applied, choice))| {
                let (choice, pick, chosen) =
                    (choice.clone(), pick.clone(), *applied == Applied::Chosen);
                let (icon, tip, name) = match chosen {
                    true => (IconName::Check, "Take it back", "picked"),
                    false => (IconName::Plus, "Add it", "pick"),
                };
                let selector = format!("{name}-{}", choice.id);
                choice
                    .pill((name, i), icon, tip, cx)
                    .debug_selector(move || selector)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        pick(this, choice.clone(), !chosen, window, cx);
                    }))
            });
        let pills = h_flex().flex_wrap().gap_1().children(choices);
        // Users found by their names are of what was asked: until its answer is here, a login has
        // to have what is typed.
        let answered = self.of != Pick::Label && !self.loading && self.error.is_none();
        let filter = self.filter.clone();
        let enter = cx.listener(move |this, _: &Enter, window, cx| {
            let typed = filter.read(cx).value().trim().to_lowercase();
            if typed.is_empty() {
                return;
            }
            let answers = answered && typed == asked;
            let first =
                (left.iter()).find(|(a, c)| *a == Applied::Free && (answers || c.matches(&typed)));
            if let Some((_, first)) = first.cloned() {
                pick(this, first, true, window, cx);
                // The next can be typed over it.
                filter.update(cx, |filter, cx| filter.select_all(window, cx));
            }
        });
        let escape = cx.listener(move |this, _: &Escape, window, cx| close(this, window, cx));
        v_flex()
            .gap_1()
            .on_action(enter)
            .on_action(escape)
            .child(Input::new(&self.filter).small())
            .child(pills)
            .children(none)
            .into_any_element()
    }
}
