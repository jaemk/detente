//! New comments on a pull request's lines, in a pending review that is submitted as Comment,
//! Approve, or Request changes, or discarded (REVIEW-6).

use std::path::PathBuf;

use detente_core::diff::Row;
use detente_core::github::{Client, NewThread, ReviewEvent, Side};
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::Textarea;
use gpui::component::{ActiveTheme, Disableable, Selectable, Sizable, h_flex, v_flex};
use gpui::{AnyElement, App, Context, Task, Window, div, prelude::*, px};

use super::{DiffView, GitHub, Item};
use crate::activity::{Did, UserDid};

const OWN_PULL: &str = "GitHub does not take this on your own pull request";

/// The thread a comment `body` on `rows` of file `path` starts: on the new side, unless the
/// last row was removed, from the first of the rows with a line on that side to the last.
pub fn new_thread(path: &str, rows: &[Row], body: &str) -> Result<NewThread, String> {
    let last = *rows.last().ok_or("no lines are selected")?;
    let side = match last {
        Row::Removed { .. } => Side::Left,
        Row::Same { .. } | Row::Added { .. } => Side::Right,
    };
    let line_of = |row: &Row| match (side, *row) {
        (Side::Right, Row::Same { new, .. } | Row::Added { new }) => Some(new as u64),
        (Side::Left, Row::Same { old, .. } | Row::Removed { old }) => Some(old as u64),
        _ => None,
    };
    let line = line_of(&last).ok_or("the last line has no number")?;
    let start_line = rows.iter().find_map(line_of).filter(|&start| start != line);
    Ok(NewThread {
        path: path.to_owned(),
        side,
        line,
        start_line,
        body: body.to_owned(),
    })
}

/// Comment `body` as shown: each `suggestion` block headed "Suggested change" (REVIEW-4).
pub fn shown_body(body: &str) -> String {
    let mut shown = String::with_capacity(body.len());
    for line in body.split_inclusive('\n') {
        match line.trim_start().strip_prefix("```suggestion") {
            Some(rest) if rest.trim().is_empty() => {
                shown.push_str("Suggested change:\n\n```\n");
            }
            _ => shown.push_str(line),
        }
    }
    shown
}

/// Runs `send` in pending review `review` of pull request `pull`, starting one when `None`,
/// with the review's id (once there is one) beside the result.
pub(super) fn send_in_review<T>(
    connect: GitHub,
    pull: &str,
    review: Option<String>,
    send: impl FnOnce(&mut Client, &str) -> Result<T, String>,
) -> (Option<String>, Result<T, String>) {
    let mut client = match connect.0() {
        Ok(client) => client,
        Err(error) => return (review, Err(error)),
    };
    let review = match review {
        Some(review) => review,
        None => match client.start_review(pull) {
            Ok(review) => review,
            Err(error) => return (None, Err(error)),
        },
    };
    let result = send(&mut client, &review);
    (Some(review), result)
}

/// What a review submitted as `event` is called.
fn event_name(event: ReviewEvent) -> &'static str {
    match event {
        ReviewEvent::Comment => "comment",
        ReviewEvent::Approve => "approval",
        ReviewEvent::RequestChanges => "request for changes",
    }
}

impl DiffView {
    /// The pull request's node id and pending review, refusing while something is being sent.
    pub(super) fn review_target(&self) -> Result<(String, Option<String>), String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        if self.sending {
            return Err("a comment or review is being sent".into());
        }
        Ok((pull.id.clone(), pull.pending_review.clone()))
    }

    /// Records `review` as the pull request's pending review.
    pub(super) fn set_pending_review(&mut self, review: Option<String>) {
        if let (Some(pull), Some(review)) = (self.pull.as_mut(), review) {
            pull.pending_review = Some(review);
        }
    }

    /// The comments in the pending review.
    pub fn pending_count(&self) -> usize {
        self.pull.as_ref().map_or(0, |pull| {
            pull.threads
                .iter()
                .flat_map(|t| &t.comments)
                .filter(|c| c.pending)
                .count()
        })
    }

    /// Opens the box for a new comment on the selected rows: for the pull request, or for the
    /// agent on any other diff.
    pub fn open_draft(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.pull.is_some() && self.pr.full_range.is_some() {
            return Err("comments are on all the changes: show them first".into());
        }
        if self.diff.rows.is_empty() {
            return Err("no lines to comment on".into());
        }
        // The box keeps its text: Cancel and posting clear it.
        self.drafting = Some(self.selected_rows());
        self.lay_out();
        if let Some(item) = self.items.iter().position(|item| *item == Item::Draft) {
            self.reveal_item_later(item, window);
        }
        self.draft.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
        Ok(())
    }

    /// Closes the new comment box, dropping its text.
    pub fn close_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drafting = None;
        self.draft
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.lay_out();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The text written in the new comment box.
    pub fn draft_text(&self, cx: &App) -> String {
        self.draft.read(cx).value().to_string()
    }

    /// Sets the text of the new comment box.
    pub fn set_draft_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.draft
            .update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
    }

    /// Adds a suggested change to the new comment box: the new lines it is on in a
    /// `suggestion` block, which GitHub offers to commit (REVIEW-4). Refused on old lines.
    pub fn suggest(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let rows = self.drafting.clone().ok_or("no comment box is open")?;
        let thread = new_thread("", &self.diff.rows[rows.clone()], "")?;
        if thread.side == Side::Left {
            return Err("a suggestion replaces new lines, and the last line is removed".into());
        }
        let lines: String = rows
            .filter(|&row| !matches!(self.diff.rows[row], Row::Removed { .. }))
            .map(|row| self.rows_text(row..row + 1))
            .collect();
        let draft = self.draft_text(cx);
        let gap = if draft.is_empty() || draft.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        self.set_draft_text(
            &format!("{draft}{gap}```suggestion\n{lines}```\n"),
            window,
            cx,
        );
        self.draft.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
        Ok(())
    }

    /// Posts the new comment box's text: in the pending review when `in_review` (starting one
    /// when there is none), else at once, which needs no review to be pending. Once GitHub has
    /// it, its thread shows, the box closes, and the diff has the focus again; when GitHub
    /// refuses, the box keeps the text and the error is shown.
    pub fn post_draft(
        &mut self,
        in_review: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let rows = self.drafting.clone().ok_or("no comment is open")?;
        let body = self.draft_text(cx).trim().to_owned();
        if body.is_empty() {
            return Err("the comment is empty".into());
        }
        if self.pull.is_none() {
            self.send_to_agent(rows, body, window, cx);
            return Ok(());
        }
        let (pull, review) = self.review_target()?;
        if !in_review && review.is_some() {
            return Err("a review is pending: add the comment to it, or submit it first".into());
        }
        let path = self.path().to_string_lossy().into_owned();
        let new = new_thread(&path, &self.diff.rows[rows.clone()], &body)?;
        let sent_body = body;
        self.sending = true;
        self.pr.sync_error = None;
        self.notice = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, cx);
        let sent = cx.background_spawn(async move {
            if in_review {
                send_in_review(connect, &pull, review, |client, review| {
                    client.add_thread(review, &new)
                })
            } else {
                (None, connect.0().and_then(|mut c| c.comment(&pull, &new)))
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let (review, result) = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update_in(cx, |this, window, cx| {
                this.sending = false;
                this.set_pending_review(review);
                match result {
                    Ok(thread) => {
                        if let Some(pull) = this.pull.as_mut() {
                            cx.emit(UserDid {
                                path: Some(PathBuf::from(&thread.path)),
                                did: Did::Commented {
                                    number: pull.number,
                                    lines: super::thread_lines(&thread),
                                    pending: in_review,
                                },
                            });
                            pull.threads.push(thread);
                        }
                        // Closed only while it holds what was posted: text typed while it
                        // was sent stays, in the box still open. Kept when another file
                        // showed meanwhile, it is not kept to be posted again.
                        let kept = this.drafting.is_none();
                        if (kept || this.drafting == Some(rows))
                            && this.draft_text(cx).trim() == sent_body
                        {
                            this.drafting = None;
                            this.draft
                                .update(cx, |state, cx| state.set_value("", window, cx));
                            if kept && this.notice.as_deref() == Some(super::KEPT_DRAFT) {
                                this.notice = None;
                            }
                        }
                        this.lay_out();
                        this.refocus(window, cx);
                    }
                    Err(error) => this.pr.sync_error = Some(format!("could not comment: {error}")),
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Sends `body`, a comment on `rows`, to the agent: the window queues it with the lines
    /// (AGENT-9), and it shows under them until the agent reads it. The box closes.
    fn send_to_agent(
        &mut self,
        rows: std::ops::Range<usize>,
        body: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (new, old) = self.row_lines(rows.clone());
        let note = super::AgentNote {
            path: self.path().to_path_buf(),
            new,
            old,
            body,
            text: self.rows_text(rows),
        };
        self.for_agent.push(note.clone());
        cx.emit(super::SentToAgent(note));
        self.close_draft(window, cx);
    }

    /// Adds `new` to the pending review as threads, in order, starting a review when there is
    /// none. Once GitHub has answered, the threads it took show and its first refusal is
    /// reported. The task tells which of `new` were taken.
    pub fn add_to_review(
        &mut self,
        new: Vec<NewThread>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Task<Vec<bool>>, String> {
        let (pull, review) = self.review_target()?;
        self.sending = true;
        self.pr.sync_error = None;
        self.notice = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, cx);
        let sent = cx.background_spawn(async move {
            send_in_review(connect, &pull, review, |client, review| {
                let results: Vec<_> = new.iter().map(|n| client.add_thread(review, n)).collect();
                Ok(results)
            })
        });
        Ok(cx.spawn_in(window, async move |this, cx| {
            let (review, result) = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            this.update_in(cx, |this, _, cx| {
                this.sending = false;
                this.set_pending_review(review);
                let results = match result {
                    Ok(results) => results,
                    Err(error) => {
                        this.pr.sync_error = Some(format!("could not add to the review: {error}"));
                        cx.notify();
                        return Vec::new();
                    }
                };
                let taken: Vec<bool> = results.iter().map(Result::is_ok).collect();
                let (added, refused) = (
                    taken.iter().filter(|&&t| t).count(),
                    taken.iter().filter(|&&t| !t).count(),
                );
                for result in results {
                    match result {
                        Ok(thread) => {
                            if let Some(pull) = this.pull.as_mut() {
                                pull.threads.push(thread);
                            }
                        }
                        Err(error) if this.pr.sync_error.is_none() => {
                            this.pr.sync_error = Some(format!(
                                "could not add {refused} of the comments to the review: {error}"
                            ));
                        }
                        Err(_) => {}
                    }
                }
                if added > 0 {
                    this.notice = Some(format!("added {added} to the review"));
                    this.lay_out();
                }
                cx.notify();
                taken
            })
            .unwrap_or_default()
        }))
    }

    /// Opens the box submitting the review, or closes it.
    pub fn open_finish(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.pr.discarding = false;
        if open && !self.pr.finishing {
            self.pr
                .summary
                .update(cx, |state, cx| state.focus(window, cx));
        }
        if !open {
            window.focus(&self.focus, cx);
        }
        self.pr.finishing = open;
        cx.notify();
    }

    /// The text written in the review's summary box.
    pub fn summary_text(&self, cx: &App) -> String {
        self.pr.summary.read(cx).value().to_string()
    }

    /// Sets the text of the review's summary box.
    pub fn set_summary_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.pr
            .summary
            .update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
    }

    /// Takes the focus back from a box of the view once what was typed in it is sent: not from
    /// a box elsewhere, as when an agent sent it (AGENT-8) while the user typed there.
    pub(super) fn refocus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if window.focused(cx).is_none() || self.focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
    }

    /// Why GitHub would not take a review submitted as `event` with `body` as its summary.
    fn refused(&self, event: ReviewEvent, body: &str) -> Option<&'static str> {
        let own = self.pull.as_ref().is_some_and(|p| p.viewer_is_author);
        match event {
            ReviewEvent::Comment if body.is_empty() && self.pending_count() == 0 => {
                Some("a comment review needs a summary or pending comments")
            }
            ReviewEvent::Approve | ReviewEvent::RequestChanges if own => Some(OWN_PULL),
            _ => None,
        }
    }

    /// Submits the review as its box's buttons and `secondary-enter` do, telling the activity
    /// list once GitHub has it.
    pub(super) fn submit_from_box(
        &mut self,
        event: ReviewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let number = self.pull.as_ref().map_or(0, |p| p.number);
        // Listed as the user's once GitHub has it.
        let result = self.submit_review(event, window, cx).map(|sent| {
            cx.spawn(async move |this, cx| {
                if sent.await {
                    let did = Did::Submitted { number, event };
                    let _ = this.update(cx, |_, cx| cx.emit(UserDid { path: None, did }));
                }
            })
            .detach()
        });
        self.report(result, cx);
    }

    /// Submits the pending review (starting one when there is none) as `event`, with the
    /// summary box's text. Once GitHub has it, its comments are no longer pending and the diff
    /// has the focus again; when GitHub refuses, the box stays open and the error is shown.
    pub fn submit_review(
        &mut self,
        event: ReviewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Task<bool>, String> {
        self.submit_review_with(event, None, window, cx)
    }

    /// [`Self::submit_review`], with `body` as the summary in place of the box's text, which
    /// then keeps what the user typed (AGENT-8).
    pub fn submit_review_with(
        &mut self,
        event: ReviewEvent,
        body: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Task<bool>, String> {
        let (pull, review) = self.review_target()?;
        let body = body.unwrap_or_else(|| self.summary_text(cx));
        let body = body.trim().to_owned();
        if let Some(why) = self.refused(event, &body) {
            return Err(why.into());
        }
        let sent_body = body.clone();
        self.sending = true;
        self.pr.sync_error = None;
        self.notice = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, cx);
        let sent = cx.background_spawn(async move {
            send_in_review(connect, &pull, review, |client, review| {
                client.submit_review(review, event, &body)
            })
        });
        Ok(cx.spawn_in(window, async move |this, cx| {
            let (review, result) = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            this.update_in(cx, |this, window, cx| {
                this.sending = false;
                this.set_pending_review(review);
                let taken = result.is_ok();
                match result {
                    Ok(()) => {
                        this.refocus(window, cx);
                        if let Some(pull) = this.pull.as_mut() {
                            pull.pending_review = None;
                            let comments = pull.threads.iter_mut().flat_map(|t| &mut t.comments);
                            for comment in comments {
                                comment.pending = false;
                            }
                        }
                        // Text typed while it was sent stays.
                        if this.summary_text(cx).trim() == sent_body {
                            this.set_summary_text("", window, cx);
                        }
                        this.pr.finishing = false;
                        this.notice = Some(format!("submitted the {}", event_name(event)));
                    }
                    Err(error) => {
                        this.pr.sync_error = Some(format!("could not submit the review: {error}"))
                    }
                }
                cx.notify();
                taken
            })
            .unwrap_or(false)
        }))
    }

    /// Deletes the pending review and its comments. Once GitHub has, they go from the threads
    /// (and threads left empty go); when GitHub refuses, the error is shown.
    pub fn discard_review(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (_, review) = self.review_target()?;
        let review = review.ok_or("no review is pending")?;
        self.sending = true;
        self.pr.sync_error = None;
        self.notice = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, cx);
        let sent = cx.background_spawn(async move { connect.0()?.discard_review(&review) });
        cx.spawn_in(window, async move |this, cx| {
            let result = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update_in(cx, |this, window, cx| {
                this.sending = false;
                match result {
                    Ok(()) => {
                        this.refocus(window, cx);
                        // Kept by thread: thread indexes may move.
                        this.set_reply_aside(cx);
                        if let Some(pull) = this.pull.as_mut() {
                            pull.pending_review = None;
                            for thread in &mut pull.threads {
                                thread.comments.retain(|c| !c.pending);
                            }
                            pull.threads.retain(|t| !t.comments.is_empty());
                            let did = Did::Discarded {
                                number: pull.number,
                            };
                            cx.emit(UserDid { path: None, did });
                        }
                        this.drop_replies_to_gone_threads();
                        this.pr.discarding = false;
                        this.pr.finishing = false;
                        this.notice = Some("discarded the pending review".into());
                        this.lay_out();
                    }
                    Err(error) => {
                        this.pr.sync_error = Some(format!("could not discard the review: {error}"))
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Reports `result`'s error in the header.
    pub(super) fn report(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        if let Err(error) = result {
            self.pr.sync_error = Some(error);
            cx.notify();
        }
    }

    /// The new comment box, under the rows it is on.
    pub(super) fn draft_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(rows) = self.drafting.clone() else {
            return div().into_any_element();
        };
        let path = self.path().to_string_lossy().into_owned();
        let local = self.pull.is_none();
        let lines = match new_thread(&path, &self.diff.rows[rows], "") {
            Ok(new) => {
                let side = match new.side {
                    Side::Left => "old ",
                    Side::Right => "",
                };
                let what = if local {
                    "comment for the agent"
                } else {
                    "new comment"
                };
                match new.start_line {
                    Some(start) => format!("{what} on {side}lines {start}-{}", new.line),
                    None => format!("{what} on {side}line {}", new.line),
                }
            }
            Err(error) => error,
        };
        let theme = cx.theme();
        let sending = self.sending;
        let post = |id: &'static str, label: &'static str, in_review: bool| {
            Button::new(id)
                .small()
                .label(if sending { "Sending..." } else { label })
                .disabled(sending)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let result = this.post_draft(in_review, window, cx);
                    this.report(result, cx);
                }))
        };
        // GitHub keeps one pending review: with one, comments go into it; without, posting at
        // once leads and adding starts one.
        let pending = self
            .pull
            .as_ref()
            .is_some_and(|p| p.pending_review.is_some());
        let buttons = if local {
            h_flex().gap_2().child(
                Button::new("send-to-agent")
                    .small()
                    .primary()
                    .label("Send to agent")
                    .on_click(cx.listener(|this, _, window, cx| {
                        let result = this.post_draft(false, window, cx);
                        this.report(result, cx);
                    })),
            )
        } else if pending {
            h_flex()
                .flex_wrap()
                .gap_2()
                .child(post("add-draft", "Add to review", true).primary())
        } else {
            h_flex()
                .flex_wrap()
                .gap_2()
                .child(post("comment-now", "Comment now", false).primary())
                .child(post("add-draft", "Start a review", true).ghost())
        };
        let suggest = Button::new("suggest")
            .ghost()
            .small()
            .label("Suggest")
            .tooltip("Add a suggested change of these lines")
            .on_click(cx.listener(|this, _, window, cx| {
                let result = this.suggest(window, cx);
                this.report(result, cx);
            }));
        let cancel = Button::new("cancel-draft")
            .ghost()
            .small()
            .label("Cancel")
            .on_click(cx.listener(|this, _, window, cx| this.close_draft(window, cx)));
        div()
            .w_full()
            .py_2()
            .pl(px(96.))
            .pr_4()
            .font_family(theme.font_family.clone())
            .text_size(theme.font_size)
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(720.))
                    .gap_2()
                    .p_2()
                    .border_1()
                    .rounded_md()
                    .bg(theme.background)
                    .border_color(theme.info)
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(lines),
                    )
                    .child(Textarea::new(&self.draft))
                    .child(
                        buttons
                            .items_center()
                            .when(!local, |d| d.child(suggest))
                            .child(cancel)
                            .child(crate::chrome::send_hint(cx)),
                    ),
            )
            .into_any_element()
    }

    /// The header's Review button, opening the box submitting the review.
    pub(super) fn review_button(&self, cx: &mut Context<Self>) -> Button {
        let pending = self.pending_count();
        let label = if pending > 0 {
            format!("Review ({pending} pending)")
        } else {
            "Review".to_owned()
        };
        let finishing = self.pr.finishing;
        Button::new("review")
            .primary()
            .small()
            .label(label)
            .selected(self.pr.finishing)
            .on_click(
                cx.listener(move |this, _, window, cx| this.open_finish(!finishing, window, cx)),
            )
    }

    /// The box submitting the review: its summary, how to submit it, and discarding it.
    pub(super) fn finish_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.pr.finishing {
            return None;
        }
        let sending = self.sending;
        let summary = self.summary_text(cx);
        let submit = |id: &'static str, label: &'static str, event: ReviewEvent| {
            let why = self.refused(event, summary.trim());
            Button::new(id)
                .debug_selector(move || id.into())
                .small()
                .label(label)
                .disabled(sending || why.is_some())
                .when_some(why, |button, why| button.tooltip(why))
                .on_click(
                    cx.listener(move |this, _, window, cx| this.submit_from_box(event, window, cx)),
                )
        };
        let comment = submit("submit-comment", "Comment", ReviewEvent::Comment).primary();
        let approve = submit("submit-approve", "Approve", ReviewEvent::Approve);
        let request = submit(
            "submit-request-changes",
            "Request changes",
            ReviewEvent::RequestChanges,
        );
        let has_pending = self
            .pull
            .as_ref()
            .is_some_and(|p| p.pending_review.is_some());
        // Discarding deletes comments on GitHub, so it asks first.
        let asking = has_pending && self.pr.discarding;
        let discard = (has_pending && !asking).then(|| {
            Button::new("discard-review")
                .debug_selector(|| "discard-review".into())
                .ghost()
                .small()
                .label("Discard")
                .disabled(sending)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.pr.discarding = true;
                    cx.notify();
                }))
        });
        let confirm_discard = asking.then(|| {
            let confirm = Button::new("confirm-discard-review")
                .debug_selector(|| "confirm-discard-review".into())
                .danger()
                .small()
                .label("Confirm: discard the review")
                .disabled(sending)
                .on_click(cx.listener(|this, _, window, cx| {
                    let result = this.discard_review(window, cx);
                    this.report(result, cx);
                }));
            let keep = Button::new("keep-review")
                .ghost()
                .small()
                .label("Not yet")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.pr.discarding = false;
                    cx.notify();
                }));
            h_flex().gap_2().child(confirm).child(keep)
        });
        let cancel = Button::new("cancel-review")
            .ghost()
            .small()
            .label("Cancel")
            .on_click(cx.listener(|this, _, window, cx| this.open_finish(false, window, cx)));
        Some(
            v_flex()
                .gap_2()
                .px_3()
                .pb_2()
                .max_w(px(720.))
                .child(Textarea::new(&self.pr.summary))
                .child(
                    h_flex()
                        .gap_2()
                        .child(comment)
                        .child(approve)
                        .child(request)
                        .children(discard)
                        .children(confirm_discard)
                        .child(cancel)
                        .child(crate::chrome::send_hint(cx)),
                )
                .into_any_element(),
        )
    }
}
