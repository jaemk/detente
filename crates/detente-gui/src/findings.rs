//! Findings an agent adds to a workspace window (AGENT-6): a side panel listing them by
//! severity, where selecting one shows its code, its Markdown body, and the user's triage.

use std::path::PathBuf;

use detente_core::command::{
    Finding, FindingState, Lines, Owner, ReviewComment, Severity, Triage, Verdict, check_each,
};
use detente_core::diff::Changed;
use detente_core::github::{NewThread, ReviewThread, Side};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::checkbox::Checkbox;
use gpui::component::input::{Textarea, TextareaState};
use gpui::component::tooltip::Tooltip;
use gpui::component::{ActiveTheme, h_flex, v_flex};
use gpui::component::{Disableable, Sizable, StyledExt};
use gpui::{AnyElement, App, ClickEvent, Context, Entity, Task, Window, div, prelude::*};

use crate::activity::{Did, counted};
use crate::chrome::Answers as _;
use crate::chrome::{PathText, written};
use crate::diff::DiffView;
use crate::ids::{self, Counted};
use crate::workspace::{SideTab, View, Workspace};

mod lines;

pub(crate) use lines::Followed;

/// A finding in a window and the user's triage of it.
pub struct Found {
    /// Unique within the app.
    pub id: u64,
    pub finding: Finding,
    pub status: Triage,
    /// The comment, saved from the comment box when the user selects another finding.
    pub comment: Option<String>,
    /// What the agent said of its fix, while it is [`Triage::Fixed`].
    pub note: Option<String>,
    /// Whether it was added to a pull request's review as a comment.
    pub in_review: bool,
    /// As [`FindingState::sent`].
    pub sent: bool,
}

impl Found {
    /// Whether All and None act on it: not one in a review, or sent to the agent.
    fn choosable(&self) -> bool {
        !self.in_review && !self.sent
    }

    /// Whether nothing is left to do about it: the user dismissed it, or the agent fixed it.
    fn settled(&self) -> bool {
        matches!(self.status, Triage::Dismissed | Triage::Fixed)
    }
}

/// The files of the work tree that are not as at the head of a pull request, and the view of the
/// pull request they were read for: another may have the focus by then.
pub(crate) struct OffHead {
    diff: Entity<DiffView>,
    pub(crate) number: u64,
    head: String,
    files: Vec<PathBuf>,
}

/// What the panel is asking to remove.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Removing {
    One(u64),
    Settled,
}

/// Adds a line to `note` for each of `findings`, with the user's comment under it.
fn name_findings(note: &mut String, findings: &[FindingState]) {
    for state in findings {
        note.push_str(&format!(
            "\n- finding {}: {} ({})",
            state.id,
            state.finding.title,
            state.finding.place.describe()
        ));
        if let Some(comment) = &state.comment {
            note.push_str(&format!("\n  my note: {}", comment.replace('\n', "\n  ")));
        }
    }
}

/// The review comment an accepted finding becomes: its title, its body, and the user's comment
/// on it.
fn review_body(state: &FindingState) -> String {
    let mut body = format!("**{}**", state.finding.title);
    for part in [Some(&state.finding.body), state.comment.as_ref()] {
        if let Some(part) = part.filter(|p| !p.is_empty()) {
            body.push_str("\n\n");
            body.push_str(part);
        }
    }
    body
}

/// The comments of the pending review among `threads`, replies too.
fn pending_comments(threads: &[ReviewThread]) -> Vec<ReviewComment> {
    let of = |thread: &ReviewThread| {
        let lines = thread.line.or(thread.original_line).map(|end| Lines {
            start: thread.start_on_side().unwrap_or(end) as usize,
            end: end as usize,
        });
        let (path, side) = (PathBuf::from(&thread.path), thread.side);
        let pending = thread.comments.iter().filter(|comment| comment.pending);
        let comments = pending.map(|comment| ReviewComment {
            id: Some(comment.id.clone()),
            path: path.clone(),
            side,
            lines,
            body: comment.body.clone(),
        });
        comments.collect::<Vec<_>>()
    };
    threads.iter().flat_map(of).collect()
}

impl Workspace {
    /// The pull request the window shows: the focused pane's when it shows one, else the first.
    pub(crate) fn pull_view(&self, cx: &App) -> Option<Entity<DiffView>> {
        let of_pull = |view: &View| {
            view.diff()
                .filter(|diff| diff.read(cx).pull.is_some())
                .cloned()
        };
        self.active_view().and_then(of_pull).or_else(|| {
            self.panes()
                .into_iter()
                .flat_map(|pane| &pane.tabs)
                .find_map(|tab| of_pull(&tab.view))
        })
    }

    /// The accepted findings not yet in a review that are on files `diff`'s pull request
    /// changes, with the review threads they become: on their lines in the new version, or on
    /// the whole file for one without lines.
    fn reviewable(&self, diff: &Entity<DiffView>, cx: &App) -> Vec<(u64, NewThread)> {
        let diff = diff.read(cx);
        let Some(pull) = diff.pull.as_ref() else {
            return Vec::new();
        };
        self.finding_states(cx)
            .into_iter()
            .filter(|s| s.status == Triage::Accepted && !s.in_review)
            .filter_map(|state| {
                let place = &state.finding.place;
                let path = place.path.to_string_lossy();
                // Without lines, the comment is on the whole file.
                let lines = place.lines;
                // Lines of another pull request, or of a revision other than this one's head,
                // are not its lines.
                let of_pull = place.pull.is_none_or(|number| number == pull.number);
                let at_head = place.rev.as_deref().is_none_or(|rev| {
                    rev == pull.head_ref || (rev.len() >= 7 && pull.head_oid.starts_with(rev))
                });
                let changed = place.repo == diff.repo().root()
                    && of_pull
                    && at_head
                    && pull.files.iter().any(|file| file.path == path);
                changed.then(|| {
                    let new = NewThread {
                        path: path.into_owned(),
                        side: Side::Right,
                        line: lines.map(|l| l.end as u64),
                        start_line: lines.filter(|l| l.start < l.end).map(|l| l.start as u64),
                        start_side: None,
                        body: review_body(&state),
                    };
                    (state.id, new)
                })
            })
            .collect()
    }

    /// Reads [`OffHead`] for the pull request shown, off the UI thread.
    pub(crate) fn off_head(&self, cx: &App) -> Result<Task<Result<OffHead, String>>, String> {
        let diff = self.pull_view(cx).ok_or("no pull request is shown")?;
        let view = diff.read(cx);
        let pull = view.pull.as_ref().ok_or("no pull request is shown")?;
        let (number, head, repo) = (pull.number, pull.head_oid.clone(), view.repo().clone());
        Ok(cx.background_spawn(async move {
            let changed = repo.changed(&head, None, None).map_err(|e| e.to_string())?;
            let paths = |of: Changed| [Some(of.path), of.from].into_iter().flatten();
            Ok(OffHead {
                diff,
                number,
                head,
                files: changed.into_iter().flat_map(paths).collect(),
            })
        }))
    }

    /// Adds the accepted findings on the files of the pull request `off_head` was read for to
    /// its pending review as comments (starting a review when there is none), for the user to
    /// submit (REVIEW-6). Those GitHub takes are marked as in the review and are not added
    /// again. Those on lines of the work tree are left out in the files that are not as at the
    /// pull request's head. Returns the ids of those being sent, and why others are not.
    pub(crate) fn review_findings(
        &mut self,
        off_head: &OffHead,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(Vec<u64>, Vec<String>), String> {
        let OffHead {
            diff,
            number,
            head,
            files,
        } = off_head;
        if !self.tabs().any(|tab| tab.view.diff() == Some(diff)) {
            return Err(format!("the tab of pull request #{number} was closed"));
        }
        if (diff.read(cx).pull.as_ref()).is_none_or(|pull| pull.head_oid != *head) {
            return Err(format!(
                "pull request #{number} got new commits meanwhile: add the findings again"
            ));
        }
        let misplaced = |found: &&Found| {
            let place = &found.finding.place;
            let of_work_tree = place.lines.is_some() && place.rev.is_none() && place.pull.is_none();
            of_work_tree && files.contains(&place.path)
        };
        let (mut ids, mut new, mut refused) = (Vec::new(), Vec::new(), Vec::new());
        for (id, thread) in self.reviewable(diff, cx) {
            let found = self.findings.iter().find(|found| found.id == id);
            match found.filter(misplaced) {
                Some(found) => refused.push(format!(
                    "finding {id} ({}) is on lines of {} in the work tree, which is not as at the \
                     head of #{number}: one with \"pull\": {number} is on the pull request's lines",
                    found.finding.title, thread.path
                )),
                None => {
                    ids.push(id);
                    new.push(thread);
                }
            }
        }
        if new.is_empty() {
            return Err(match refused.is_empty() {
                true => "no accepted findings are on the pull request's files".into(),
                false => refused.join("\n"),
            });
        }
        let sending = ids.clone();
        let sent = diff.update(cx, |diff, cx| diff.add_to_review(new, window, cx))?;
        cx.spawn(async move |this, cx| {
            let taken = sent.await;
            let _ = this.update(cx, |this, cx| {
                for (id, taken) in ids.into_iter().zip(taken) {
                    if taken && let Ok(found) = this.found(id) {
                        found.in_review = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok((sending, refused))
    }

    /// Reads [`Self::off_head`], then [`Self::review_findings`], the window saying which are left
    /// out.
    pub fn send_findings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reading = match self.off_head(cx) {
            Ok(reading) => reading,
            Err(error) => return self.tell(error, cx),
        };
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match read.and_then(|off_head| this.review_findings(&off_head, window, cx)) {
                    Ok((_, refused)) if refused.is_empty() => {}
                    Ok((_, refused)) => this.tell(refused.join("\n"), cx),
                    Err(error) => this.tell(error, cx),
                }
            });
        })
        .detach();
    }

    /// Adds an activity entry (WORKSP-10) for `comments` comments added to the pending review
    /// of pull request `number`, in its view.
    pub fn record_review(&mut self, number: u64, comments: usize, cx: &mut Context<Self>) {
        let of_pull = |diff: &Entity<DiffView>| {
            (diff.read(cx).pull.as_ref()).is_some_and(|pull| pull.number == number)
        };
        let found = (self.tabs()).find(|tab| tab.view.diff().is_some_and(of_pull));
        if let Some(view) = found.map(|tab| tab.id) {
            let did = Did::Reviewed { number, comments };
            self.record(view, None, did, cx);
        }
    }

    /// Submits the pending review of pull request `pull`, which the window shows (the one
    /// [`Self::pull_view`] picks when `None`), as `event`, with `body` as its summary when
    /// given (AGENT-8), and records it in the activity list once GitHub has it. The view
    /// reports what GitHub refuses.
    pub fn submit_review(
        &mut self,
        pull: Option<u64>,
        event: detente_core::github::ReviewEvent,
        body: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let diff = self.review_view(pull, cx)?;
        let number = diff
            .read(cx)
            .pull
            .as_ref()
            .ok_or("no pull request is shown")?
            .number;
        if diff.read(cx).sending {
            return Err(format!(
                "the review of pull request #{number} is still being sent; call get_review until \
                 sending is false"
            ));
        }
        let sent = diff.update(cx, |diff, cx| {
            diff.submit_review_with(event.into(), body, window, cx)
        })?;
        let view = self
            .tabs()
            .find(|tab| tab.view.diff() == Some(&diff))
            .map(|tab| tab.id);
        cx.spawn(async move |this, cx| {
            if sent.await
                && let Some(view) = view
            {
                let _ = this.update(cx, |this, cx| {
                    let did = Did::Submitted { number, event };
                    this.record(view, None, did, cx);
                });
            }
        })
        .detach();
        Ok(())
    }

    /// The view of pull request `pull`, which the window shows (the one [`Self::pull_view`]
    /// picks when `None`).
    fn review_view(&self, pull: Option<u64>, cx: &App) -> Result<Entity<DiffView>, String> {
        let number_of = |diff: &Entity<DiffView>| diff.read(cx).pull.as_ref().map(|p| p.number);
        match pull {
            None => self.pull_view(cx).ok_or("no pull request is shown".into()),
            Some(number) => self
                .tabs()
                .filter_map(|tab| tab.view.diff())
                .find(|diff| number_of(diff) == Some(number))
                .cloned()
                .ok_or(format!(
                    "pull request #{number} is not shown in the window; open it with open_pr"
                )),
        }
    }

    /// Where the pending review of pull request `pull` stands (as for
    /// [`Self::add_review_comments`]), as an [`Outcome::Review`]: whether something is being
    /// sent, the review's comments, and why the last change sent failed.
    ///
    /// [`Outcome::Review`]: detente_core::command::Outcome::Review
    pub fn review_state(
        &self,
        pull: Option<u64>,
        cx: &App,
    ) -> Result<detente_core::command::Outcome, String> {
        let diff = self.review_view(pull, cx)?;
        let view = diff.read(cx);
        let shown = view.pull.as_ref().ok_or("no pull request is shown")?;
        Ok(detente_core::command::Outcome::Review {
            window: self.id,
            pull: shown.number,
            sending: view.sending || view.writing(),
            comments: pending_comments(&shown.threads),
            error: view.pr.sync_error.clone(),
        })
    }

    /// Removes comment `id` (its node id) from the pending review of pull request `pull`, which
    /// the window shows (the one [`Self::pull_view`] picks when `None`), and adds that to the
    /// activity list (AGENT-8). When GitHub refuses, the comment stays and the view reports why.
    pub fn remove_review_comment(
        &mut self,
        pull: Option<u64>,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let diff = self.review_view(pull, cx)?;
        let view = diff.read(cx);
        let shown = view.pull.as_ref().ok_or("no pull request is shown")?;
        let number = shown.number;
        let comment = (pending_comments(&shown.threads).into_iter())
            .find(|comment| comment.id.as_deref() == Some(id))
            .ok_or_else(|| {
                format!("the pending review of pull request #{number} has no comment {id}")
            })?;
        diff.update(cx, |diff, cx| diff.delete_comment(id, cx))?;
        let tab = self.tabs().find(|tab| tab.view.diff() == Some(&diff));
        if let Some(view) = tab.map(|tab| tab.id) {
            let lines = comment.lines;
            let did = Did::Removed { number, lines };
            self.record(view, Some(comment.path), did, cx);
        }
        Ok(())
    }

    /// Adds `comments` to the pending review of pull request `pull`, which the window shows
    /// (the one [`Self::pull_view`] picks when `None`), each on its lines of a file the pull
    /// request changes, starting a review when there is none, to be submitted later
    /// (AGENT-8). Returns the pull request's number, how many are being sent, and how many
    /// comments the review already had. The view reports those GitHub refuses.
    pub fn add_review_comments(
        &mut self,
        pull: Option<u64>,
        comments: Vec<ReviewComment>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(u64, usize, usize), String> {
        if comments.is_empty() {
            return Err("no comments to add".into());
        }
        let diff = self.review_view(pull, cx)?;
        let (number, new) = {
            let view = diff.read(cx);
            let shown = view.pull.as_ref().ok_or("no pull request is shown")?;
            let thread = |comment: ReviewComment| {
                let path = crate::instance::within(view.repo(), &comment.path)?;
                let path = path.to_string_lossy().into_owned();
                if !shown.files.iter().any(|file| file.path == path) {
                    return Err(format!(
                        "{path} is not a file of pull request #{}",
                        shown.number
                    ));
                }
                let lines = comment.lines;
                if let Some(lines) = lines
                    && (lines.start == 0 || lines.end < lines.start)
                {
                    return Err(format!(
                        "lines {}-{} are not a range of 1-based lines",
                        lines.start, lines.end
                    ));
                }
                if comment.body.trim().is_empty() {
                    return Err("the body is empty".into());
                }
                Ok(NewThread {
                    path,
                    side: comment.side,
                    line: lines.map(|l| l.end as u64),
                    start_line: lines.filter(|l| l.start < l.end).map(|l| l.start as u64),
                    start_side: None,
                    body: comment.body,
                })
            };
            let new = check_each("comment", comments, |comment| &comment.body, thread)?;
            (shown.number, new)
        };
        let (sending, pending) = (new.len(), diff.read(cx).pending_count());
        diff.update(cx, |diff, cx| diff.add_to_review(new, window, cx))?
            .detach();
        Ok((number, sending, pending))
    }

    /// The review threads of pull request `pull`, which the window shows (the one
    /// [`Self::pull_view`] picks when `None`), as an [`Outcome::Threads`]: with whether
    /// something is being sent and why the last change sent failed.
    ///
    /// [`Outcome::Threads`]: detente_core::command::Outcome::Threads
    pub fn threads_state(
        &self,
        pull: Option<u64>,
        cx: &App,
    ) -> Result<detente_core::command::Outcome, String> {
        let diff = self.review_view(pull, cx)?;
        let view = diff.read(cx);
        let shown = view.pull.as_ref().ok_or("no pull request is shown")?;
        if view.pr.partial && view.pr.refreshing {
            return Err(format!(
                "the threads of pull request #{} are still being read",
                shown.number
            ));
        }
        Ok(detente_core::command::Outcome::Threads {
            window: self.id,
            pull: shown.number,
            sending: view.sending || view.writing(),
            threads: shown.threads.clone(),
            error: view.pr.sync_error.clone(),
        })
    }

    /// Adds `body` as a reply to review thread `thread` (its node id) of pull request `pull`,
    /// which the window shows (the one [`Self::pull_view`] picks when `None`), to the pending
    /// review, starting one when there is none (AGENT-8). It is in the activity list once
    /// GitHub has it; the view reports what GitHub refuses.
    pub fn reply_to_thread(
        &mut self,
        pull: Option<u64>,
        thread: &str,
        body: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let diff = self.review_view(pull, cx)?;
        let done = diff.update(cx, |diff, cx| {
            let index = diff.thread_index(thread)?;
            diff.reply(index, body, true, cx)
        })?;
        self.record_once_done(&diff, done, cx);
        Ok(())
    }

    /// Resolves review thread `thread` (its node id) of pull request `pull`, which the window
    /// shows (the one [`Self::pull_view`] picks when `None`), or unresolves it (AGENT-8). It is
    /// in the activity list once GitHub has it; when GitHub refuses, the thread goes back and
    /// the view reports why.
    pub fn resolve_thread(
        &mut self,
        pull: Option<u64>,
        thread: &str,
        resolved: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let diff = self.review_view(pull, cx)?;
        let done = diff.update(cx, |diff, cx| {
            let index = diff.thread_index(thread)?;
            diff.resolve(index, resolved, cx)
        })?;
        self.record_once_done(&diff, done, cx);
        Ok(())
    }

    /// Adds what `done` did in `diff`'s view to the activity list as the agent's, once it ends
    /// with something.
    fn record_once_done(
        &self,
        diff: &Entity<DiffView>,
        done: Task<Option<crate::activity::UserDid>>,
        cx: &mut Context<Self>,
    ) {
        let view = self
            .tabs()
            .find(|tab| tab.view.diff() == Some(diff))
            .map(|tab| tab.id);
        cx.spawn(async move |this, cx| {
            if let (Some(done), Some(view)) = (done.await, view) {
                let _ = this.update(cx, |this, cx| this.record(view, done.path, done.did, cx));
            }
        })
        .detach();
    }

    /// Adds `findings` to the window. Their paths are relative to their repository, and diff
    /// findings' `base` is set. Returns them with their ids.
    pub fn add_findings(
        &mut self,
        findings: Vec<Finding>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Vec<FindingState>, String> {
        if findings.is_empty() {
            return Err("no findings to add".into());
        }
        let shown = |finding: &Finding| self.check_shown(&finding.place, cx);
        check_each("finding", &findings, |finding| &finding.title, shown)?;
        if self.finding_comment.is_none() {
            let comment = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 6)
                    .placeholder("Note for the agent (and the review)")
            });
            cx.observe(&comment, |this, _, cx| {
                this.unsend_edited(cx);
                cx.notify();
            })
            .detach();
            self.finding_comment = Some(comment);
        }
        let mut added = Vec::new();
        for finding in findings {
            let id = ids::next(Counted::Finding, cx);
            self.findings.push(Found {
                id,
                finding,
                status: Triage::Open,
                comment: None,
                note: None,
                in_review: false,
                sent: false,
            });
            added.push(id);
        }
        self.watch_lines(cx);
        self.record_findings(added.clone(), "added", Owner::Agent, cx);
        let states = self.finding_states(cx);
        Ok(states
            .into_iter()
            .filter(|s| added.contains(&s.id))
            .collect())
    }

    /// The window's findings, oldest first, with the comment being written on the one selected.
    pub fn finding_states(&self, cx: &App) -> Vec<FindingState> {
        self.findings
            .iter()
            .map(|f| FindingState {
                id: f.id,
                finding: f.finding.clone(),
                status: f.status,
                comment: match (&self.finding_comment, self.selected_finding == Some(f.id)) {
                    (Some(comment), true) => written(comment, cx),
                    _ => f.comment.clone(),
                },
                note: f.note.clone(),
                in_review: f.in_review,
                sent: f.sent,
            })
            .collect()
    }

    /// A sent finding whose note is being rewritten is no longer as the agent has it.
    fn unsend_edited(&mut self, cx: &App) {
        let (Some(id), Some(comment)) = (self.selected_finding, &self.finding_comment) else {
            return;
        };
        let text = written(comment, cx);
        if let Ok(found) = self.found(id)
            && found.comment != text
        {
            found.sent = false;
        }
    }

    /// Removes the findings `ids` for `owner`, all of them or, when one is not there, none.
    pub fn remove_findings(
        &mut self,
        ids: &[u64],
        owner: Owner,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        for &id in ids {
            self.found(id)?;
        }
        if self.selected_finding.is_some_and(|id| ids.contains(&id)) {
            self.selected_finding = None;
        }
        self.record_findings(ids.to_vec(), "removed", owner, cx);
        self.findings.retain(|f| !ids.contains(&f.id));
        self.removing_findings = None;
        cx.notify();
        Ok(())
    }

    /// Lists that `ids`, findings of the list, were `said` in the activity list.
    fn record_findings(
        &mut self,
        ids: Vec<u64>,
        said: &'static str,
        owner: Owner,
        cx: &mut Context<Self>,
    ) {
        let what = match &ids[..] {
            [id] => (self.found(*id)).map_or_else(|_| String::new(), |f| f.finding.title.clone()),
            _ => counted(ids.len(), "finding"),
        };
        self.record_apart(Did::Findings { ids, what, said }, owner, cx);
    }

    fn found(&mut self, id: u64) -> Result<&mut Found, String> {
        self.findings
            .iter_mut()
            .find(|f| f.id == id)
            .ok_or(format!("no finding {id}"))
    }

    /// Changes the given fields of finding `id`. Returns it.
    pub fn update_finding(
        &mut self,
        id: u64,
        severity: Option<Severity>,
        title: Option<String>,
        body: Option<String>,
        lines: Option<Lines>,
        cx: &mut Context<Self>,
    ) -> Result<FindingState, String> {
        if let Some(lines) = lines {
            let place = self.found(id)?.finding.place.clone();
            self.check_moved(&place, lines)?;
        }
        let found = self.found(id)?;
        found.finding.place.lines = lines.or(found.finding.place.lines);
        if let Some(severity) = severity {
            found.finding.severity = severity;
        }
        if let Some(title) = title {
            found.finding.title = title;
        }
        if let Some(body) = body {
            found.finding.body = body;
        }
        self.watch_lines(cx);
        cx.notify();
        self.finding_state(id, cx)
    }

    /// Marks finding `id` as fixed by the agent, with what it says of that.
    pub fn mark_fixed(
        &mut self,
        id: u64,
        note: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<FindingState, String> {
        let found = self.found(id)?;
        found.status = Triage::Fixed;
        found.note = note;
        found.sent = true;
        self.record_findings(vec![id], "fixed", Owner::Agent, cx);
        self.finding_state(id, cx)
    }

    fn finding_state(&self, id: u64, cx: &App) -> Result<FindingState, String> {
        self.finding_states(cx)
            .into_iter()
            .find(|s| s.id == id)
            .ok_or(format!("no finding {id}"))
    }

    /// Selects finding `id` (or, when it is selected, deselects it), keeping the comment
    /// written on the one left, and shows its code.
    pub fn select_finding(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.found(id)?;
        self.removing_findings = None;
        let comment = self.finding_comment.clone().ok_or("no findings")?;
        if let Some(left) = self.selected_finding {
            let text = written(&comment, cx);
            self.found(left)?.comment = text;
        }
        if self.selected_finding == Some(id) {
            self.selected_finding = None;
            cx.notify();
            return Ok(());
        }
        self.selected_finding = Some(id);
        if let Some(at) = self.listed().iter().position(|f| f.id == id) {
            self.finding_scroll.scroll_to_item(at);
        }
        let found = self.found(id)?;
        let text = found.comment.clone().unwrap_or_default();
        let place = found.finding.place.clone();
        comment.update(cx, |state, cx| state.set_value(text, window, cx));
        self.show_place(place, window, cx, move |this, shown, _, cx| {
            if let Err(error) = shown {
                this.tell(format!("could not show finding {id}: {error}"), cx);
            }
        });
        cx.notify();
        Ok(())
    }

    /// Sets finding `id`'s triage to `status`, or back to open when it already is.
    pub fn triage(
        &mut self,
        id: u64,
        status: Triage,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let found = self.found(id)?;
        found.status = if found.status == status {
            Triage::Open
        } else {
            status
        };
        found.note = None;
        found.sent = false;
        cx.notify();
        Ok(())
    }

    /// Sets finding `id`'s triage to `status` and its comment to `comment`, as a tour of
    /// findings does. A selected finding is deselected, its comment box giving way.
    pub(crate) fn set_triage(
        &mut self,
        id: u64,
        status: Triage,
        comment: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let found = self.found(id)?;
        found.status = status;
        found.comment = comment;
        found.note = None;
        found.sent = false;
        if self.selected_finding == Some(id) {
            self.selected_finding = None;
        }
        cx.notify();
        Ok(())
    }

    /// The findings in the list's order: by severity, then oldest first.
    fn listed(&self) -> Vec<&Found> {
        let mut order: Vec<&Found> = self.findings.iter().collect();
        order.sort_by_key(|f| (f.finding.severity, f.id));
        order
    }

    /// Selects the finding `by` places from the selected one in the list's order (the first
    /// or last when none is selected), when there is one, in the list brought to the front.
    pub fn step_finding(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self.listed().iter().map(|f| f.id).collect();
        let at = self
            .selected_finding
            .and_then(|id| ids.iter().position(|&i| i == id));
        let to = match at {
            Some(at) => at as isize + by,
            None if by > 0 => 0,
            None => ids.len() as isize - 1,
        };
        self.side_tab = Some(SideTab::Findings);
        cx.notify();
        if to >= 0
            && let Some(&id) = ids.get(to as usize)
            && let Err(error) = self.select_finding(id, window, cx)
        {
            self.tell(error, cx);
        }
    }

    /// Chooses every finding to act on (accepts it), but those dismissed or fixed and those already
    /// in a review; or, when `chosen` is false, chooses none (reopens the accepted ones not in one).
    /// With `severity`, only those of it.
    pub fn choose_all(&mut self, chosen: bool, severity: Option<Severity>, cx: &mut Context<Self>) {
        let listed = |f: &&mut Found| {
            f.choosable() && severity.is_none_or(|severity| f.finding.severity == severity)
        };
        for found in self.findings.iter_mut().filter(listed) {
            match (chosen, found.status) {
                (true, Triage::Open) => found.status = Triage::Accepted,
                (false, Triage::Accepted) => found.status = Triage::Open,
                _ => {}
            }
        }
        cx.notify();
    }

    /// The findings chosen to act on: accepted and not yet in a review, in the list's order.
    fn chosen(&self, cx: &App) -> Vec<FindingState> {
        let states = self.finding_states(cx);
        self.listed()
            .into_iter()
            .filter(|f| f.status == Triage::Accepted && !f.in_review)
            .filter_map(|f| states.iter().find(|s| s.id == f.id).cloned())
            .collect()
    }

    /// Sends the agent a message (AGENT-9) asking it to fix the chosen findings, each with its
    /// id, place, title, and the user's comment, and with those comments on dismissed ones that
    /// it was not sent yet. Returns how many it is to fix.
    pub fn ask_to_fix(&mut self, cx: &mut Context<Self>) -> Result<usize, String> {
        let chosen = self.chosen(cx);
        if chosen.is_empty() {
            return Err("no findings are chosen".into());
        }
        let mut dismissed = self.finding_states(cx);
        dismissed.retain(|f| f.status == Triage::Dismissed && f.comment.is_some() && !f.sent);
        let mut note = String::from(
            "Fix these findings (list_findings has them in full; mark each with update_finding once fixed):",
        );
        name_findings(&mut note, &chosen);
        if !dismissed.is_empty() {
            note.push_str("\nThese are not issues:");
            name_findings(&mut note, &dismissed);
        }
        self.messages.push(detente_core::command::Message {
            note,
            selection: None,
        });
        for state in chosen.iter().chain(&dismissed) {
            if let Ok(found) = self.found(state.id) {
                if state.status == Triage::Accepted {
                    found.status = Triage::Open;
                }
                // The note sent, so the box of the selected one does not read as rewritten.
                found.comment = state.comment.clone();
                found.sent = true;
            }
        }
        let ids: Vec<u64> = chosen.iter().map(|state| state.id).collect();
        self.record_findings(ids, "sent to the agent", Owner::User, cx);
        Ok(chosen.len())
    }

    /// Judges the step of the tour in front of the side panel, which hides the findings. Else sets
    /// the selected finding's triage as [`Self::triage`] does, when one is selected.
    pub fn triage_selected(&mut self, status: Triage, cx: &mut Context<Self>) {
        let toured = self.side_front() == Some(SideTab::Tour);
        if let Some(tour) = self.open_tour().filter(|_| toured).map(|t| t.id) {
            let verdict = match status {
                Triage::Dismissed => Verdict::Dismiss,
                _ => Verdict::Agree,
            };
            let _ = self.judge(tour, verdict, cx);
        } else if let Some(id) = self.selected_finding {
            let _ = self.triage(id, status, cx);
        }
    }

    /// A button removing `what`, which asks to be confirmed first.
    fn remove_button(
        &self,
        what: Removing,
        name: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ask = move |to: Option<Removing>| {
            move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.removing_findings = to;
                cx.notify();
            }
        };
        if self.removing_findings != Some(what) {
            return Button::new(name)
                .outline()
                .small()
                .label(label)
                .debug_selector(move || name.into())
                .on_click(cx.listener(ask(Some(what))))
                .into_any_element();
        }
        let ids: Vec<u64> = match what {
            Removing::One(id) => vec![id],
            Removing::Settled => (self.findings.iter())
                .filter(|f| f.settled())
                .map(|f| f.id)
                .collect(),
        };
        let confirm = format!("Confirm: remove {}", ids.len());
        h_flex()
            .gap_1()
            .child(
                Button::new("confirm-remove-finding")
                    .danger()
                    .small()
                    .label(confirm)
                    .debug_selector(|| "confirm-remove-finding".into())
                    .on_answer(cx.listener(move |this, _, _, cx| {
                        if let Err(error) = this.remove_findings(&ids, Owner::User, cx) {
                            this.tell(error, cx);
                        }
                    })),
            )
            .child(
                Button::new("keep-finding")
                    .ghost()
                    .xsmall()
                    .label("Not yet")
                    .on_click(cx.listener(ask(None))),
            )
            .into_any_element()
    }

    /// The panel listing the window's findings, if there are any.
    pub(crate) fn finding_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.findings.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let (muted, active) = (theme.muted_foreground, theme.list_active);
        let (danger, warning, success) = (theme.danger, theme.warning, theme.success);
        let said = |severity: Severity| match severity {
            Severity::High => ("high", danger),
            Severity::Medium => ("medium", warning),
            Severity::Low => ("low", muted),
        };
        let touring = self.open_tour().is_some();
        let reviewable = self
            .pull_view(cx)
            .map_or(0, |diff| self.reviewable(&diff, cx).len());
        let order = self.listed();
        let open = (order.iter()).any(|f| f.status == Triage::Open && !f.sent);
        let chosen = self.chosen(cx).len();
        let settled = order.iter().any(|f| f.settled());
        let fixed = (order.iter()).filter(|f| f.status == Triage::Fixed).count();
        // What can be done with those chosen, open, and settled, under the list.
        let fix = (chosen > 0).then(|| {
            Button::new("fix-findings")
                .primary()
                .small()
                .label(format!("Ask the agent to fix {chosen}"))
                .debug_selector(|| "fix-findings".into())
                .tooltip("Send the agent the chosen findings and your notes")
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Err(error) = this.ask_to_fix(cx) {
                        this.tell(error, cx);
                    }
                }))
        });
        let review = (reviewable > 0).then(|| {
            Button::new("review-findings")
                .outline()
                .small()
                .label(format!("Add {reviewable} chosen to the review"))
                .tooltip("Comment them on the pull request's pending review")
                .debug_selector(|| "review-findings".into())
                .on_click(cx.listener(|this, _, window, cx| this.send_findings(window, cx)))
        });
        let tour = (open && !touring).then(|| {
            Button::new("tour-findings")
                .outline()
                .small()
                .icon(IconName::Play)
                .label("Tour the open findings")
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Err(error) = this.tour_findings(window, cx) {
                        this.tell(error, cx);
                    }
                }))
        });
        let remove_settled = settled.then(|| {
            let label = match fixed {
                0 => "Remove all dismissed",
                _ => "Remove all fixed and dismissed",
            };
            self.remove_button(Removing::Settled, "remove-settled-findings", label, cx)
        });
        let acts = fix.is_some() || review.is_some() || tour.is_some() || remove_settled.is_some();
        // How many of each severity are neither dismissed nor fixed. Clicking one chooses those.
        let counts: Vec<_> = [Severity::High, Severity::Medium, Severity::Low]
            .into_iter()
            .filter_map(|severity| {
                let count = (order.iter())
                    .filter(|f| f.finding.severity == severity && !f.settled())
                    .count();
                let (label, color) = said(severity);
                let all = !(order.iter()).any(|f| {
                    f.finding.severity == severity && f.choosable() && f.status == Triage::Open
                });
                (count > 0).then(|| {
                    div()
                        .id(label)
                        .debug_selector(move || format!("choose-{label}"))
                        .cursor_pointer()
                        .hover(|d| d.opacity(0.8))
                        .child(crate::chrome::chip(format!("{count} {label}"), color))
                        .tooltip(move |window, cx| {
                            let tip = match all {
                                true => format!("Choose no {label} finding"),
                                false => format!("Choose every {label} finding"),
                            };
                            Tooltip::new(tip).build(window, cx)
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.choose_all(!all, Some(severity), cx)
                        }))
                })
            })
            .collect();
        let fixed = (fixed > 0).then(|| {
            div()
                .debug_selector(|| "fixed-findings".into())
                .child(crate::chrome::chip(format!("{fixed} fixed"), success))
        });
        let rows: Vec<_> = order
            .into_iter()
            .map(|f| {
                let id = f.id;
                let selected = self.selected_finding == Some(id);
                let (label, color) = said(f.finding.severity);
                let status = match f.status {
                    Triage::Accepted if f.in_review => Some(("in review", success)),
                    Triage::Dismissed => Some(("not an issue", muted)),
                    Triage::Fixed => Some(("fixed", success)),
                    _ => f.sent.then_some(("sent", success)),
                };
                let chosen = f.status == Triage::Accepted;
                let choose = Checkbox::new(("choose-finding", id))
                    .checked(chosen)
                    .disabled(f.in_review || f.sent && f.status != Triage::Fixed)
                    .tooltip("Act on this finding: fix it, or add it to the review")
                    .on_click(cx.listener(move |this, _: &bool, _, cx| {
                        if let Err(error) = this.triage(id, Triage::Accepted, cx) {
                            this.tell(error, cx);
                        }
                    }));
                let row = h_flex()
                    .id(("finding", id))
                    .gap_2()
                    .items_start()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .when(selected, |d| d.bg(active))
                    .hover(|d| d.bg(active))
                    .when(f.settled(), |d| d.opacity(0.6))
                    .child(
                        v_flex()
                            .min_w_0()
                            .flex_1()
                            .gap_0p5()
                            .child(
                                div()
                                    .when(f.status == Triage::Fixed, |d| d.line_through())
                                    .child(crate::chrome::title(&f.finding.title, cx)),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(crate::chrome::chip(label, color))
                                    .child(
                                        div()
                                            .flex_1()
                                            .truncate_path()
                                            .text_xs()
                                            .text_color(muted)
                                            .child(f.finding.place.describe()),
                                    )
                                    .children(
                                        status.map(|(s, color)| crate::chrome::chip(s, color)),
                                    ),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Err(error) = this.select_finding(id, window, cx) {
                            this.tell(error, cx);
                        }
                    }));
                let detail = selected.then(|| self.finding_detail(f, cx));
                let row = h_flex()
                    .items_start()
                    .gap_1()
                    .child(div().pt_1p5().pl_1().child(choose))
                    .child(div().flex_1().min_w_0().child(row));
                v_flex().gap_1().child(row).children(detail)
            })
            .collect();
        Some(
            v_flex()
                .id("findings")
                .flex_1()
                .min_h_0()
                .gap_2()
                .p_3()
                .child(
                    h_flex()
                        .gap_2()
                        .text_sm()
                        .child(div().font_semibold().child("Findings"))
                        .child(
                            div()
                                .flex_1()
                                .text_xs()
                                .text_color(muted)
                                .child(format!("{chosen} of {} chosen", self.findings.len())),
                        )
                        .child(
                            Button::new("choose-all-findings")
                                .ghost()
                                .xsmall()
                                .label("All")
                                .tooltip("Choose every finding but those not an issue or fixed")
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.choose_all(true, None, cx)),
                                ),
                        )
                        .child(
                            Button::new("choose-no-findings")
                                .ghost()
                                .xsmall()
                                .label("None")
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.choose_all(false, None, cx)),
                                ),
                        ),
                )
                .child(h_flex().gap_1().children(counts).children(fixed))
                .child(
                    crate::chrome::section_body("finding-list")
                        .gap_2()
                        .track_scroll(&self.finding_scroll)
                        .children(rows),
                )
                .when(acts, |d| {
                    d.child(
                        crate::chrome::section_foot(cx).child(
                            (h_flex().flex_wrap().gap_2())
                                .children(fix)
                                .children(review)
                                .children(tour)
                                .children(remove_settled),
                        ),
                    )
                })
                .into_any_element(),
        )
    }

    /// The selected finding's body, triage buttons, and comment box.
    fn finding_detail(&self, found: &Found, cx: &mut Context<Self>) -> AnyElement {
        let id = found.id;
        let status = found.status;
        let choose = |name: &'static str, label: &'static str, to: Triage| {
            let button = Button::new(name).small().label(label).on_click(cx.listener(
                move |this, _, _, cx| {
                    if let Err(error) = this.triage(id, to, cx) {
                        this.tell(error, cx);
                    }
                },
            ));
            if status == to {
                button.primary()
            } else {
                button.outline()
            }
        };
        let dismiss = choose("dismiss-finding", "Not an issue", Triage::Dismissed)
            .tooltip("Tell the agent this finding is wrong or not worth acting on");
        v_flex()
            .gap_2()
            .px_2()
            .pb_2()
            .when(!found.finding.body.is_empty(), |d| {
                d.child(crate::markdown::text(
                    ("finding-body", id),
                    &found.finding.body,
                ))
            })
            .children(found.note.as_ref().map(|note| {
                crate::markdown::text(("finding-fix", id), &format!("**Fixed:** {note}"))
            }))
            .child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .child(dismiss)
                    .child(self.remove_button(Removing::One(id), "remove-finding", "Remove", cx)),
            )
            .children(self.finding_comment.as_ref().map(Textarea::new))
            .into_any_element()
    }
}
