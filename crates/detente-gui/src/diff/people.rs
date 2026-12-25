//! A pull request's labels, assignees, and reviewers changed on GitHub (REVIEW-2).

use detente_core::github::{Label, PullRequest};
use gpui::assets::IconName;
use gpui::component::Sizable;
use gpui::component::button::{Button, ButtonVariants};
use gpui::{AnyElement, Context, InteractiveElement, Window, div, prelude::*};

use crate::picker::{self, Changes, Choice, PeopleChange, Pick, Picking};

use super::DiffView;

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

    /// Makes `change` on GitHub, as the user, then reads the pull request again. It shows at once,
    /// and the list of those to add stays open, to add another: one made while another is sent
    /// is sent after it.
    pub fn change_people(
        &mut self,
        change: PeopleChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        // Its author may ask one who reviewed it to do so again.
        if !pull.can_edit && !pull.may_triage() {
            return Err("GitHub does not let you edit this pull request".into());
        }
        let id = pull.id.clone();
        let what = change.what();
        let doing = format!("Changing {what}...");
        let waiting = self.pr.people.clone();
        if waiting.is_some() {
            self.pr.acting = Some(doing.into());
        } else {
            self.begin(doing, cx)?;
        }
        if let Some(pull) = self.pull.as_mut() {
            change.show_on_pull(pull);
        }
        cx.notify();
        if let Some(changes) = waiting {
            changes.add(change);
            return Ok(());
        }
        let changes = Changes::default();
        changes.add(change);
        self.pr.people = Some(changes.clone());
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        cx.spawn_in(window, async move |this, cx| {
            let sent = changes.send(id, move || connect.client(), cx).await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update_in(cx, |this, window, cx| {
                this.pr.people = None;
                this.pr.acting = None;
                // Also when one was refused, as it shows here. After it, as it clears both.
                let _ = this.refresh_pull(window, cx);
                match sent {
                    Ok(()) => this.say_done(format!("changed {what}"), cx),
                    Err(error) => this.pr.sync_error = Some(error),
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
        let viewer = Choice::from(pull.viewer.clone().filter(|_| may)?);
        Some(picker::assign_yourself(cx, move |this, window, cx| {
            let change = PeopleChange::adding(Pick::Assignee, viewer.clone());
            let result = this.change_people(change, window, cx);
            this.report(result, cx);
        }))
    }

    /// The list of what can be added of `of`, while it is open.
    pub(super) fn picker_list(&self, of: Pick, cx: &Context<Self>) -> Option<AnyElement> {
        let picking = self.pr.picking.as_ref().filter(|p| p.of == of)?;
        let pull = self.pull.as_ref()?;
        let applied = |id: &str, name: &str| applied(pull, of, id, name);
        Some(picking.list(applied, cx, move |this, choice, window, cx| {
            let result = this.change_people(PeopleChange::adding(of, choice), window, cx);
            this.report(result, cx);
        }))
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
            let user = Choice::from(person.clone());
            let selector = format!("unassign-{}", user.id);
            let tip = "Unassign";
            crate::picker::pill(("assignee", i), &person.login, IconName::X, tip, cx)
                .debug_selector(move || selector)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let (user, add) = (user.clone(), false);
                    let change = PeopleChange::Assignee { user, add };
                    let result = this.change_people(change, window, cx);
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
        let label = Choice::from(label.clone());
        let selector = format!("remove-label-{}", label.id);
        let button = Button::new(("remove-label", i))
            .xsmall()
            .ghost()
            .icon(IconName::X)
            .tooltip("Remove the label")
            .on_click(cx.listener(move |this, _, window, cx| {
                let (label, add) = (label.clone(), false);
                let result = this.change_people(PeopleChange::Label { label, add }, window, cx);
                this.report(result, cx);
            }));
        let name = div().debug_selector(move || selector);
        Some(name.child(button).into_any_element())
    }
}
