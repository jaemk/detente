//! The Runs tab of the list panel (REVIEW-14): the listed repository's GitHub Actions runs.

use detente_core::github::{ActionRun, RUNS_LISTED, RunFilter, Runs, Workflow, run_word};

use super::*;
use crate::diff::{check_icon, state_color};
use crate::start_run::{StartEvent, StartForm};

/// The listed repository's runs.
#[derive(Default)]
pub struct RunList {
    pub which: Runs,
    /// The workflow whose runs alone are listed.
    pub workflow: Option<Workflow>,
    /// Whether only the runs of the checked out branch are listed.
    pub here: bool,
    /// Whether the workflows to choose from are shown.
    picking: bool,
    /// The repository's workflows once read, or why they were not.
    workflows: Option<Result<Vec<Workflow>, String>>,
    workflows_id: u64,
    /// The form that starts a workflow by hand, while it shows.
    pub starting: Option<Entity<StartForm>>,
    pub runs: Vec<ActionRun>,
    pub loading: bool,
    /// Why they could not be read.
    pub error: Option<String>,
    id: u64,
}

/// How long GitHub takes to list a run that was just started.
const LISTED_AFTER: std::time::Duration = std::time::Duration::from_secs(3);

impl Workspace {
    /// Lists the runs that are `which` in the Runs tab.
    pub fn set_runs(&mut self, which: Runs, cx: &mut Context<Self>) {
        self.filter_runs(cx, |runs| runs.which = which);
    }

    /// Lists only the runs of `workflow`, or those of all workflows.
    pub fn set_runs_workflow(&mut self, workflow: Option<Workflow>, cx: &mut Context<Self>) {
        self.filter_runs(cx, |runs| {
            runs.picking = false;
            runs.workflow = workflow;
        });
        cx.notify();
    }

    /// Lists only the runs of the checked out branch, or those of all branches again.
    pub fn toggle_runs_here(&mut self, cx: &mut Context<Self>) {
        self.filter_runs(cx, |runs| runs.here = !runs.here);
    }

    /// Reads the runs again if `change` changes which are listed.
    fn filter_runs(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut RunList)) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        let runs = &mut list.runs;
        let before = (runs.which, runs.workflow.clone(), runs.here);
        change(runs);
        if before == (runs.which, runs.workflow.clone(), runs.here) {
            return;
        }
        runs.runs.clear();
        runs.error = None;
        list.cursor = None;
        self.read_runs(false, cx);
    }

    /// Shows the form that starts a workflow by hand, that of the runs listed when they are of
    /// one, or closes it.
    pub fn toggle_start_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        if list.runs.starting.take().is_some() {
            return;
        }
        let repo = list.repo.clone();
        let wanted = list.runs.workflow.as_ref().map(|w| w.name.clone());
        let form = cx.new(|cx| StartForm::new(repo, wanted, window, cx));
        cx.subscribe_in(&form, window, |this, form, event, window, cx| {
            let list = this.pull_list.as_mut();
            let list = list.filter(|list| list.runs.starting.as_ref() == Some(form));
            match (list, event) {
                // The form says why.
                (Some(_), StartEvent::Failed(_)) | (None, StartEvent::Closed) => {}
                (Some(list), StartEvent::Closed) => {
                    list.runs.starting = None;
                    cx.notify();
                }
                (Some(list), StartEvent::Started { workflow, run }) => {
                    list.runs.starting = None;
                    this.run_started(workflow, *run, window, cx);
                    cx.notify();
                }
                (None, StartEvent::Started { workflow, .. }) => {
                    this.tell_done(format!("Started {workflow}."), cx)
                }
                (None, StartEvent::Failed(error)) => this.tell_failed(error.clone(), cx),
            }
        })
        .detach();
        list.runs.starting = Some(form);
    }

    /// Shows the run a workflow started by hand became, and lists it once GitHub does.
    fn run_started(
        &mut self,
        workflow: &str,
        run: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match run {
            Some(run) => {
                let result = self.open_listed_run(run, window, cx);
                self.list_failed(result, cx);
            }
            None => self.tell_done(format!("Started {workflow}. It is listed in a moment."), cx),
        }
        let listed = cx.background_executor().timer(LISTED_AFTER);
        cx.spawn(async move |this, cx| {
            listed.await;
            let _ = this.update(cx, |this, cx| this.read_runs(true, cx));
        })
        .detach();
    }

    /// Shows the repository's workflows to choose one from, or hides them.
    pub fn toggle_workflows(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        list.runs.picking = !list.runs.picking;
        cx.notify();
        // Workflows that could not be read are tried again.
        if !list.runs.picking || matches!(list.runs.workflows, Some(Ok(_))) {
            return;
        }
        let (repo, id) = (list.repo.clone(), next_read());
        (list.runs.workflows, list.runs.workflows_id) = (None, id);
        let connect = cx.default_global::<GitHub>().clone();
        let read = crate::busy::read("Reading the workflows...", cx, async move {
            let (_, repository) = repo.github()?;
            connect.0(&repository.host)?.workflows(&repository)
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                let list = this.pull_list.as_mut();
                // Another repository's list since then reads its own.
                if let Some(list) = list.filter(|l| l.runs.workflows_id == id) {
                    list.runs.workflows = Some(read);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Reads the runs off the UI thread. A `quiet` read shows nothing of itself, and one that
    /// fails leaves them as they were.
    pub(super) fn read_runs(&mut self, quiet: bool, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        if quiet && list.runs.loading {
            return;
        }
        let id = next_read();
        list.runs.id = id;
        if !quiet {
            list.runs.loading = true;
            cx.notify();
        }
        let connect = cx.default_global::<GitHub>().clone();
        let (repo, here) = (list.repo.clone(), list.runs.here);
        let mut filter = RunFilter {
            which: list.runs.which,
            workflow: list.runs.workflow.as_ref().map(|workflow| workflow.id),
            branch: None,
        };
        let read = crate::busy::read_when(!quiet, "Reading the runs...", cx, async move {
            let (_, repository) = repo.github()?;
            if here {
                filter.branch = Some(repo.checked_out()?);
            }
            connect.0(&repository.host)?.action_runs(&repository, &filter)
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                let list = this.pull_list.as_mut().filter(|l| l.runs.id == id);
                let Some(list) = list else {
                    return;
                };
                list.runs.loading = false;
                // The keys stay at the run they were at.
                let at = (list.cursor)
                    .filter(|_| list.tab == ListTab::Runs)
                    .and_then(|at| Some((at, list.runs.runs.get(at)?.id)));
                match read {
                    Ok(runs) => (list.runs.runs, list.runs.error) = (runs, None),
                    Err(error) if !quiet => list.runs.error = Some(error),
                    Err(_) => return,
                }
                if let Some((at, run)) = at {
                    let runs = &list.runs.runs;
                    list.cursor = (runs.iter().position(|r| r.id == run))
                        .or((!runs.is_empty()).then(|| at.min(runs.len() - 1)));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens run `id` of the listed repository in its tab.
    pub fn open_listed_run(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let list = self.pull_list.as_ref().ok_or("no runs are listed")?;
        let repo = list.repo.clone();
        let repository = match &list.repository {
            Some(repository) => repository.clone(),
            None => repo.github()?.1,
        };
        self.open_run(repo, repository, id, window, cx).map(drop)
    }

    /// The Runs tab: which are listed, then a row for each.
    pub(super) fn draw_runs<R: IntoElement>(
        &self,
        list: &PullList,
        cursor_at: impl Fn(usize) -> bool,
        reveal: impl Fn(usize) -> Option<R>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let runs = &list.runs;
        let shown = match self.active_view() {
            Some(crate::workspace::View::Run(run)) => Some(run.read(cx).id),
            _ => None,
        };
        let rows = runs.runs.iter().enumerate().map(|(at, run)| {
            let id = run.id;
            let part = |text: String| div().min_w_0().truncate().child(text);
            let color = state_color(&run.state, cx);
            let details = h_flex()
                .min_w_0()
                .gap_2()
                .child(
                    div()
                        .flex_none()
                        .text_color(color)
                        .child(run_word(&run.state)),
                )
                .children(crate::run_page::ran(run).map(|ran| div().flex_none().child(ran)))
                // One on a schedule, or started by hand, is titled as its workflow.
                .children(
                    (runs.workflow.is_none() && run.title != run.workflow)
                        .then(|| part(run.workflow.clone())),
                )
                .child(div().flex_none().child(format!("#{}", run.number)))
                .children(run.branch.clone().filter(|_| !runs.here).map(part));
            entry(
                ("run", id as usize),
                check_icon(&run.state),
                color,
                run.title.clone(),
                &run.updated_at,
                details,
                shown == Some(id),
                false,
                cursor_at(at),
                cx,
            )
            .debug_selector(move || format!("run-{id}"))
            .children(reveal(at))
            .on_click(cx.listener(move |this, _, window, cx| {
                let result = this.open_listed_run(id, window, cx);
                this.list_failed(result, cx);
            }))
        });
        let rows: Vec<_> = rows.collect();
        let choices = Runs::ALL.map(|which| {
            let id = match which {
                Runs::All => "runs-all",
                Runs::Waiting => "runs-waiting",
                Runs::Going => "runs-going",
                Runs::Failed => "runs-failed",
            };
            Button::new(id)
                .xsmall()
                .map(|b| match runs.which == which {
                    true => b.secondary().border_1().selected(true),
                    false => b.outline(),
                })
                .label(which.name())
                .debug_selector(move || id.into())
                .on_click(cx.listener(move |this, _, _, cx| this.set_runs(which, cx)))
        });
        let muted_text = |text: String, color| div().text_xs().text_color(color).child(text);
        let filters = h_flex()
            .min_w_0()
            .gap_1()
            .child(
                Button::new("runs-here")
                    .outline()
                    .xsmall()
                    .flex_none()
                    .label("This branch")
                    .debug_selector(|| "runs-here".into())
                    .selected(runs.here)
                    .tooltip("List the runs of the checked out branch")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_runs_here(cx))),
            )
            .child(
                Button::new("runs-workflow")
                    .outline()
                    .xsmall()
                    .min_w_0()
                    .label(match &runs.workflow {
                        Some(workflow) => workflow.name.clone(),
                        None => "Workflow".into(),
                    })
                    .debug_selector(|| "runs-workflow".into())
                    .selected(runs.picking || runs.workflow.is_some())
                    .tooltip("List the runs of one workflow")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_workflows(cx))),
            )
            .child(div().flex_1())
            .child(
                Button::new("runs-start")
                    .outline()
                    .xsmall()
                    .flex_none()
                    .icon(IconName::Play)
                    .label("Run")
                    .debug_selector(|| "runs-start".into())
                    .selected(runs.starting.is_some())
                    .tooltip("Start a workflow by hand")
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_start_run(window, cx))),
            );
        let picker = runs.picking.then(|| match &runs.workflows {
            None => muted_text("reading workflows...".into(), muted).into_any_element(),
            Some(Err(error)) => muted_text(error.clone(), cx.theme().danger).into_any_element(),
            Some(Ok(workflows)) if workflows.is_empty() => {
                muted_text("the repository has no workflows".into(), muted).into_any_element()
            }
            Some(Ok(workflows)) => h_flex()
                .flex_wrap()
                .gap_1()
                .children(runs.workflow.is_some().then(|| {
                    Button::new("runs-of-all")
                        .outline()
                        .xsmall()
                        .label("All workflows")
                        .debug_selector(|| "runs-of-all".into())
                        .on_click(cx.listener(|this, _, _, cx| this.set_runs_workflow(None, cx)))
                }))
                .children(workflows.iter().map(|workflow| {
                    let (id, chosen) = (workflow.id, workflow.clone());
                    Button::new(("runs-of", id as usize))
                        .outline()
                        .xsmall()
                        .label(workflow.name.clone())
                        .debug_selector(move || format!("runs-of-{id}"))
                        .selected(runs.workflow.as_ref() == Some(workflow))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_runs_workflow(Some(chosen.clone()), cx)
                        }))
                }))
                .into_any_element(),
        });
        let narrowed = runs.workflow.is_some() || runs.here;
        let none = match runs.which {
            _ if narrowed => "No run matches",
            Runs::All => "No workflow has run here",
            Runs::Waiting => "No run waits for approval",
            Runs::Going => "No run is going",
            Runs::Failed => "No run failed",
        };
        let empty = runs.runs.is_empty();
        let none = (empty && !runs.loading && runs.error.is_none()).then_some(none);
        let page = (list.repository.as_ref()).map(|r| format!("{}/actions", r.url()));
        // Older ones are not read.
        let more = (runs.runs.len() >= RUNS_LISTED).then(|| {
            let page = page.clone().map(|page| {
                Button::new("runs-page")
                    .ghost()
                    .xsmall()
                    .label("Open on GitHub")
                    .on_click(move |_, _, cx| cx.open_url(&page))
            });
            h_flex()
                .debug_selector(|| "runs-more".into())
                .gap_1()
                .items_center()
                .child(muted_text(format!("The latest {RUNS_LISTED}"), muted))
                .children(page)
        });
        v_flex()
            .gap_2()
            .child(h_flex().flex_wrap().gap_1().children(choices))
            .child(filters)
            .children(picker)
            .children(runs.starting.clone())
            .children(
                (runs.error.as_ref())
                    .map(|error| crate::sign_in::error_line("runs-sign-in", error, page, cx)),
            )
            .children(none.map(|none| div().text_xs().text_color(muted).child(none)))
            .when(empty && runs.loading, |d| {
                d.child(crate::busy::placeholder("runs-reading", 6))
            })
            .child(v_flex().gap_0p5().children(rows))
            .children(more)
            .into_any_element()
    }
}
