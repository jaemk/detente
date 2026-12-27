//! A pull request's labels, assignees, and reviewers changed on GitHub (REVIEW-2).

use detente_core::github::{Label, Person, PullRequest, Reviewer};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::tooltip::Tooltip;
use gpui::component::{ActiveTheme, Icon, Sizable, h_flex, v_flex};
use gpui::{AnyElement, Context, InteractiveElement, SharedString, Window, div, prelude::*};

use crate::picker::{self, Applied, Changes, Choice, PeopleChange, Pick, Picking};

use super::DiffView;

/// Whether `pull` has the found `(id, name)` already, so a click takes it back: the author is
/// never offered as a reviewer, and one who reviewed can be asked again.
fn applied(pull: &PullRequest, of: Pick, id: &str, name: &str) -> Applied {
    match of {
        Pick::Label => (pull
            .labels
            .iter()
            .any(|label| label.id == id || label.name == name))
        .into(),
        Pick::Assignee => pull.assignees.iter().any(|a| a.id == id).into(),
        Pick::Reviewer => {
            let author = pull.author.as_deref().map(crate::chrome::login);
            let requested = |r: &Reviewer| r.state.is_none() && r.user_id.as_deref() == Some(id);
            match author == Some(name) {
                true => Applied::Never,
                false => pull.reviewers.iter().any(requested).into(),
            }
        }
    }
}

/// What [`PeopleChange`]s change of `pull`.
fn people_of(pull: &PullRequest) -> (Vec<Label>, Vec<Person>, Vec<Reviewer>) {
    let (labels, assignees) = (pull.labels.clone(), pull.assignees.clone());
    (labels, assignees, pull.reviewers.clone())
}

impl DiffView {
    /// Lists what can be added of `of` under its row, or hides the list: with `None`, or when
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
        let number = pull.number;
        let mut picking = Picking::new(of, Self::read_picker, window, cx);
        picking.pull = Some(number);
        self.pr.picking = Some(picking);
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
        let before = self.pull.as_ref().map(people_of);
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
            let (made, sent) = changes.send(id, move || connect.client(), cx).await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update_in(cx, |this, window, cx| {
                this.pr.people = None;
                this.pr.acting = None;
                // At once: reading it again takes a moment, and may be held.
                if let (Err(_), Some(pull), Some(before)) = (&sent, this.pull.as_mut(), before) {
                    (pull.labels, pull.assignees, pull.reviewers) = before;
                    made.iter().for_each(|change| change.show_on_pull(pull));
                }
                this.read_again(window, cx);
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

    /// Who reviews the pull request, who it is assigned to, its labels, and the tickets its title and
    /// branch name, a row each, with what can be added to one under it while that is listed. Rows with
    /// nothing in them are for a viewer who may add to them.
    pub(super) fn people_rows(&self, pull: &PullRequest, cx: &Context<Self>) -> Vec<AnyElement> {
        let row = |of: Pick, name: &'static str, mut shown: Vec<AnyElement>| {
            let add = self.add_button(of, cx);
            if shown.is_empty() {
                add.as_ref()?;
                shown.push(match of {
                    Pick::Assignee => {
                        (self.assign_yourself(pull, cx)).unwrap_or_else(|| crate::chrome::none(cx))
                    }
                    Pick::Label | Pick::Reviewer => crate::chrome::none(cx),
                });
            }
            let row = crate::chrome::field(name, shown, cx).child(crate::chrome::field_end(
                add.map(|add| add.into_any_element()),
            ));
            let list = self.picker_list(of, cx);
            Some(
                v_flex()
                    .gap_1()
                    .child(row)
                    .children(list)
                    .into_any_element(),
            )
        };
        let reviewers = row(Pick::Reviewer, "Reviewers", self.reviewers(pull, cx));
        let assignees = row(Pick::Assignee, "Assignees", self.assignee_pills(pull, cx));
        let labels = row(Pick::Label, "Labels", self.label_pills(pull, cx));
        let tickets = crate::links::tickets_row(&[&pull.title, &pull.head_ref], cx);
        [reviewers, assignees, labels, tickets]
            .into_iter()
            .flatten()
            .collect()
    }

    /// The reviewers, each with an icon for what their review says, or that it is waited for.
    fn reviewers(&self, pull: &PullRequest, cx: &Context<Self>) -> Vec<AnyElement> {
        let muted = cx.theme().muted_foreground;
        let each = pull.reviewers.iter().map(|reviewer| {
            let state = match reviewer.still_against {
                true => "changes_requested",
                false => reviewer.state.as_deref().unwrap_or("requested"),
            };
            let icon = match state {
                "approved" => IconName::CircleCheck,
                "changes_requested" => IconName::CircleX,
                "requested" => IconName::Clock,
                "dismissed" => IconName::CircleDashed,
                _ => IconName::MessageSquare,
            };
            let did = match state {
                "approved" => "approved",
                "changes_requested" => "requested changes",
                "requested" => "is asked to review",
                "dismissed" => "reviewed, which was dismissed",
                _ => "commented",
            };
            let asked = match reviewer.still_against {
                true => ", and is asked to review again",
                false => "",
            };
            let said = SharedString::from(format!("{} {did}{asked}", reviewer.name));
            // A team's name can be another account's login, and have spaces.
            let user = reviewer.user_id.as_ref();
            let account = reviewer.state.is_some() || user.is_some_and(|id| !id.contains('/'));
            let (badge, login) = match account {
                true => (
                    self.badge(&reviewer.name),
                    crate::chrome::login(&reviewer.name),
                ),
                false => (crate::avatars::badge(&reviewer.name), &*reviewer.name),
            };
            let login = login.to_owned();
            let user = reviewer.user_id.clone();
            let again = user.filter(|_| reviewer.state.is_some()).map(|user| {
                Button::new(SharedString::from(format!("re-request-{user}")))
                    .ghost()
                    .xsmall()
                    .icon(IconName::RefreshCw)
                    .tooltip("Request their review again")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let result = this.request_review(&user, cx);
                        this.report(result, cx);
                    }))
            });
            let asked = reviewer.state.is_none() || reviewer.still_against;
            let back = reviewer
                .user_id
                .clone()
                .filter(|_| asked && pull.may_triage());
            let back = back.map(|id| {
                let selector = format!("unrequest-{id}");
                let change = PeopleChange::Unrequested {
                    user: Choice {
                        id,
                        name: reviewer.name.clone(),
                        color: None,
                    },
                    repository: pull.repository.clone(),
                    number: pull.number,
                };
                Button::new(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .ghost()
                    .xsmall()
                    .icon(IconName::X)
                    .tooltip("Take the request back")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let result = this.change_people(change.clone(), window, cx);
                        this.report(result, cx);
                    }))
            });
            let waits = div().debug_selector(|| "asked-again".into());
            let waits = waits.child(Icon::from(IconName::Clock).xsmall().text_color(muted));
            let selector = format!("reviewer-{login}-{state}");
            h_flex()
                .id(SharedString::from(format!("reviewer-{login}")))
                .debug_selector(move || selector)
                .gap_1()
                .max_w_full()
                .child(badge)
                .child(div().min_w_0().truncate().child(login))
                .child((Icon::from(icon).xsmall()).text_color(super::state_color(state, cx)))
                .children(reviewer.still_against.then_some(waits))
                .children(again)
                .children(back)
                .tooltip(move |window, cx| Tooltip::new(said.clone()).build(window, cx))
                .into_any_element()
        });
        each.collect()
    }

    /// The button that lists what can be added of `of`, when the viewer may add it.
    fn add_button(&self, of: Pick, cx: &Context<Self>) -> Option<AnyElement> {
        self.pull.as_ref().filter(|p| p.may_triage())?;
        let open = self.pr.picking.as_ref().is_some_and(|p| p.of == of);
        Some(picker::add_button(of, open, cx, move |this, window, cx| {
            let result = this.pick(Some(of), window, cx);
            this.report(result, cx);
        }))
    }

    /// The button that assigns the viewer, while nobody is assigned.
    fn assign_yourself(&self, pull: &PullRequest, cx: &Context<Self>) -> Option<AnyElement> {
        let may = pull.may_triage() && pull.assignees.is_empty();
        let viewer = Choice::from(pull.viewer.clone().filter(|_| may)?);
        Some(picker::assign_yourself(cx, move |this, window, cx| {
            let change = PeopleChange::adding(Pick::Assignee, viewer.clone());
            let result = this.change_people(change, window, cx);
            this.report(result, cx);
        }))
    }

    /// The list of what can be added of `of`, while it is open.
    fn picker_list(&self, of: Pick, cx: &Context<Self>) -> Option<AnyElement> {
        let picking = self.pr.picking.as_ref().filter(|p| p.of == of)?;
        let pull = self.pull.as_ref()?;
        let applied = |id: &str, name: &str| applied(pull, of, id, name);
        let (repository, number) = (pull.repository.clone(), pull.number);
        let pick =
            move |this: &mut Self, user, add, window: &mut Window, cx: &mut Context<Self>| {
                let change = match (of, add) {
                    (Pick::Reviewer, false) => {
                        let (repository, number) = (repository.clone(), number);
                        PeopleChange::Unrequested {
                            user,
                            repository,
                            number,
                        }
                    }
                    (of, add) => PeopleChange::choosing(of, user, add),
                };
                let result = this.change_people(change, window, cx);
                this.report(result, cx);
            };
        Some(picking.list(applied, cx, pick, |this, window, cx| {
            let result = this.pick(None, window, cx);
            this.report(result, cx);
        }))
    }

    /// The assignees as pills, which remove them when the viewer may.
    fn assignee_pills(&self, pull: &PullRequest, cx: &Context<Self>) -> Vec<AnyElement> {
        let pills = pull.assignees.iter().enumerate().map(|(i, person)| {
            if !pull.may_triage() {
                return (h_flex().gap_1())
                    .child(self.badge(&person.login))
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

    /// The labels, which a click takes off when the viewer may.
    fn label_pills(&self, pull: &PullRequest, cx: &Context<Self>) -> Vec<AnyElement> {
        let pills = pull.labels.iter().enumerate().map(|(i, label)| {
            let (name, color) = (&label.name, &label.color);
            if !pull.may_triage() {
                return crate::chrome::label(name.clone(), color, cx).into_any_element();
            }
            let selector = format!("remove-label-{}", label.id);
            let label = Choice::from(label.clone());
            let tip = "Remove the label";
            picker::label_pill(("remove-label", i), name, color, IconName::X, tip, cx)
                .debug_selector(move || selector)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let (label, add) = (label.clone(), false);
                    let result = this.change_people(PeopleChange::Label { label, add }, window, cx);
                    this.report(result, cx);
                }))
                .into_any_element()
        });
        pills.collect()
    }
}
