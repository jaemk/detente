//! Tours an agent gives in a workspace window (AGENT-5): a side panel showing the oldest
//! unfinished tour's current step, its Markdown note, the user's verdict and comment on it,
//! the list of its steps, and buttons to move between them or end it. Each step shows its file or diff in the window.

use detente_core::command::{
    AskedKind, Owner, Reaction, Severity, Step, Style, TourStatus, Triage, Verdict, check_each,
    first_said,
};
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{InputEvent, Textarea, TextareaState};
use gpui::component::{ActiveTheme, Disableable, Sizable, StyledExt, h_flex, v_flex};
use gpui::{AnyElement, Context, Entity, Window, div, prelude::*, px};

use crate::activity::{Did, counted};
use crate::chrome::{focused, written};
use crate::ids::{self, Counted};
use crate::workspace::Workspace;

/// A tour given in a window, and where it stands.
pub struct Touring {
    /// Unique within the app.
    pub id: u64,
    pub steps: Vec<Step>,
    /// The index of the step shown.
    pub current: usize,
    /// Whether the panel lists the steps.
    listed: bool,
    /// The user's reaction to each step.
    pub reactions: Vec<Reaction>,
    pub status: TourStatus,
    /// The comment on the step shown, saved into `reactions` when the user moves on.
    pub comment: Entity<TextareaState>,
    /// The view and id of each highlight the step shown placed, cleared when it is left.
    pub marks: Vec<(u64, u64)>,
    /// The finding each step is of, in a tour of findings (AGENT-6); empty in other tours.
    pub findings: Vec<u64>,
    /// The reaction each step's finding was last given, or started from: a step not changed
    /// since leaves its finding as the findings list has it.
    synced: Vec<Reaction>,
    /// Whether each step was shown.
    seen: Vec<bool>,
    /// Whether the agent cancelled it while the user wrote a comment: it stays in the panel until
    /// they leave it, as [`crate::questions::Asked::kept`] does.
    pub(crate) kept: bool,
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
        let shown = |step: &Step| self.check_shown(&step.place, cx);
        check_each("step", &steps, |step| &step.note, shown)?;
        let id = ids::next(Counted::Tour, cx);
        let comment = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 6)
                .placeholder("Comment on this step")
        });
        cx.observe(&comment, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(
            &comment,
            window,
            move |this, comment, event: &InputEvent, window, cx| {
                let left = matches!(event, InputEvent::Blur) && !focused(comment, window, cx);
                if left && written(comment, cx).is_none() {
                    this.leave_tour(id, window, cx);
                }
            },
        )
        .detach();
        for tour in &mut self.tours {
            tour.kept &= focused(&tour.comment, window, cx);
        }
        let first = self.open_tour().is_none();
        self.tours.push(Touring {
            id,
            reactions: vec![Reaction::default(); steps.len()],
            seen: vec![false; steps.len()],
            steps,
            current: 0,
            listed: false,
            status: TourStatus::Pending,
            comment,
            marks: Vec::new(),
            findings: Vec::new(),
            synced: Vec::new(),
            kept: false,
        });
        self.watch_lines(cx);
        if first {
            self.show_step(id, window, cx);
        }
        cx.notify();
        Ok(id)
    }

    /// Starts a tour of the window's open findings in the list's order, each step a finding's
    /// place with its severity, title, and body. The steps start from the findings' comments,
    /// and a step's verdict and comment become its finding's triage and comment.
    pub fn tour_findings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        // The comment being written on the selected finding counts.
        let states = self.finding_states(cx);
        let (sent, mut open): (Vec<_>, Vec<_>) = states
            .into_iter()
            .filter(|f| f.status == Triage::Open)
            .partition(|f| f.sent);
        if open.is_empty() {
            return Err(match sent.is_empty() {
                true => "no findings are open".into(),
                false => "every open finding was sent to the agent to fix".into(),
            });
        }
        open.sort_by_key(|f| (f.finding.severity, f.id));
        let steps = open
            .iter()
            .map(|f| {
                let severity = match f.finding.severity {
                    Severity::High => "high",
                    Severity::Medium => "medium",
                    Severity::Low => "low",
                };
                Step {
                    note: format!("**{}** ({severity})\n\n{}", f.finding.title, f.finding.body),
                    place: f.finding.place.clone(),
                    highlights: Vec::new(),
                }
            })
            .collect();
        let id = self.tour(steps, window, cx)?;
        if let Some(tour) = self.tours.iter_mut().find(|t| t.id == id) {
            tour.findings = open.iter().map(|f| f.id).collect();
            for (reaction, finding) in tour.reactions.iter_mut().zip(&open) {
                reaction.comment = finding.comment.clone();
            }
            tour.synced = tour.reactions.clone();
            let text = tour.reactions[0].comment.clone().unwrap_or_default();
            let comment = tour.comment.clone();
            comment.update(cx, |state, cx| state.set_value(text, window, cx));
        }
        Ok(id)
    }

    /// Gives the finding of tour `id`'s step `at` the step's verdict and comment, in a tour of
    /// findings, when they changed since it was last given them.
    fn sync_finding(&mut self, id: u64, at: usize, cx: &mut Context<Self>) {
        let Some(tour) = self.tours.iter_mut().find(|t| t.id == id) else {
            return;
        };
        let (Some(&finding), Some(reaction), Some(synced)) = (
            tour.findings.get(at),
            tour.reactions.get(at),
            tour.synced.get_mut(at),
        ) else {
            return;
        };
        // Unchanged in the tour: what the findings list has, maybe triaged there, stays.
        if reaction == synced {
            return;
        }
        *synced = reaction.clone();
        let reaction = reaction.clone();
        // Removed from the list since the tour began.
        if !self.findings.iter().any(|f| f.id == finding) {
            return;
        }
        let status = match reaction.verdict {
            Some(Verdict::Agree) => Triage::Accepted,
            Some(Verdict::Dismiss) => Triage::Dismissed,
            None => Triage::Open,
        };
        let comment = reaction.comment.clone();
        if let Err(error) = self.set_triage(finding, status, comment, cx) {
            log::warn!("{error}");
        }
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
        for (i, reaction) in reactions.iter_mut().enumerate() {
            reaction.finding = tour.findings.get(i).copied();
            reaction.seen = tour.seen[i];
        }
        Ok((tour.status, tour.current, reactions))
    }

    /// The tour the panel shows: the oldest not finished or cancelled, or kept.
    pub fn open_tour(&self) -> Option<&Touring> {
        (self.tours.iter()).find(|t| t.status == TourStatus::Pending || t.kept)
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
        self.sync_finding(id, at, cx);
        self.show_step(id, window, cx);
        cx.notify();
        Ok(())
    }

    /// Moves the open tour `by` steps, when that stays within it. One past the last ends it, as
    /// Done does.
    pub fn step_tour(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tour) = self.open_tour() else {
            return;
        };
        let (id, count) = (tour.id, tour.steps.len());
        let Some(to) = tour.current.checked_add_signed(by) else {
            return;
        };
        let _ = match to < count {
            true => self.go_to_step(id, to, window, cx),
            false => self.close_tour(id, true, window, cx),
        };
    }

    /// Sets (or, when already set, clears) the user's verdict on tour `id`'s step shown.
    pub fn judge(
        &mut self,
        id: u64,
        verdict: Verdict,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let tour = self.pending_tour(id)?;
        let at = tour.current;
        let comment = written(&tour.comment, cx);
        let reaction = &mut tour.reactions[at];
        reaction.verdict = (reaction.verdict != Some(verdict)).then_some(verdict);
        reaction.comment = comment;
        self.sync_finding(id, at, cx);
        cx.notify();
        Ok(())
    }

    /// Ends tour `id` for the user: finished when they saw its last step, else ended early.
    pub fn finish_tour(&mut self, id: u64, cx: &mut Context<Self>) -> Result<(), String> {
        let status = match self.pending_tour(id)?.seen.last() {
            Some(true) => TourStatus::Done,
            _ => TourStatus::Ended,
        };
        self.end_tour(id, status, cx)
    }

    /// Cancels tour `id` if it is still under way.
    pub fn cancel_tour(&mut self, id: u64, cx: &mut Context<Self>) -> Result<(), String> {
        match self.end_tour(id, TourStatus::Cancelled, cx) {
            Err(e) if e.ends_with("is over") => Ok(()),
            other => other,
        }
    }

    /// Ends tour `id`, finished by the user when `done`, else cancelled if still under way.
    /// When it was the tour shown, the next one's step shows, and the focus moves on from its
    /// comment box when that had it. One cancelled while the user writes there is kept.
    pub(crate) fn close_tour(
        &mut self,
        id: u64,
        done: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let shown = self.open_tour().is_some_and(|t| t.id == id);
        match done {
            true => self.finish_tour(id, cx)?,
            false => self.cancel_tour(id, cx)?,
        }
        let Some(tour) = self.tours.iter_mut().find(|t| t.id == id && shown) else {
            return Ok(());
        };
        let typing = focused(&tour.comment, window, cx);
        tour.kept = typing && !done;
        if !tour.kept {
            self.go_on_from_tour(typing, window, cx);
        }
        Ok(())
    }

    /// Takes tour `id` out of the panel when it is kept there.
    fn leave_tour(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tour) = self.tours.iter_mut().find(|t| t.id == id && t.kept) else {
            return;
        };
        tour.kept = false;
        let typing = focused(&tour.comment, window, cx);
        self.go_on_from_tour(typing, window, cx);
        cx.notify();
    }

    /// Shows the next tour's step, and moves the focus on when the box of the one gone had it.
    fn go_on_from_tour(&mut self, typing: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(next) = self.open_tour().map(|t| t.id) {
            self.show_step(next, window, cx);
        }
        if typing {
            self.focus_shown(window, cx);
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
        let (said, owner) = match status {
            TourStatus::Cancelled => ("withdrawn".into(), Owner::Agent),
            TourStatus::Ended => {
                let said = format!("ended at step {} of {}", at + 1, tour.steps.len());
                (said, Owner::User)
            }
            _ => ("done".into(), Owner::User),
        };
        let first = &tour.steps[0];
        let title = match tour.findings.len() {
            0 => first_said(&first.note).unwrap_or_else(|| first.place.describe()),
            findings => counted(findings, "finding"),
        };
        let settled = Did::Settled {
            kind: AskedKind::Tour,
            id,
            title,
            said,
            place: Some(tour.steps[at].place.clone()),
        };
        self.record_apart(settled, owner, cx);
        self.sync_finding(id, at, cx);
        self.clear_step_marks(id, cx);
        cx.notify();
        Ok(())
    }

    /// Shows tour `id`'s current step in the window, with its highlights in place of the last
    /// step's.
    fn show_step(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_step_marks(id, cx);
        let Some(tour) = self.tours.iter_mut().find(|t| t.id == id) else {
            return;
        };
        let at = tour.current;
        tour.seen[at] = true;
        let step = tour.steps[at].clone();
        let place = step.place.clone();
        self.show_place(place, window, cx, move |this, shown, _, cx| match shown {
            Ok(view) => this.mark_step(id, at, view, step, cx),
            Err(error) => this.tell(format!("could not show step: {error}"), cx),
        });
    }

    /// Places the highlights of step `at` of tour `id` in view `view`, unless the tour moved on
    /// or ended while it was read.
    fn mark_step(&mut self, id: u64, at: usize, view: u64, step: Step, cx: &mut Context<Self>) {
        let shown = self
            .tours
            .iter()
            .any(|t| t.id == id && t.current == at && t.status == TourStatus::Pending);
        if !shown {
            return;
        }
        let on_diff = step.place.diff.then(|| step.place.path.clone());
        let mut marks = Vec::new();
        for mark in step.highlights {
            let style = mark.style.unwrap_or(Style::Info);
            let placed = match (on_diff.clone(), mark.note) {
                (Some(path), note) => {
                    let mark = crate::diff::Mark {
                        id: 0,
                        path,
                        lines: mark.lines,
                        columns: None,
                        style,
                        owner: Owner::Agent,
                        note,
                        bookmark: None,
                    };
                    self.mark_diff(view, mark, cx)
                }
                (None, Some(note)) => self.annotate(view, None, mark.lines, note, style, cx),
                (None, None) => self.highlight(view, None, mark.lines, None, style, cx),
            };
            match placed {
                Ok(highlight) => marks.push((view, highlight)),
                Err(error) => log::warn!("could not highlight step: {error}"),
            }
        }
        if let Some(tour) = self.tours.iter_mut().find(|t| t.id == id) {
            tour.marks = marks;
        }
    }

    /// Removes the highlights tour `id`'s step shown placed.
    fn clear_step_marks(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(tour) = self.tours.iter_mut().find(|t| t.id == id) else {
            return;
        };
        for (view, highlight) in std::mem::take(&mut tour.marks) {
            // The user may have closed the view.
            self.clear_mark(view, highlight, cx);
        }
    }

    /// Opens or closes the open tour's list of steps.
    fn list_steps(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Ok(tour) = self.pending_tour(id) {
            tour.listed = !tour.listed;
            cx.notify();
        }
    }

    /// The tour's steps, each with its finding's title, else the first line of its note, else its
    /// place, and what the user made of it. Clicking one shows it.
    fn step_list(&self, tour: &Touring, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, shown) = (theme.muted_foreground, theme.accent);
        let id = tour.id;
        let rows = tour.steps.iter().enumerate().map(|(i, step)| {
            let title = (tour.findings.get(i))
                .and_then(|&finding| self.findings.iter().find(|f| f.id == finding))
                .map(|f| f.finding.title.clone())
                .or_else(|| first_said(&step.note))
                .unwrap_or_else(|| step.place.describe());
            let title = format!("{}. {title}", i + 1);
            let reaction = &tour.reactions[i];
            let judged = match reaction.verdict {
                Some(Verdict::Agree) => Some("agreed"),
                Some(Verdict::Dismiss) => Some("dismissed"),
                None => reaction.comment.is_some().then_some("commented"),
            };
            h_flex()
                .id(("tour-step", i))
                .debug_selector(move || format!("tour-step-{i}"))
                .justify_between()
                .gap_2()
                .px_1()
                .text_sm()
                .rounded_sm()
                .cursor_pointer()
                .when(i == tour.current, |row| row.bg(shown))
                .hover(|row| row.bg(shown))
                .child(div().min_w_0().child(crate::chrome::title_line(&title, cx)))
                .children(judged.map(|judged| div().flex_none().text_color(muted).child(judged)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Err(error) = this.go_to_step(id, i, window, cx) {
                        this.tell(error, cx);
                    }
                }))
        });
        v_flex().children(rows).into_any_element()
    }

    /// A line with a part for each of the tour's steps, colored by what the user made of it and
    /// filled at the one shown. Clicking one shows it.
    fn step_line(&self, tour: &Touring, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (fg, rest) = (theme.foreground, theme.muted_foreground.opacity(0.3));
        let (agreed, dismissed, commented) = (theme.success, theme.warning, theme.info);
        let id = tour.id;
        let parts = tour.reactions.iter().enumerate().map(|(i, reaction)| {
            let color = match reaction.verdict {
                _ if i == tour.current => fg,
                Some(Verdict::Agree) => agreed,
                Some(Verdict::Dismiss) => dismissed,
                None if reaction.comment.is_some() => commented,
                None => rest,
            };
            div()
                .id(("tour-part", i))
                .debug_selector(move || format!("tour-part-{i}"))
                .flex_1()
                .py_1()
                .cursor_pointer()
                .child(div().h(px(4.)).rounded_full().bg(color))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Err(error) = this.go_to_step(id, i, window, cx) {
                        this.tell(error, cx);
                    }
                }))
        });
        h_flex().w_full().gap_0p5().children(parts)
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
        let place = step.place.describe();
        // A file step's notes are listed below its editor; a diff has no such list.
        let notes: Vec<String> = step
            .highlights
            .iter()
            .filter(|_| step.place.diff)
            .filter_map(|mark| {
                let (start, end) = (mark.lines.start, mark.lines.end);
                let lines = if start == end {
                    format!("line {start}")
                } else {
                    format!("lines {start}-{end}")
                };
                Some(format!("{lines}: {}", mark.note.as_ref()?))
            })
            .collect();
        let verdict = tour.reactions[at].verdict;
        let judge = |name: &'static str, label: &'static str, v: Verdict| {
            let button =
                Button::new(name)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(error) = this.judge(id, v, cx) {
                            this.tell(error, cx);
                        }
                    }));
            if verdict == Some(v) {
                button.primary()
            } else {
                button.outline()
            }
        };
        let context = Some(crate::WORKSPACE_CONTEXT);
        let agree = judge("agree", "Agree", Verdict::Agree).tooltip_with_action(
            "Agree with this step",
            &crate::AcceptFinding,
            context,
        );
        let dismiss = judge("dismiss-step", "Dismiss", Verdict::Dismiss).tooltip_with_action(
            "Dismiss this step",
            &crate::DismissFinding,
            context,
        );
        let line = self.step_line(tour, cx);
        let list = tour.listed.then(|| self.step_list(tour, cx));
        // Done and End tour both finish it with what was judged so far.
        let finishes = |name: &'static str, label: &'static str| {
            Button::new(name)
                .label(label)
                .debug_selector(move || name.into())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Err(error) = this.close_tour(id, true, window, cx) {
                        this.tell(error, cx);
                    }
                }))
        };
        let withdrawn = tour.kept.then(|| {
            let leave = cx.listener(move |this, _, window, cx| this.leave_tour(id, window, cx));
            crate::chrome::withdrawn("The agent ended this tour", &tour.comment, leave, cx)
        });
        let done = (finishes("done", "Done").primary()).tooltip_with_action(
            "End the tour",
            &crate::NextStep,
            context,
        );
        let end = (finishes("end-tour", "End tour").ghost()).tooltip("End the tour at this step");
        Some(
            v_flex()
                .id("tour")
                .flex_1()
                .min_h_0()
                .gap_3()
                .p_3()
                .child(
                    h_flex()
                        .justify_between()
                        .text_sm()
                        .child(div().font_semibold().child("Tour"))
                        .child(
                            Button::new("tour-steps")
                                .ghost()
                                .small()
                                .label(format!("Step {} of {count}", at + 1))
                                .dropdown_caret(true)
                                .tooltip("List the steps")
                                .debug_selector(|| "tour-steps".into())
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.list_steps(id, cx)),
                                ),
                        ),
                )
                .child(line)
                .child(
                    crate::chrome::section_body(("tour-body", at))
                        .gap_3()
                        .children(list)
                        .child(div().text_xs().text_color(muted).child(place))
                        .child(crate::markdown::text(("note", at), &step.note))
                        .children(notes.into_iter().enumerate().map(|(i, note)| {
                            div()
                                .text_sm()
                                .child(crate::markdown::text(("mark", i), &note))
                        })),
                )
                .child(withdrawn.unwrap_or_else(|| {
                    crate::chrome::section_foot(cx)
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
                                        .tooltip_with_action(
                                            "Previous step",
                                            &crate::PreviousStep,
                                            context,
                                        )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.step_tour(-1, window, cx)
                                        })),
                                )
                                .child(if at + 1 < count {
                                    Button::new("next")
                                        .primary()
                                        .label("Next")
                                        .debug_selector(|| "next".into())
                                        .tooltip_with_action("Next step", &crate::NextStep, context)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.step_tour(1, window, cx)
                                        }))
                                } else {
                                    done
                                })
                                .child(end),
                        )
                }))
                .into_any_element(),
        )
    }
}
