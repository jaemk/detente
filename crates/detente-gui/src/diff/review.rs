//! New comments on a pull request's lines, in a pending review that is submitted as Comment,
//! Approve, or Request changes, or discarded (REVIEW-6).

use crate::comments::markdown_box;
use std::path::{Path, PathBuf};

use detente_core::diff::Row;
use detente_core::github::{
    self, BodyPart, Client, NewThread, PullState, ReviewEvent, ReviewThread, Side,
};
use detente_core::outbox::Write;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{Textarea, TextareaState};
use gpui::component::{ActiveTheme, Disableable, Selectable, Sizable, h_flex, v_flex};
use gpui::{
    AnyElement, App, Context, ElementId, Entity, Hsla, SharedString, Task, Window, div, prelude::*,
    px,
};

use super::{DiffView, Finish, Item, Writer};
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
        line: Some(line),
        start_line,
        body: body.to_owned(),
    })
}

/// A suggested change: the lines it replaces, when they are at hand, as removed, and the
/// suggested ones as added.
fn suggestion_box(replaced: Option<&str>, suggested: &str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (red, green) = (theme.red, theme.success);
    let line = |text: &str, color: Hsla| {
        let text = if text.is_empty() { " " } else { text };
        h_flex()
            .w_full()
            .bg(color.opacity(0.15))
            .child(div().w(px(3.)).flex_none().self_stretch().bg(color))
            .child(div().flex_1().min_w_0().px_2().child(text.to_owned()))
    };
    let removed = replaced.into_iter().flat_map(str::lines);
    let has_removed = replaced.is_some();
    v_flex()
        .w_full()
        .border_1()
        .border_color(theme.border)
        .rounded_md()
        .overflow_hidden()
        .child(
            div()
                .px_2()
                .py_0p5()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("Suggested change"),
        )
        .child(
            v_flex()
                .font_family(theme.mono_font_family.clone())
                .text_sm()
                .when(has_removed, |d| {
                    d.child(
                        v_flex()
                            .debug_selector(|| "suggestion-removed".into())
                            .children(removed.map(|text| line(text, red))),
                    )
                })
                .child(
                    v_flex()
                        .debug_selector(|| "suggestion-added".into())
                        .children(suggested.lines().map(|text| line(text, green))),
                ),
        )
        .into_any_element()
}

/// Puts a suggestion replacing `lines` in `state` at its cursor, on a line of its own.
fn insert_suggestion(
    state: &Entity<TextareaState>,
    lines: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let block = github::suggestion_block(lines);
    state.update(cx, |state, cx| {
        let value = state.value();
        let before = value.get(..state.cursor()).unwrap_or_default();
        let gap = if before.is_empty() || before.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        state.insert(format!("{gap}{block}"), window, cx);
        state.focus(window, cx);
    });
}

/// Runs `send` in pending review `review` of pull request `pull`, starting one when `None`,
/// with the review's id (once there is one) beside the result.
pub(super) fn send_in_review<T>(
    connect: Writer,
    pull: &str,
    review: Option<String>,
    send: impl FnOnce(&mut Client, &str) -> Result<T, String>,
) -> (Option<String>, Result<T, String>) {
    let mut client = match connect.client() {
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

/// Whether a suggestion on `thread` could be committed: the pull request is open, and the
/// thread is on the new lines only (not starting on removed ones), current, and not resolved.
pub(super) fn takes_suggestion(state: PullState, thread: &ReviewThread) -> bool {
    let new_only = thread.side == Side::Right && thread.start_side.is_none();
    state == PullState::Open
        && new_only
        && !thread.outdated
        && !thread.resolved
        && thread.line.is_some()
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
    /// Comment `body` of thread `index` as drawn: its text as Markdown, and each suggested
    /// change as the thread's lines removed and the suggested ones added (REVIEW-4). `id` tells
    /// its Markdown apart from others'.
    pub(super) fn drawn_body(&self, id: &str, index: usize, body: &str, cx: &App) -> AnyElement {
        let page = self.pull.as_ref().map_or("", |p| &p.url);
        let parts = github::body_parts(body)
            .into_iter()
            .enumerate()
            .map(|(k, part)| match part {
                BodyPart::Text(text) => {
                    let name = gpui::ElementId::Name(format!("{id}-{k}").into());
                    crate::markdown::github(name, &text, page).into_any_element()
                }
                BodyPart::Suggestion(lines) => {
                    suggestion_box(self.replaced_lines(index).as_deref(), &lines, cx)
                }
            });
        v_flex().w_full().gap_1().children(parts).into_any_element()
    }

    /// The lines thread `index` is on, each ending in a line break, as the shown file has them:
    /// what a suggestion on it replaces. `None` when it is not on new lines only, is outdated,
    /// or its file's changes are not what is shown.
    pub fn replaced_lines(&self, index: usize) -> Option<String> {
        let thread = self.pull.as_ref()?.threads.get(index)?;
        let new_only = thread.side == Side::Right && thread.start_side.is_none();
        let shown = self.takes_thread(thread) && Path::new(&thread.path) == self.path();
        if !new_only || thread.outdated || !shown {
            return None;
        }
        let end = thread.line?;
        let start = thread.start_on_side().unwrap_or(end);
        let rows: Vec<usize> = (self.diff.rows.iter().enumerate())
            .filter(|(_, row)| {
                matches!(row, Row::Same { new, .. } | Row::Added { new }
                    if (start..=end).contains(&(*new as u64)))
            })
            .map(|(row, _)| row)
            .collect();
        if rows.len() as u64 != (end + 1).checked_sub(start)? {
            return None;
        }
        Some(
            rows.into_iter()
                .map(|row| self.rows_text(row..row + 1))
                .collect(),
        )
    }

    /// The lines a new suggestion on thread `index` starts as, when one could be committed.
    pub(super) fn lines_to_suggest_on(&self, index: usize) -> Result<String, String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        let thread = pull
            .threads
            .get(index)
            .ok_or_else(|| format!("no review thread {index}"))?;
        if !takes_suggestion(pull.state, thread) {
            return Err("the thread is not on current new lines".into());
        }
        self.replaced_lines(index)
            .ok_or_else(|| format!("show the changes to {} to suggest on them", thread.path))
    }

    /// Adds a suggested change to the reply box at its cursor, holding the lines its thread is
    /// on (REVIEW-5).
    pub fn suggest_in_reply(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let index = self.pr.replying.ok_or("no reply is open")?;
        let lines = self.lines_to_suggest_on(index)?;
        insert_suggestion(&self.pr.reply, &lines, window, cx);
        cx.notify();
        Ok(())
    }

    /// The thread holding the comment being edited.
    pub(super) fn edited_thread(&self) -> Option<usize> {
        let (id, _) = self.pr.editing.as_ref()?;
        let threads = &self.pull.as_ref()?.threads;
        threads
            .iter()
            .position(|t| t.comments.iter().any(|c| c.id == *id))
    }

    /// Adds a suggested change to the box editing a thread's comment, at its cursor, holding
    /// the lines the thread is on (REVIEW-5).
    pub fn suggest_in_edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let index = self
            .edited_thread()
            .ok_or("no thread's comment is being edited")?;
        let lines = self.lines_to_suggest_on(index)?;
        insert_suggestion(&self.pr.edit, &lines, window, cx);
        cx.notify();
        Ok(())
    }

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
        self.check_takes_comments()?;
        if self.diff.rows.is_empty() {
            return Err("no lines to comment on".into());
        }
        let rows = self.selected_rows();
        let removed = matches!(self.diff.rows[rows.end - 1], Row::Removed { .. });
        if removed && self.pr.full_range.is_some() {
            // Its number is of the commit the range starts from, not of the base.
            return Err("comments on removed lines are on all the changes: show them first".into());
        }
        self.show_draft(rows, window, cx);
        Ok(())
    }

    /// Opens the box for a new comment on the whole shown file of the pull request, which a file
    /// with no lines to comment on takes too: binary, renamed, deleted, or not shown.
    pub fn open_file_draft(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.pull.is_none() {
            return Err("only a pull request takes a comment on a file".into());
        }
        self.check_takes_comments()?;
        self.show_draft(0..0, window, cx);
        Ok(())
    }

    /// Refuses a new comment on what the pull request does not take one on: earlier commits'
    /// lines, and files only the range shown changes, such as those of a base merged since.
    fn check_takes_comments(&self) -> Result<(), String> {
        if !self.takes_comments() {
            return Err("comments are on all the changes: show them first".into());
        }
        let Some(pull) = self.pull.as_ref().filter(|_| self.pr.full_range.is_some()) else {
            return Ok(());
        };
        let path = self.path();
        let changed = pull.files.iter().any(|f| Path::new(&f.path) == path);
        changed
            .then_some(())
            .ok_or_else(|| format!("{} is not among the pull request's changes", path.display()))
    }

    fn show_draft(
        &mut self,
        rows: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The box keeps its text: Cancel and posting clear it.
        self.draft_on = self.lines_said(&rows);
        self.drafting = Some(rows);
        self.lay_out();
        if let Some(item) = self.items.iter().position(|item| *item == Item::Draft) {
            self.reveal_item_later(item, window);
        }
        self.draft.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// The shown file and the lines `rows` are, in words: `src/a.rs:12`.
    fn lines_said(&self, rows: &std::ops::Range<usize>) -> String {
        let path = self.path().display();
        let line = |row: &Row| match *row {
            Row::Same { new, .. } | Row::Added { new } => new,
            Row::Removed { old } => old,
        };
        let on = &self.diff.rows[rows.clone()];
        match (on.first().map(line), on.last().map(line)) {
            (Some(first), Some(last)) if first != last => format!("{path}:{first}-{last}"),
            (Some(line), _) => format!("{path}:{line}"),
            _ => path.to_string(),
        }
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
        let block = github::suggestion_block(&lines);
        self.set_draft_text(&format!("{draft}{gap}{block}"), window, cx);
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
        if !in_review && (review.is_some() || self.review_pending()) {
            return Err("a review is pending: add the comment to it, or submit it first".into());
        }
        let path = self.path().to_string_lossy().into_owned();
        let new = match rows.is_empty() {
            true => NewThread {
                path,
                side: Side::Right,
                line: None,
                start_line: None,
                body: body.clone(),
            },
            false => new_thread(&path, &self.diff.rows[rows.clone()], &body)?,
        };
        let sent_body = body;
        let write = Write::Thread {
            new: new.clone(),
            in_review,
        };
        self.sending = true;
        self.pr.sync_error = None;
        self.notice = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let sent = crate::busy::spawn("Posting comment...", cx, async move {
            if in_review {
                send_in_review(connect, &pull, review, |client, review| {
                    client.add_thread(review, &new)
                })
            } else {
                (
                    None,
                    connect.client().and_then(|mut c| c.comment(&pull, &new)),
                )
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let (review, result) = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update_in(cx, |this, window, cx| {
                this.sending = false;
                this.set_pending_review(review);
                let taken = match result {
                    Ok(thread) => Ok((thread, true)),
                    // Shown already.
                    Err(error) => match this.wait(&error, write, cx) {
                        Some(id) => {
                            let id = detente_core::outbox::node_id(id);
                            let mut threads = this.pull.iter().flat_map(|pull| &pull.threads);
                            (threads.find(|t| t.id == id).cloned())
                                .map(|thread| (thread, false))
                                .ok_or(error)
                        }
                        None => Err(error),
                    },
                };
                match taken {
                    Ok((thread, new)) => {
                        if let Some(pull) = this.pull.as_mut() {
                            cx.emit(UserDid {
                                path: Some(PathBuf::from(&thread.path)),
                                did: Did::Commented {
                                    number: pull.number,
                                    lines: super::thread_lines(&thread),
                                    pending: in_review,
                                    thread: Some(thread.id.clone()),
                                },
                            });
                            pull.threads.extend(new.then_some(thread));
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
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let sent = crate::busy::spawn("Posting comments...", cx, async move {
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
                    this.say_done(format!("added {added} to the review"), cx);
                    this.lay_out();
                }
                cx.notify();
                taken
            })
            .unwrap_or_default()
        }))
    }

    /// Opens the box submitting the review, in place of the actions panel, or closes it.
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
        self.pr.finish = Finish::Comment;
        if open && self.pr.actions_open {
            self.show_actions(false, cx);
        }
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
    pub(super) fn refused(&self, event: ReviewEvent, body: &str) -> Option<&'static str> {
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
    /// list once GitHub has it, and then merges the pull request when `finish` does.
    pub fn submit_from_box(&mut self, finish: Finish, window: &mut Window, cx: &mut Context<Self>) {
        let event = finish.event();
        let (number, head) =
            (self.pull.as_ref()).map_or_else(Default::default, |p| (p.number, p.head_oid.clone()));
        // Listed as the user's once GitHub has it.
        let result = self.submit_review(event, window, cx).map(|sent| {
            cx.spawn_in(window, async move |this, cx| {
                if sent.await {
                    let did = Did::Submitted { number, event };
                    let _ = this.update_in(cx, |this, window, cx| {
                        cx.emit(UserDid { path: None, did });
                        if let Finish::Merge(method) = finish {
                            this.merge_approved(head, method, window, cx);
                        }
                    });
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
        if self.waiting_in_review().next().is_some() {
            return Err("comments of the review are not sent yet: send them first".into());
        }
        let sent_body = body.clone();
        self.sending = true;
        self.pr.sync_error = None;
        self.notice = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let sent = crate::busy::spawn("Sending review...", cx, async move {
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
                        this.say_done(format!("submitted the {}", event_name(event)), cx);
                        cx.emit(super::ReviewSent);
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
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let sent = crate::busy::spawn("Discarding review...", cx, async move {
            connect.client()?.discard_review(&review)
        });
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
                        this.say_done("discarded the pending review", cx);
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

    /// Notes that `what` ("Merging it into main...") is being done to the pull request: the header
    /// says so, in place of its panels, until `acting` is cleared. Refused while something is.
    pub(super) fn begin(
        &mut self,
        what: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Result<SharedString, String> {
        if self.pr.acting.is_some() {
            return Err("a change to the pull request is being sent".into());
        }
        let what = what.into();
        self.pr.acting = Some(what.clone());
        self.pr.sync_error = None;
        self.notice = None;
        cx.notify();
        Ok(what)
    }

    /// Reports `result`'s error in the header.
    pub(crate) fn report(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        if let Err(error) = result {
            self.pr.sync_error = Some(error);
            cx.notify();
        }
    }

    /// Says `what` was done in the header, for a while.
    pub(super) fn say_done(&mut self, what: impl Into<String>, cx: &mut Context<Self>) {
        let what = what.into();
        self.notice = Some(what.clone());
        self.notice_leaves = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(crate::NOTICE_LASTS).await;
            let _ = this.update(cx, |this, cx| {
                this.notice.take_if(|notice| *notice == what);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// [`Self::report`]s `result`, of what button `id` was pressed for: when it is being sent,
    /// the button shows so.
    pub fn pressed(
        &mut self,
        id: impl Into<ElementId>,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        self.pr.pressed = result.is_ok().then(|| id.into());
        self.report(result, cx);
    }

    /// Whether what button `id` was pressed for is being sent.
    pub fn pending(&self, id: impl Into<ElementId>) -> bool {
        (self.sending || self.pr.acting.is_some()) && self.pr.pressed == Some(id.into())
    }

    /// The new comment box, under the rows it is on.
    pub(super) fn draft_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(rows) = self.drafting.clone() else {
            return div().into_any_element();
        };
        let path = self.path().to_string_lossy().into_owned();
        let local = self.pull.is_none();
        let on_file = rows.is_empty();
        let what = if local {
            "comment for the agent"
        } else {
            "new comment"
        };
        let lines = match new_thread(&path, &self.diff.rows[rows], "") {
            _ if on_file => format!("{what} on the file"),
            Ok(new) => {
                let side = match new.side {
                    Side::Left => "old ",
                    Side::Right => "",
                };
                let end = new.line.unwrap_or_default();
                match new.start_line {
                    Some(start) => format!("{what} on {side}lines {start}-{end}"),
                    None => format!("{what} on {side}line {end}"),
                }
            }
            Err(error) => error,
        };
        let theme = cx.theme();
        let sending = self.sending;
        let post = |id: &'static str, label: &'static str, in_review: bool| {
            Button::new(id)
                .small()
                .label(label)
                .loading(self.pending(id))
                .disabled(sending)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let result = this.post_draft(in_review, window, cx);
                    this.pressed(id, result, cx);
                }))
        };
        // GitHub keeps one pending review: with one, comments go into it; without, posting at
        // once leads and adding starts one.
        let pending = self.review_pending();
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
                    .child(match local {
                        // A note to the agent is not drawn as Markdown.
                        true => Textarea::new(&self.draft).into_any_element(),
                        false => {
                            markdown_box("draft", &self.draft, self.page_url()).into_any_element()
                        }
                    })
                    .child(
                        buttons
                            .items_center()
                            .when(!local && !on_file, |d| d.child(suggest))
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
            .disabled(self.pr.acting.is_some())
            .on_click(
                cx.listener(move |this, _, window, cx| this.open_finish(!finishing, window, cx)),
            )
    }

    /// The box submitting the review: its summary, how to submit it, and discarding it.
    pub(super) fn finish_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.pr.finishing || self.pr.acting.is_some() {
            return None;
        }
        let sending = self.sending;
        let summary = self.summary_text(cx);
        let leads = self.pr.finish;
        let submit = |id: &'static str, label: String, finish: Finish| {
            let why = self.refused(finish.event(), summary.trim());
            Button::new(id)
                .debug_selector(move || id.into())
                .small()
                .when(finish == leads, |button| match finish {
                    Finish::Merge(_) => button.danger(),
                    _ => button.primary(),
                })
                .label(label)
                .loading(self.pending(id))
                .disabled(sending || why.is_some())
                .when_some(why, |button, why| button.tooltip(why))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.submit_from_box(finish, window, cx);
                    this.pressed(id, Ok(()), cx);
                }))
        };
        let queues = self.queues(cx);
        // Merging cannot be taken back, so it asks first, saying how.
        let submits = match leads {
            Finish::Merge(method) => {
                let base = self.pull.as_ref().map_or("", |pull| &pull.base_ref);
                let how = match queues {
                    true => "add it to the merge queue".to_owned(),
                    false => super::actions::merges(method, self.commit_count(), base),
                };
                let confirm = format!("Confirm: approve, then {how}");
                let back = Button::new("not-merge")
                    .debug_selector(|| "not-merge".into())
                    .ghost()
                    .small()
                    .label("Not yet")
                    .disabled(sending)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pr.finish = Finish::Comment;
                        cx.notify();
                    }));
                vec![submit("submit-approve-merge", confirm, leads), back]
            }
            _ => {
                let request = submit(
                    "submit-request-changes",
                    "Request changes".into(),
                    Finish::RequestChanges,
                );
                let merge = self.can_approve_and_merge(cx).is_ok().then(|| {
                    let label = match self.commit_count() {
                        _ if queues => "Approve and queue".to_owned(),
                        0 => "Approve and merge".to_owned(),
                        count => format!(
                            "Approve and merge {}",
                            crate::activity::counted(count, "commit")
                        ),
                    };
                    Button::new("approve-merge")
                        .debug_selector(|| "approve-merge".into())
                        .small()
                        .label(label)
                        .tooltip(match queues {
                            true => "Approve it, then add it to the merge queue of its base",
                            false => {
                                "Approve it, then merge it: now, or when its required checks pass \
                                 where GitHub can wait for them"
                            }
                        })
                        .disabled(sending)
                        .on_click(cx.listener(|this, _, window, cx| {
                            let result = this.ask_approve_and_merge(window, cx);
                            this.report(result, cx);
                        }))
                });
                let mut buttons = vec![
                    submit("submit-comment", "Comment".into(), Finish::Comment),
                    submit("submit-approve", "Approve".into(), Finish::Approve),
                    request,
                ];
                buttons.extend(merge);
                buttons
            }
        };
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
                .loading(self.pending("confirm-discard-review"))
                .disabled(sending)
                .on_click(cx.listener(|this, _, window, cx| {
                    let result = this.discard_review(window, cx);
                    this.pressed("confirm-discard-review", result, cx);
                }));
            let keep = Button::new("keep-review")
                .ghost()
                .small()
                .label("Not yet")
                .disabled(sending)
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
            .disabled(sending)
            .on_click(cx.listener(|this, _, window, cx| this.open_finish(false, window, cx)));
        let merges = matches!(leads, Finish::Merge(_));
        Some(
            v_flex()
                .gap_2()
                .px_3()
                .pb_2()
                .max_w(px(720.))
                .child(markdown_box("summary", &self.pr.summary, self.page_url()))
                .children(merges.then(|| self.stack_note(cx)).flatten())
                .child(
                    h_flex()
                        .gap_2()
                        .children(submits)
                        .children(discard)
                        .children(confirm_discard)
                        .child(cancel)
                        .child(crate::chrome::send_hint(cx)),
                )
                .into_any_element(),
        )
    }
}
