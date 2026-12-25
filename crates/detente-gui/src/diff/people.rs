//! A pull request's labels, assignees, and reviewers changed on GitHub (REVIEW-2).

use detente_core::github::{Label, PullRequest};
use gpui::assets::IconName;
use gpui::component::Sizable;
use gpui::component::button::{Button, ButtonVariants};
use gpui::{AnyElement, Context, InteractiveElement, Window, div, prelude::*};

use crate::picker::{self, Choice, Pick, Picking};

use super::DiffView;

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

/// Whether `pull` has the found `(id, name)` already, so it is not offered: the author is never
/// offered as a reviewer, and one who reviewed can be asked again.
fn applied(pull: &PullRequest, of: Pick, id: &str, name: &str) -> bool {
    match of {
        Pick::Label => (pull.labels.iter()).any(|label| label.id == id || label.name == name),
        Pick::Assignee => pull.assignees.iter().any(|a| a.id == id),
        Pick::Reviewer => {
            let author = pull.author.as_deref().map(crate::chrome::login);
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
        if !pull.may_triage() {
            return Err("that takes triage access to the repository".into());
        }
        self.pr.picking = Some(Picking::new(of, Self::read_picker, window, cx));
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
        let (read_id, read) = picking.read(repository, cx);
        cx.spawn(async move |this, cx| {
            let found = read.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(picking) = this.pr.picking.as_mut() {
                    picking.take(read_id, found);
                    cx.notify();
                }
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
        // Its author may ask one who reviewed it to do so again.
        if !pull.can_edit && !pull.may_triage() {
            return Err("GitHub does not let you edit this pull request".into());
        }
        let id = pull.id.clone();
        self.pr.acting = true;
        self.pr.sync_error = None;
        self.notice = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let what = change.what();
        let sent = crate::busy::spawn("Saving to GitHub...", cx, async move {
            let mut client = connect.client()?;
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
                        this.say_done(format!("changed {what}"), cx);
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

    /// The card's button that lists what can be added of `of`, when the viewer may add it.
    pub(super) fn add_button(&self, of: Pick, cx: &Context<Self>) -> Option<AnyElement> {
        self.pull.as_ref().filter(|p| p.may_triage())?;
        let open = self.pr.picking.as_ref().is_some_and(|p| p.of == of);
        Some(picker::add_button(of, open, cx, move |this, window, cx| {
            let result = this.pick(Some(of), window, cx);
            this.report(result, cx);
        }))
    }

    /// The button that assigns the viewer, while nobody is assigned.
    pub(super) fn assign_yourself(
        &self,
        pull: &PullRequest,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let may = pull.may_triage() && pull.assignees.is_empty();
        let id = pull.viewer.as_ref().filter(|_| may)?.id.clone();
        Some(picker::assign_yourself(cx, move |this, window, cx| {
            let (id, add) = (id.clone(), true);
            let result = this.change_people(PeopleChange::Assignee { id, add }, window, cx);
            this.report(result, cx);
        }))
    }

    /// The list of what can be added of `of`, while it is open.
    pub(super) fn picker_list(&self, of: Pick, cx: &Context<Self>) -> Option<AnyElement> {
        let picking = self.pr.picking.as_ref().filter(|p| p.of == of)?;
        let pull = self.pull.as_ref()?;
        let applied = |id: &str, name: &str| applied(pull, of, id, name);
        Some(
            picking.list(applied, cx, move |this, Choice { id, .. }, window, cx| {
                let change = match of {
                    Pick::Label => PeopleChange::Label { id, add: true },
                    Pick::Assignee => PeopleChange::Assignee { id, add: true },
                    Pick::Reviewer => PeopleChange::Reviewer { id },
                };
                let result = this.change_people(change, window, cx);
                this.report(result, cx);
            }),
        )
    }

    /// The assignees as pills, which remove them when the viewer may.
    pub(super) fn assignee_pills(&self, pull: &PullRequest, cx: &Context<Self>) -> Vec<AnyElement> {
        let pills = pull.assignees.iter().enumerate().map(|(i, person)| {
            if !pull.may_triage() {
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

    /// The button on a label that removes it, when the viewer may.
    pub(super) fn remove_label(
        &self,
        i: usize,
        label: &Label,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        self.pull.as_ref().filter(|p| p.may_triage())?;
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
