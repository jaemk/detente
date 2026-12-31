//! A pull request's conversation in the workspace's side panel: checks, reviewers, labels, and
//! the timeline of events, with a box for a top-level comment (REVIEW-2).

use crate::chrome::{Answers as _, PathText};
use detente_core::github::{Check, Event, PullRequest, PullState, ReviewThread, Reviewer};
use detente_core::outbox::{Sending, Write};
use detente_core::recent::Section;
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::spinner::Spinner;
use gpui::component::{
    ActiveTheme, Disableable, Icon, Selectable, Sizable, StyledExt, h_flex, v_flex,
};
use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::{AnyElement, App, ClickEvent, Context, Hsla, SharedString, Window, div, prelude::*, px};

use super::{DiffView, Item, PullAction};
use crate::comments::Said;

/// The color of check or review state `state`.
pub(crate) fn state_color(state: &str, cx: &App) -> Hsla {
    let theme = cx.theme();
    match state {
        "success" | "approved" => theme.success,
        "failure" | "error" | "changes_requested" | "timed_out" | "startup_failure" => theme.red,
        "pending" | "expected" | "queued" | "in_progress" | "waiting" | "action_required" => {
            theme.warning
        }
        _ => theme.muted_foreground,
    }
}

/// Where a check in `state` is listed: 0 when it failed, 1 when it was cancelled or is to finish,
/// else 2.
pub(crate) fn check_rank(state: &str) -> usize {
    match state {
        "failure" | "error" | "timed_out" | "startup_failure" => 0,
        "cancelled" | "pending" | "expected" | "queued" | "in_progress" | "waiting"
        | "requested" | "action_required" => 1,
        _ => 2,
    }
}

/// The combined `state` of `checks` as it is shown: to GitHub they failed also when some were
/// cancelled and none failed.
fn combined<'a>(state: &'a str, checks: &[Check]) -> &'a str {
    let is = |check: &Check| check.state == "cancelled";
    let failed = checks.iter().any(|check| check_rank(&check.state) == 0);
    match state == "failure" && !failed && checks.iter().any(is) {
        true => "cancelled",
        false => state,
    }
}

/// `checks` with their places in it: the failed ones first, then those cancelled or still to
/// finish, then the rest, those skipped last, each in the order they were in.
fn failed_first(checks: &[Check]) -> Vec<(usize, &Check)> {
    let mut ordered: Vec<_> = checks.iter().enumerate().collect();
    ordered.sort_by_key(|(_, check)| (check.state == "skipped", check_rank(&check.state)));
    ordered
}

/// How many of `words`, of checks or jobs, are the same, in their order: `1 failed, 12 passed`.
pub(crate) fn counted(words: impl Iterator<Item = String>) -> String {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for word in words {
        match counts.iter_mut().find(|(known, _)| *known == word) {
            Some((_, n)) => *n += 1,
            None => counts.push((word, 1)),
        }
    }
    let said = counts.iter().map(|(word, n)| format!("{n} {word}"));
    said.collect::<Vec<_>>().join(", ")
}

/// The icon of check state `state`.
pub(crate) fn check_icon(state: &str) -> IconName {
    match state {
        "success" => IconName::CircleCheck,
        "failure" | "error" | "timed_out" | "startup_failure" => IconName::CircleX,
        "cancelled" => IconName::CircleSlash,
        "pending" | "expected" | "queued" | "in_progress" => IconName::Clock,
        // Waits for someone to act, e.g. to approve a run.
        "action_required" | "waiting" => IconName::TriangleAlert,
        _ => IconName::CircleDashed,
    }
}

/// An avatar, or an icon in the same space, leading a row.
fn lead(event: &Event, badge: crate::avatars::Badge, color: Hsla) -> AnyElement {
    match event {
        Event::Review { .. } | Event::Comment { .. } | Event::Commit { .. } => {
            badge.into_any_element()
        }
        event => crate::happened::lead(event, true, color),
    }
}

/// The most resolved threads the conversation lists without being asked to.
const RESOLVED_LISTED: usize = 5;

/// The most skipped checks the conversation lists without being asked to.
const SKIPPED_LISTED: usize = 2;

/// The most passed checks the conversation lists without being asked to.
const PASSED_LISTED: usize = 8;

/// Which of a pull request's threads the panels list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThreadsOf {
    #[default]
    All,
    Open,
    /// Those that wait for the user ([`PullRequest::waits_for_viewer`]).
    Waiting,
}

impl ThreadsOf {
    /// Whether `thread` of `pull` is one of them.
    fn has(self, pull: &PullRequest, thread: &ReviewThread) -> bool {
        match self {
            ThreadsOf::All => true,
            ThreadsOf::Open => !thread.resolved,
            ThreadsOf::Waiting => pull.waits_for_viewer(thread),
        }
    }
}

/// A place in a pull request to go to once it is read.
#[derive(Debug, Clone)]
pub(crate) enum GoTo {
    /// The review thread with this node id.
    Thread(String),
    /// A comment or review, by what names it in a link
    /// ([`Link::comment`](detente_core::links::Link::comment)).
    Comment {
        comment: String,
        /// Whether the pull request was read for it.
        read: bool,
    },
    /// A changed file.
    File(PathBuf),
}

impl DiffView {
    /// Shows the conversation in the workspace's side panel, or hides it.
    pub fn show_conversation(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.pr.conversation = open;
        self.pr.threads_open &= !open;
        if !open {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Shows the list of the pull request's threads in the workspace's side panel, or hides
    /// it. It takes the conversation's place.
    pub fn show_threads(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.pr.threads_open = open;
        self.pr.conversation &= !open;
        if !open {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// The text written in the top-level comment box.
    pub fn comment_text(&self, cx: &App) -> String {
        self.pr.comment.read(cx).value().to_string()
    }

    /// Sets the text of the top-level comment box.
    pub fn set_comment_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        crate::comments::fill(&self.pr.comment, text.to_owned(), window, cx);
    }

    /// Adds `body` to the comment box quoted (each line after `> `), then a blank line, and
    /// focuses the box.
    pub fn quote(&mut self, body: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = crate::comments::quoting(&self.comment_text(cx), body);
        self.set_comment_text(&text, window, cx);
        self.pr
            .comment
            .update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// Posts the comment box's text as a top-level comment. Once GitHub has it, it ends the
    /// timeline and the box empties; when GitHub refuses, the box keeps the text and the error
    /// is shown.
    pub fn post_comment(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.post_comment_and(None, window, cx)
    }

    /// As [`Self::post_comment`], then closes or reopens the pull request, as `ending` says, once
    /// GitHub has the comment.
    fn post_comment_and(
        &mut self,
        ending: Option<PullAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let body = self.comment_text(cx).trim().to_owned();
        if body.is_empty() {
            return Err("the comment is empty".into());
        }
        let pull = self.review_target()?.pull;
        self.sending = true;
        self.pr.closing_with = false;
        self.pr.sync_error = None;
        self.notice = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let posted = body.clone();
        let write = Write::Comment { body: body.clone() };
        let sending = Sending::new(write.clone(), &pull);
        let sent = crate::busy::change("Posting comment...", cx, async move {
            let mut client = connect.client()?;
            let sent = client.add_comment(&pull, &posted);
            sending.made(sent, &mut client)
        });
        // What ends it follows the comment.
        let ends = ending.map(|_| crate::busy::changing("Posting comment...", cx));
        cx.spawn_in(window, async move |this, cx| {
            let _ends = ends;
            let result = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update_in(cx, |this, window, cx| {
                this.sending = false;
                let waits = result.is_err();
                match this.taken(result, write, cx) {
                    Ok(item) => {
                        if let Some(pull) = this.pull.as_mut() {
                            pull.timeline.extend(item);
                            let did = crate::activity::Did::Commented {
                                number: pull.number,
                                lines: None,
                                pending: false,
                                thread: None,
                            };
                            cx.emit(crate::activity::UserDid { path: None, did });
                        }
                        // What was typed since stays.
                        crate::comments::take_sent(&this.pr.comment, &body, window, cx);
                        this.pr.timeline_scroll.scroll_to_bottom();
                        if let Some(ending) = ending {
                            let why = "the comment is not sent yet";
                            let ended = match waits {
                                true => Err(format!("could not {}: {why}", ending.verb())),
                                false => this.pull_action(ending, window, cx),
                            };
                            this.report(ended, cx);
                        }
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

    /// Whether thread `index` has its place in the changes shown ([`Self::takes_thread`]).
    fn placed(&self, index: usize) -> bool {
        let thread = self.pull.as_ref().and_then(|p| p.threads.get(index));
        thread.is_some_and(|thread| {
            let on = |f: &detente_core::diff::Changed| f.path == Path::new(&thread.path);
            self.files.iter().any(on) && self.takes_thread(thread)
        })
    }

    /// Shows the file of thread `index` of the pull request at the thread's first line, in full
    /// (expanding it and its file when collapsed), and gives the diff the focus (REVIEW-5).
    pub fn go_to_thread(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let thread = self
            .pull
            .as_ref()
            .and_then(|p| p.threads.get(index))
            .ok_or("no such thread")?;
        let (id, path) = (thread.id.clone(), PathBuf::from(&thread.path));
        if self.pr.full_range.is_some() && !self.placed(index) {
            return self.go_to_first(vec![id], window, cx);
        }
        self.shown_folded.insert(path.clone());
        self.show_file(&path, None, window, cx)?;
        if self.pr.expanded.insert(id) {
            self.lay_out();
        }
        self.show_thread(index, window, cx);
        // A thread with no line shows after the last (outdated), or before the first (on the
        // file).
        let item = (self.items.iter()).position(|item| match item {
            Item::Outdated(threads) => threads.contains(&index),
            Item::Threads(threads) => {
                let on_file = (self.pull.as_ref())
                    .and_then(|p| p.threads.get(index))
                    .is_some_and(|t| t.file);
                on_file && threads.contains(&index)
            }
            _ => false,
        });
        if let Some(item) = item {
            // The cursor is at the end it shows at, which stays in view with it.
            self.cursor = match &self.items[item] {
                Item::Outdated(_) => self.diff.rows.len().saturating_sub(1),
                _ => 0,
            };
            self.reveal_item_later(item, window);
        }
        self.stay_at_thread(index);
        window.focus(&self.focus, cx);
        cx.notify();
        Ok(())
    }

    /// Goes to `to` once the pull request read has it and its diff shows (WORKSP-7).
    pub(crate) fn go_once_read(&mut self, to: GoTo, window: &mut Window, cx: &mut Context<Self>) {
        self.pr.go_to = Some(to);
        if self.pr.opening.is_none() {
            self.go_to_wanted(window, cx);
        }
    }

    /// Goes to the thread with node id `thread`, or to file `path` when the pull request no
    /// longer has it (it was deleted, or sent since under another id).
    pub(crate) fn go_to_place(
        &mut self,
        thread: Option<&str>,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let threads = self.pull.as_ref().map_or(&[][..], |p| &p.threads[..]);
        let to = thread
            .filter(|id| self.pr.opening.is_some() || threads.iter().any(|t| t.id == *id))
            .map_or(GoTo::File(path), |id| GoTo::Thread(id.to_owned()));
        self.go_once_read(to, window, cx);
    }

    pub(super) fn go_to_wanted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (what, went) = match self.pr.go_to.take() {
            None => return,
            Some(GoTo::Thread(id)) => {
                let threads = self.pull.as_ref().map_or(&[][..], |p| &p.threads[..]);
                let Some(index) = threads.iter().position(|t| t.id == id) else {
                    // The next read may have it.
                    self.pr.go_to = Some(GoTo::Thread(id));
                    return;
                };
                ("thread", self.go_to_thread(index, window, cx))
            }
            Some(GoTo::Comment { comment, read }) => {
                let pull = self.pull.as_ref();
                let thread = pull.and_then(|pull| {
                    (pull.threads.iter()).position(|thread| {
                        let mut comments = thread.comments.iter();
                        comments.any(|c| detente_core::links::is_of_comment(&c.url, &comment))
                    })
                });
                let led_to =
                    pull.and_then(|pull| crate::comments::LedTo::find(&pull.timeline, &comment));
                let went = if let Some(index) = thread {
                    self.go_to_thread(index, window, cx)
                } else if led_to.is_some() {
                    self.pr.led_to = led_to;
                    self.show_conversation(true, window, cx);
                    Ok(())
                } else if !read || self.pr.refreshing || self.pr.partial {
                    // It may be newer than what is shown.
                    self.pr.go_to = Some(GoTo::Comment {
                        comment,
                        read: true,
                    });
                    match self.pr.refreshing || self.pr.partial {
                        true => Ok(()),
                        false => self.refresh_asked(window, cx),
                    }
                } else {
                    Err("it was deleted, or is not among those read".into())
                };
                ("comment", went)
            }
            Some(GoTo::File(path)) => ("file", self.go_to_file(&path, window, cx)),
        };
        if let Err(error) = went {
            self.notice = Some(format!("could not show the {what}: {error}"));
            cx.notify();
        }
    }

    /// Shows file `path`, among all the changes when those shown leave it out.
    fn go_to_file(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let listed = self.files.iter().any(|f| f.path == path);
        if !listed && self.pr.full_range.is_some() {
            let path = path.to_path_buf();
            let then = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                let result = this.show_file(&path, None, window, cx);
                this.report(result, cx);
            };
            return self.limit_then(None, then, window, cx);
        }
        self.show_file(path, None, window, cx)
    }

    /// Goes to the first of `threads` (node ids) whose file the diff has, once all the changes
    /// show when it is not among those shown.
    fn go_to_first(
        &mut self,
        threads: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mut result = Ok(());
        for (at, id) in threads.iter().enumerate() {
            let index = self.thread_index(id)?;
            if self.pr.full_range.is_some() && !self.placed(index) {
                let rest = threads[at..].to_vec();
                let then = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    let result = this.go_to_first(rest, window, cx);
                    this.report(result, cx);
                };
                return self.limit_then(None, then, window, cx);
            }
            result = self.go_to_thread(index, window, cx);
            if result.is_ok() {
                break;
            }
        }
        result
    }

    /// Which threads of `pull` [`Self::step_comment`] goes through: those that wait for the user
    /// while only they are listed and there is one, else every unresolved one.
    fn stepped(&self, pull: &PullRequest, cx: &App) -> ThreadsOf {
        let waits = |thread| ThreadsOf::Waiting.has(pull, thread);
        match self.lists_waiting(cx) && pull.threads.iter().any(waits) {
            true => ThreadsOf::Waiting,
            false => ThreadsOf::Open,
        }
    }

    /// Whether a panel lists the threads, and only those that wait for the user.
    pub(crate) fn lists_waiting(&self, cx: &App) -> bool {
        self.pr.threads_of == ThreadsOf::Waiting && self.lists_threads(cx)
    }

    /// Whether the conversation or the threads panel lists the threads.
    fn lists_threads(&self, cx: &App) -> bool {
        let folded = crate::layout::folded(Section::Threads, cx);
        self.pr.threads_open || self.pr.conversation && !folded
    }

    /// Goes to the unresolved thread `by` after the one last gone to, or after the cursor once
    /// it moved, in [`Self::threads_order`] across files and around its ends: of those that wait
    /// for the user while only they are listed (REVIEW-5).
    pub fn step_comment(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pull) = &self.pull else {
            return;
        };
        let mut order = self.threads_order();
        let stepped = self.stepped(pull, cx);
        order.retain(|&i| stepped.has(pull, &pull.threads[i]));
        if order.is_empty() {
            self.say_done("no unresolved comments", cx);
            return;
        }
        let shown = self.path().to_str().unwrap_or_default();
        let at = (self.pr.at_thread.as_ref())
            .filter(|(_, path, cursor)| path == self.path() && *cursor == self.cursor)
            .and_then(|(id, ..)| order.iter().position(|&i| pull.threads[i].id == *id));
        // With none gone to, the cursor is between those that start above it and the rest.
        let above = |&&i: &&usize| {
            let thread = &pull.threads[i];
            match thread.path.as_str().cmp(shown) {
                std::cmp::Ordering::Equal => {
                    // One on the whole file is above every line.
                    thread.file
                        || (self.thread_rows(thread)).is_some_and(|rows| rows.start < self.cursor)
                }
                side => side.is_lt(),
            }
        };
        let first = match at {
            Some(at) => at as isize + by,
            None if by > 0 => order.iter().filter(above).count() as isize + by - 1,
            None => order.iter().filter(above).count() as isize + by,
        };
        // A thread whose file the diff has not is passed over.
        let after = (0..order.len() as isize).map(|tried| {
            let next = (first + tried * by.signum()).rem_euclid(order.len() as isize);
            pull.threads[order[next as usize]].id.clone()
        });
        let result = self.go_to_first(after.collect(), window, cx);
        self.report(result, cx);
    }

    /// The thread the cursor is on: the one last gone to or clicked while the cursor is still
    /// where that left it, else of those whose lines hold it the first that is not resolved, or
    /// the first.
    pub(super) fn thread_at_cursor(&self) -> Result<usize, String> {
        let on_line = || {
            let threads = &self.pull.as_ref()?.threads;
            (self.threads().into_iter())
                .filter(|(_, rows)| rows.as_ref().is_some_and(|r| r.contains(&self.cursor)))
                .map(|(index, _)| index)
                .min_by_key(|&index| threads[index].resolved)
        };
        self.thread_gone_to()
            .or_else(on_line)
            .ok_or("no thread at the cursor".into())
    }

    /// The thread last gone to or clicked, while the cursor is still where that left it.
    fn thread_gone_to(&self) -> Option<usize> {
        let (id, path, cursor) = self.pr.at_thread.as_ref()?;
        let there = path == self.path() && *cursor == self.cursor;
        there.then(|| self.thread_index(id).ok()).flatten()
    }

    /// Whether thread `index`, on `rows`, is the one at the cursor.
    pub(super) fn is_at_cursor(&self, index: usize, rows: Option<&Range<usize>>) -> bool {
        let may_be = match self.thread_gone_to() {
            Some(gone_to) => gone_to == index,
            None => rows.is_some_and(|r| r.contains(&self.cursor)),
        };
        may_be && self.thread_at_cursor() == Ok(index)
    }

    /// Has the keys act on thread `index` while the cursor stays where it is.
    pub(super) fn stay_at_thread(&mut self, index: usize) {
        let thread = self.pull.as_ref().and_then(|p| p.threads.get(index));
        self.pr.at_thread = thread.map(|t| (t.id.clone(), PathBuf::from(&t.path), self.cursor));
    }

    /// Opens the reply box of the thread at the cursor, showing a resolved one in full
    /// (REVIEW-5).
    pub fn reply_at_cursor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let index = self.thread_at_cursor()?;
        if self.collapsed(index) {
            self.toggle_thread(index, cx)?;
        }
        self.open_reply(Some(index), window, cx)
    }

    /// Resolves the thread at the cursor, or unresolves a resolved one (REVIEW-5).
    pub fn resolve_at_cursor(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let index = self.thread_at_cursor()?;
        let thread = self.pull.as_ref().and_then(|p| p.threads.get(index));
        let resolved = thread.is_some_and(|t| t.resolved);
        // Pressed again it takes that back, though another on the line is not resolved.
        self.stay_at_thread(index);
        self.set_resolved(index, !resolved, cx)
    }

    /// Opens thread `index` in the conversation panel's list, with its comments and replies,
    /// or closes it there (REVIEW-5).
    pub fn toggle_panel_thread(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let id = self
            .pull
            .as_ref()
            .and_then(|p| p.threads.get(index))
            .ok_or("no such thread")?
            .id
            .clone();
        if !self.pr.panel_threads.remove(&id) {
            self.pr.panel_threads.insert(id);
        } else if self.pr.replying == Some(index) && self.pr.reply_in_panel {
            // Collapsing its thread is not Cancel.
            self.set_reply_aside(cx);
            self.open_panel_reply(None, window, cx)?;
        }
        cx.notify();
        Ok(())
    }

    /// Lists only the threads `of` in the conversation and the threads panel.
    pub fn list_threads_of(&mut self, of: ThreadsOf, cx: &mut Context<Self>) {
        self.pr.threads_of = of;
        cx.notify();
    }

    /// Lists only the threads that wait for the user, in the threads panel unless the
    /// conversation lists them, or all of them again.
    pub fn toggle_waiting_threads(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.lists_waiting(cx) {
            return self.list_threads_of(ThreadsOf::All, cx);
        }
        self.list_threads_of(ThreadsOf::Waiting, cx);
        if !self.lists_threads(cx) {
            self.show_threads(true, window, cx);
        }
    }

    /// The choices of which threads to list, each with how many there are, in the panel named
    /// `panel`.
    fn thread_choices(&self, pull: &PullRequest, panel: &str, cx: &Context<Self>) -> gpui::Div {
        let chosen = self.pr.threads_of;
        let choices = [
            (ThreadsOf::All, "all", "All", "List every thread"),
            (
                ThreadsOf::Open,
                "open",
                "Open",
                "List the unresolved threads",
            ),
            (
                ThreadsOf::Waiting,
                "waiting",
                "Waiting for you",
                "List the unresolved threads you are part of, or all of your own pull request, \
                 where someone else wrote last",
            ),
        ];
        let choices = choices.into_iter().filter_map(|(of, id, label, tip)| {
            let count = pull.threads.iter().filter(|t| of.has(pull, t)).count();
            if of == ThreadsOf::Waiting && count == 0 && chosen != of {
                return None;
            }
            let id = format!("{panel}-{id}");
            let selector = id.clone();
            let button = Button::new(SharedString::from(id))
                .debug_selector(move || selector)
                .xsmall()
                .map(|b| match of == chosen {
                    true => b.secondary().selected(true),
                    false => b.ghost(),
                })
                .label(format!("{label} ({count})"))
                .tooltip(tip)
                .on_click(cx.listener(move |this, _, _, cx| this.list_threads_of(of, cx)));
            Some(button)
        });
        h_flex().flex_none().gap_0p5().children(choices)
    }

    /// Whether the panels list `thread`, number `i` of `pull`: one of those chosen, and one with
    /// an open box in them, which would go with what is typed in it.
    fn lists(&self, pull: &PullRequest, i: usize, thread: &ReviewThread) -> bool {
        let replying = self.pr.reply_in_panel && self.pr.replying == Some(i);
        let edited = (self.pr.editing.as_ref()).filter(|(_, in_panel)| *in_panel);
        let editing = edited.is_some_and(|(id, _)| thread.comments.iter().any(|c| c.id == *id));
        replying || editing || self.pr.threads_of.has(pull, thread)
    }

    /// Thread `i` in the conversation panel's list: where it is, its state, and who started it,
    /// and while open there, its comments with Go to code, Reply, and Resolve.
    /// `under_file`: its file is named above it.
    fn panel_thread(
        &self,
        i: usize,
        under_file: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pull = self.pull.as_ref()?;
        let thread = (pull.threads.get(i)).filter(|t| self.lists(pull, i, t))?;
        let theme = cx.theme();
        let (muted, border, hover, warning, success, fg) = (
            theme.muted_foreground,
            theme.border,
            theme.list_hover,
            theme.warning,
            theme.success,
            theme.foreground,
        );
        let at = match under_file {
            true => thread.lines().unwrap_or("the file".into()),
            false => thread.place(),
        };
        let (state, color) = match (thread.resolved, thread.outdated) {
            (true, _) => ("resolved", muted),
            (false, true) => ("outdated", warning),
            (false, false) => ("open", success),
        };
        let count = match thread.comments.len() {
            1 => "1 comment".to_owned(),
            n => format!("{n} comments"),
        };
        let pending = thread.comments.iter().any(|c| c.pending);
        let open = self.pr.panel_threads.contains(&thread.id);
        let first = thread.comments.first();
        let author = first
            .and_then(|c| c.author.clone())
            .unwrap_or("ghost".into());
        let excerpt = first
            .and_then(|c| c.body.lines().find(|l| !l.trim().is_empty()))
            .map(crate::activity::plain_markdown)
            .unwrap_or_default();
        let head = v_flex()
            .id(("thread-link", i))
            .debug_selector(move || format!("thread-link-{i}"))
            .px_1()
            .rounded_md()
            .cursor_pointer()
            .hover(|d| d.bg(hover))
            .child(
                h_flex()
                    .gap_2()
                    .text_xs()
                    .child(div().flex_1().truncate_path().text_color(muted).child(at))
                    .child(div().flex_none().text_color(muted).child(count))
                    .when(pending, |d| {
                        d.child(crate::chrome::chip("pending", warning))
                    })
                    // A reply that waits marks its thread as the thread's own wait does.
                    .children(crate::outbox::chip(&thread.id, cx).or_else(|| {
                        (thread.comments.iter()).find_map(|c| crate::outbox::chip(&c.id, cx))
                    }))
                    .child(crate::chrome::chip(state, color)),
            )
            .when(!open, |d| {
                d.child(
                    h_flex()
                        .gap_2()
                        .py_0p5()
                        .text_sm()
                        .when(thread.resolved, |d| d.opacity(0.6))
                        .child(self.badge(&author))
                        .child(div().flex_1().min_w_0().truncate().child(excerpt)),
                )
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                let result = this.toggle_panel_thread(i, window, cx);
                this.report(result, cx);
            }));
        if !open {
            return Some(head.into_any_element());
        }
        let comments = thread.comments.iter().enumerate().map(|(j, comment)| {
            let author = comment.author.clone().unwrap_or("ghost".into());
            crate::comments::with_menu(v_flex(), self.review_comment_menu(comment))
                .gap_1()
                .when(j > 0, |d| d.pt_2().border_t_1().border_color(border))
                .child(
                    h_flex()
                        .gap_2()
                        .text_xs()
                        .child(self.badge(&author))
                        .child(div().font_semibold().text_color(fg).child(author))
                        .child(
                            div()
                                .text_color(muted)
                                .child(crate::chrome::ago(&comment.created_at)),
                        )
                        .when(comment.pending, |d| {
                            d.child(crate::chrome::chip("pending", warning))
                        })
                        .children(crate::outbox::chip(&comment.id, cx)),
                )
                .child(
                    v_flex()
                        .pl(px(26.))
                        .gap_1()
                        .child(self.comment_body(
                            &comment.id,
                            true,
                            self.drawn_body(
                                &format!("panel-comment-{i}-{j}"),
                                i,
                                &comment.body,
                                cx,
                            ),
                            comment.hiding.hidden.as_deref(),
                            cx,
                        ))
                        .children(
                            self.suggestion(i, j)
                                .map(|_| self.commit_button(i, j, &comment.id, cx)),
                        )
                        .child(self.comment_footer(&comment.into(), true, None, cx)),
                )
        });
        let go = Button::new(("go-to-thread", i))
            .ghost()
            .small()
            .label("Go to code")
            .on_click(cx.listener(move |this, _, window, cx| {
                let result = this.go_to_thread(i, window, cx);
                this.report(result, cx);
            }));
        let resolved = thread.resolved;
        Some(
            v_flex()
                .id(("panel-thread", i))
                .gap_2()
                .p_1()
                .border_1()
                .rounded_md()
                .border_color(border)
                .child(head)
                .child(v_flex().px_1().gap_2().children(comments))
                .child(
                    v_flex()
                        .px_1()
                        .gap_1()
                        .child(h_flex().child(go))
                        .child(self.thread_actions(i, resolved, true, cx)),
                )
                .into_any_element(),
        )
    }

    /// The header's Conversation button.
    pub(super) fn conversation_button(&self, pull: &PullRequest, cx: &mut Context<Self>) -> Button {
        let open = self.pr.conversation;
        Button::new("conversation")
            .ghost()
            .xsmall()
            .icon(IconName::MessagesSquare)
            .label(pull.timeline.len().to_string())
            .selected(open)
            .tooltip(if open {
                "Hide the conversation"
            } else {
                "Conversation"
            })
            .on_click(
                cx.listener(move |this, _, window, cx| this.show_conversation(!open, window, cx)),
            )
    }

    /// The header's Threads button.
    pub(super) fn threads_button(&self, pull: &PullRequest, cx: &mut Context<Self>) -> Button {
        let open = self.pr.threads_open;
        let unresolved = pull.threads.iter().filter(|t| !t.resolved).count();
        Button::new("threads")
            .ghost()
            .xsmall()
            .icon(IconName::MessageSquare)
            .label(format!("{unresolved}/{}", pull.threads.len()))
            .selected(open)
            .tooltip(if open {
                "Hide the threads"
            } else {
                "Threads: unresolved / all"
            })
            .on_click(cx.listener(move |this, _, window, cx| this.show_threads(!open, window, cx)))
    }

    /// The badge of `name`, an account on the pull request's host.
    pub(super) fn badge(&self, name: &str) -> crate::avatars::Badge {
        let badge = crate::avatars::badge(name);
        match &self.pull {
            Some(pull) => badge.on(&pull.repository.host),
            None => badge,
        }
    }

    /// Who approved the pull request, and who requested changes, as chips for the header beside
    /// its state: up to 2 are named, and the tooltip names all. A click shows the conversation,
    /// which lists the reviewers.
    pub(super) fn review_chips(
        &self,
        pull: &PullRequest,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme();
        [
            (
                Reviewer::approves as fn(&Reviewer) -> bool,
                "approved",
                "Approved by",
                IconName::CircleCheck,
                theme.success,
            ),
            (
                Reviewer::against,
                "changes_requested",
                "Changes requested by",
                IconName::CircleX,
                theme.red,
            ),
        ]
        .into_iter()
        .filter_map(|(is, state, what, icon, color)| {
            let names: Vec<&str> = (pull.reviewers.iter())
                .filter(|r| is(r))
                .map(|r| r.name.as_str())
                .collect();
            if names.is_empty() {
                return None;
            }
            let more = names.len().saturating_sub(2);
            let tooltip = SharedString::from(format!("{what} {}", names.join(", ")));
            let people = names.iter().take(2).map(|name| {
                // The login alone: the tooltip has the display name.
                let login = name.split(" (").next().unwrap_or(name).to_owned();
                h_flex().gap_1().child(self.badge(name)).child(login)
            });
            Some(
                h_flex()
                    .id(state)
                    .debug_selector(move || format!("reviews-{state}"))
                    .flex_none()
                    .gap_1()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded_full()
                    .bg(crate::chrome::tint(color, 0.15))
                    .text_color(color)
                    .text_xs()
                    .cursor_pointer()
                    .child(Icon::from(icon).xsmall())
                    .children(people)
                    .children((more > 0).then(|| format!("+{more}")))
                    .tooltip(move |window, cx| {
                        gpui::component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx)
                    })
                    .on_click(
                        cx.listener(|this, _, window, cx| this.show_conversation(true, window, cx)),
                    )
                    .into_any_element(),
            )
        })
        .collect()
    }

    /// The header's arrows to the previous and next comment of [`Self::step_comment`], when there
    /// is one.
    pub(super) fn comment_arrows(
        &self,
        pull: &PullRequest,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let stepped = self.stepped(pull, cx);
        let any = pull.threads.iter().any(|t| stepped.has(pull, t));
        let context = Some(crate::DIFF_CONTEXT);
        let (previous, next) = match stepped {
            ThreadsOf::Waiting => (
                "Previous comment waiting for you",
                "Next comment waiting for you",
            ),
            _ => ("Previous comment", "Next comment"),
        };
        any.then(|| {
            h_flex()
                .child(
                    Button::new("previous-comment")
                        .ghost()
                        .xsmall()
                        .icon(IconName::ChevronUp)
                        .tooltip_with_action(previous, &crate::PreviousComment, context)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.step_comment(-1, window, cx)),
                        ),
                )
                .child(
                    Button::new("next-comment")
                        .ghost()
                        .xsmall()
                        .icon(IconName::ChevronDown)
                        .tooltip_with_action(next, &crate::NextComment, context)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.step_comment(1, window, cx)),
                        ),
                )
        })
    }

    /// The pull request's threads (indexes into `pull.threads`) by file, then by line, a
    /// file's outdated ones last as the diff shows them: the order the Threads panel lists
    /// them in.
    pub fn threads_order(&self) -> Vec<usize> {
        let Some(pull) = &self.pull else {
            return Vec::new();
        };
        let mut order: Vec<usize> = (0..pull.threads.len()).collect();
        order.sort_by_key(|&i| {
            let thread = &pull.threads[i];
            let line = thread.line.or(thread.original_line);
            (&thread.path, thread.line.is_none() && !thread.file, line)
        });
        order
    }

    /// The threads panel, when it is open on a pull request. The workspace shows it in its
    /// side panel.
    pub(crate) fn threads_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pull = self.pull.as_ref().filter(|_| self.pr.threads_open)?;
        let count = pull.threads.len();
        let of = self.pr.threads_of;
        // Each file under its path.
        let order = self.threads_order();
        let mut rows = Vec::new();
        let mut file: Option<&str> = None;
        for i in order {
            let Some(row) = self.panel_thread(i, true, cx) else {
                continue;
            };
            let path = pull.threads[i].path.as_str();
            if file != Some(path) {
                file = Some(path);
                let listed = (pull.threads.iter().enumerate())
                    .filter(|(i, t)| t.path == path && self.lists(pull, *i, t));
                let shown = listed.count();
                let theme = cx.theme();
                rows.push(
                    h_flex()
                        .id(SharedString::from(format!("threads-file-{path}")))
                        .gap_2()
                        .pt_1()
                        .text_xs()
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child(div().flex_1().truncate_path().child(path.to_owned()))
                        .child(
                            div()
                                .text_color(theme.muted_foreground)
                                .child(shown.to_string()),
                        )
                        .into_any_element(),
                );
            }
            rows.push(row);
        }
        let empty = rows.is_empty();
        let theme = cx.theme();
        let (muted, border, fg) = (theme.muted_foreground, theme.border, theme.foreground);
        let choices = (count > 0).then(|| self.thread_choices(pull, "threads", cx));
        let outdated = self.outdated_open().len();
        let resolve = (outdated > 0).then(|| {
            Button::new("resolve-outdated")
                .debug_selector(|| "resolve-outdated".into())
                .ghost()
                .xsmall()
                .label("Resolve outdated")
                .tooltip(format!(
                    "Resolve the {} on lines changed since",
                    crate::activity::counted(outdated, "open thread")
                ))
                .on_click(cx.listener(|this, _, _, cx| {
                    let result = this.resolve_outdated(cx);
                    this.report(result, cx);
                }))
        });
        Some(
            side_section(v_flex().id("threads"))
                .debug_selector(|| "threads".into())
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_x_2()
                        .gap_y_1()
                        .p_2()
                        .border_b_1()
                        .border_color(border)
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(fg)
                                .child("Threads"),
                        )
                        .children(choices)
                        .children(resolve),
                )
                .child(
                    v_flex()
                        .id("threads-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p_2()
                        .gap_2()
                        .children(rows)
                        .when(empty, |d| {
                            let unread = self.unread() || self.pr.partial;
                            let none = match count == 0 {
                                true if unread && self.pr.refreshing => {
                                    return d.child(crate::busy::placeholder("threads-reading", 4));
                                }
                                true if unread => "The threads were not read.",
                                true => "no threads",
                                false if of == ThreadsOf::Waiting => "no thread waits for you",
                                false => "no unresolved threads",
                            };
                            d.child(div().text_sm().text_color(muted).child(none))
                        }),
                )
                .into_any_element(),
        )
    }

    /// The conversation panel, when it is open on a pull request. The workspace shows it in its
    /// side panel.
    pub(crate) fn conversation_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pull = self.pull.as_ref().filter(|_| self.pr.conversation)?;
        if self.unread() {
            let muted = cx.theme().muted_foreground;
            let unread = || div().child("The conversation was not read.");
            return Some(
                side_section(v_flex().id("conversation"))
                    .debug_selector(|| "conversation".into())
                    .p_3()
                    .map(|d| match self.pr.refreshing {
                        true => d.child(crate::busy::placeholder("conversation-reading", 4)),
                        false => d.child(unread().text_sm().text_color(muted)),
                    })
                    .into_any_element(),
            );
        }
        let count = pull.threads.len();
        // Many threads done with would push the timeline out of view.
        let done =
            |thread: &ReviewThread| thread.resolved && !self.pr.panel_threads.contains(&thread.id);
        let done_count = pull.threads.iter().filter(|t| done(t)).count();
        let fold_done = done_count > RESOLVED_LISTED && self.pr.threads_of == ThreadsOf::All;
        let hide_done = fold_done && !self.pr.resolved_shown;
        let links: Vec<_> = (0..count)
            .filter(|&i| !(hide_done && done(&pull.threads[i])))
            .filter_map(|i| self.panel_thread(i, false, cx))
            .collect();
        let done_button = fold_done.then(|| {
            let shown = self.pr.resolved_shown;
            Button::new("resolved-threads")
                .debug_selector(|| "resolved-threads".into())
                .ghost()
                .xsmall()
                .label(match shown {
                    true => "Hide the resolved ones".to_owned(),
                    false => format!("Show {done_count} resolved"),
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pr.resolved_shown = !shown;
                    cx.notify();
                }))
        });
        let edit_buttons =
            (self.pr.editing_pull).then(|| self.pull_edit_buttons("description", cx));
        let theme = cx.theme();
        let (muted, border, bg, sidebar) = (
            theme.muted_foreground,
            theme.border,
            theme.background,
            theme.sidebar,
        );
        let hover = theme.list_hover;
        let heading = |text: &'static str| {
            div()
                .text_sm()
                .font_semibold()
                .text_color(theme.foreground)
                .child(text)
        };
        // Each section is a card on the panel's tinted ground.
        let card = |section: gpui::Div| {
            section
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(border)
                .bg(bg)
        };

        let editing = self.pr.editing_pull;
        let is_folded = |section: Section| crate::layout::folded(section, cx);
        let description_folded = is_folded(Section::Description) && !editing;
        let description = (editing || !pull.body.trim().is_empty()).then(|| {
            let said = (!editing).then(|| crate::QuoteInNewIssue {
                root: self.repo.root().to_path_buf(),
                repository: Some(pull.repository.clone()),
                author: pull.author.clone(),
                url: pull.url.clone(),
                body: pull.body.clone(),
            });
            let card = crate::comments::with_menu(card(v_flex()), said)
                .id("pull-body")
                .debug_selector(|| "pull-body".into())
                .gap_1()
                .child(fold_heading(Section::Description, description_folded, cx));
            if description_folded {
                return card;
            }
            if !editing {
                let id = ("pull-description", pull.number as usize);
                let (body, page) = (&pull.body, &pull.url);
                if !pull.can_edit {
                    return card.child(crate::markdown::github(id, body, page));
                }
                let view = cx.weak_entity();
                let tick = move |nth, ticked, _: &mut Window, cx: &mut App| {
                    let _ = view.update(cx, |view, cx| view.tick_task(nth, ticked, cx));
                };
                return card.child(crate::markdown::with_tasks(id, body, page, tick));
            }
            let description = &self.pr.pull_description;
            let description = crate::comments::markdown_box("description", description, &*pull.url)
                .disabled(self.pr.acting.is_some());
            card.child(description).child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .children(edit_buttons.into_iter().flatten())
                    .child(crate::chrome::send_hint(cx)),
            )
        });
        let stack = self.stack_card(pull, cx).map(&card);
        let waiting = &self.pr.waiting_runs;
        let any_checks = pull.checks_state.is_some() || !pull.checks.is_empty();
        let unread = pull.checks_unread;
        let checks = (any_checks || unread || !waiting.is_empty()).then(|| {
            let state = pull.checks_state.as_deref();
            let state = state.map(|state| combined(state, &pull.checks));
            let state = state.or((!unread).then_some("none"));
            let rerun = (!super::actions::failed_runs(&pull.checks).is_empty()).then(|| {
                Button::new("rerun-failed")
                    .ghost()
                    .xsmall()
                    .label("Re-run failed")
                    .loading(self.pending("rerun-failed"))
                    .disabled(self.pr.acting.is_some())
                    .debug_selector(|| "rerun-failed".into())
                    .on_click(cx.listener(|this, _, window, cx| {
                        let result = this.pull_action(super::PullAction::RerunFailed, window, cx);
                        this.pressed("rerun-failed", result, cx);
                    }))
            });
            let folded = is_folded(Section::Checks);
            let mut listed = failed_first(&pull.checks);
            let word = |check: &Check| detente_core::github::check_word(&check.state);
            let counts = counted(listed.iter().map(|(_, check)| word(check)));
            // Nothing is to be done about those, and they are often most of the checks.
            let kinds = [
                ("success", PASSED_LISTED, "passed"),
                ("skipped", SKIPPED_LISTED, "skipped"),
            ];
            let many = kinds.into_iter().filter_map(|(state, most, word)| {
                let count = pull.checks.iter().filter(|c| c.state == state).count();
                (count > most).then_some((state, count, word))
            });
            let many: Vec<_> = many.collect();
            let shown = self.pr.done_checks_shown;
            if folded {
                listed.clear();
            } else if !shown {
                listed.retain(|(_, check)| !many.iter().any(|(state, ..)| check.state == *state));
            }
            let done = (!folded && !many.is_empty()).then(|| {
                let words = |said: &dyn Fn(usize, &str) -> String, and: &str| {
                    let said = many.iter().map(|(_, count, word)| said(*count, word));
                    said.collect::<Vec<_>>().join(and)
                };
                Button::new("done-checks")
                    .debug_selector(|| "done-checks".into())
                    .ghost()
                    .xsmall()
                    .label(match shown {
                        true => format!("Hide the {} ones", words(&|_, word| word.into(), " and ")),
                        false => format!("Show {}", words(&|n, word| format!("{n} {word}"), ", ")),
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pr.done_checks_shown = !shown;
                        cx.notify();
                    }))
            });
            card(v_flex())
                .gap_1()
                .child(
                    h_flex()
                        .gap_2()
                        .child(fold_heading(Section::Checks, folded, cx))
                        .children(state.map(|state| {
                            let word = detente_core::github::check_word(state);
                            crate::chrome::chip(word, state_color(state, cx))
                        }))
                        .child(
                            div()
                                .debug_selector(|| "checks-counted".into())
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(muted)
                                .child(counts),
                        )
                        .children(rerun),
                )
                .children((unread && !folded).then(|| {
                    let page = format!("{}/checks", pull.url);
                    h_flex()
                        .debug_selector(|| "checks-unread".into())
                        .gap_2()
                        .px_1()
                        .text_sm()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(muted)
                                .child("The GitHub token may not read them."),
                        )
                        .child(
                            Button::new("checks-page")
                                .ghost()
                                .xsmall()
                                .label("Open on GitHub")
                                .tooltip(
                                    "A fine-grained personal access token never may: the GitHub \
                                     App, gh's token, and a classic one do",
                                )
                                .on_click(move |_, _, cx| cx.open_url(&page)),
                        )
                }))
                .children(waiting.iter().map(|run| self.waiting_run(run, cx)))
                .children(listed.into_iter().map(|(i, check)| {
                    let color = state_color(&check.state, cx);
                    // A check opens its run, or its page when it is not of GitHub Actions.
                    let url = check.url.clone();
                    let run = check.run.map(|id| self.run_opener(&pull.repository, id));
                    let failed = !matches!(
                        check.state.as_str(),
                        "success" | "pending" | "neutral" | "skipped" | "expected"
                    );
                    let log = check.job.filter(|_| failed).map(|job| {
                        let show = crate::ShowCheckLog {
                            root: self.repo().root().to_path_buf(),
                            repository: pull.repository.clone(),
                            job,
                            name: check.shown().to_owned(),
                            step: None,
                            failed: false,
                        };
                        Button::new(("check-log", i))
                            .ghost()
                            .xsmall()
                            .label("Show Log")
                            .debug_selector(move || format!("check-log-{i}"))
                            .on_click(move |_, window, cx| {
                                // Not the row's page.
                                cx.stop_propagation();
                                window.dispatch_action(Box::new(show.clone()), cx)
                            })
                    });
                    h_flex()
                        .id(("check", i))
                        .debug_selector(move || format!("check-{i}"))
                        .gap_2()
                        .px_1()
                        .rounded_md()
                        .text_sm()
                        .when(url.is_some() || run.is_some(), |d| {
                            d.cursor_pointer().hover(|d| d.bg(hover)).on_click(
                                move |_, window, cx| match (&run, &url) {
                                    (Some(run), _) => {
                                        window.dispatch_action(Box::new(run.clone()), cx)
                                    }
                                    (None, Some(url)) => cx.open_url(url),
                                    (None, None) => {}
                                },
                            )
                        })
                        .child(
                            Icon::new(check_icon(&check.state))
                                .small()
                                .text_color(color),
                        )
                        .child(crate::chrome::one_line(check.shown(), cx))
                        .children(pull.requires_check(&check.name).then(|| {
                            div()
                                .debug_selector(move || format!("check-required-{i}"))
                                .flex_none()
                                .text_xs()
                                .text_color(muted)
                                .child("required")
                        }))
                        .child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(color)
                                .child(detente_core::github::check_word(&check.state)),
                        )
                        .children(log)
                }))
                .children(done.map(|button| h_flex().child(button)))
        });
        let people = self.people_rows(pull, cx);
        let people = (!people.is_empty()).then(|| {
            let rows = v_flex().debug_selector(|| "people".into()).gap_1();
            card(rows.children(people))
        });
        let threads = (count > 0).then(|| {
            let folded = is_folded(Section::Threads);
            let links = if folded { Vec::new() } else { links };
            card(v_flex())
                .gap_1()
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_x_2()
                        .gap_y_1()
                        .child(fold_heading(Section::Threads, folded, cx))
                        .child(match folded {
                            true => {
                                let open = pull.threads.iter().filter(|t| !t.resolved).count();
                                let counted = format!("{open} open of {count}");
                                div().text_xs().text_color(muted).child(counted)
                            }
                            false => self.thread_choices(pull, "conversation", cx),
                        }),
                )
                .children(links)
                .children(done_button.filter(|_| !folded).map(|b| h_flex().child(b)))
        });
        let shown = self.limited_commits();
        let active = theme.list_active;
        let mut after = 0;
        let rows = detente_core::github::rows(&pull.timeline).map(|row| {
            let at = after;
            after += row.len();
            (at, row)
        });
        let mut after_commit = false;
        let items = rows.map(|(i, row)| {
            let item = &row[0];
            // Commits one after the other are a list, closer than what else happened.
            let committed = match &item.event {
                Event::Commit { oid, headline } => {
                    let (short, headline) = (crate::short_rev(oid), headline.clone());
                    let title =
                        move |cx: &App| div().truncate().child(crate::chrome::title(&headline, cx));
                    let line = h_flex()
                        .debug_selector(move || format!("commit-{i}"))
                        .gap_2()
                        .child(crate::chrome::whole_on_hover(item.summary(), title, cx))
                        .child(
                            (div().flex_none().text_xs().text_color(muted))
                                .font_family(theme.mono_font_family.clone())
                                .child(short),
                        );
                    Some(line)
                }
                _ => None,
            };
            let joined = committed.is_some() && after_commit;
            after_commit = committed.is_some();
            let color = match &item.event {
                Event::Review { state, .. } => state_color(state, cx),
                _ => theme.foreground,
            };
            let carded = item.body().is_some();
            let commit = match &item.event {
                Event::Commit { oid, .. } => Some(oid.clone()),
                _ => None,
            };
            let limited = commit.as_ref().is_some_and(|c| shown.contains(c));
            // A review that says nothing as a whole is a line, with nothing to react to.
            let comment =
                Said::of(item).filter(|_| carded || matches!(item.event, Event::Comment { .. }));
            let pushed = detente_core::github::row_pushed(row);
            let pushed = pushed.map(|(before, after)| (before.to_owned(), after.to_owned()));
            let mentioned = item.leads_to().map(str::to_owned);
            let quote = item.body().map(|body| {
                let body = body.to_owned();
                Button::new(("quote", i))
                    .ghost()
                    .xsmall()
                    .label("Quote")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.quote(&body, window, cx);
                    }))
            });
            let review = match &item.event {
                Event::Review { id, state, .. } if self.can_dismiss(state) => Some(id.clone()),
                _ => None,
            };
            let asked = review.is_some() && self.pr.dismissing == review;
            // A box in it has the keys, also out of view.
            let edited = self.pr.editing.as_ref().map(|(id, _)| id.as_str());
            let typed = asked || (comment.as_ref()).is_some_and(|said| edited == Some(said.id));
            let led_to = self.pr.led_to.as_ref();
            // The one a link led to, when it is in the row.
            let led = row
                .iter()
                .find(|item| crate::comments::LedTo::is(led_to, item));
            let kept = typed || !carded || led.is_some();
            let height = item.body().map(str::to_owned);
            let why = asked.then(|| self.dismiss_box(cx));
            let dismiss = review.filter(|_| !asked).map(|id| {
                Button::new(("dismiss", i))
                    .ghost()
                    .xsmall()
                    .label("Dismiss...")
                    .tooltip("Dismiss the review: it neither approves nor blocks then")
                    .debug_selector(move || format!("dismiss-{i}"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.ask_dismiss(Some(&id), window, cx);
                    }))
            });
            let drawn = crate::comments::with_menu(v_flex(), self.timeline_menu(item))
                .id(("timeline-item", i))
                .debug_selector(move || format!("timeline-item-{i}"))
                .gap_1()
                .when(joined, |d| d.mt(px(-8.)))
                .when(limited, |d| d.bg(active).rounded_md())
                .when_some(commit, |d, oid| {
                    d.cursor_pointer()
                        .hover(|d| d.bg(theme.list_hover))
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            let extend = event.modifiers().shift;
                            let result = this.limit_to_commit(&oid, extend, window, cx);
                            this.report(result, cx);
                        }))
                })
                .when_some(pushed, |d, range| {
                    d.debug_selector(move || format!("pushed-{i}"))
                        .cursor_pointer()
                        .hover(|d| d.bg(theme.list_hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let result = this.in_force_push(range.clone(), window, cx);
                            this.report(result, cx);
                        }))
                })
                .when_some(mentioned, |d, link| {
                    d.debug_selector(move || format!("mentioned-{i}"))
                        .cursor_pointer()
                        .hover(|d| d.bg(theme.list_hover))
                        .on_click(move |_, window, cx| {
                            let link = link.clone();
                            window.dispatch_action(Box::new(crate::links::FollowLink { link }), cx)
                        })
                })
                .when(carded, |d| {
                    d.p_2()
                        .border_1()
                        .rounded_md()
                        .border_color(border)
                        .bg(sidebar)
                })
                .map(|d| {
                    let scroll = &self.pr.timeline_scroll;
                    crate::comments::LedTo::mark(led_to, led.unwrap_or(item), d, scroll, cx)
                })
                .child(
                    h_flex()
                        .items_start()
                        .gap_2()
                        .text_sm()
                        .child(lead(
                            &item.event,
                            self.badge(item.actor.as_deref().unwrap_or("ghost")),
                            muted,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(color)
                                .child(match committed {
                                    Some(commit) => commit,
                                    None => crate::happened::said(row, cx),
                                }),
                        )
                        .children(
                            (comment.as_ref()).and_then(|said| crate::outbox::chip(said.id, cx)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .pt(px(2.))
                                .text_xs()
                                .text_color(muted)
                                .child(crate::chrome::ago(crate::happened::at(row))),
                        ),
                )
                .children(item.body().map(|body| {
                    let shown = crate::markdown::github(("timeline", i), body, &pull.url)
                        .into_any_element();
                    let shown = match &comment {
                        Some(said) => {
                            let hidden = said.hiding.hidden.as_deref();
                            self.comment_body(said.id, true, shown, hidden, cx)
                        }
                        None => shown,
                    };
                    div().pl(px(26.)).child(shown)
                }))
                .map(|d| match comment {
                    Some(said) => {
                        let node = said.id.to_string();
                        let post = crate::outbox::is_reply(&node, cx).then(|| {
                            Button::new(("post-reply", i))
                                .ghost()
                                .xsmall()
                                .label("Post as a comment")
                                .tooltip("Its thread is gone: post it on the pull request instead")
                                .debug_selector(move || format!("post-reply-{i}"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let result = crate::outbox::post_as_comment(&node, cx);
                                    this.report(result, cx);
                                }))
                        });
                        let extra = quote.into_iter().chain(dismiss).chain(post);
                        let footer = self.comment_footer(&said, true, extra, cx);
                        d.child(div().pl(px(26.)).child(footer))
                    }
                    None => d.children(dismiss.map(|dismiss| h_flex().pl(px(20.)).child(dismiss))),
                })
                .children(why);
            match kept {
                true => drawn.into_any_element(),
                false => crate::in_view::in_view(("in-view", i), height, drawn).into_any_element(),
            }
        });
        let sending = self.sending;
        let post = Button::new("post-comment")
            .primary()
            .small()
            .label("Comment")
            .loading(self.pending("post-comment"))
            .disabled(sending || self.comment_text(cx).trim().is_empty())
            .on_click(cx.listener(|this, _, window, cx| {
                let result = this.post_comment(window, cx);
                this.pressed("post-comment", result, cx);
            }));
        let ending = self.end_with_comment(pull, cx);
        let rest = self.pr.partial.then(|| {
            let line = h_flex()
                .debug_selector(|| "timeline-unread".into())
                .gap_2()
                .text_sm()
                .text_color(cx.theme().muted_foreground);
            match self.pr.refreshing {
                true => line
                    .child(Spinner::new().small())
                    .child("Reading the comments and timeline..."),
                false => line.child("The comments and timeline were not read."),
            }
        });
        Some(
            side_section(v_flex().id("conversation"))
                .debug_selector(|| "conversation".into())
                // Escape with nothing else to close, from a button or a box in the panel.
                .on_action(cx.listener(|this, _: &crate::DismissNotice, _, cx| {
                    if !this.close_choices(cx) {
                        cx.propagate();
                    }
                }))
                .child(
                    v_flex()
                        .id("timeline")
                        .track_scroll(&self.pr.timeline_scroll)
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p_2()
                        .gap_3()
                        .children(description)
                        .children(stack)
                        .children(checks)
                        .children(people)
                        .children(self.pr.about.clone())
                        .children(threads)
                        .child(
                            card(v_flex())
                                .gap_2()
                                .child(heading("Timeline"))
                                .children(items)
                                .children(rest),
                        ),
                )
                .child(
                    v_flex()
                        .gap_2()
                        .p_2()
                        .border_t_1()
                        .border_color(border)
                        .child(crate::comments::markdown_box(
                            "comment",
                            &self.pr.comment,
                            &*pull.url,
                        ))
                        .child(
                            h_flex()
                                .flex_wrap()
                                .justify_end()
                                .gap_2()
                                .items_center()
                                .children(ending)
                                .child(post)
                                .child(crate::chrome::send_hint(cx)),
                        ),
                )
                .into_any_element(),
        )
    }

    /// The buttons that close `pull`, or reopen it, with what is written in the comment box:
    /// where there is something, and the viewer may. Closing asks first.
    fn end_with_comment(&self, pull: &PullRequest, cx: &Context<Self>) -> Vec<Button> {
        let ending = match pull.state {
            PullState::Open => PullAction::Close,
            PullState::Closed => PullAction::Reopen,
            PullState::Merged => return Vec::new(),
        };
        if !pull.may_close() || self.comment_text(cx).trim().is_empty() {
            return Vec::new();
        }
        const END: &str = "end-with-comment";
        let asks = ending == PullAction::Close && !self.pr.closing_with;
        let button = Button::new(END)
            .debug_selector(|| END.into())
            .small()
            .loading(self.pending(END))
            .disabled(self.sending || self.pr.acting.is_some());
        if asks {
            let ask = cx.listener(|this, _, _, cx| {
                this.pr.closing_with = true;
                cx.notify();
            });
            return vec![button.ghost().label("Close with comment").on_click(ask)];
        }
        let end = button.on_answer(cx.listener(move |this, _, window, cx| {
            let result = this.post_comment_and(Some(ending), window, cx);
            this.pressed(END, result, cx);
        }));
        if ending == PullAction::Reopen {
            return vec![end.ghost().label("Reopen with comment")];
        }
        let not_yet = Button::new("not-end-with-comment")
            .debug_selector(|| "not-end-with-comment".into())
            .ghost()
            .small()
            .label("Not yet")
            .on_click(cx.listener(|this, _, _, cx| {
                this.pr.closing_with = false;
                cx.notify();
            }));
        vec![end.danger().label("Confirm: comment and close"), not_yet]
    }
}

/// The heading of a section of the conversation: a click on it folds the section to its heading,
/// or shows it again, in every pull request.
pub(crate) fn fold_heading(section: Section, folded: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let theme = cx.theme();
    let title = match section {
        Section::Description => "Description",
        Section::Stack => "Stack",
        Section::Checks => "Checks",
        Section::Details => "Details",
        Section::Threads => "Threads",
    };
    let icon = match folded {
        true => IconName::ChevronRight,
        false => IconName::ChevronDown,
    };
    h_flex()
        .id(title)
        .debug_selector(move || format!("fold-{title}"))
        .gap_1()
        .items_center()
        .cursor_pointer()
        .text_sm()
        .font_semibold()
        .text_color(theme.foreground)
        .child(Icon::new(icon).xsmall().text_color(theme.muted_foreground))
        .child(title)
        .on_click(move |_, _, cx| crate::layout::toggle_fold(section, cx))
}

/// A section of the workspace's side panel that takes most of its height, leaving a share
/// for the sections under it.
fn side_section(section: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    let mut section = section.min_h_0().min_w_0();
    let style = section.style();
    style.flex_grow = Some(3.);
    style.flex_shrink = Some(1.);
    style.flex_basis = Some(gpui::relative(0.).into());
    section
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_states_are_said_in_the_lists_words() {
        let said = [
            ("success", "passed"),
            ("failure", "failed"),
            ("error", "failed"),
            ("pending", "running"),
            ("in_progress", "running"),
            ("expected", "running"),
            ("startup_failure", "failed to start"),
            ("action_required", "needs action"),
            ("timed_out", "timed out"),
            ("cancelled", "cancelled"),
            ("skipped", "skipped"),
            ("none", "none"),
        ];
        for (state, word) in said {
            assert_eq!(detente_core::github::check_word(state), word, "{state}");
        }
    }

    #[test]
    fn cancelled_checks_are_told_from_failed_ones() {
        let checks = |states: &[&str]| -> Vec<Check> {
            let check = |state: &&str| Check {
                name: "test".into(),
                label: None,
                state: (*state).to_owned(),
                url: None,
                job: None,
                run: None,
            };
            states.iter().map(check).collect()
        };
        for (states, shown) in [
            (&["success", "cancelled"][..], "cancelled"),
            (&["cancelled", "timed_out"], "failure"),
            (&["success"], "failure"),
        ] {
            assert_eq!(combined("failure", &checks(states)), shown, "{states:?}");
        }
        assert_eq!(combined("pending", &checks(&["cancelled"])), "pending");
        let checks = checks(&["skipped", "success", "cancelled", "failure", "success"]);
        let listed = failed_first(&checks);
        let order: Vec<usize> = listed.iter().map(|(at, _)| *at).collect();
        assert_eq!(order, [3, 2, 1, 4, 0]);
        let words = |(_, check): &(usize, &Check)| detente_core::github::check_word(&check.state);
        assert_eq!(
            counted(listed.iter().map(words)),
            "1 failed, 1 cancelled, 2 passed, 1 skipped"
        );
        assert_eq!(counted(std::iter::empty()), "");
    }

    #[test]
    fn check_states_have_their_icons() {
        let icons = [
            "success",
            "startup_failure",
            "cancelled",
            "action_required",
            "stale",
            "skipped",
        ]
        .map(|state| format!("{:?}", check_icon(state)));
        assert_eq!(
            icons,
            [
                "CircleCheck",
                "CircleX",
                "CircleSlash",
                "TriangleAlert",
                "CircleDashed",
                "CircleDashed"
            ]
        );
    }
}
