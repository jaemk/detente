//! The tab of a GitHub Actions run (REVIEW-14): how it and its jobs stand, what it waits for a
//! person to approve, and the buttons to approve, cancel, and start it again.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::time::Duration;

use detente_core::git::Repo;
use detente_core::github::{ActionRun, Gate, Job, Repository, RunPage, run_word};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::input::{Input, InputState};
use gpui::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui::{
    AnyElement, Context, Entity, FocusHandle, SharedString, Task, Window, div, prelude::*, px,
};

use crate::diff::{GitHub, check_icon, state_color};
use crate::workspace::{View, Workspace};

/// How often it is seen whether the run is to be read again, and after how many of those one
/// that goes on is, or one just acted on, which GitHub takes a moment to show.
const TICK: Duration = Duration::from_secs(3);
const TICKS: u32 = 4;
const TICKS_ACTED: u32 = 1;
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
    pub id: u64,
    pub(crate) focus: FocusHandle,
    /// Whether it is its pane's shown tab: it is read again only then.
    pub(crate) in_front: Cell<bool>,
    pub page: Option<RunPage>,
    /// Whether it is being read.
    pub reading: bool,
    /// Why it could not be read, or what was asked of it was refused.
    pub error: Option<String>,
    /// What was done to it last.
    pub done: Option<&'static str>,
    /// What is asked about before it is done.
    pub asking: Option<RunAct>,
    /// Whether something is being asked of GitHub.
    pub acting: bool,
    /// What is said with an approval or a refusal.
    pub comment: Entity<InputState>,
    /// The jobs whose steps the user showed or hid.
    steps: BTreeMap<u64, bool>,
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
            repo,
            repository,
            id,
            focus: cx.focus_handle(),
            in_front: Cell::new(true),
            page: None,
            reading: false,
            error: None,
            done: None,
            asking: None,
            acting: false,
            comment: cx.new(|cx| InputState::new(window, cx).placeholder("Comment (optional)")),
            steps: BTreeMap::new(),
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

    /// Reads it again when it is time to: while it goes on, or was just acted on.
    fn tick(&mut self, cx: &mut Context<Self>) {
        let goes = self.follow > 0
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

    /// Reads it off the UI thread. A `quiet` read shows nothing of itself, and one that fails
    /// leaves it as it was.
    pub fn read(&mut self, quiet: bool, cx: &mut Context<Self>) {
        if self.reading {
            return;
        }
        self.reading = true;
        self.left = TICKS;
        cx.notify();
        let connect = cx.default_global::<GitHub>().clone();
        let (repository, id) = (self.repository.clone(), self.id);
        let read = crate::busy::read_when(!quiet, "Reading the run...", cx, async move {
            connect.0(&repository.host)?.action_run(&repository, id)
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = false;
                match read {
                    Ok(page) => {
                        // What was asked about may have been decided meanwhile.
                        this.asking = this.asking.filter(|act| allowed(&page, *act));
                        this.page = Some(page);
                        if !quiet {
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
        if self.acting || !(self.page.as_ref()).is_some_and(|page| allowed(page, act)) {
            return;
        }
        (self.acting, self.asking, self.error, self.done) = (true, None, None, None);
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

    /// Whether job `job`'s steps show: those of a failed one do until hidden.
    fn shows_steps(&self, job: &Job) -> bool {
        let shown = self.steps.get(&job.id).copied();
        shown.unwrap_or(job.state == "failure") && !job.steps.is_empty()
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
            .on_click(cx.listener(move |this, _, window, cx| this.press(act, window, cx)))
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

    fn buttons(&self, run: &ActionRun, cx: &Context<Self>) -> AnyElement {
        if self.asking == Some(RunAct::Cancel) {
            let question = "Cancel this run? Its jobs stop where they are.".to_owned();
            return self.asked(question, "Cancel Run", RunAct::Cancel, cx);
        }
        let url = self.url();
        let rerun_failed = (self.page.as_ref()).is_some_and(|p| allowed(p, RunAct::RerunFailed));
        h_flex()
            .flex_wrap()
            .gap_2()
            .when(run.going(), |d| {
                d.child(self.button("run-cancel", "Cancel Run", RunAct::Cancel, cx))
            })
            .when(rerun_failed, |d| {
                d.child(self.button("run-rerun-failed", "Re-run Failed", RunAct::RerunFailed, cx))
            })
            .when(!run.going() && !run.waits_to_start(), |d| {
                d.child(self.button("run-rerun", "Re-run All", RunAct::Rerun, cx))
            })
            .child(
                Button::new("run-page")
                    .small()
                    .ghost()
                    .icon(IconName::ExternalLink)
                    .label("Open on GitHub")
                    .debug_selector(|| "run-page".into())
                    .on_click(move |_, _, cx| cx.open_url(&url)),
            )
            .into_any_element()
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
            let start = self.button("run-start", "Approve and Run", RunAct::Start, cx);
            return Some(
                card()
                    .debug_selector(|| "run-to-start".into())
                    .child(format!(
                        "{who} is new to this repository: look at what changed in the workflows \
                         before it runs."
                    ))
                    .child(h_flex().child(start.primary()))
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

    fn job(&self, at: usize, job: &Job, run: &ActionRun, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.list_hover);
        let steps = self.shows_steps(job);
        let id = job.id;
        // One that ran has a log once it ended.
        let ran = job.completed_at.is_some() && job.state != "skipped";
        let log = ran.then(|| {
            let show = crate::ShowCheckLog {
                root: self.repo.root().to_path_buf(),
                repository: self.repository.clone(),
                job: job.id,
                name: job.name.clone(),
            };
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
        let rerun = (!run.going() && ran).then(|| {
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
            .child(div().flex_1().min_w_0().truncate().child(job.name.clone()))
            .children(took(job).map(|took| div().text_xs().text_color(muted).child(took)))
            .child(
                div()
                    .text_xs()
                    .text_color(state_color(&job.state, cx))
                    .child(run_word(&job.state)),
            )
            .children(log)
            .children(rerun);
        let listed = job.steps.iter().filter(|_| steps).map(|(name, state)| {
            h_flex()
                .gap_2()
                .pl(px(28.))
                .text_xs()
                .child(
                    Icon::new(check_icon(state))
                        .xsmall()
                        .text_color(state_color(state, cx)),
                )
                .child(div().min_w_0().truncate().child(name.clone()))
        });
        v_flex().child(row).children(listed).into_any_element()
    }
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
            "It failed before any job started: its workflow file is likely invalid. GitHub's page \
             says where."
        }
        _ => "It ran no jobs.",
    })
}

/// How long `job` ran, or has.
fn took(job: &Job) -> Option<String> {
    if job.state == "skipped" {
        return None;
    }
    let at = |time: &str| time.parse::<jiff::Timestamp>().ok();
    let started = at(job.started_at.as_deref()?)?;
    let ended = match &job.completed_at {
        Some(ended) => at(ended)?,
        None if job.state == "in_progress" => jiff::Timestamp::now(),
        None => return None,
    };
    let ran = ended.as_second() - started.as_second();
    let ran = Duration::from_secs(u64::try_from(ran).ok()?);
    Some(crate::test_run::seconds(ran))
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
            None => v_flex().gap_3().children(error).when(self.reading, |d| {
                d.child(crate::busy::placeholder("run-reading", 5))
            }),
            Some(page) => {
                let run = &page.run;
                let attempt = (run.attempt > 1).then(|| format!("attempt {}", run.attempt));
                let about = [
                    Some(run.event.replace('_', " ")),
                    run.branch.clone(),
                    Some(crate::short_rev(&run.head).to_string()),
                    run.actor.clone().map(|actor| format!("by {actor}")),
                    Some(crate::chrome::when(&run.started_at, jiff::Timestamp::now())),
                    attempt,
                ];
                let about: Vec<String> = (about.into_iter().flatten())
                    .filter(|part| !part.is_empty())
                    .collect();
                let jobs = page.jobs.iter().enumerate();
                let jobs: Vec<_> = jobs.map(|(at, job)| self.job(at, job, run, cx)).collect();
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
                                    .child(run.title.clone()),
                            )
                            .child(crate::chrome::chip(
                                run_word(&run.state),
                                state_color(&run.state, cx),
                            ))
                            .child(refresh),
                    )
                    .child(div().text_sm().text_color(muted).child(format!(
                        "{} #{} - {}",
                        run.workflow,
                        run.number,
                        about.join(", ")
                    )))
                    .children(self.approvals(page, cx))
                    .child(self.buttons(run, cx))
                    .children(done)
                    .children(error)
                    .children(without_jobs(page).map(|why| {
                        div()
                            .debug_selector(|| "run-no-jobs".into())
                            .text_sm()
                            .text_color(muted)
                            .child(why)
                    }))
                    .child(v_flex().gap_0p5().children(jobs))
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
