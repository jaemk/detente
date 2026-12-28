//! What gets through a review in fewer steps: approving with a key and merging what was approved
//! (REVIEW-6), marking many files viewed at once (REVIEW-3), and resolving the threads the
//! changes since have left behind (REVIEW-5).

use std::time::Duration;

use detente_core::github::{MergeMethod, MergeState};
use detente_core::outbox::Write;

use super::actions::{PullAction, can_merge_when_ready, merge_note, merging};
use super::*;
use crate::activity::counted;

/// How often GitHub is asked whether a pull request just approved can be merged, while it is
/// working that out, and how many times.
const MERGE_WAIT: Duration = Duration::from_secs(2);
const MERGE_TRIES: usize = 6;

/// What the box submitting a review does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finish {
    Comment,
    Approve,
    RequestChanges,
    /// Approves, then merges the pull request, or has GitHub merge it once it is ready, or adds
    /// it to its base's merge queue.
    Merge(MergeMethod),
}

impl Finish {
    /// What the review is submitted as.
    pub fn event(self) -> ReviewEvent {
        match self {
            Finish::Comment => ReviewEvent::Comment,
            Finish::Approve | Finish::Merge(_) => ReviewEvent::Approve,
            Finish::RequestChanges => ReviewEvent::RequestChanges,
        }
    }
}

impl From<ReviewEvent> for Finish {
    fn from(event: ReviewEvent) -> Self {
        match event {
            ReviewEvent::Comment => Finish::Comment,
            ReviewEvent::Approve => Finish::Approve,
            ReviewEvent::RequestChanges => Finish::RequestChanges,
        }
    }
}

/// Runs `send` with a client: what was sent, and the error, which is that of connecting when
/// it cannot be made.
fn send_all(
    connect: Writer,
    send: impl FnOnce(&mut Client) -> (Vec<String>, Option<String>),
) -> (Vec<String>, Option<String>) {
    match connect.client() {
        Ok(mut client) => send(&mut client),
        Err(error) => (Vec::new(), Some(error)),
    }
}

impl DiffView {
    /// Opens the box submitting the review with `finish` leading, which `secondary-enter` in it
    /// then submits.
    pub fn open_finish_as(
        &mut self,
        finish: Finish,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let summary = self.summary_text(cx);
        if let Some(why) = self.refused(finish.event(), summary.trim()) {
            return Err(why.into());
        }
        self.open_finish(true, window, cx);
        self.pr.finish = finish;
        Ok(())
    }

    /// The way approving and merging would merge the pull request, or why it cannot be done.
    pub(super) fn can_approve_and_merge(&self, cx: &App) -> Result<MergeMethod, String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        if let Some(why) = self.refused(ReviewEvent::Approve, "") {
            return Err(why.into());
        }
        if pull.state != PullState::Open {
            return Err("the pull request is not open".into());
        }
        if pull.draft {
            return Err("the pull request is a draft".into());
        }
        if !pull.may_merge() {
            return Err(format!(
                "only those who can write to {} can merge it",
                pull.repository
            ));
        }
        if pull.merge_state == Some(MergeState::Conflicts) {
            return Err(format!("it conflicts with {}", pull.base_ref));
        }
        if (self.about_pull(cx)).is_some_and(|about| about.queued.is_some()) {
            return Err("it is in the merge queue".into());
        }
        // As the actions panel leads with.
        Ok((pull.merge_methods.first().copied()).unwrap_or(MergeMethod::Squash))
    }

    /// Opens the box submitting the review asking to confirm approving the pull request and
    /// merging it.
    pub fn ask_approve_and_merge(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let method = self.can_approve_and_merge(cx)?;
        self.open_finish_as(Finish::Merge(method), window, cx)
    }

    /// Merges the pull request, just approved at `head`, by `method`: now when GitHub says it can
    /// be, or by auto-merge when it waits for something. Anything else in the way is said, and
    /// it is left approved.
    pub(super) fn merge_approved(
        &mut self,
        head: String,
        method: MergeMethod,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pull) = self.pull.as_ref() else {
            return;
        };
        let id = pull.id.clone();
        let then = match self.queues(cx) {
            true => "Adding it to the merge queue".to_owned(),
            false => {
                let (what, base) = self.merged_what();
                merging(method, (&what, &base))
            }
        };
        // GitHub may take a while to count the approval, so this is said until it is merged.
        let doing = match self.begin(format!("Approved. {then}..."), cx) {
            Ok(doing) => doing,
            Err(why) => {
                self.report(Err(format!("approved, but not merged: {why}")), cx);
                return;
            }
        };
        let github = cx.default_global::<GitHub>().clone();
        let host = self.host();
        let mut waits = crate::busy::changing(doing.clone(), cx);
        // It is merged also when its tab is closed meanwhile.
        let kept = cx.entity();
        cx.spawn_in(window, async move |this, cx| {
            let _kept = kept;
            for tried in 1..=MERGE_TRIES {
                let writer = Writer {
                    github: github.clone(),
                    host: host.clone(),
                };
                let id = id.clone();
                let Ok(asked) = this.update(cx, |_, cx| {
                    cx.background_spawn(async move { writer.client()?.pull_status(&id) })
                }) else {
                    return;
                };
                let status = asked.await;
                let last = tried == MERGE_TRIES;
                let decided = this.update_in(cx, |this, window, cx| {
                    let decided = this.merge_when(status, &head, method, last, window, cx);
                    waits.came_to(this.pr.acting.is_some());
                    decided
                });
                // Decided, or the view is gone.
                if decided.unwrap_or(true) {
                    return;
                }
                cx.background_executor().timer(MERGE_WAIT).await;
            }
        })
        .detach();
    }

    /// Merges the approved pull request by what GitHub says of it, `status`. Returns whether that
    /// is settled: not while GitHub is still taking the approval in, unless this was the `last`
    /// time to ask.
    fn merge_when(
        &mut self,
        status: Result<github::PullStatus, String>,
        head: &str,
        method: MergeMethod,
        last: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let queues = self.queues(cx);
        let state = match status {
            Ok(status) => status.merge_state,
            Err(error) => {
                return self.left_approved(&error, cx);
            }
        };
        let Some(pull) = self.pull.as_mut() else {
            return true;
        };
        // What was approved is what is merged: not commits pushed since.
        if pull.head_oid != head {
            return self.left_approved("commits were pushed since", cx);
        }
        pull.merge_state = state;
        let action = match state {
            None => return self.left_approved("it is no longer open", cx),
            Some(MergeState::Clean) if queues => PullAction::Enqueue,
            Some(MergeState::Clean) => PullAction::Merge(method),
            Some(_) if can_merge_when_ready(pull) => PullAction::AutoMerge(method),
            // The review may not be counted yet.
            Some(MergeState::Unknown | MergeState::Blocked) if !last => return false,
            Some(_) => {
                // The reviews here were read before the approval, so they are not counted.
                let mut asked = pull.clone();
                (asked.rules.approvals, asked.rules.owners) = (0, false);
                let why = merge_note(&asked).map_or_else(String::new, |(_, why)| why);
                return self.left_approved(&why, cx);
            }
        };
        self.pr.acting = None;
        // GitHub words the commit: boxes left filled in the actions panel are not this merge's.
        self.pr.merge_filled = None;
        self.pr.delete_branch = false;
        if let Err(why) = self.pull_action(action, window, cx) {
            return self.left_approved(&why, cx);
        }
        true
    }

    /// Says `why` the pull request was approved and not merged.
    fn left_approved(&mut self, why: &str, cx: &mut Context<Self>) -> bool {
        self.pr.acting = None;
        let said = format!("approved, but not merged: {why}");
        self.pr.sync_error = Some(said.clone());
        cx.emit(super::ChangeSaid(said));
        cx.notify();
        true
    }

    /// Marks each generated, vendored, and lock file not viewed yet as viewed.
    pub fn view_generated(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let generated = (self.files.iter())
            .filter(|f| f.generated)
            .map(|f| f.path.clone());
        self.view_files(generated.collect(), "generated file", cx)
    }

    /// Marks each file the file list shows and not viewed yet as viewed.
    pub fn view_listed(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let listed = self.listed(cx);
        let listed = (listed.into_iter()).map(|i| self.files[i].path.clone());
        self.view_files(listed.collect(), "listed file", cx)
    }

    /// Marks those of `paths` not viewed yet as viewed, here and then on GitHub one after another.
    /// The ones GitHub does not take go back to how they were, and the error is shown. `what`
    /// names them, for when there is none.
    fn view_files(
        &mut self,
        paths: Vec<PathBuf>,
        what: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let left = paths.into_iter().filter(|path| {
            let viewed = self.viewed(path);
            !matches!(viewed, None | Some(Viewed::Viewed))
        });
        let left: Vec<PathBuf> = left.collect();
        if left.is_empty() {
            return Err(format!("no {what} is left to view"));
        }
        let done = format!("marked {} viewed", counted(left.len(), what));
        if self.local() {
            for path in &left {
                self.set_viewed(path, true, cx)?;
            }
            self.say_done(done, cx);
            return Ok(());
        }
        let pull = self.pull.as_mut().ok_or("not a pull request")?;
        let mut was = HashMap::new();
        for file in &mut pull.files {
            if left.iter().any(|path| *path == Path::new(&file.path)) {
                was.insert(file.path.clone(), file.viewed);
                file.viewed = Viewed::Viewed;
            }
        }
        // In the order of the files.
        let paths: Vec<String> = left.iter().map(|p| p.display().to_string()).collect();
        let (id, number) = (pull.id.clone(), pull.number);
        let head = Some(pull.head_oid.clone()).filter(|head| !head.is_empty());
        for path in &paths {
            self.forget_waiting_mark(path, cx);
        }
        self.pr.sync_error = None;
        cx.notify();
        let (connect, writing) = writer(&self.pr.writes, self.host(), cx);
        let (sending, order) = (paths.clone(), paths);
        let sent = crate::busy::spawn("Saving the viewed marks...", cx, async move {
            send_all(connect, |client| {
                client.view_all(&id, &sending, head.as_deref())
            })
        });
        cx.spawn(async move |this, cx| {
            let (sent, error) = sent.await;
            // The writes are done: a refresh held for them can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update(cx, |this, cx| {
                for path in &sent {
                    was.remove(path);
                }
                let mut count = sent.len();
                let error = error.filter(|error| {
                    for path in &order {
                        let write = Write::Viewed {
                            path: path.clone(),
                            viewed: true,
                        };
                        if was.contains_key(path) && this.wait(error, write, cx).is_some() {
                            was.remove(path);
                            count += 1;
                        }
                    }
                    !was.is_empty()
                });
                let files = this.pull.iter_mut().flat_map(|pull| &mut pull.files);
                for file in files.filter(|f| f.viewed == Viewed::Viewed) {
                    if let Some(was) = was.get(&file.path) {
                        file.viewed = *was;
                    }
                }
                if count > 0 {
                    let did = Did::ViewedFiles { number, count };
                    cx.emit(UserDid { path: None, did });
                }
                match error {
                    Some(error) => {
                        let left = counted(was.len(), "file");
                        this.pr.sync_error = Some(format!("could not mark {left} viewed: {error}"));
                    }
                    None => this.say_done(done, cx),
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// The unresolved threads on lines the pull request has changed since, by index.
    pub(super) fn outdated_open(&self) -> Vec<usize> {
        let threads = self.pull.iter().flat_map(|pull| &pull.threads);
        (threads.enumerate())
            .filter(|(_, thread)| thread.outdated && !thread.resolved)
            .map(|(i, _)| i)
            .collect()
    }

    /// Resolves the unresolved outdated threads, here and then on GitHub. The ones GitHub does
    /// not take are unresolved again, and the error is shown.
    pub fn resolve_outdated(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let outdated = self.outdated_open();
        let pull = self.pull.as_mut().ok_or("not a pull request")?;
        if outdated.is_empty() {
            return Err("no outdated thread is unresolved".into());
        }
        let mut ids = Vec::new();
        for i in outdated {
            pull.threads[i].resolved = true;
            ids.push(pull.threads[i].id.clone());
        }
        let number = pull.number;
        for id in &ids {
            self.pr.expanded.remove(id);
        }
        self.lay_out();
        self.pr.sync_error = None;
        cx.notify();
        let (connect, writing) = writer(&self.pr.writes, self.host(), cx);
        let threads = ids.clone();
        let sent = crate::busy::spawn("Saving the threads...", cx, async move {
            send_all(connect, |client| client.resolve_all(&threads))
        });
        cx.spawn(async move |this, cx| {
            let (sent, error) = sent.await;
            // The writes are done: a refresh held for them can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update(cx, |this, cx| {
                ids.retain(|id| !sent.contains(id));
                let threads = this.pull.iter_mut().flat_map(|pull| &mut pull.threads);
                for thread in threads.filter(|t| ids.contains(&t.id)) {
                    thread.resolved = false;
                }
                this.lay_out();
                let count = sent.len();
                if count > 0 {
                    let did = Did::ResolvedOutdated { number, count };
                    cx.emit(UserDid { path: None, did });
                }
                match error {
                    Some(error) => {
                        let left = counted(ids.len(), "thread");
                        this.pr.sync_error = Some(format!("could not resolve {left}: {error}"));
                    }
                    None => {
                        let threads = counted(count, "outdated thread");
                        this.say_done(format!("resolved {threads}"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }
}
