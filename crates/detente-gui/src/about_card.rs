//! The Details card of an issue and a pull request (REVIEW-15): its milestone, what it is linked
//! to, whether the user is told of it, whether it is locked, and the branches made for an issue. It reads all of it by itself,
//! after the issue or pull request shows.

use std::path::PathBuf;

use detente_core::github::{
    About, Deployment, Linked, LinkedBranch, Milestone, Repository, Subscription, branch_for_issue,
};
use detente_core::recent::Section;
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::component::tooltip::Tooltip;
use gpui::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, h_flex, v_flex,
};
use gpui::{AnyElement, Context, Entity, Hsla, SharedString, Window, div, prelude::*};

use crate::chrome::Answers as _;
use crate::chrome::{field, field_end};
use crate::diff::GitHub;

/// What the card's buttons do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AboutAct {
    /// Puts it in the milestone, or in none.
    Milestone(Option<Milestone>),
    Subscribe(Subscription),
    /// Lets only those who can write to the repository comment, or everyone again.
    Lock(bool),
    /// Makes a branch of this name for the issue.
    Branch(String),
}

pub struct AboutCard {
    pub repository: Repository,
    pub number: u64,
    /// `None` until it is read.
    pub about: Option<About>,
    /// Why it could not be read, or what was asked refused.
    pub error: Option<String>,
    pub reading: bool,
    /// Whether something is being asked of GitHub.
    pub acting: bool,
    /// The repository's open milestones, while one is chosen; `None` within until read.
    pub choosing: Option<Option<Vec<Milestone>>>,
    /// Whether locking it is asked about.
    pub locking: bool,
    /// The box the name of a new branch is written in, while one is made.
    pub naming: Option<Entity<InputState>>,
    /// The work tree a branch of it is checked out in, when it has one.
    folder: Option<PathBuf>,
    /// Counts what makes a running read out of date.
    turn: u64,
}

impl AboutCard {
    pub fn new(repository: Repository, number: u64) -> Self {
        AboutCard {
            repository,
            number,
            about: None,
            error: None,
            reading: false,
            acting: false,
            choosing: None,
            locking: false,
            naming: None,
            folder: None,
            turn: 0,
        }
    }

    /// The card, whose branches are checked out in the work tree `folder`.
    pub fn in_folder(mut self, folder: Option<PathBuf>) -> Self {
        self.folder = folder;
        self
    }

    /// Asks for the name of a new branch, offering one after the issue, or stops asking.
    pub fn name_branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if self.naming.take().is_some() {
            return;
        }
        let title = self.about.as_ref().map_or("", |about| &about.title);
        let name = branch_for_issue(self.number, title);
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        cx.subscribe_in(&input, window, |this, _, event, _, cx| match event {
            InputEvent::PressEnter { .. } => this.make_branch(cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        input.update(cx, |input, cx| input.focus(window, cx));
        self.naming = Some(input);
    }

    /// Makes the branch that is named in the box.
    pub fn make_branch(&mut self, cx: &mut Context<Self>) {
        if let Some(name) = self.branch_named(cx) {
            self.act(AboutAct::Branch(name), cx);
        }
    }

    fn branch_named(&self, cx: &Context<Self>) -> Option<String> {
        let name = self.naming.as_ref()?.read(cx).value().trim().to_owned();
        (!name.is_empty()).then_some(name)
    }

    /// Reads it off the UI thread. A read that fails leaves what an earlier one found.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        self.turn += 1;
        self.reading = true;
        cx.notify();
        let turn = self.turn;
        let connect = cx.default_global::<GitHub>().clone();
        let (repository, number) = (self.repository.clone(), self.number);
        let read =
            cx.background_spawn(
                async move { connect.0(&repository.host)?.about(&repository, number) },
            );
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                // Another read replaced it, or something was changed since it began.
                if this.turn != turn {
                    return;
                }
                this.reading = false;
                match read {
                    Ok(about) => (this.about, this.error) = (Some(about), None),
                    Err(error) if this.about.is_none() => this.error = Some(error),
                    Err(error) => log::info!("reading #{} again: {error}", this.number),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads them again when they could not be read for want of a token.
    pub(crate) fn signed_in(&mut self, cx: &mut Context<Self>) {
        if (self.error.as_deref()).is_some_and(crate::sign_in::of_token) {
            self.error = None;
            self.read(cx);
        }
    }

    /// Lists the open milestones to choose from, reading them, or closes the list.
    pub fn choose_milestone(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.choosing.take().is_some() {
            return;
        }
        self.choosing = Some(None);
        let connect = cx.default_global::<GitHub>().clone();
        let repository = self.repository.clone();
        let read = crate::busy::read("Reading the milestones...", cx, async move {
            connect.0(&repository.host)?.milestones(&repository)
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok(milestones) if this.choosing.is_some() => {
                        this.choosing = Some(Some(milestones));
                    }
                    Ok(_) => {}
                    Err(error) => (this.choosing, this.error) = (None, Some(error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Does `act` on GitHub, then shows it done; when GitHub refuses, the error is shown.
    pub fn act(&mut self, act: AboutAct, cx: &mut Context<Self>) {
        let Some(about) = self.about.clone().filter(|_| !self.acting) else {
            return;
        };
        (self.acting, self.locking, self.choosing, self.error) = (true, false, None, None);
        cx.notify();
        let connect = cx.default_global::<GitHub>().clone();
        let (repository, asked) = (self.repository.clone(), act.clone());
        let sent = crate::busy::spawn("Saving to GitHub...", cx, async move {
            let mut client = connect.0(&repository.host)?;
            match asked {
                AboutAct::Milestone(to) => {
                    client.set_milestone(&about, to.map(|m| m.id).as_deref())
                }
                AboutAct::Subscribe(to) => client.subscribe(&about.id, to),
                AboutAct::Lock(locked) => client.set_locked(&about.id, locked),
                AboutAct::Branch(name) => client.branch_from_issue(&repository, &about.id, &name),
            }
        });
        cx.spawn(async move |this, cx| {
            let sent = sent.await;
            let _ = this.update(cx, |this, cx| {
                this.acting = false;
                match sent {
                    Ok(()) => {
                        if let Some(about) = this.about.as_mut() {
                            match act {
                                AboutAct::Milestone(to) => about.milestone = to,
                                AboutAct::Subscribe(to) => about.subscription = to,
                                AboutAct::Lock(locked) => about.locked = locked,
                                AboutAct::Branch(name) => {
                                    this.naming = None;
                                    about.branches.push(LinkedBranch {
                                        repository: this.repository.clone(),
                                        name,
                                    });
                                }
                            }
                        }
                        // One running may be from before the change.
                        if this.reading {
                            this.read(cx);
                        }
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn button(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        act: AboutAct,
        cx: &Context<Self>,
    ) -> Button {
        let id: SharedString = id.into();
        let named = id.to_string();
        Button::new(id)
            .ghost()
            .xsmall()
            .label(label)
            .disabled(self.acting)
            .debug_selector(move || named.clone())
            .on_answer(cx.listener(move |this, _, _, cx| this.act(act.clone(), cx)))
    }

    fn milestone(&self, about: &About, cx: &Context<Self>) -> Option<AnyElement> {
        if about.milestone.is_none() && !about.can_plan {
            return None;
        }
        let muted = cx.theme().muted_foreground;
        let current = about.milestone.as_ref();
        let change = about.can_plan.then(|| {
            Button::new("milestone-change")
                .ghost()
                .xsmall()
                .label("Change")
                .selected(self.choosing.is_some())
                .disabled(self.acting)
                .debug_selector(|| "milestone-change".into())
                .on_click(cx.listener(|this, _, _, cx| this.choose_milestone(cx)))
        });
        let list = self.choosing.as_ref().map(|milestones| {
            let row = h_flex().flex_wrap().gap_1();
            let Some(milestones) = milestones else {
                return row.text_xs().text_color(muted).child("Reading...");
            };
            let others = milestones.iter().filter(|m| current != Some(*m));
            let none = current
                .map(|_| self.button("milestone-none", "None", AboutAct::Milestone(None), cx));
            let empty = none.is_none() && milestones.is_empty();
            row.children(others.map(|m| {
                let act = AboutAct::Milestone(Some(m.clone()));
                self.button(format!("milestone-{}", m.number), m.title.clone(), act, cx)
                    .outline()
            }))
            .children(none)
            .when(empty, |d| {
                d.text_xs()
                    .text_color(muted)
                    .child("The repository has no open milestones.")
            })
        });
        let title = current.map(|m| div().child(m.title.clone()).into_any_element());
        let title = title.unwrap_or_else(|| crate::chrome::none(cx));
        Some(
            v_flex()
                .gap_1()
                .child({
                    let change = change.map(|change| change.into_any_element());
                    field("Milestone", vec![title], cx).child(field_end(change))
                })
                .children(list)
                .into_any_element(),
        )
    }

    fn subscription(&self, about: &About, cx: &Context<Self>) -> Option<AnyElement> {
        let choices = [
            (
                Subscription::Participating,
                "Participating",
                "Told when you take part or are mentioned",
            ),
            (Subscription::Subscribed, "All", "Told of everything on it"),
            (Subscription::Ignored, "None", "Never told"),
        ];
        about.can_subscribe.then(|| {
            let choices = choices.map(|(to, label, tip)| {
                let id = format!("notify-{}", label.to_lowercase());
                self.button(id, label, AboutAct::Subscribe(to), cx)
                    .selected(about.subscription == to)
                    .tooltip(tip)
                    .into_any_element()
            });
            field("Notifications", choices.into(), cx).into_any_element()
        })
    }

    fn lock(&self, about: &About, cx: &Context<Self>) -> Option<AnyElement> {
        if !about.locked && !about.can_lock {
            return None;
        }
        let row = |says: &'static str, buttons: Vec<AnyElement>| {
            // On more than one line beside its buttons, when it has to be.
            let says = div().min_w_0().child(says);
            field("Comments", vec![says.into_any_element()], cx).child(field_end(buttons))
        };
        Some(
            match (about.locked, self.locking) {
                (true, _) => {
                    let unlock = (about.can_lock).then(|| {
                        let act = AboutAct::Lock(false);
                        (self.button("unlock", "Unlock", act, cx)).into_any_element()
                    });
                    row(
                        "locked: only collaborators can comment",
                        unlock.into_iter().collect(),
                    )
                }
                (false, false) => {
                    let lock = Button::new("lock")
                        .ghost()
                        .xsmall()
                        .label("Lock")
                        .disabled(self.acting)
                        .debug_selector(|| "lock".into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.locking = true;
                            cx.notify();
                        }));
                    row("open", vec![lock.into_any_element()])
                }
                (false, true) => {
                    let lock =
                        (self.button("confirm-lock", "Lock", AboutAct::Lock(true), cx)).danger();
                    let keep = Button::new("keep-unlocked")
                        .ghost()
                        .xsmall()
                        .label("Not yet")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.locking = false;
                            cx.notify();
                        }));
                    let buttons = vec![lock.into_any_element(), keep.into_any_element()];
                    row("Let only collaborators comment?", buttons)
                }
            }
            .into_any_element(),
        )
    }

    /// `name`, then a row for each of `linked`, which opens it here; `None` without any.
    fn links(
        &self,
        name: String,
        key: &'static str,
        linked: &[Linked],
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.list_hover);
        let rows = linked.iter().enumerate().map(|(i, item)| {
            let kind = if item.pull { "pull" } else { "issues" };
            let link = format!("{}/{kind}/{}", item.repository.url(), item.number);
            let title = match item.repository.same(&self.repository) {
                true => format!("#{} {}", item.number, item.title),
                false => format!("{}#{} {}", item.repository, item.number, item.title),
            };
            h_flex()
                .id((key, i))
                .debug_selector(move || format!("{key}-{i}"))
                .gap_2()
                .px_1()
                .rounded_md()
                .cursor_pointer()
                .hover(|d| d.bg(hover))
                .child(div().flex_1().min_w_0().truncate().child(title))
                .child(crate::chrome::chip(
                    item.state.replace('_', " "),
                    linked_color(&item.state, cx),
                ))
                .on_click(move |_, window, cx| {
                    let link = link.clone();
                    window.dispatch_action(Box::new(crate::links::FollowLink { link }), cx)
                })
        });
        (!linked.is_empty()).then(|| {
            v_flex()
                .gap_1()
                .child(div().text_color(muted).child(name))
                .children(rows)
                .into_any_element()
        })
    }

    /// The branches made for an issue, each checked out by its button, and making one.
    fn branches(&self, about: &About, cx: &Context<Self>) -> Option<AnyElement> {
        if about.branches.is_empty() && !about.can_branch {
            return None;
        }
        let new = about.can_branch.then(|| {
            Button::new("new-branch")
                .ghost()
                .xsmall()
                .label("New branch")
                .selected(self.naming.is_some())
                .disabled(self.acting)
                .debug_selector(|| "new-branch".into())
                .on_click(cx.listener(|this, _, window, cx| this.name_branch(window, cx)))
                .into_any_element()
        });
        let rows = about.branches.iter().enumerate().map(|(i, branch)| {
            let name = match branch.repository.same(&self.repository) {
                true => branch.name.clone(),
                false => format!("{}:{}", branch.repository, branch.name),
            };
            let copied = branch.name.clone();
            let check_out = self.folder.clone().map(|root| {
                let action = crate::CheckOutLinked {
                    root,
                    repository: branch.repository.clone(),
                    name: branch.name.clone(),
                };
                Button::new(("check-out-linked", i))
                    .ghost()
                    .xsmall()
                    .label("Check Out")
                    .debug_selector(move || format!("check-out-linked-{i}"))
                    .tooltip("Fetch the branch and switch to it")
                    .on_click(move |_, window, cx| {
                        window.dispatch_action(Box::new(action.clone()), cx)
                    })
            });
            h_flex()
                .debug_selector(move || format!("linked-branch-{i}"))
                .gap_1()
                .px_1()
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(
                    Button::new(("copy-linked", i))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Copy)
                        .tooltip("Copy the branch's name")
                        .debug_selector(move || format!("copy-linked-{i}"))
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(copied.clone()))
                        }),
                )
                .children(check_out)
        });
        let rows: Vec<_> = rows.collect();
        let naming = self.naming.as_ref().map(|input| {
            let make = Button::new("make-branch")
                .primary()
                .small()
                .label("Create")
                .loading(self.acting)
                .disabled(self.acting || self.branch_named(cx).is_none())
                .debug_selector(|| "make-branch".into())
                .on_click(cx.listener(|this, _, _, cx| this.make_branch(cx)));
            h_flex()
                .gap_1()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(input).small().disabled(self.acting)),
                )
                .child(make)
        });
        let none = (rows.is_empty()).then(|| crate::chrome::none(cx));
        Some(
            v_flex()
                .gap_1()
                .child(field("Branches", none.into_iter().collect(), cx).child(field_end(new)))
                .children(rows)
                .children(naming)
                .into_any_element(),
        )
    }

    /// What the last commit was deployed to, each a link to it where GitHub knows one.
    fn deployments(&self, deployments: &[Deployment], cx: &Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.list_hover);
        let rows = deployments.iter().enumerate().map(|(i, deployment)| {
            let state = match deployment.state.as_str() {
                "success" => "deployed".to_owned(),
                state => detente_core::github::run_word(state).to_owned(),
            };
            h_flex()
                .id(("deployment", i))
                .debug_selector(move || format!("deployment-{i}"))
                .gap_2()
                .px_1()
                .rounded_md()
                .child((div().flex_1().min_w_0().truncate()).child(deployment.environment.clone()))
                .when_some(deployment.url.clone(), |d, url| {
                    let to = url.clone();
                    d.cursor_pointer()
                        .hover(|d| d.bg(hover))
                        .tooltip(move |window, cx| Tooltip::new(to.clone()).build(window, cx))
                        .child(Icon::new(IconName::ExternalLink).xsmall().text_color(muted))
                        .on_click(move |_, _, cx| cx.open_url(&url))
                })
                .child(crate::chrome::chip(
                    state,
                    crate::diff::state_color(&deployment.state, cx),
                ))
        });
        (!deployments.is_empty()).then(|| {
            v_flex()
                .gap_1()
                .child(div().text_color(muted).child("Deployments"))
                .children(rows)
                .into_any_element()
        })
    }
}

fn linked_color(state: &str, cx: &gpui::App) -> Hsla {
    let theme = cx.theme();
    match state {
        "open" => theme.success,
        "merged" => theme.magenta,
        _ => theme.muted_foreground,
    }
}

impl Render for AboutCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (border, bg) = (theme.border, theme.background);
        let folded = crate::layout::folded(Section::Details, cx);
        let heading = crate::diff::fold_heading(Section::Details, folded, cx);
        let card = v_flex()
            .debug_selector(|| "about-card".into())
            .p_2()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_sm()
            .child(heading);
        if folded {
            return card;
        }
        let error = self.error.clone().map(|error| {
            let again = self.about.is_none().then(|| {
                Button::new("about-again")
                    .ghost()
                    .xsmall()
                    .icon(IconName::RefreshCw)
                    .label("Try Again")
                    .disabled(self.reading)
                    .debug_selector(|| "about-again".into())
                    .on_click(cx.listener(|this, _, _, cx| this.read(cx)))
            });
            v_flex()
                .items_start()
                .gap_1()
                .debug_selector(|| "about-error".into())
                .child(crate::sign_in::error_line(
                    "about-sign-in",
                    &error,
                    None,
                    cx,
                ))
                .children(again)
        });
        let Some(about) = &self.about else {
            let reading = self.reading && error.is_none();
            return card.children(error).when(reading, |d| {
                d.child(crate::busy::placeholder("about-reading", 2))
            });
        };
        let closes = match about.pull {
            true => "Closes when merged",
            false => "Pull requests that close it",
        };
        let parts = format!("Sub-issues ({})", about.sub_issue_count);
        let left = about
            .sub_issue_count
            .saturating_sub(about.sub_issues.len() as u64);
        let more = (left > 0 && !about.sub_issues.is_empty()).then(|| format!("and {left} more"));
        card.children(self.deployments(&about.deployments, cx))
            .children(self.links(closes.into(), "linked", &about.linked, cx))
            .children(self.links(
                "Duplicate of".into(),
                "duplicate-of",
                about.duplicate_of.as_slice(),
                cx,
            ))
            .children(self.links("Part of".into(), "parent", about.parent.as_slice(), cx))
            .children(self.links("Blocked by".into(), "blocked-by", &about.blocked_by, cx))
            .children(self.links("Blocks".into(), "blocks", &about.blocking, cx))
            .children(self.links(parts, "sub-issue", &about.sub_issues, cx))
            .children(more)
            .children((about.kind.clone()).map(|kind| {
                field("Type", vec![div().child(kind).into_any_element()], cx)
                    .debug_selector(|| "issue-type".into())
            }))
            .children(self.milestone(about, cx))
            .children(self.branches(about, cx))
            .children(self.subscription(about, cx))
            .children(self.lock(about, cx))
            .children(error)
    }
}
