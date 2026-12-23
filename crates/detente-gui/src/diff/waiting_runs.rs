//! The GitHub Actions runs of a pull request that wait for a person (REVIEW-14): GitHub lists
//! no check for a run it has not started, and calls one that waits to deploy pending.

use detente_core::github::{ActionRun, PullState, Repository};
use gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui::{AnyElement, Context, div, prelude::*};

use super::{Button, ButtonVariants as _, DiffView, GitHub, IconName};

impl DiffView {
    /// Reads the runs of the pull request's head that wait, off the UI thread. One that cannot
    /// be read (a token without access to Actions) is only logged.
    pub(super) fn read_waiting_runs(&mut self, cx: &mut Context<Self>) {
        let Some(pull) = self.pull.as_ref() else {
            return;
        };
        if pull.state != PullState::Open {
            self.pr.waiting_runs.clear();
            return;
        }
        let github = cx.default_global::<GitHub>().clone();
        let (repository, head, number) =
            (pull.repository.clone(), pull.head_oid.clone(), pull.number);
        let of = head.clone();
        let reading = cx.background_spawn(async move {
            github.0(&repository.host)?.waiting_runs(&repository, &head)
        });
        cx.spawn(async move |this, cx| {
            let runs = match reading.await {
                Ok(runs) => runs,
                Err(error) => return log::info!("the waiting runs of #{number}: {error}"),
            };
            let _ = this.update(cx, |this, cx| {
                let still = this.pull.as_ref().is_some_and(|p| p.head_oid == of);
                if still && this.pr.waiting_runs != runs {
                    this.pr.waiting_runs = runs;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// What shows run `id` in its tab.
    pub(super) fn run_opener(&self, repository: &Repository, id: u64) -> crate::OpenRun {
        crate::OpenRun {
            root: self.repo().root().to_path_buf(),
            repository: repository.clone(),
            id,
        }
    }

    /// The row of a run that waits, with the button to look at it and approve it.
    pub(super) fn waiting_run(&self, run: &ActionRun, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let waits = match run.waits_to_start() {
            true => "waits for approval to run",
            false => "waits for approval to deploy",
        };
        let id = run.id;
        let open = (self.pull.as_ref()).map(|pull| self.run_opener(&pull.repository, id));
        h_flex()
            .debug_selector(move || format!("waiting-run-{id}"))
            .gap_2()
            .px_1()
            .text_sm()
            .child(
                Icon::new(IconName::TriangleAlert)
                    .small()
                    .text_color(theme.warning),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(format!("{} {waits}", run.workflow)),
            )
            .children(open.map(|open| {
                Button::new(("review-run", id as usize))
                    .primary()
                    .xsmall()
                    .label("Review")
                    .debug_selector(move || format!("review-run-{id}"))
                    .on_click(move |_, window, cx| {
                        window.dispatch_action(Box::new(open.clone()), cx)
                    })
            }))
            .into_any_element()
    }
}
