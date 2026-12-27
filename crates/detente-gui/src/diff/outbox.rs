//! Comments, replies, and viewed marks of a pull request made without a connection: shown in it
//! as not sent yet until GitHub has them (REVIEW-13, [`crate::outbox`]).

use detente_core::github::{Event, Failure};
use detente_core::outbox::{self, Waiting, Write, Written};
use gpui::component::Sizable;
use gpui::component::button::{Button, ButtonVariants};

use super::*;
use crate::outbox::{Sent, shared};

/// Why a comment that is not sent yet cannot be replied to, resolved, or reacted to.
pub(super) const UNSENT: &str = "GitHub does not have that comment yet";

impl DiffView {
    /// Shows what becomes of the pull request's writes that wait.
    pub(super) fn watch_outbox(&self, cx: &mut Context<Self>) {
        let Some(outbox) = shared(cx) else {
            return;
        };
        cx.subscribe(&outbox, |this, _, sent, cx| this.sent_later(sent, cx))
            .detach();
        // Another view of the pull request may have edited or dropped one.
        cx.observe(&outbox, |this, _, cx| this.show_waiting(cx))
            .detach();
        let view = cx.entity_id();
        cx.on_release(move |_, cx| {
            outbox.update(cx, |outbox, _| outbox.hold(view, None));
        })
        .detach();
    }

    /// The writes of the shown pull request that wait.
    fn waiting(&self, cx: &App) -> Vec<Waiting> {
        let (Some(pull), Some(outbox)) = (&self.pull, shared(cx)) else {
            return Vec::new();
        };
        let outbox = outbox.read(cx);
        outbox.of(&pull.repository, pull.number).cloned().collect()
    }

    /// Has `write` wait when `error`, which sending it gave, says there was no connection, or, for
    /// a viewed mark, which can be sent twice, that GitHub's answer was lost: its number, once the
    /// pull request shows it. `None` when the error is to be reported.
    pub(super) fn wait(
        &mut self,
        error: &str,
        write: Write,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let mark = matches!(write, Write::Viewed { .. });
        match Failure::of(error) {
            Failure::Unreached => {}
            Failure::Unknown if mark => {}
            _ => return None,
        }
        let pull = self.pull.clone().filter(|pull| !pull.id.is_empty())?;
        let id = shared(cx)?.update(cx, |outbox, cx| outbox.add(&pull, write, cx));
        self.show_waiting(cx);
        Some(id)
    }

    /// What GitHub gave for `write`, whose sending gave `result`: `None` when it waits, or when only
    /// GitHub's answer was lost, and the next read shows it.
    pub(super) fn taken<T>(
        &mut self,
        result: Result<Option<T>, String>,
        write: Write,
        cx: &mut Context<Self>,
    ) -> Result<Option<T>, String> {
        match result {
            Ok(made) => {
                self.pr.held |= made.is_none();
                Ok(made)
            }
            Err(error) => match self.wait(&error, write, cx) {
                Some(_) => Ok(None),
                None => Err(error),
            },
        }
    }

    /// Says that `what` was not done, for `error`, or, when GitHub's answer to it was lost, that
    /// `may` be so. The pull request is then read again, for the user to see.
    pub(super) fn say_failed(&mut self, what: &str, may: &str, error: &str) {
        let lost = outbox::lost(may, error);
        self.look_again(lost.is_some());
        self.pr.sync_error = Some(lost.unwrap_or_else(|| format!("could not {what}: {error}")));
    }

    /// Has the pull request read again when GitHub's answer to a write was `lost`, also while the
    /// box of what was written is open.
    pub(super) fn look_again(&mut self, lost: bool) {
        self.pr.held |= lost;
        self.pr.lost |= lost;
    }

    /// Puts what waits in the pull request shown, in place of what waited before.
    pub(super) fn show_waiting(&mut self, cx: &mut Context<Self>) {
        let (waiting, replying) = (self.waiting(cx), self.replied_thread());
        let Some(pull) = self.pull.as_mut() else {
            return;
        };
        let threads = pull.threads.iter().flat_map(|t| &t.comments);
        let had = (threads.map(|c| &c.id))
            .chain(pull.timeline.iter().filter_map(|item| match &item.event {
                Event::Comment { id, .. } => Some(id),
                _ => None,
            }))
            .any(|id| outbox::waiting_id(id).is_some());
        if waiting.is_empty() && !had {
            return;
        }
        let author = match crate::account::current(cx) {
            Some(Ok(account)) => account.login.clone(),
            _ => "you".to_owned(),
        };
        outbox::show(pull, &waiting, Some(&author));
        self.pr.replying = replying.and_then(|id| self.thread_index(&id).ok());
        self.lay_out();
        cx.notify();
    }

    /// Drops the mark waiting for the file at `path`: another one is sent now.
    pub(super) fn forget_waiting_mark(&self, path: &str, cx: &mut Context<Self>) {
        if let (Some(pull), Some(outbox)) = (&self.pull, shared(cx)) {
            let (repository, number) = (pull.repository.clone(), pull.number);
            outbox.update(cx, |outbox, cx| {
                outbox.forget_viewed(&repository, number, path, cx);
            });
        }
    }

    /// Keeps the edit of a comment on disk, and the comment, when it waits, from being sent
    /// meanwhile.
    pub(super) fn hold_edited(&self, cx: &mut Context<Self>) {
        self.keep_unsent(cx);
        let Some(outbox) = shared(cx) else {
            return;
        };
        let edited = (self.pr.editing.as_ref()).and_then(|(id, _)| outbox::waiting_id(id));
        let view = cx.entity_id();
        outbox.update(cx, |outbox, _| outbox.hold(view, edited));
    }

    /// The comments of the shown pull request's pending review that wait.
    pub(super) fn waiting_in_review(&self) -> impl Iterator<Item = u64> + '_ {
        let threads = self.pull.iter().flat_map(|pull| &pull.threads);
        (threads.flat_map(|t| &t.comments))
            .filter(|c| c.pending)
            .filter_map(|c| outbox::waiting_id(&c.id))
    }

    /// Drops the comments with numbers `ids`, of a review that was discarded, from what waits.
    pub(super) fn drop_waiting(&self, ids: Vec<u64>, cx: &mut Context<Self>) {
        if let Some(outbox) = shared(cx).filter(|_| !ids.is_empty()) {
            outbox.update(cx, |outbox, cx| {
                for id in ids {
                    // One being sent goes into a review of its own.
                    let _ = outbox.remove(id, cx);
                }
            });
        }
    }

    /// Whether thread `index` is not sent yet.
    pub(super) fn thread_waits(&self, index: usize) -> bool {
        self.thread_id(index)
            .is_ok_and(|id| outbox::waiting_id(&id).is_some())
    }

    /// Takes what became of a write that waited, when it is of this pull request.
    fn sent_later(&mut self, sent: &Sent, cx: &mut Context<Self>) {
        let (Sent::Taken(waiting, _) | Sent::Refused(waiting, _)) = sent;
        let replying = self.replied_thread();
        let Some(pull) = self.pull.as_mut().filter(|pull| {
            pull.number == waiting.number && pull.repository.same(&waiting.repository)
        }) else {
            return;
        };
        // What is being read now may be from before it.
        self.pr.writes.set(self.pr.writes.get() + 2);
        match sent {
            Sent::Taken(_, Written::Viewed) => {}
            Sent::Taken(waiting, written) => {
                // A box opened on it while it was sent goes on with GitHub's comment.
                let given = match written {
                    Written::Thread(thread) => thread.comments.first().map(|c| c.id.clone()),
                    Written::Reply { comment, .. } => Some(comment.id.clone()),
                    Written::Comment(item) => match &item.event {
                        Event::Comment { id, .. } => Some(id.clone()),
                        _ => None,
                    },
                    Written::Before(id) => Some(id.clone()),
                    Written::Viewed => None,
                };
                if let Some((edited, _)) = &mut self.pr.editing
                    && outbox::waiting_id(edited) == Some(waiting.id)
                    && let Some(given) = given
                {
                    *edited = given;
                }
                outbox::strip(pull);
                let review = waiting.write.in_review();
                match written.clone() {
                    Written::Thread(thread) => {
                        if !pull.threads.iter().any(|t| t.id == thread.id) {
                            pull.threads.push(thread);
                        }
                    }
                    Written::Reply { thread, comment } => {
                        let thread = pull.threads.iter_mut().find(|t| t.id == thread);
                        if let Some(thread) = thread
                            && !thread.comments.iter().any(|c| c.id == comment.id)
                        {
                            thread.comments.push(comment);
                        }
                    }
                    Written::Comment(item) => {
                        if !pull.timeline.contains(&item) {
                            pull.timeline.push(item);
                        }
                    }
                    Written::Viewed => {}
                    // The next read shows it.
                    Written::Before(_) => self.pr.held = true,
                }
                self.pr.replying = replying.and_then(|id| self.thread_index(&id).ok());
                self.lay_out();
                self.show_waiting(cx);
                if review {
                    self.read_pending_review(cx);
                }
            }
            Sent::Refused(waiting, why) => {
                if let Write::Viewed { path, viewed } = &waiting.write {
                    if let Some(file) = pull.files.iter_mut().find(|f| f.path == *path) {
                        file.viewed = match viewed {
                            true => Viewed::Unviewed,
                            false => Viewed::Viewed,
                        };
                    }
                    let mark = if *viewed { "viewed" } else { "not viewed" };
                    self.pr.sync_error = Some(format!("could not mark {path} {mark}: {why}"));
                }
            }
        }
        cx.notify();
    }

    /// Reads which review is pending, once a comment that waited went into one it may have
    /// started.
    fn read_pending_review(&mut self, cx: &mut Context<Self>) {
        let Some(pull) = self.pull.as_ref().filter(|p| p.pending_review.is_none()) else {
            return;
        };
        let id = pull.id.clone();
        let (connect, host) = (cx.default_global::<GitHub>().clone(), self.host());
        let read = cx.background_spawn(async move { connect.0(&host)?.pending_review(&id) });
        cx.spawn(async move |this, cx| {
            // Without it, the next read of the pull request says so.
            if let Ok(review) = read.await {
                let _ = this.update(cx, |this, cx| {
                    this.set_pending_review(review.map(super::review::Pending::here));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// What the header says of what waits, with the button that sends it now.
    pub(super) fn waiting_message(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<(SharedString, AnyElement)> {
        let waiting = self.waiting(cx);
        if waiting.is_empty() {
            return None;
        }
        let (refused, left): (Vec<_>, Vec<_>) = waiting.iter().partition(|w| w.refused.is_some());
        let (others, left): (Vec<_>, Vec<_>) = (left.into_iter())
            .partition(|waiting| crate::outbox::of_another(waiting, cx).is_some());
        let others = others.first().and_then(|first| {
            let (by, viewer) = crate::outbox::of_another(first, cx)?;
            let what = outbox::said(others.iter().copied());
            Some(format!("{what} by {by} not sent: {viewer} is signed in"))
        });
        let left = (!left.is_empty()).then(|| {
            let outbox = shared(cx)?;
            let what = outbox::said(left.iter().copied());
            Some(match outbox.read(cx).stuck() {
                Some(why) => format!("{what} not sent yet: {why}"),
                None => format!("{what} not sent yet: sent once GitHub is reached"),
            })
        });
        let refused = refused.first().map(|first| {
            let why = first.refused.as_deref().unwrap_or_default();
            let count = outbox::said(refused.iter().copied());
            format!("GitHub refused {count}: {why}")
        });
        let said = refused.into_iter().chain(others).chain(left.flatten());
        let said: Vec<String> = said.collect();
        let button = Button::new("send-waiting")
            .debug_selector(|| "send-waiting".into())
            .ghost()
            .xsmall()
            .label("Send now")
            .on_click(cx.listener(|this, _, _, cx| {
                if let (Some(outbox), Some(pull)) = (shared(cx), &this.pull) {
                    let (repository, number) = (pull.repository.clone(), pull.number);
                    outbox.update(cx, |outbox, cx| outbox.send_now(&repository, number, cx));
                }
            }));
        Some((said.join(". ").into(), button.into_any_element()))
    }
}
