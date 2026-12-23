//! The Runs tab of the list panel (REVIEW-14): the listed repository's GitHub Actions runs.

use detente_core::github::{ActionRun, Runs, run_word};

use super::*;
use crate::diff::{check_icon, state_color};

/// The listed repository's runs.
#[derive(Default)]
pub struct RunList {
    pub which: Runs,
    pub runs: Vec<ActionRun>,
    pub loading: bool,
    /// Why they could not be read.
    pub error: Option<String>,
    id: u64,
}

impl Workspace {
    /// Lists the runs that are `which` in the Runs tab.
    pub fn set_runs(&mut self, which: Runs, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut().filter(|l| l.runs.which != which) else {
            return;
        };
        list.runs = RunList {
            which,
            ..RunList::default()
        };
        list.cursor = None;
        self.read_runs(false, cx);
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
        let (repo, which) = (list.repo.clone(), list.runs.which);
        let read = crate::busy::read_when(!quiet, "Reading the runs...", cx, async move {
            let (_, repository) = repo.github()?;
            connect.0(&repository.host)?.action_runs(&repository, which)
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
                // One on a schedule, or started by hand, is titled as its workflow.
                .child(part(match run.title == run.workflow {
                    true => format!("#{}", run.number),
                    false => format!("{} #{}", run.workflow, run.number),
                }))
                .children(run.branch.clone().map(part));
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
                    true => b.secondary().selected(true),
                    false => b.ghost(),
                })
                .label(which.name())
                .debug_selector(move || id.into())
                .on_click(cx.listener(move |this, _, _, cx| this.set_runs(which, cx)))
        });
        let none = match runs.which {
            Runs::All => "No workflow has run here",
            Runs::Waiting => "No run waits for approval",
            Runs::Going => "No run is going",
            Runs::Failed => "No run failed",
        };
        let empty = runs.runs.is_empty();
        let none = (empty && !runs.loading && runs.error.is_none()).then_some(none);
        v_flex()
            .gap_2()
            .child(h_flex().flex_wrap().gap_1().children(choices))
            .children((runs.error.as_ref()).map(|error| {
                let page = (list.repository.as_ref()).map(|r| format!("{}/actions", r.url()));
                crate::sign_in::error_line("runs-sign-in", error, page, cx)
            }))
            .children(none.map(|none| div().text_xs().text_color(muted).child(none)))
            .when(empty && runs.loading, |d| {
                d.child(crate::busy::placeholder("runs-reading", 6))
            })
            .children(rows)
            .into_any_element()
    }
}
