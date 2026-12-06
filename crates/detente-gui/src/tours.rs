//! Tours an agent gives in a workspace window (AGENT-5): a side panel showing the oldest
//! unfinished tour's current step, its Markdown note, the user's verdict and comment on it,
//! and buttons to move between steps. Each step shows its file or diff in the window.

use detente_core::command::{Reaction, Step, TourStatus, Verdict};
use detente_core::git::Repo;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{Textarea, TextareaState};
use gpui::component::text::TextView;
use gpui::component::{ActiveTheme, Disableable, h_flex, v_flex};
use gpui::{AnyElement, Context, Entity, Window, div, prelude::*};

use crate::workspace::Workspace;

/// A tour given in a window, and where it stands.
pub struct Touring {
    /// Unique within the window.
    pub id: u64,
    pub steps: Vec<Step>,
    /// The index of the step shown.
    pub current: usize,
    /// The user's reaction to each step.
    pub reactions: Vec<Reaction>,
    pub status: TourStatus,
    /// The comment on the step shown, saved into `reactions` when the user moves on.
    pub comment: Entity<TextareaState>,
}

impl Workspace {
    /// Starts a tour of `steps`, showing its first step unless another tour is under way.
    /// Steps' paths are relative to their repository, and diff steps' `base` is set.
    pub fn tour(
        &mut self,
        steps: Vec<Step>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        if steps.is_empty() {
            return Err("a tour needs steps".into());
        }
        let id = self.next_tour;
        self.next_tour += 1;
        let comment = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 6)
                .placeholder("Comment on this step")
        });
        cx.observe(&comment, |_, _, cx| cx.notify()).detach();
        let first = self.open_tour().is_none();
        self.tours.push(Touring {
            id,
            reactions: vec![Reaction::default(); steps.len()],
            steps,
            current: 0,
            status: TourStatus::Pending,
            comment,
        });
        if first {
            self.show_step(id, window, cx);
        }
        cx.notify();
        Ok(id)
    }

    /// Where tour `id` stands: its status, the step shown, and the reactions, with the comment
    /// being written on the step shown.
    pub fn tour_state(
        &self,
        id: u64,
        cx: &gpui::App,
    ) -> Result<(TourStatus, usize, Vec<Reaction>), String> {
        let tour = self
            .tours
            .iter()
            .find(|t| t.id == id)
            .ok_or(format!("no tour {id}"))?;
        let mut reactions = tour.reactions.clone();
        if tour.status == TourStatus::Pending {
            reactions[tour.current].comment = written(&tour.comment, cx);
        }
        Ok((tour.status, tour.current, reactions))
    }

    /// The oldest tour not finished or cancelled.
    pub fn open_tour(&self) -> Option<&Touring> {
        self.tours.iter().find(|t| t.status == TourStatus::Pending)
    }

    fn pending_tour(&mut self, id: u64) -> Result<&mut Touring, String> {
        let tour = self
            .tours
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or(format!("no tour {id}"))?;
        match tour.status {
            TourStatus::Pending => Ok(tour),
            _ => Err(format!("tour {id} is over")),
        }
    }

    /// Moves tour `id` to step `to`, keeping the comment written on the step left.
    pub fn go_to_step(
        &mut self,
        id: u64,
        to: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let tour = self.pending_tour(id)?;
        if to >= tour.steps.len() {
            return Err(format!("no step {to}"));
        }
        let at = tour.current;
        tour.reactions[at].comment = written(&tour.comment, cx);
        tour.current = to;
        let text = tour.reactions[to].comment.clone().unwrap_or_default();
        let comment = tour.comment.clone();
        comment.update(cx, |state, cx| state.set_value(text, window, cx));
        self.show_step(id, window, cx);
        cx.notify();
        Ok(())
    }

    /// Moves the open tour `by` steps, when that stays within it.
    pub fn step_tour(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tour) = self.open_tour() else {
            return;
        };
        let to = tour.current as isize + by;
        if to >= 0 && (to as usize) < tour.steps.len() {
            let id = tour.id;
            let _ = self.go_to_step(id, to as usize, window, cx);
        }
    }

    /// Sets (or, when already set, clears) the user's verdict on tour `id`'s step shown.
    pub fn judge(
        &mut self,
        id: u64,
        verdict: Verdict,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let tour = self.pending_tour(id)?;
        let reaction = &mut tour.reactions[tour.current];
        reaction.verdict = (reaction.verdict != Some(verdict)).then_some(verdict);
        cx.notify();
        Ok(())
    }

    /// Ends tour `id` as the user finishing it.
    pub fn finish_tour(&mut self, id: u64, cx: &mut Context<Self>) -> Result<(), String> {
        self.end_tour(id, TourStatus::Done, cx)
    }

    /// Cancels tour `id` if it is still under way.
    pub fn cancel_tour(&mut self, id: u64, cx: &mut Context<Self>) -> Result<(), String> {
        match self.end_tour(id, TourStatus::Cancelled, cx) {
            Err(e) if e.ends_with("is over") => Ok(()),
            other => other,
        }
    }

    fn end_tour(
        &mut self,
        id: u64,
        status: TourStatus,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let tour = self.pending_tour(id)?;
        let at = tour.current;
        tour.reactions[at].comment = written(&tour.comment, cx);
        tour.status = status;
        cx.notify();
        Ok(())
    }

    /// Shows tour `id`'s current step in the window.
    fn show_step(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(step) = self
            .tours
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| t.steps.get(t.current).cloned())
        else {
            return;
        };
        let shown = Repo::discover(&step.repo)
            .map_err(|e| e.to_string())
            .and_then(|repo| {
                if !step.diff {
                    return self
                        .open(repo, step.rev, step.path, step.lines, None, window, cx)
                        .map(drop);
                }
                let base = step.base.unwrap_or_else(|| "HEAD".into());
                let view = self.open_diff(repo, None, base, step.rev, None, window, cx)?;
                let line = step.lines.map(|l| l.start);
                match self.diff(view).cloned() {
                    Some(diff) => {
                        diff.update(cx, |diff, cx| diff.show_file(&step.path, line, window, cx))
                    }
                    None => Ok(()),
                }
            });
        if let Err(error) = shown {
            log::warn!("could not show step: {error}");
        }
    }

    /// The panel showing the open tour's current step, if a tour is under way.
    pub(crate) fn tour_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tour = self.open_tour()?;
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let id = tour.id;
        let at = tour.current;
        let count = tour.steps.len();
        let step = &tour.steps[at];
        let lines = step
            .lines
            .map(|l| format!(":{}-{}", l.start, l.end))
            .unwrap_or_default();
        let place = format!(
            "{}{lines}{}",
            step.path.display(),
            if step.diff { " (changes)" } else { "" }
        );
        let verdict = tour.reactions[at].verdict;
        let judge = |name: &'static str, label: &'static str, v: Verdict| {
            let button =
                Button::new(name)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(error) = this.judge(id, v, cx) {
                            log::warn!("{error}");
                        }
                    }));
            if verdict == Some(v) {
                button.primary()
            } else {
                button.ghost()
            }
        };
        let agree = judge("agree", "Agree", Verdict::Agree);
        let dismiss = judge("dismiss-step", "Dismiss", Verdict::Dismiss);
        Some(
            v_flex()
                .id("tour")
                .flex_1()
                .min_h_0()
                .gap_3()
                .p_3()
                .overflow_y_scroll()
                .child(
                    h_flex()
                        .justify_between()
                        .text_sm()
                        .text_color(muted)
                        .child("Tour")
                        .child(format!("step {} of {count}", at + 1)),
                )
                .child(div().text_xs().text_color(muted).child(place))
                .child(TextView::markdown(("note", at), step.note.clone()))
                .child(h_flex().gap_2().child(agree).child(dismiss))
                .child(Textarea::new(&tour.comment))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("back")
                                .ghost()
                                .label("Back")
                                .disabled(at == 0)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.step_tour(-1, window, cx)
                                })),
                        )
                        .child(if at + 1 < count {
                            Button::new("next").primary().label("Next").on_click(
                                cx.listener(|this, _, window, cx| this.step_tour(1, window, cx)),
                            )
                        } else {
                            Button::new("done")
                                .primary()
                                .label("Done")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Err(error) = this.finish_tour(id, cx) {
                                        log::warn!("{error}");
                                    }
                                }))
                        }),
                )
                .into_any_element(),
        )
    }
}

/// The text written in `comment`, trimmed, when there is any.
fn written(comment: &Entity<TextareaState>, cx: &gpui::App) -> Option<String> {
    let text = comment.read(cx).value().trim().to_owned();
    (!text.is_empty()).then_some(text)
}
