//! New comments on a pull request's lines, in a pending review that is submitted as Comment,
//! Approve, or Request changes, or discarded (REVIEW-6).

use crate::comments::markdown_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use detente_core::diff::Row;
use detente_core::github::{
    self, BodyPart, Client, Failure, NewThread, PullState, ReviewEvent, ReviewThread, Side,
};
use detente_core::line_shift::Version;
use detente_core::outbox::{self, Sending, Write};
use detente_core::unsent::CommentOn;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{Textarea, TextareaState};
use gpui::component::{ActiveTheme, Disableable, Selectable, Sizable, h_flex, v_flex};
use gpui::{
    AnyElement, App, Context, ElementId, Entity, Hsla, SharedString, Task, Window, div, prelude::*,
    px,
};

use super::{DiffView, Finish, Item, Writer};
use crate::activity::{Did, UserDid};
use crate::chrome::Answers as _;

const OWN_PULL: &str = "GitHub does not take this on your own pull request";

/// The thread a comment `body` on `rows` of file `path` starts: on the new side, unless the
/// last row was removed, from the first of the rows with a line on that side to the last. A
/// selection that starts on a removed row and ends on a new line starts on the old side, as
/// GitHub takes it, unless `body` has a suggestion, which GitHub takes on new lines only: then
/// the removed rows are left out.
pub fn new_thread(path: &str, rows: &[Row], body: &str) -> Result<NewThread, String> {
    let new_only: Vec<Row>;
    let suggests = (github::body_parts(body).iter()).any(|p| matches!(p, BodyPart::Suggestion(_)));
    let rows = match rows.last() {
        Some(Row::Same { .. } | Row::Added { .. }) if suggests => {
            new_only = (rows.iter().copied())
                .filter(|row| !matches!(row, Row::Removed { .. }))
                .collect();
            &new_only[..]
        }
        _ => rows,
    };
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
    let (start_line, start_side) = match (side, rows.first()) {
        (Side::Right, Some(&Row::Removed { old })) => (Some(old as u64), Some(Side::Left)),
        _ => (
            rows.iter().find_map(line_of).filter(|&start| start != line),
            None,
        ),
    };
    Ok(NewThread {
        path: path.to_owned(),
        side,
        line: Some(line),
        start_line,
        start_side,
        body: body.to_owned(),
    })
}

/// What is said of the comments GitHub did not take, each with where it is and why: the places by
/// the reasons.
fn not_added(refused: &[(String, String)]) -> Option<String> {
    let mut reasons: Vec<(&str, Vec<&str>)> = Vec::new();
    for (place, why) in refused {
        match reasons.iter_mut().find(|(reason, _)| reason == why) {
            Some((_, places)) => places.push(place),
            None => reasons.push((why, vec![place])),
        }
    }
    let said = reasons.iter().map(|(why, places)| {
        let comments = match places[..] {
            [place] => format!("the comment on {place}"),
            _ => format!("the comments on {}", places.join(", ")),
        };
        outbox::lost(&format!("{comments} may have been added"), why)
            .unwrap_or_else(|| format!("could not add {comments}: {why}"))
    });
    (!refused.is_empty()).then(|| said.collect::<Vec<_>>().join("; "))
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
            .bg(crate::chrome::tint(color, 0.15))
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

/// Why a review is not submitted when one started elsewhere is found: what it says is not shown.
const ELSEWHERE: &str = "one you started elsewhere is not submitted: it is read now, submit it \
                         again to send its comments too";

/// What to do with a comment GitHub does not post for a review started elsewhere.
const ADD_TO_IT: &str = "Add it to the review you started, or submit that first";

/// What a comment or review is sent to: the pull request's node id, its head as read, and the
/// viewer's pending review.
pub(super) struct ReviewTarget {
    pub pull: String,
    pub head: String,
    pub review: Option<String>,
}

/// The viewer's pending review, once known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Pending {
    pub review: String,
    /// Whether it was started elsewhere, so that its comments are not shown.
    pub elsewhere: bool,
}

impl Pending {
    /// One whose comments are shown.
    pub fn here(review: String) -> Self {
        Self {
            review,
            elsewhere: false,
        }
    }
}

/// Runs `send` in the pending review of `target`, starting one when there is none, with the
/// review (once there is one) beside the result. GitHub allows one: when it refuses another, the
/// one started elsewhere is found.
pub(super) fn send_in_review<T>(
    connect: Writer,
    target: ReviewTarget,
    send: impl FnOnce(&mut Client, &Pending) -> Result<T, String>,
) -> (Option<Pending>, Result<T, String>) {
    let known = target.review.map(Pending::here);
    let mut client = match connect.client() {
        Ok(client) => client,
        Err(error) => return (known, Err(error)),
    };
    let pending = match known {
        Some(pending) => pending,
        None => match client.start_review(&target.pull, Some(&target.head)) {
            Ok(review) => Pending::here(review),
            Err(error) => match elsewhere(&mut client, &target.pull, &error) {
                Some(pending) => pending,
                None => return (None, Err(error)),
            },
        },
    };
    let result = send(&mut client, &pending);
    (Some(pending), result)
}

/// The viewer's review of `pull` started elsewhere, when there is one, once starting another
/// failed with `error`.
fn elsewhere(client: &mut Client, pull: &str, error: &str) -> Option<Pending> {
    if github::unreached(error) {
        return None;
    }
    let review = client.pending_review(pull).ok()??;
    Some(Pending {
        review,
        elsewhere: true,
    })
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

/// A review that was sent and whose answer was lost: what to look for when the pull request is
/// read again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SentReview {
    finish: Finish,
    body: String,
    /// When it was sent (RFC 3339).
    at: String,
    /// The head it was sent for.
    head: String,
    /// The ids of the reviews the timeline had then, which are not it.
    before: Vec<String>,
    /// When the merge it is to be followed by is no longer to be made unasked; `None` once the
    /// pull request was read without the review, or its box was closed. A later approval, made
    /// elsewhere, is then not one to merge on.
    merge_until: Option<Instant>,
}

/// How long after an approval was sent that got no answer the pull request is merged on finding it.
const MERGE_WITHIN: Duration = Duration::from_secs(120);

impl SentReview {
    /// Whether `item` of the timeline is the review, by `viewer`.
    fn is_in(&self, item: &github::TimelineItem, viewer: &str) -> bool {
        let state = match self.finish.event() {
            ReviewEvent::Comment => "commented",
            ReviewEvent::Approve => "approved",
            ReviewEvent::RequestChanges => "changes_requested",
        };
        let github::Event::Review {
            id,
            state: has,
            body,
            ..
        } = &item.event
        else {
            return false;
        };
        if self.before.contains(id) {
            return false;
        }
        let seconds = |at: &str| at.parse::<jiff::Timestamp>().ok().map(|at| at.as_second());
        // The clocks of GitHub and this machine can be apart.
        let new = match (seconds(&item.at), seconds(&self.at)) {
            (Some(item), Some(sent)) => item >= sent - 10 * 60,
            _ => true,
        };
        let actor = item.actor.as_deref().map(crate::chrome::login);
        has == state && body.trim() == self.body && new && actor == Some(viewer)
    }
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

    /// What a comment or review is sent to, refusing while something is being sent.
    pub(super) fn review_target(&self) -> Result<ReviewTarget, String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        if self.sending {
            return Err("a comment or review is being sent".into());
        }
        Ok(ReviewTarget {
            pull: pull.id.clone(),
            head: pull.head_oid.clone(),
            review: pull.pending_review.clone(),
        })
    }

    /// Records `pending` as the pull request's pending review. The comments of one started
    /// elsewhere are read once nothing holds that.
    pub(super) fn set_pending_review(&mut self, pending: Option<Pending>) {
        if let (Some(pull), Some(pending)) = (self.pull.as_mut(), pending) {
            pull.pending_review = Some(pending.review);
            self.pr.held |= pending.elsewhere;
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
        self.typed.lines = false;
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

    /// The rows of `rows` a comment can be on: in a part of the pull request's changes not those
    /// removed, whose numbers are of the commit the part starts from.
    fn rows_to_comment(&self, rows: std::ops::Range<usize>) -> Vec<Row> {
        let part = self.pr.full_range.is_some();
        (self.diff.rows[rows].iter().copied())
            .filter(|row| !part || !matches!(row, Row::Removed { .. }))
            .collect()
    }

    fn show_draft(
        &mut self,
        rows: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The box keeps its text: Cancel and posting clear it.
        let was = self.put_draft_on(&rows);
        let written = !self.draft_text(cx).trim().is_empty();
        if self.drafting.is_none() && written && !was.is_empty() && was != self.draft_on {
            self.notice = Some(format!("this is the comment you began on {was}"));
        }
        self.drafting = Some(rows);
        self.lay_out();
        if let Some(item) = self.items.iter().position(|item| *item == Item::Draft) {
            self.reveal_item_later(item, window);
        }
        self.draft.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// Says that the new comment is on `rows` of the shown file. Returns what it was on.
    pub(super) fn put_draft_on(&mut self, rows: &std::ops::Range<usize>) -> String {
        let place = |row: &Row| match *row {
            Row::Same { new, .. } | Row::Added { new } => (Side::Right, new),
            Row::Removed { old } => (Side::Left, old),
        };
        let on = &self.diff.rows[rows.clone()];
        self.draft_at = Some(CommentOn {
            path: self.path().to_string_lossy().into_owned(),
            lines: (on.first().zip(on.last())).map(|(first, last)| [place(first), place(last)]),
            text: self.rows_text(rows.clone()),
        });
        let said = self.lines_said(rows);
        std::mem::replace(&mut self.draft_on, said)
    }

    /// Opens the box of the new comment that is written on the lines it was begun on, when those
    /// show and say what they did. Not while the pull request is read, which it would hold.
    pub(super) fn open_draft_again(&mut self, cx: &App) {
        if self.drafting.is_some() || self.pr.refreshing || self.draft_text(cx).trim().is_empty() {
            return;
        }
        let Some(on) = &self.draft_at else {
            return;
        };
        let here = on.path == self.path().to_string_lossy();
        if !here || self.pull.is_some() && self.check_takes_comments().is_err() {
            return;
        }
        let row = |(side, line): (Side, usize)| {
            self.diff.rows.iter().position(|row| match (side, row) {
                (Side::Right, Row::Same { new, .. } | Row::Added { new }) => *new == line,
                (Side::Left, Row::Removed { old }) => *old == line,
                _ => false,
            })
        };
        let rows = match on.lines {
            None => 0..0,
            Some([first, last]) => match (row(first), row(last)) {
                (Some(first), Some(last)) if first <= last => first..last + 1,
                _ => return,
            },
        };
        if self.rows_text(rows.clone()) == on.text {
            self.drafting = Some(rows);
            self.lay_out();
        }
    }

    /// The shown file and the lines `rows` are, in words: `src/a.rs:12`, and
    /// `src/a.rs, old line 12` for one that was removed.
    pub(super) fn lines_said(&self, rows: &std::ops::Range<usize>) -> String {
        let path = self.path().display();
        let line = |row: &Row| match *row {
            Row::Same { new, .. } | Row::Added { new } => new,
            Row::Removed { old } => old,
        };
        let on = &self.diff.rows[rows.clone()];
        let removed = on.iter().all(|row| matches!(row, Row::Removed { .. }));
        match (on.first().map(line), on.last().map(line)) {
            (Some(first), Some(last)) if first != last => match removed {
                true => format!("{path}, old lines {first}-{last}"),
                false => format!("{path}:{first}-{last}"),
            },
            (Some(line), _) if removed => format!("{path}, old line {line}"),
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
        let thread = new_thread("", &self.rows_to_comment(rows.clone()), "")?;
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
        let target = self.review_target()?;
        if !in_review && (target.review.is_some() || self.review_pending()) {
            return Err("a review is pending: add the comment to it, or submit it first".into());
        }
        let path = self.path().to_string_lossy().into_owned();
        let new = match rows.is_empty() {
            true => NewThread {
                path,
                side: Side::Right,
                line: None,
                start_line: None,
                start_side: None,
                body: body.clone(),
            },
            false => new_thread(&path, &self.rows_to_comment(rows.clone()), &body)?,
        };
        let sent_body = body;
        let path = Some(PathBuf::from(&new.path));
        let lines = new.line.map(|end| super::Lines {
            start: new.start_on_side().unwrap_or(end) as usize,
            end: end as usize,
        });
        let write = Write::Thread {
            new: new.clone(),
            in_review,
        };
        let sending = Sending::new(write.clone(), &target.pull);
        self.sending = true;
        self.pr.sync_error = None;
        self.notice = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let sent = crate::busy::change("Posting comment...", cx, async move {
            if in_review {
                return send_in_review(connect, target, |client, pending| {
                    let sent = client.add_thread(&pending.review, &new);
                    sending.made(sent, client)
                });
            }
            let mut client = match connect.client() {
                Ok(client) => client,
                Err(error) => return (None, Err(error)),
            };
            let sent = client.comment(&target.pull, Some(&target.head), &new);
            sending.made(sent, &mut client).map_or_else(
                |error| match elsewhere(&mut client, &target.pull, &error) {
                    // The box then offers to add it to that.
                    Some(pending) => (Some(pending), Err(format!("{error}. {ADD_TO_IT}"))),
                    None => (None, Err(error)),
                },
                |thread| (None, Ok(thread)),
            )
        });
        let focused = window.focused(cx);
        cx.spawn_in(window, async move |this, cx| {
            let (review, result) = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update_in(cx, |this, window, cx| {
                this.sending = false;
                this.set_pending_review(review);
                let taken = match result {
                    Ok(thread) => {
                        // GitHub's answer was lost: the next read shows it.
                        this.pr.held |= thread.is_none();
                        Ok((thread.as_ref().map(|thread| thread.id.clone()), thread))
                    }
                    // Shown already.
                    Err(error) => match this.wait(&error, write, cx) {
                        Some(id) => Ok((Some(outbox::node_id(id)), None)),
                        None => Err(error),
                    },
                };
                match taken {
                    Ok((id, thread)) => {
                        if let Some(pull) = this.pull.as_mut() {
                            cx.emit(UserDid {
                                path,
                                did: Did::Commented {
                                    number: pull.number,
                                    lines,
                                    pending: in_review,
                                    thread: id,
                                },
                            });
                            pull.threads.extend(thread);
                        }
                        // Text typed while it was sent stays, in the box still open. What was
                        // posted goes, also from a box closed or moved to other rows meanwhile.
                        if crate::comments::take_sent(&this.draft, &sent_body, window, cx) {
                            if this.drafting.is_none()
                                && this.notice.as_deref() == Some(super::KEPT_DRAFT)
                            {
                                this.notice = None;
                            }
                            if this.drafting == Some(rows) {
                                this.drafting = None;
                                // Unless the user went on to type elsewhere.
                                if window.focused(cx) == focused {
                                    this.refocus(window, cx);
                                }
                            }
                        }
                        this.lay_out();
                    }
                    Err(error) => {
                        this.say_failed("comment", "the comment may have been posted", &error);
                    }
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
        self.follow_notes();
        if self.rev.is_none()
            && let Some(text) = self.new_text(self.path())
        {
            let path = self.path().to_path_buf();
            self.noted_in.insert(path, Version::of(text));
        }
        let note = super::AgentNote {
            of: self.compares(),
            sent: new.or(old),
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
    /// none. Once GitHub has answered, the threads it took show, and where those it refused are
    /// and why is said. The task tells which of `new` were taken.
    pub fn add_to_review(
        &mut self,
        new: Vec<NewThread>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Task<Vec<bool>>, String> {
        let target = self.review_target()?;
        self.sending = true;
        self.pr.sync_error = None;
        self.notice = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let places: Vec<String> = new.iter().map(NewThread::place).collect();
        let pull = target.pull.clone();
        let sent = crate::busy::let_finish(
            crate::busy::changing("Posting comments...", cx),
            cx,
            async move {
                send_in_review(connect, target, |client, pending| {
                    let add = |new: NewThread| {
                        let sent = client.add_thread(&pending.review, &new);
                        let in_review = true;
                        Sending::new(Write::Thread { new, in_review }, &pull).made(sent, client)
                    };
                    Ok(new.into_iter().map(add).collect::<Vec<_>>())
                })
            },
            |(_, sent)| matches!(sent, Ok(sent) if sent.iter().all(Result::is_ok)),
        );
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
                let added = taken.iter().filter(|&&t| t).count();
                let mut refused = Vec::new();
                for (result, place) in results.into_iter().zip(places) {
                    match result {
                        Ok(thread) => {
                            // GitHub's answer was lost: the next read shows it.
                            this.pr.held |= thread.is_none();
                            if let Some(pull) = this.pull.as_mut() {
                                pull.threads.extend(thread);
                            }
                        }
                        Err(error) => refused.push((place, error)),
                    }
                }
                let lost = |(_, why): &(String, String)| Failure::of(why) == Failure::Unknown;
                this.look_again(refused.iter().any(lost));
                this.pr.sync_error = not_added(&refused);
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
        if let Some(sent) = self.sent_review.as_mut().filter(|_| !open) {
            sent.merge_until = None;
        }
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
        let result = self
            .submit_review_with(finish, None, window, cx)
            .map(|sent| {
                // The merge follows it, also when its tab is closed meanwhile.
                let merges = matches!(finish, Finish::Merge(_))
                    .then(|| (crate::busy::changing("Sending review...", cx), cx.entity()));
                cx.spawn_in(window, async move |this, cx| {
                    let _merges = merges;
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

    /// Once the pull request is read and has the review whose submitting got no answer (same
    /// state and text, by the viewer, new since it was sent), closes its box and takes the
    /// warning away, and goes on with the merge it was sent with, if there was one.
    pub(super) fn find_sent_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(sent), Some(pull)) = (&self.sent_review, &self.pull) else {
            return;
        };
        let viewer = match (&pull.viewer, crate::account::current(cx)) {
            (Some(viewer), _) => viewer.login.clone(),
            (None, Some(Ok(account))) => account.login.clone(),
            _ => return,
        };
        let found = pull.timeline.iter().any(|item| sent.is_in(item, &viewer));
        let Some(mut sent) = self.sent_review.take() else {
            return;
        };
        if !found {
            sent.merge_until = None;
            self.sent_review = Some(sent);
            return;
        }
        crate::comments::take_sent(&self.pr.summary, &sent.body, window, cx);
        self.pr.finishing = false;
        self.pr.sync_error.take_if(|error| {
            // Sending it once more is refused.
            error.contains("the review may have been submitted")
                || error.starts_with("could not submit the review")
        });
        cx.emit(super::ReviewSent);
        let now = cx.background_executor().now();
        match sent.finish {
            // Says that it is approved, and what is left.
            Finish::Merge(method) if sent.merge_until.is_some_and(|until| now < until) => {
                self.merge_approved(sent.head, method, window, cx)
            }
            Finish::Merge(_) => {
                self.say_done("submitted the approval, and did not merge after it", cx)
            }
            finish => {
                let name = event_name(finish.event());
                self.say_done(format!("submitted the {name}"), cx);
            }
        }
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
        self.submit_review_with(event.into(), None, window, cx)
    }

    /// [`Self::submit_review`] as `finish`, with `body` as the summary in place of the box's text,
    /// which then keeps what the user typed (AGENT-8).
    pub fn submit_review_with(
        &mut self,
        finish: Finish,
        body: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Task<bool>, String> {
        let target = self.review_target()?;
        let event = finish.event();
        let body = body.unwrap_or_else(|| self.summary_text(cx));
        let body = body.trim().to_owned();
        if let Some(why) = self.refused(event, &body) {
            return Err(why.into());
        }
        if self.waiting_in_review().next().is_some() {
            return Err("comments of the review are not sent yet: send them first".into());
        }
        let sent_body = body.clone();
        let sent_at = jiff::Timestamp::now().to_string();
        let sent_head = target.head.clone();
        let reviews = self.pull.iter().flat_map(|pull| &pull.timeline);
        let sent_before: Vec<String> = (reviews.filter_map(|item| match &item.event {
            github::Event::Review { id, .. } => Some(id.clone()),
            _ => None,
        }))
        .collect();
        let merge_until = cx.background_executor().now() + MERGE_WITHIN;
        // One sent before, whose answer was lost, is looked for still: when GitHub has it, it
        // refuses this one. What follows it is what is asked for now.
        if let Some(before) = &mut self.sent_review {
            before.merge_until = (before.finish == finish).then_some(merge_until);
        }
        self.sending = true;
        self.pr.sync_error = None;
        self.notice = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let sent = crate::busy::change("Sending review...", cx, async move {
            send_in_review(connect, target, |client, pending| match pending.elsewhere {
                true => Err(ELSEWHERE.into()),
                false => client.submit_review(&pending.review, event, &body),
            })
        });
        let focused = window.focused(cx);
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
                        this.sent_review = None;
                        if window.focused(cx) == focused {
                            this.refocus(window, cx);
                        }
                        if let Some(pull) = this.pull.as_mut() {
                            pull.pending_review = None;
                            let comments = pull.threads.iter_mut().flat_map(|t| &mut t.comments);
                            for comment in comments {
                                comment.pending = false;
                            }
                        }
                        // Text typed while it was sent stays.
                        crate::comments::take_sent(&this.pr.summary, &sent_body, window, cx);
                        this.pr.finishing = false;
                        // How it stands now shows at once. A merge reads it once it is merged.
                        if !matches!(finish, Finish::Merge(_)) {
                            this.read_again(window, cx);
                        }
                        this.say_done(format!("submitted the {}", event_name(event)), cx);
                        cx.emit(super::ReviewSent);
                    }
                    Err(error) => {
                        let may = "the review may have been submitted";
                        this.say_failed("submit the review", may, &error);
                        // The read it asks for looks for the review.
                        if Failure::of(&error) == Failure::Unknown {
                            this.sent_review = Some(SentReview {
                                finish,
                                body: sent_body,
                                at: sent_at,
                                head: sent_head,
                                before: sent_before,
                                merge_until: Some(merge_until),
                            });
                        }
                        this.look_again(this.sent_review.is_some());
                    }
                }
                cx.notify();
                taken
            })
            .unwrap_or(false)
        }))
    }

    /// Deletes the pending review and its comments, those not sent yet too. Once GitHub has, they
    /// go from the threads (and threads left empty go); when GitHub refuses, the error is shown.
    pub fn discard_review(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let review = (self.review_target()?.review).ok_or("no review is pending")?;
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
                        this.drop_waiting(this.waiting_in_review().collect(), cx);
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
                        this.pr.discarding = false;
                        this.pr.finishing = false;
                        this.say_done("discarded the pending review", cx);
                        this.give_back_what_is_on_nothing(window, cx);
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

    /// Says why what the user asked for was not done, `result`'s error. It leaves after a while,
    /// unless something could not be done or it offers to sign in ([`Self::fail`]).
    pub(crate) fn report(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        let Err(error) = result else {
            return;
        };
        let stays = error.contains("could not") || crate::sign_in::of_token(&error);
        self.fail(error.clone(), cx);
        self.pr.refusal_leaves = (!stays).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(crate::NOTICE_LASTS).await;
                let _ = this.update(cx, |this, cx| {
                    this.pr.sync_error.take_if(|said| *said == error);
                    cx.notify();
                });
            })
        });
    }

    /// Says that something failed, until the user takes it away or does something else.
    pub(super) fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.pr.refusal_leaves = None;
        self.pr.sync_error = Some(error);
        cx.notify();
    }

    /// Says `what` was done in the header, for a while.
    pub(super) fn say_done(&mut self, what: impl Into<String>, cx: &mut Context<Self>) {
        let what = what.into();
        self.notice = Some(what.clone());
        let done = what.clone();
        let leaves = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(crate::NOTICE_LASTS).await;
            let _ = this.update(cx, |this, cx| {
                this.notice.take_if(|notice| *notice == done);
                cx.notify();
            });
        });
        self.notice_leaves = Some((what, leaves));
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
        let lines = match new_thread(&path, &self.rows_to_comment(rows), &self.draft_text(cx)) {
            _ if on_file => format!("{what} on the file"),
            Ok(new) => {
                let side = match new.side {
                    Side::Left => "old ",
                    Side::Right => "",
                };
                let end = new.line.unwrap_or_default();
                match (new.start_line, new.start_side) {
                    (Some(start), Some(_)) => {
                        format!("{what} on old line {start} to line {end}")
                    }
                    (Some(start), None) => format!("{what} on {side}lines {start}-{end}"),
                    _ => format!("{what} on {side}line {end}"),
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
                .on_answer(cx.listener(move |this, _, window, cx| {
                    this.submit_from_box(finish, window, cx);
                    this.pressed(id, Ok(()), cx);
                }))
        };
        let queues = self.queues(cx);
        // Merging cannot be taken back, so it asks first, saying how.
        let submits = match leads {
            Finish::Merge(method) => {
                let (what, base) = self.merged_what();
                let how = match queues {
                    true => "add it to the merge queue".to_owned(),
                    false => super::actions::merges(method, (&what, &base)),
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
            let label = match self.waiting_in_review().count() {
                0 => "Confirm: discard the review".to_owned(),
                n => format!(
                    "Confirm: discard the review, with {} not sent yet",
                    crate::activity::counted(n, "comment")
                ),
            };
            let confirm = Button::new("confirm-discard-review")
                .debug_selector(|| "confirm-discard-review".into())
                .danger()
                .small()
                .label(label)
                .loading(self.pending("confirm-discard-review"))
                .disabled(sending)
                .on_answer(cx.listener(|this, _, window, cx| {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_not_taken_are_named_by_why() {
        let refused = |places: &[(&str, &str)]| {
            let owned: Vec<_> = (places.iter())
                .map(|(place, why)| (place.to_string(), why.to_string()))
                .collect();
            not_added(&owned)
        };
        assert_eq!(refused(&[]), None);
        assert_eq!(
            refused(&[("a.rs:3", "no")]).as_deref(),
            Some("could not add the comment on a.rs:3: no")
        );
        assert_eq!(
            refused(&[("a.rs:3", "far"), ("b.rs", "gone"), ("c.rs:1-4", "far")]).as_deref(),
            Some(
                "could not add the comments on a.rs:3, c.rs:1-4: far; \
                 could not add the comment on b.rs: gone"
            )
        );
    }
}
