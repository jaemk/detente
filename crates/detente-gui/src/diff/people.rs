//! A pull request's labels, assignees, and reviewers changed on GitHub (REVIEW-2).

use detente_core::github::{Label, Person, PullRequest};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::component::{ActiveTheme, Selectable, Sizable, h_flex, v_flex};
use gpui::{
    AnyElement, AppContext, Context, Entity, InteractiveElement, SharedString, Subscription,
    Window, div, prelude::*,
};

use super::DiffView;

/// What is being added to a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Label,
    Assignee,
    Reviewer,
}

impl Pick {
    /// The word for one, in a button and a selector.
    fn word(self) -> &'static str {
        match self {
            Pick::Label => "label",
            Pick::Assignee => "assignee",
            Pick::Reviewer => "reviewer",
        }
    }
}

/// The list of what can be added, open under its card.
pub(super) struct Picking {
    of: Pick,
    /// What is typed to narrow the list.
    filter: Entity<InputState>,
    /// The repository's labels, or the users matching what is typed, as (node id, name).
    found: Vec<(String, String)>,
    loading: bool,
    error: Option<String>,
    /// Counts reads, so one another replaced is dropped.
    read_id: u64,
    _typed: Subscription,
}

/// A change to a pull request's labels, assignees, or reviewers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeopleChange {
    /// Adds or removes the label with this node id.
    Label { id: String, add: bool },
    /// Assigns or unassigns the user with this node id.
    Assignee { id: String, add: bool },
    /// Requests the review of the user with this node id.
    Reviewer { id: String },
}

impl PeopleChange {
    /// What it changed, after "could not change".
    fn what(&self) -> &'static str {
        match self {
            PeopleChange::Label { .. } => "the labels",
            PeopleChange::Assignee { .. } => "the assignees",
            PeopleChange::Reviewer { .. } => "the reviewers",
        }
    }
}

/// The login of `name`, a login with the user's name after it.
fn login(name: &str) -> &str {
    name.split(' ').next().unwrap_or(name)
}

/// Whether `pull` has the found `(id, name)` already, so it is not offered: the author is never
/// offered as a reviewer, and one who reviewed can be asked again.
fn applied(pull: &PullRequest, of: Pick, id: &str, name: &str) -> bool {
    match of {
        Pick::Label => (pull.labels.iter()).any(|label| label.id == id || label.name == name),
        Pick::Assignee => pull.assignees.iter().any(|a| a.id == id),
        Pick::Reviewer => {
            let author = pull.author.as_deref().map(login);
            let requested = |r: &detente_core::github::Reviewer| {
                r.state.is_none() && r.user_id.as_deref() == Some(id)
            };
            author == Some(name) || pull.reviewers.iter().any(requested)
        }
    }
}

impl DiffView {
    /// Lists what can be added of `of` under its card, or hides the list: with `None`, or when
    /// it is the one shown.
    pub fn pick(
        &mut self,
        of: Option<Pick>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let shown = self.pr.picking.as_ref().map(|p| p.of);
        self.pr.picking = None;
        cx.notify();
        let Some(of) = of.filter(|of| shown != Some(*of)) else {
            return Ok(());
        };
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        if !pull.can_edit {
            return Err("GitHub does not let you edit this pull request".into());
        }
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
        let typed = cx.subscribe_in(&filter, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                // Labels are all read: users are asked for by what is typed.
                if this
                    .pr
                    .picking
                    .as_ref()
                    .is_some_and(|p| p.of != Pick::Label)
                {
                    this.read_picker(cx);
                }
                cx.notify();
            }
        });
        filter.update(cx, |state, cx| state.focus(window, cx));
        self.pr.picking = Some(Picking {
            of,
            filter,
            found: Vec::new(),
            loading: false,
            error: None,
            read_id: 0,
            _typed: typed,
        });
        self.read_picker(cx);
        Ok(())
    }

    /// Reads what the open list offers, off the UI thread.
    fn read_picker(&mut self, cx: &mut Context<Self>) {
        let Some(repository) = self.pull.as_ref().map(|p| p.repository.clone()) else {
            return;
        };
        let Some(picking) = self.pr.picking.as_mut() else {
            return;
        };
        picking.loading = true;
        picking.error = None;
        picking.read_id = crate::pulls::next_read();
        let (of, read_id) = (picking.of, picking.read_id);
        let typed = picking.filter.read(cx).value().trim().to_owned();
        let connect = cx.default_global::<super::GitHub>().clone();
        let read = cx.background_spawn(async move {
            let mut client = connect.0()?;
            Ok::<_, String>(match of {
                Pick::Label => client.repo_labels(&repository)?,
                Pick::Assignee | Pick::Reviewer => (client
                    .assignable_users(&repository, &typed)?)
                .into_iter()
                .map(|Person { id, login }| (id, login))
                .collect(),
            })
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                let picking = this.pr.picking.as_mut();
                let Some(picking) = picking.filter(|p| p.read_id == read_id) else {
                    return;
                };
                picking.loading = false;
                match read {
                    Ok(found) => picking.found = found,
                    Err(error) => picking.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Makes `change` on GitHub, as the user, then reads the pull request again.
    pub fn change_people(
        &mut self,
        change: PeopleChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        if self.pr.acting {
            return Err("a change to the pull request is being sent".into());
        }
        if !pull.can_edit {
            return Err("GitHub does not let you edit this pull request".into());
        }
        let id = pull.id.clone();
        self.pr.acting = true;
        self.pr.sync_error = None;
        self.notice = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, cx);
        let what = change.what();
        let sent = cx.background_spawn(async move {
            let mut client = connect.0()?;
            match change {
                PeopleChange::Label { id: label, add } => client.set_labels(&id, &[label], add),
                PeopleChange::Assignee { id: user, add } => client.set_assignees(&id, &[user], add),
                PeopleChange::Reviewer { id: user } => client.request_review(&id, &user),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update_in(cx, |this, window, cx| {
                this.pr.acting = false;
                match result {
                    Ok(()) => {
                        this.pr.picking = None;
                        let _ = this.refresh_pull(window, cx);
                        // After the refresh, which clears the notice.
                        this.notice = Some(format!("changed {what}"));
                    }
                    Err(error) => {
                        this.pr.sync_error = Some(format!("could not change {what}: {error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// The card's button that lists what can be added of `of`, when the viewer can edit.
    pub(super) fn add_button(&self, of: Pick, cx: &Context<Self>) -> Option<AnyElement> {
        self.pull.as_ref().filter(|p| p.can_edit)?;
        let open = self.pr.picking.as_ref().is_some_and(|p| p.of == of);
        let word = of.word();
        let button = Button::new(SharedString::from(format!("add-{word}")))
            .xsmall()
            .ghost()
            .icon(IconName::Plus)
            .selected(open)
            .tooltip(format!("Add a {word}"))
            .on_click(cx.listener(move |this, _, window, cx| {
                let result = this.pick(Some(of), window, cx);
                this.report(result, cx);
            }));
        let name = div().debug_selector(move || format!("add-{word}"));
        Some(name.child(button).into_any_element())
    }

    /// The list of what can be added of `of`, while it is open.
    pub(super) fn picker_list(&self, of: Pick, cx: &Context<Self>) -> Option<AnyElement> {
        let picking = self.pr.picking.as_ref().filter(|p| p.of == of)?;
        let pull = self.pull.as_ref()?;
        let muted = cx.theme().muted_foreground;
        let typed = picking.filter.read(cx).value().trim().to_lowercase();
        let choices: Vec<&(String, String)> = (picking.found.iter())
            .filter(|(id, name)| !applied(pull, of, id, name))
            .filter(|(_, name)| of != Pick::Label || name.to_lowercase().contains(&typed))
            .collect();
        let none = choices.is_empty().then(|| {
            let why = match (&picking.error, picking.loading) {
                (Some(error), _) => error.clone(),
                (None, true) => "Reading...".into(),
                (None, false) => format!("no other {}", of.word()),
            };
            div().text_xs().text_color(muted).child(why)
        });
        let choices = choices.into_iter().enumerate().map(|(i, (id, name))| {
            let id = id.clone();
            let selector = format!("pick-{id}");
            let pill = crate::picker::pill(("pick", i), name, IconName::Plus, "Add it", cx);
            pill.debug_selector(move || selector).on_click(cx.listener(
                move |this, _, window, cx| {
                    let id = id.clone();
                    let change = match of {
                        Pick::Label => PeopleChange::Label { id, add: true },
                        Pick::Assignee => PeopleChange::Assignee { id, add: true },
                        Pick::Reviewer => PeopleChange::Reviewer { id },
                    };
                    let result = this.change_people(change, window, cx);
                    this.report(result, cx);
                },
            ))
        });
        Some(
            v_flex()
                .gap_1()
                .child(Input::new(&picking.filter).small())
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_1()
                        .children(choices)
                        .children(none),
                )
                .into_any_element(),
        )
    }

    /// The assignees as pills, which remove them when the viewer can edit.
    pub(super) fn assignee_pills(&self, pull: &PullRequest, cx: &Context<Self>) -> Vec<AnyElement> {
        let pills = pull.assignees.iter().enumerate().map(|(i, person)| {
            if !pull.can_edit {
                return div()
                    .text_sm()
                    .child(person.login.clone())
                    .into_any_element();
            }
            let id = person.id.clone();
            let selector = format!("unassign-{id}");
            let tip = "Unassign";
            crate::picker::pill(("assignee", i), &person.login, IconName::X, tip, cx)
                .debug_selector(move || selector)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let (id, add) = (id.clone(), false);
                    let result = this.change_people(PeopleChange::Assignee { id, add }, window, cx);
                    this.report(result, cx);
                }))
                .into_any_element()
        });
        pills.collect()
    }

    /// The button on a label that removes it, when the viewer can edit.
    pub(super) fn remove_label(
        &self,
        i: usize,
        label: &Label,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        self.pull.as_ref().filter(|p| p.can_edit)?;
        let id = label.id.clone();
        let selector = format!("remove-label-{id}");
        let button = Button::new(("remove-label", i))
            .xsmall()
            .ghost()
            .icon(IconName::X)
            .tooltip("Remove the label")
            .on_click(cx.listener(move |this, _, window, cx| {
                let (id, add) = (id.clone(), false);
                let result = this.change_people(PeopleChange::Label { id, add }, window, cx);
                this.report(result, cx);
            }));
        let name = div().debug_selector(move || selector);
        Some(name.child(button).into_any_element())
    }
}
