//! The tab of a GitHub Actions run (REVIEW-14): how it and its jobs stand, what it waits for a
//! person to approve, and the buttons to approve, cancel, and start it again.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::time::Duration;

use detente_core::git::Repo;
use detente_core::github::{ActionRun, Artifact, Gate, Job, Repository, RunPage, Step, run_word};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::input::{Input, InputState};
use gpui::component::tooltip::Tooltip;
use gpui::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui::{
    AnyElement, Context, Entity, FocusHandle, SharedString, Task, Window, div, prelude::*, px,
};

use crate::chrome::Answers as _;
use crate::diff::{GitHub, check_icon, check_rank, counted, state_color};
use crate::workspace::{View, Workspace};

/// How often it is seen whether the run is to be read again, and after how many of those one
/// that goes on is, or one just acted on, which GitHub takes a moment to show.
const TICK: Duration = Duration::from_secs(3);
const TICKS: u32 = 4;
const TICKS_ACTED: u32 = 1;
/// The most steps in a row that passed or were skipped which a job lists each of, when it shows
/// for another.
const STEPS_LISTED: usize = 2;
/// How many times a run is read again after it was acted on, though it has ended.
const FOLLOWED: u32 = 3;

/// What is done to a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunAct {
    Rerun,
    RerunFailed,
    /// Starts the job again, and those that need it.
    RerunJob(u64),
    Cancel,
    /// Lets a run of a contributor new to the repository start.
    Start,
    /// Lets it deploy to the environment, or refuses it.
    Deploy {
        environment: u64,
        approve: bool,
    },
}

impl RunAct {
    /// Whether it is asked about first: it cannot be taken back.
    fn asks(self) -> bool {
        matches!(self, RunAct::Cancel | RunAct::Deploy { .. })
    }

    fn done(self) -> &'static str {
        match self {
            RunAct::Rerun => "started again",
            RunAct::RerunFailed => "its failed jobs were started again",
            RunAct::RerunJob(_) => "the job was started again",
            RunAct::Cancel => "asked to stop",
            RunAct::Start => "approved: it starts",
            RunAct::Deploy { approve: true, .. } => "approved: it goes on",
            RunAct::Deploy { .. } => "rejected",
        }
    }
}

/// The tab of a run.
pub struct RunTab {
    repo: Repo,
    pub repository: Repository,
    /// Whether the repository is not on disk: the page then says which it is.
    apart: bool,
    pub id: u64,
    pub(crate) focus: FocusHandle,
    /// Whether it is its pane's shown tab: it is read again only then.
    pub(crate) in_front: Cell<bool>,
    pub page: Option<RunPage>,
    /// Whether the viewer can start and stop it, once read.
    pub writes: Option<bool>,
    /// Whether it is being read.
    pub reading: bool,
    /// Why it could not be read, or what was asked of it was refused.
    pub error: Option<String>,
    /// What was done to it last, until it has ended since.
    pub done: Option<&'static str>,
    /// The attempt that was done to, and whether that one had ended then.
    done_to: (u64, bool),
    /// What is asked about before it is done.
    pub asking: Option<RunAct>,
    /// Whether something is being asked of GitHub.
    pub acting: bool,
    /// What is said with an approval or a refusal.
    pub comment: Entity<InputState>,
    /// The jobs whose steps the user showed or hid.
    steps: BTreeMap<u64, bool>,
    /// The jobs that list each step, also those that passed.
    whole: BTreeSet<u64>,
    /// Ticks left until it is read again, and how many reads follow though it ended.
    left: u32,
    follow: u32,
    _poll: Task<()>,
}

impl RunTab {
    fn new(
        repo: Repo,
        repository: Repository,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        RunTab {
            apart: detente_core::stand_in::is(&repo),
            repo,
            repository,
            id,
            focus: cx.focus_handle(),
            in_front: Cell::new(true),
            page: None,
            writes: None,
            reading: false,
            error: None,
            done: None,
            done_to: (0, false),
            asking: None,
            acting: false,
            comment: cx.new(|cx| InputState::new(window, cx).placeholder("Comment (optional)")),
            steps: BTreeMap::new(),
            whole: BTreeSet::new(),
            left: TICKS,
            follow: 0,
            _poll: cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(TICK).await;
                    if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                        return;
                    }
                }
            }),
        }
    }

    pub fn repo(&self) -> &Repo {
        &self.repo
    }

    pub fn title(&self) -> String {
        match &self.page {
            Some(page) => format!("{} #{}", page.run.workflow, page.run.number),
            None => format!("Run {}", self.id),
        }
    }

    /// Its page on GitHub.
    pub fn url(&self) -> String {
        match &self.page {
            Some(page) if !page.run.url.is_empty() => page.run.url.clone(),
            _ => format!("{}/actions/runs/{}", self.repository.url(), self.id),
        }
    }

    /// Reads it again when it is time to: while it goes on, was just acted on, or is not here
    /// yet, as after the network was away.
    fn tick(&mut self, cx: &mut Context<Self>) {
        let goes = (self.follow > 0 || self.page.is_none())
            || (self.page.as_ref()).is_some_and(|page| page.run.going() || page.run.waits());
        if !goes || self.reading || !self.in_front.get() || cx.active_window().is_none() {
            return;
        }
        self.left = self.left.saturating_sub(1);
        if self.left == 0 {
            self.follow = self.follow.saturating_sub(1);
            self.read(true, cx);
        }
    }

    /// Reads it off the UI thread. A `quiet` read shows nothing of itself but the page, and one
    /// that fails leaves it as it was.
    pub fn read(&mut self, quiet: bool, cx: &mut Context<Self>) {
        if self.reading {
            return;
        }
        self.reading = true;
        self.left = TICKS;
        cx.notify();
        let connect = cx.default_global::<GitHub>().clone();
        let (repository, id, writes) = (self.repository.clone(), self.id, self.writes);
        let read = crate::busy::read_when(!quiet, "Reading the run...", cx, async move {
            let mut client = connect.0(&repository.host)?;
            let page = client.action_run(&repository, id)?;
            // Not known, GitHub refuses what it does not take.
            let writes = writes.unwrap_or_else(|| client.can_write(&repository).unwrap_or(true));
            Ok::<_, String>((page, writes))
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = false;
                match read {
                    Ok((mut page, writes)) => {
                        // As a pull request's checks are listed: what failed is why one looks.
                        (page.jobs)
                            .sort_by_key(|job| (job.state == "skipped", check_rank(&job.state)));
                        let (run, (attempt, ended)) = (&page.run, this.done_to);
                        let over = !run.going() && !run.waits();
                        if over && (run.attempt > attempt || !ended) {
                            this.done = None;
                        }
                        // What went wrong before it was here is over.
                        let first = this.page.replace(page).is_none();
                        this.writes = Some(writes);
                        // What was asked about may have been decided meanwhile.
                        this.asking = this.asking.filter(|act| this.may(*act));
                        if !quiet || first {
                            this.error = None;
                        }
                    }
                    Err(error) if !quiet => this.error = Some(error),
                    Err(error) => log::info!("reading run {} again: {error}", this.id),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Does `act`, or first asks about it when it cannot be taken back.
    pub fn press(&mut self, act: RunAct, window: &mut Window, cx: &mut Context<Self>) {
        if act.asks() && self.asking != Some(act) {
            self.asking = Some(act);
            return cx.notify();
        }
        self.act(act, window, cx);
    }

    fn act(&mut self, act: RunAct, window: &mut Window, cx: &mut Context<Self>) {
        if self.acting || !self.may(act) {
            return;
        }
        (self.acting, self.asking, self.error, self.done) = (true, None, None, None);
        if let Some(run) = self.page.as_ref().map(|page| &page.run) {
            self.done_to = (run.attempt, !run.going() && !run.waits());
        }
        cx.notify();
        let connect = cx.default_global::<GitHub>().clone();
        let (repository, id) = (self.repository.clone(), self.id);
        let comment = self.comment.read(cx).value().trim().to_owned();
        let sent = crate::busy::spawn("Sending to GitHub...", cx, async move {
            let mut client = connect.0(&repository.host)?;
            match act {
                RunAct::Rerun => client.rerun(&repository, id),
                RunAct::RerunFailed => client.rerun_failed_jobs(&repository, id),
                RunAct::RerunJob(job) => client.rerun_job(&repository, job),
                RunAct::Cancel => client.cancel_run(&repository, id),
                RunAct::Start => client.approve_run(&repository, id),
                RunAct::Deploy {
                    environment,
                    approve,
                } => client.review_deployment(&repository, id, &[environment], approve, &comment),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let sent = sent.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.acting = false;
                match sent {
                    Ok(()) => {
                        this.done = Some(act.done());
                        if let RunAct::Deploy { .. } = act {
                            (this.comment).update(cx, |box_, cx| box_.set_value("", window, cx));
                        }
                        this.follow = FOLLOWED;
                        this.read(true, cx);
                        this.left = TICKS_ACTED;
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether the viewer may do `act` to the run as it was read.
    pub fn may(&self, act: RunAct) -> bool {
        // Who may approve deploying is said with each environment.
        let may = self.writes != Some(false) || matches!(act, RunAct::Deploy { .. });
        may && (self.page.as_ref()).is_some_and(|page| allowed(page, act))
    }

    /// Whether job `job`'s steps show: those of a failed one, of one that goes on, and of the
    /// only one do until hidden.
    fn shows_steps(&self, job: &Job) -> bool {
        let only = (self.page.as_ref()).is_some_and(|page| page.jobs.len() == 1);
        let shown = self.steps.get(&job.id).copied();
        shown.unwrap_or(only || matches!(job.state.as_str(), "failure" | "in_progress"))
            && !job.steps.is_empty()
    }

    /// The button that does `act`, or once pressed what asks about it with the button that does.
    fn button(
        &self,
        id: impl Into<SharedString>,
        label: &'static str,
        act: RunAct,
        cx: &Context<Self>,
    ) -> Button {
        let id: SharedString = id.into();
        let named = id.to_string();
        Button::new(id)
            .small()
            .label(label)
            .disabled(self.acting)
            .debug_selector(move || named.clone())
            .on_answer(cx.listener(move |this, _, window, cx| this.press(act, window, cx)))
    }

    /// `question` with the button that does `act` and one to leave it.
    fn asked(
        &self,
        question: String,
        label: &'static str,
        act: RunAct,
        cx: &Context<Self>,
    ) -> AnyElement {
        h_flex()
            .flex_wrap()
            .gap_2()
            .text_sm()
            .child(question)
            .child(match act {
                RunAct::Deploy { approve: true, .. } => {
                    self.button("run-sure", label, act, cx).primary()
                }
                _ => self.button("run-sure", label, act, cx).danger(),
            })
            .child(
                Button::new("run-leave")
                    .small()
                    .ghost()
                    .label("Back")
                    .debug_selector(|| "run-leave".into())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.asking = None;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn buttons(&self, cx: &Context<Self>) -> AnyElement {
        if self.asking == Some(RunAct::Cancel) {
            let question = "Cancel this run? Its jobs stop where they are.".to_owned();
            return self.asked(question, "Cancel Run", RunAct::Cancel, cx);
        }
        let url = self.url();
        h_flex()
            .flex_wrap()
            .gap_2()
            .when(self.may(RunAct::Cancel), |d| {
                d.child(self.button("run-cancel", "Cancel Run", RunAct::Cancel, cx))
            })
            .when(self.may(RunAct::RerunFailed), |d| {
                d.child(self.button("run-rerun-failed", "Re-run Failed", RunAct::RerunFailed, cx))
            })
            .when(self.may(RunAct::Rerun), |d| {
                d.child(self.button("run-rerun", "Re-run All", RunAct::Rerun, cx))
            })
            .child(
                Button::new("run-page")
                    .small()
                    .outline()
                    .icon(IconName::ExternalLink)
                    .label("Open on GitHub")
                    .debug_selector(|| "run-page".into())
                    .on_click(move |_, _, cx| cx.open_url(&url)),
            )
            .when(self.writes == Some(false), |d| {
                d.child(
                    div()
                        .debug_selector(|| "run-not-yours".into())
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("Starting or stopping it takes write access to the repository."),
                )
            })
            .into_any_element()
    }

    /// What the run is of, in a line: its workflow, what started it, its commit, and when.
    fn about(&self, page: &RunPage, cx: &Context<Self>) -> AnyElement {
        let run = &page.run;
        let theme = cx.theme();
        let (muted, foreground) = (theme.muted_foreground, theme.foreground);
        let fact = |icon: Option<IconName>, text: String| {
            h_flex()
                .flex_none()
                .gap_1()
                .children(icon.map(|icon| Icon::new(icon).xsmall()))
                .child(text)
        };
        // Leads to a page of the repository, shown here when the app has it.
        let leads = |id: String, icon, text: String, page: String, tip: &'static str| {
            let url = format!("{}/{page}", self.repository.url());
            let named = id.clone();
            fact(Some(icon), text)
                .id(SharedString::from(id))
                .debug_selector(move || named.clone())
                .cursor_pointer()
                .hover(move |d| d.text_color(foreground))
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .on_click(move |event, window, cx| {
                    crate::markdown::open(url.clone(), event, window, cx)
                })
        };
        let named = format!("{} #{}", run.workflow, run.number);
        let workflow = match &run.file {
            Some(file) => {
                let page = format!("blob/{}/{file}", run.head);
                let tip = "Open the workflow's file as it ran";
                leads("run-file".into(), IconName::FileCog, named, page, tip).into_any_element()
            }
            None => fact(None, named).into_any_element(),
        };
        let pulls = run.pulls.iter().map(|number| {
            let (id, page) = (format!("run-pull-{number}"), format!("pull/{number}"));
            let tip = "Open the pull request";
            leads(
                id,
                IconName::GitPullRequest,
                format!("#{number}"),
                page,
                tip,
            )
        });
        let commit = (!run.head.is_empty()).then(|| {
            let (short, page) = (crate::short_rev(&run.head), format!("commit/{}", run.head));
            let tip = "Show what the commit changed";
            let icon = IconName::GitCommitHorizontal;
            leads("run-commit".into(), icon, short.to_string(), page, tip)
        });
        let actor = run.actor.as_ref().map(|actor| {
            h_flex()
                .flex_none()
                .gap_1()
                .child(crate::avatars::badge(actor).on(&self.repository.host))
                .child(crate::chrome::login(actor).to_owned())
        });
        let event = Some(run.event.replace('_', " ")).filter(|event| !event.is_empty());
        let attempt = (run.attempt > 1).then(|| {
            let url = format!("{}/attempts/{}", self.url(), run.attempt - 1);
            (div().id("run-attempts").flex_none().cursor_pointer())
                .debug_selector(|| "run-attempts".into())
                .hover(move |d| d.text_color(foreground))
                .tooltip(|window, cx| {
                    Tooltip::new("Open the attempt before it in the browser").build(window, cx)
                })
                .child(format!("attempt {}", run.attempt))
                .on_click(move |_, _, cx| cx.open_url(&url))
        });
        h_flex()
            .flex_wrap()
            .gap_x_3()
            .gap_y_1()
            .text_sm()
            .text_color(muted)
            .children(self.apart.then(|| fact(None, self.repository.to_string())))
            .child(workflow)
            .children(event.map(|event| fact(None, event)))
            .children(pulls)
            .children((run.branch.clone()).map(|branch| fact(Some(IconName::GitBranch), branch)))
            .children(commit)
            .children(actor)
            .child(crate::chrome::ago(&run.started_at))
            .children(took_in_all(page).map(|took| fact(Some(IconName::Clock), took)))
            .children(attempt)
            .into_any_element()
    }

    /// The files the run left, each of which GitHub's page downloads.
    fn artifacts(&self, artifacts: &[Artifact], cx: &Context<Self>) -> Option<AnyElement> {
        if artifacts.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.list_hover);
        let rows = artifacts.iter().map(|left| {
            let (id, url) = (left.id, format!("{}/artifacts/{}", self.url(), left.id));
            let said = match left.expired {
                true => "expired".to_owned(),
                false => crate::chrome::size_text(left.size),
            };
            h_flex()
                .id(("artifact", id as usize))
                .debug_selector(move || format!("artifact-{id}"))
                .gap_2()
                .px_1()
                .py_0p5()
                .rounded_md()
                .text_sm()
                .child(Icon::new(IconName::File).small().text_color(muted))
                .child(div().min_w_0().truncate().child(left.name.clone()))
                .child(div().text_xs().text_color(muted).child(said))
                .map(|d| match left.expired {
                    true => d.text_color(muted),
                    false => d
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover))
                        .tooltip(|window, cx| {
                            Tooltip::new("Download it in the browser").build(window, cx)
                        })
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                })
        });
        let heading = div().px_1().text_sm().font_semibold().child("Artifacts");
        Some(
            v_flex()
                .gap_0p5()
                .child(heading)
                .children(rows)
                .into_any_element(),
        )
    }

    /// What asks the user to approve a run that has not started, or deploying.
    fn approvals(&self, page: &RunPage, cx: &Context<Self>) -> Option<AnyElement> {
        let run = &page.run;
        let theme = cx.theme();
        let card = || {
            v_flex()
                .gap_2()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(theme.warning)
                .text_sm()
        };
        if run.waits_to_start() {
            let who = run.actor.as_deref().unwrap_or("its author");
            let start = (self.may(RunAct::Start))
                .then(|| self.button("run-start", "Approve and Run", RunAct::Start, cx));
            let says = match start {
                Some(_) => "look at what changed in the workflows before it runs.",
                None => "someone who can write to it has to let the workflows run.",
            };
            return Some(
                card()
                    .debug_selector(|| "run-to-start".into())
                    .child(format!("{who} is new to this repository: {says}"))
                    .children(start.map(|start| h_flex().child(start.primary())))
                    .into_any_element(),
            );
        }
        if page.gates.is_empty() {
            return None;
        }
        let any = page.gates.iter().any(|gate| gate.can_approve);
        let gates = page.gates.iter().map(|gate| self.gate(gate, cx));
        Some(
            card()
                .debug_selector(|| "run-gates".into())
                .children(gates.collect::<Vec<_>>())
                .when(any, |d| d.child(Input::new(&self.comment).small()))
                .into_any_element(),
        )
    }

    fn gate(&self, gate: &Gate, cx: &Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let act = |approve| RunAct::Deploy {
            environment: gate.environment,
            approve,
        };
        if self.asking == Some(act(true)) {
            let question = format!("Deploy to {}?", gate.name);
            return self.asked(question, "Approve", act(true), cx);
        }
        if self.asking == Some(act(false)) {
            let question = format!("Refuse deploying to {}? The run fails.", gate.name);
            return self.asked(question, "Reject", act(false), cx);
        }
        let who = match (gate.can_approve, gate.reviewers.is_empty(), gate.wait) {
            (true, ..) => None,
            (false, true, 0) => Some("waits by its rules".to_owned()),
            (false, true, wait) => Some(format!("waits {wait} min")),
            (false, false, _) => Some(format!("needs {}", gate.reviewers.join(" or "))),
        };
        let id = gate.environment;
        h_flex()
            .flex_wrap()
            .gap_2()
            .child(Icon::new(IconName::TriangleAlert).small())
            .child(format!("Waits to deploy to {}", gate.name))
            .children(who.map(|who| div().text_xs().text_color(muted).child(who)))
            .when(gate.can_approve, |d| {
                let approve = self.button(format!("run-approve-{id}"), "Approve", act(true), cx);
                let reject = self.button(format!("run-reject-{id}"), "Reject", act(false), cx);
                d.child(div().flex_1())
                    .child(approve.primary())
                    .child(reject)
            })
            .into_any_element()
    }

    fn job(&self, at: usize, job: &Job, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.list_hover);
        let steps = self.shows_steps(job);
        let id = job.id;
        // One that ran has a log once it ended.
        let ended = job.completed_at.is_some() && job.state != "skipped";
        let ran = ended && !job.never_ran();
        let failed = |step: &Step| matches!(step.state.as_str(), "failure" | "timed_out");
        let show = |step: Option<&Step>| crate::ShowCheckLog {
            root: self.repo.root().to_path_buf(),
            repository: self.repository.clone(),
            job: job.id,
            name: job.name.clone(),
            step: step.and_then(|step| step.started_at.clone()),
            failed: step.is_some_and(failed),
        };
        let log = ran.then(|| {
            let show = show(job.steps.iter().find(|step| failed(step)));
            Button::new(("job-log", at))
                .ghost()
                .xsmall()
                .label("Show Log")
                .debug_selector(move || format!("job-log-{id}"))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    window.dispatch_action(Box::new(show.clone()), cx)
                })
        });
        let rerun = (ended && self.may(RunAct::RerunJob(id))).then(|| {
            Button::new(("job-rerun", at))
                .ghost()
                .xsmall()
                .label("Re-run")
                .disabled(self.acting)
                .debug_selector(move || format!("job-rerun-{id}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.press(RunAct::RerunJob(id), window, cx)
                }))
        });
        let chevron = match steps {
            true => IconName::ChevronDown,
            false => IconName::ChevronRight,
        };
        // How long one that never ran waited is not how long it took.
        let took = job_took(job).filter(|_| !job.never_ran());
        let row = h_flex()
            .id(("job", at))
            .debug_selector(move || format!("job-{id}"))
            .gap_2()
            .px_1()
            .py_0p5()
            .rounded_md()
            .text_sm()
            .when(!job.steps.is_empty(), |d| {
                d.cursor_pointer()
                    .hover(|d| d.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.steps.insert(id, !steps);
                        this.whole.remove(&id);
                        cx.notify();
                    }))
            })
            .child(
                div()
                    .w(px(14.))
                    .children((!job.steps.is_empty()).then(|| Icon::new(chevron).xsmall())),
            )
            .child(
                Icon::new(check_icon(&job.state))
                    .small()
                    .text_color(state_color(&job.state, cx)),
            )
            .child(crate::chrome::one_line(&job.name, cx))
            .children(took.map(|took| div().text_xs().text_color(muted).child(took)))
            .child(
                div()
                    .text_xs()
                    .text_color(state_color(&job.state, cx))
                    .child(run_word(&job.state)),
            )
            .children(log)
            .children(rerun);
        let step = |nth: usize| {
            let step = &job.steps[nth];
            // One not reached yet is not marked like the one that runs.
            let (icon, color) = match step.state.as_str() {
                "queued" | "pending" => (IconName::Circle, muted),
                state => (check_icon(state), state_color(state, cx)),
            };
            let logged = ran && step.state != "skipped" && step.started_at.is_some();
            let show = logged.then(|| show(Some(step)));
            let what = match failed(step) {
                true => "Show the log at its error",
                false => "Show the log from here",
            };
            h_flex()
                .id(SharedString::from(format!("step-{id}-{nth}")))
                .debug_selector(move || format!("step-{id}-{nth}"))
                .gap_2()
                .ml(px(24.))
                .pl_1()
                .pr_2()
                .rounded_md()
                .text_xs()
                .when(step.state == "skipped", |d| d.text_color(muted))
                .when_some(show, |d, show| {
                    d.cursor_pointer()
                        .hover(move |d| d.bg(hover))
                        .tooltip(move |window, cx| Tooltip::new(what).build(window, cx))
                        .on_click(move |_, window, cx| {
                            window.dispatch_action(Box::new(show.clone()), cx)
                        })
                })
                .child(Icon::new(icon).xsmall().text_color(color))
                .child(div().flex_1().min_w_0().truncate().child(step.name.clone()))
                .children(step_took(step).map(|took| div().text_color(muted).child(took)))
                .into_any_element()
        };
        let folded = |steps: Range<usize>| {
            let first = steps.start;
            let words = steps.map(|nth| run_word(&job.steps[nth].state));
            h_flex()
                .id(SharedString::from(format!("steps-{id}-{first}")))
                .debug_selector(move || format!("steps-{id}-{first}"))
                .gap_2()
                .ml(px(24.))
                .pl_1()
                .rounded_md()
                .text_xs()
                .text_color(muted)
                .cursor_pointer()
                .hover(move |d| d.bg(hover))
                .tooltip(|window, cx| Tooltip::new("Show every step").build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.whole.insert(id);
                    cx.notify();
                }))
                .child(Icon::new(IconName::ChevronsUpDown).xsmall())
                .child(counted(words))
                .into_any_element()
        };
        let whole = self.whole.contains(&id);
        let rows = steps.then(|| listed(job, whole)).into_iter().flatten();
        let rows = rows.map(|row| match row {
            Row::Step(nth) => step(nth),
            Row::Folded(steps) => folded(steps),
        });
        let rows: Vec<_> = rows.collect();
        let unstarted = (ended && job.never_ran()).then(|| "It did not start.".to_owned());
        let notes = unstarted.into_iter().chain(job.notes.iter().cloned());
        let notes = notes.enumerate().map(|(nth, note)| {
            div()
                .debug_selector(move || format!("job-note-{id}-{nth}"))
                .ml(px(36.))
                .px_1()
                .text_xs()
                .text_color(muted)
                .child(note)
        });
        let notes: Vec<_> = notes.collect();
        (v_flex().child(row).children(notes).children(rows)).into_any_element()
    }
}

/// A row under a job: a step by its place, or several in a line of their own.
#[derive(Debug, PartialEq, Eq)]
enum Row {
    Step(usize),
    Folded(Range<usize>),
}

/// The rows of `job`'s steps. One that failed or goes on is looked at for that: unless it is to be
/// `whole`, the steps that passed or were skipped are only counted when there are several in a row.
fn listed(job: &Job, whole: bool) -> Vec<Row> {
    let whole = whole || check_rank(&job.state) > 1;
    let done = |step: &Step| matches!(step.state.as_str(), "success" | "skipped" | "neutral");
    let mut rows = Vec::new();
    let mut at = 0;
    for steps in job.steps.chunk_by(|a, b| done(a) && done(b)) {
        let (from, to) = (at, at + steps.len());
        at = to;
        match !whole && steps.len() > STEPS_LISTED {
            true => rows.push(Row::Folded(from..to)),
            false => rows.extend((from..to).map(Row::Step)),
        }
    }
    rows
}

/// Whether `act` can be done to the run as `page` shows it.
fn allowed(page: &RunPage, act: RunAct) -> bool {
    let run = &page.run;
    match act {
        RunAct::Cancel => run.going(),
        RunAct::Rerun => !run.going() && !run.waits_to_start(),
        RunAct::RerunFailed => run.failed() && !page.jobs.is_empty(),
        RunAct::RerunJob(_) => !run.going(),
        RunAct::Start => run.waits_to_start(),
        RunAct::Deploy { environment, .. } => {
            (page.gates.iter()).any(|gate| gate.environment == environment && gate.can_approve)
        }
    }
}

/// Why `page` lists no jobs, when it lists none.
fn without_jobs(page: &RunPage) -> Option<&'static str> {
    let run = &page.run;
    if !page.jobs.is_empty() || run.waits_to_start() {
        return None;
    }
    Some(match (run.going(), run.failed()) {
        (true, _) => "No job has started yet.",
        (_, true) => {
            "It failed before any job started: its workflow file may be invalid. GitHub's page \
             says why."
        }
        _ => "It ran no jobs.",
    })
}

/// How long what started at `started` ran until `ended`, or has when it runs still.
fn took(state: &str, started: Option<&str>, ended: Option<&str>) -> Option<Duration> {
    if state == "skipped" {
        return None;
    }
    let at = |time: &str| time.parse::<jiff::Timestamp>().ok();
    let started = at(started?)?;
    let ended = match ended {
        Some(ended) => at(ended)?,
        None if state == "in_progress" => jiff::Timestamp::now(),
        None => return None,
    };
    let ran = ended.as_second() - started.as_second();
    u64::try_from(ran).ok().map(Duration::from_secs)
}

fn job_took(job: &Job) -> Option<String> {
    let (started, ended) = (job.started_at.as_deref(), job.completed_at.as_deref());
    took(&job.state, started, ended).map(crate::test_run::seconds)
}

/// How long `step` ran, or has, when that is worth saying.
fn step_took(step: &Step) -> Option<String> {
    let (started, ended) = (step.started_at.as_deref(), step.completed_at.as_deref());
    let took = took(&step.state, started, ended).filter(|took| !took.is_zero());
    took.map(crate::test_run::seconds)
}

/// How long the run ran in all, until its last job ended, or has.
fn took_in_all(page: &RunPage) -> Option<String> {
    let run = &page.run;
    let ended = (page.jobs.iter()).filter_map(|job| job.completed_at.as_deref());
    // The times are all as `2026-01-02T03:04:05Z`.
    let ended = ended.max().filter(|_| !run.going());
    took(&run.state, Some(&run.started_at), ended).map(crate::test_run::seconds)
}

/// How long `run` ran, or has, as told without its jobs.
pub(crate) fn ran(run: &ActionRun) -> Option<String> {
    let ended = (!run.going()).then_some(run.updated_at.as_str());
    let ran = took(&run.state, Some(&run.started_at), ended).filter(|_| !run.waits_to_start());
    ran.map(crate::test_run::seconds)
}

impl Render for RunTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger, success) = (theme.muted_foreground, theme.danger, theme.success);
        let refresh = Button::new("run-refresh")
            .ghost()
            .xsmall()
            .icon(IconName::RefreshCw)
            .loading(self.reading)
            .tooltip("Read the run again")
            .debug_selector(|| "run-refresh".into())
            .on_click(cx.listener(|this, _, _, cx| this.read(false, cx)));
        let error = (self.error.as_ref()).map(|error| {
            let page = Some(self.url());
            div()
                .debug_selector(|| "run-error".into())
                .text_color(danger)
                .child(crate::sign_in::error_line("run-sign-in", error, page, cx))
        });
        let done = self.done.map(|done| {
            div()
                .debug_selector(|| "run-done".into())
                .text_sm()
                .text_color(success)
                .child(done)
        });
        let body = match &self.page {
            None => v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_lg()
                                .font_semibold()
                                .child(self.title()),
                        )
                        .child(refresh),
                )
                .children(error)
                .when(self.reading, |d| {
                    d.child(crate::busy::placeholder("run-reading", 5))
                }),
            Some(page) => {
                let run = &page.run;
                let jobs = page.jobs.iter().enumerate();
                let jobs: Vec<_> = jobs.map(|(at, job)| self.job(at, job, cx)).collect();
                let words = page.jobs.iter().map(|job| run_word(&job.state));
                let counts = (jobs.len() > 1).then(|| {
                    div()
                        .debug_selector(|| "run-counted".into())
                        .pl_1()
                        .text_xs()
                        .text_color(muted)
                        .child(counted(words))
                });
                v_flex()
                    .gap_3()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_lg()
                                    .font_semibold()
                                    .child(crate::chrome::title(&run.title, cx)),
                            )
                            .child(crate::chrome::chip(
                                run_word(&run.state),
                                state_color(&run.state, cx),
                            ))
                            .child(refresh),
                    )
                    .child(self.about(page, cx))
                    .children(self.approvals(page, cx))
                    .child(self.buttons(cx))
                    .children(done)
                    .children(error)
                    .children(without_jobs(page).map(|why| {
                        div()
                            .debug_selector(|| "run-no-jobs".into())
                            .text_sm()
                            .text_color(muted)
                            .child(why)
                    }))
                    .child(v_flex().gap_0p5().children(counts).children(jobs))
                    .children(self.artifacts(&page.artifacts, cx))
            }
        };
        div()
            .id("run-tab")
            .debug_selector(|| "run-tab".into())
            .size_full()
            .overflow_y_scroll()
            .track_focus(&self.focus)
            .child(body.max_w(px(860.)).p_3())
    }
}

impl Workspace {
    /// Shows run `id` of `repository`, whose work tree is `repo`, in its tab, reading it.
    /// Returns the view.
    pub fn open_run(
        &mut self,
        repo: Repo,
        repository: Repository,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let found = self.panes().into_iter().find_map(|pane| {
            let is = |tab: &crate::workspace::Tab| match &tab.view {
                View::Run(run) => {
                    let run = run.read(cx);
                    run.id == id && run.repository.same(&repository)
                }
                _ => false,
            };
            let index = pane.tabs.iter().position(is)?;
            Some((pane.id, index, pane.tabs[index].id))
        });
        let (pane, index, view) = match found {
            Some(at) => at,
            None => {
                let run = self.run_view(repo, repository, id, window, cx);
                self.add_tab(self.focused, View::Run(run))?
            }
        };
        self.activate(pane, index, window, cx);
        if let (Some(_), Some(View::Run(run))) = (found, self.active_view()) {
            run.clone().update(cx, |run, cx| run.read(false, cx));
        }
        Ok(view)
    }

    /// The view of run `id`, being read, not in any pane yet.
    pub(crate) fn run_view(
        &mut self,
        repo: Repo,
        repository: Repository,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<RunTab> {
        let run = cx.new(|cx| RunTab::new(repo, repository, id, window, cx));
        // The tab's title is the run's.
        cx.observe(&run, |_, _, cx| cx.notify()).detach();
        run.update(cx, |run, cx| run.read(false, cx));
        run
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_that_passed_in_a_row_are_folded_in_a_job_looked_at_for_another() {
        let job = |state: &str, steps: &[&str]| {
            let step = |state: &&str| Step {
                name: "step".into(),
                state: (*state).to_owned(),
                started_at: None,
                completed_at: None,
            };
            Job {
                id: 1,
                name: "job".into(),
                state: state.into(),
                started_at: None,
                completed_at: None,
                url: None,
                steps: steps.iter().map(step).collect(),
                notes: Vec::new(),
            }
        };
        let steps = [
            "success", "skipped", "success", "failure", "skipped", "success",
        ];
        let every: Vec<Row> = (0..6).map(Row::Step).collect();
        let failed = job("failure", &steps);
        let folded = [Row::Folded(0..3), Row::Step(3), Row::Step(4), Row::Step(5)];
        assert_eq!(listed(&failed, false), folded);
        assert_eq!(listed(&failed, true), every);
        assert_eq!(listed(&job("success", &steps), false), every);
        // What is to come is not done.
        let runs = job(
            "in_progress",
            &["success", "in_progress", "queued", "queued", "queued"],
        );
        assert_eq!(listed(&runs, false).len(), 5);
        assert_eq!(listed(&job("failure", &[]), false), []);
    }
}
