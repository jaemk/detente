//! What can be done with a pull request as a whole (REVIEW-1): merging it, closing or reopening
//! it, marking a draft ready for review, reverting it, restoring its branch, its merge queue,
//! requesting a review again, checking its branch out in
//! the work tree (REVIEW-8), and resolving its conflicts there (REVIEW-10).

use std::time::Duration;

use detente_core::branches::Switched;
use detente_core::git::Repo;
use detente_core::github::{
    About, AutoMerge, Check, Failure, MergeMessage, MergeMethod, MergeState, Merging, PullLook,
    PullRequest, PullState, UpdateMethod,
};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::checkbox::Checkbox;
use gpui::component::input::{Input, Textarea};
use gpui::component::{ActiveTheme, Disableable, Icon, Selectable, Sizable, h_flex, v_flex};
use gpui::{AnyElement, App, Context, PromptLevel, Window, div, prelude::*, px};

use super::DiffView;
use crate::chrome::Answers as _;

/// A change to a pull request on GitHub, from its actions panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullAction {
    Merge(MergeMethod),
    Close,
    Reopen,
    Ready,
    /// Brings the head branch up to date with the base on GitHub.
    UpdateBranch(UpdateMethod),
    /// Has GitHub merge it once its requirements are met.
    AutoMerge(MergeMethod),
    DisableAutoMerge,
    /// Makes it a draft again.
    Draft,
    /// Starts the failed jobs of its GitHub Actions runs again.
    RerunFailed,
    /// Opens a pull request taking back what the merged one changed.
    Revert,
    /// Makes its deleted head branch again.
    RestoreBranch,
    /// Deletes the head branch of a merged pull request.
    DeleteBranch,
    Enqueue,
    Dequeue,
}

/// How long until GitHub is asked again whether it has merged a stack, and how many times.
const STACK_WAIT: Duration = Duration::from_secs(2);
const STACK_TRIES: usize = 45;

/// The workflow runs of `checks` that failed, each once.
pub(super) fn failed_runs(checks: &[Check]) -> Vec<u64> {
    let failed = ["failure", "cancelled", "timed_out", "startup_failure"];
    let mut runs: Vec<u64> = (checks.iter())
        .filter(|check| failed.contains(&check.state.as_str()))
        .filter_map(|check| check.run)
        .collect();
    runs.sort_unstable();
    runs.dedup();
    runs
}

impl PullAction {
    /// Whether a commit message written for the merge has no use after it.
    fn settles_merge(self) -> bool {
        use PullAction::{AutoMerge, Close, Enqueue, Merge};
        matches!(self, Merge(_) | AutoMerge(_) | Enqueue | Close)
    }

    /// What it did, after "the pull request was".
    fn done(self) -> &'static str {
        match self {
            PullAction::Merge(MergeMethod::Merge) => "merged with a merge commit",
            PullAction::Merge(MergeMethod::Squash) => "squashed and merged",
            PullAction::Merge(MergeMethod::Rebase) => "rebased and merged",
            PullAction::Close => "closed",
            PullAction::Reopen => "reopened",
            PullAction::Ready => "marked ready for review",
            PullAction::UpdateBranch(UpdateMethod::Merge) => "brought up to date with its base",
            PullAction::UpdateBranch(UpdateMethod::Rebase) => "rebased onto its base",
            PullAction::AutoMerge(_) => "set to merge when it is ready",
            PullAction::DisableAutoMerge => "taken off auto-merge",
            PullAction::Draft => "converted to a draft",
            PullAction::RerunFailed => "asked to run its failed checks again",
            PullAction::Revert => "reverted",
            PullAction::RestoreBranch => "given its branch back",
            PullAction::DeleteBranch => "left without its branch",
            PullAction::Enqueue => "added to the merge queue",
            PullAction::Dequeue => "taken out of the merge queue",
        }
    }

    /// What it is doing to a pull request opened into `base`, with `merged` what a merge takes,
    /// and into which branch.
    fn doing(self, merged: (&str, &str), base: &str) -> String {
        match self {
            PullAction::Merge(method) => merging(method, merged),
            PullAction::Close => "Closing".into(),
            PullAction::Reopen => "Reopening".into(),
            PullAction::Ready => "Marking it ready for review".into(),
            PullAction::UpdateBranch(UpdateMethod::Merge) => {
                format!("Merging {base} into the branch")
            }
            PullAction::UpdateBranch(UpdateMethod::Rebase) => {
                format!("Rebasing the branch onto {base}")
            }
            PullAction::AutoMerge(_) => "Turning on auto-merge".into(),
            PullAction::DisableAutoMerge => "Turning off auto-merge".into(),
            PullAction::Draft => "Converting it to a draft".into(),
            PullAction::RerunFailed => "Running the failed checks again".into(),
            PullAction::Revert => "Opening a pull request that reverts it".into(),
            PullAction::RestoreBranch => "Restoring the branch".into(),
            PullAction::DeleteBranch => "Deleting the branch".into(),
            PullAction::Enqueue => "Adding it to the merge queue".into(),
            PullAction::Dequeue => "Taking it out of the merge queue".into(),
        }
    }

    /// Shows on `pull` what it did, until it is read again.
    fn show_done(self, pull: &mut PullRequest) {
        match self {
            PullAction::Merge(_) => pull.state = PullState::Merged,
            PullAction::Close => pull.state = PullState::Closed,
            PullAction::Reopen => pull.state = PullState::Open,
            PullAction::Ready => pull.draft = false,
            PullAction::Draft => pull.draft = true,
            PullAction::AutoMerge(method) => {
                let by = pull.viewer.as_ref().map(|viewer| viewer.login.clone());
                pull.auto_merge = Some(AutoMerge { method, by });
            }
            PullAction::DisableAutoMerge => pull.auto_merge = None,
            PullAction::DeleteBranch => pull.head_ref_id = None,
            _ => {}
        }
    }

    /// Whether `look` at the pull request shows that this was done.
    fn is_done(self, look: &PullLook) -> bool {
        match self {
            PullAction::Merge(_) => look.state == PullState::Merged,
            PullAction::Close => look.state == PullState::Closed,
            PullAction::Reopen => look.state == PullState::Open,
            PullAction::Ready => !look.draft,
            PullAction::Draft => look.draft,
            PullAction::RestoreBranch => !look.head_ref_gone,
            PullAction::DeleteBranch => look.head_ref_gone,
            _ => false,
        }
    }

    /// What it does, after "could not".
    pub(super) fn verb(self) -> &'static str {
        match self {
            PullAction::Merge(_) => "merge",
            PullAction::Close => "close",
            PullAction::Reopen => "reopen",
            PullAction::Ready => "mark it ready for review",
            PullAction::UpdateBranch(UpdateMethod::Merge) => "update the branch",
            PullAction::UpdateBranch(UpdateMethod::Rebase) => "rebase the branch",
            PullAction::AutoMerge(_) => "turn on auto-merge",
            PullAction::DisableAutoMerge => "turn off auto-merge",
            PullAction::Draft => "convert it to a draft",
            PullAction::RerunFailed => "run the failed checks again",
            PullAction::Revert => "revert it",
            PullAction::RestoreBranch => "restore the branch",
            PullAction::DeleteBranch => "delete the branch",
            PullAction::Enqueue => "add it to the merge queue",
            PullAction::Dequeue => "take it out of the merge queue",
        }
    }
}

/// The label of a merge by `method`.
pub(super) fn merge_label(method: MergeMethod) -> &'static str {
    match method {
        MergeMethod::Merge => "Merge commit",
        MergeMethod::Squash => "Squash and merge",
        MergeMethod::Rebase => "Rebase and merge",
    }
}

/// The button merging `count` commits by `method`; `count` is 0 when it is not known.
pub(super) fn merge_button(method: MergeMethod, count: usize) -> String {
    let commits = crate::activity::counted(count, "commit");
    match method {
        _ if count == 0 => merge_label(method).to_owned(),
        MergeMethod::Merge => format!("Merge {commits}"),
        MergeMethod::Squash => format!("Squash {commits} and merge"),
        MergeMethod::Rebase => format!("Rebase {commits} and merge"),
    }
}

/// `count` commits, or `it` when that is 0, as not known.
pub(super) fn commits_or_it(count: usize) -> String {
    match count {
        0 => "it".to_owned(),
        count => crate::activity::counted(count, "commit"),
    }
}

/// What merging `what` into `base` by `method` does ([`DiffView::merged_what`]).
pub(super) fn merges(method: MergeMethod, (what, base): (&str, &str)) -> String {
    match method {
        MergeMethod::Merge => format!("merge {what} into {base}"),
        MergeMethod::Squash => format!("squash {what} into {base}"),
        MergeMethod::Rebase => format!("rebase {what} onto {base}"),
    }
}

/// [`merges`] while it is under way.
pub(super) fn merging(method: MergeMethod, (what, base): (&str, &str)) -> String {
    match method {
        MergeMethod::Merge => format!("Merging {what} into {base}"),
        MergeMethod::Squash => format!("Squashing {what} into {base}"),
        MergeMethod::Rebase => format!("Rebasing {what} onto {base}"),
    }
}

/// What GitHub says of merging `pull` when something stands in the way: a word for the header
/// (`None` when it can be merged anyway) and why. A draft is blocked by being one, which its state
/// says.
pub(super) fn merge_note(pull: &PullRequest) -> Option<(Option<&'static str>, String)> {
    let base = &pull.base_ref;
    Some(match pull.merge_state? {
        MergeState::Conflicts => (
            Some("conflicts"),
            format!("It conflicts with {base}: resolve the conflicts to merge it."),
        ),
        MergeState::Behind => (
            Some("behind"),
            format!("The branch must have {base}'s latest commits before it can be merged."),
        ),
        MergeState::Blocked if pull.draft => return None,
        MergeState::Blocked => (
            Some("blocked"),
            match pull.missing() {
                missing if missing.is_empty() => {
                    "Merging is blocked: a required review or check is missing, or a rule forbids \
                     it."
                    .into()
                }
                missing => format!("Merging is blocked: {}.", missing.join("; ")),
            },
        ),
        MergeState::Unstable => (
            None,
            "Checks that are not required failed or have not finished.".into(),
        ),
        MergeState::Unknown => (
            None,
            "GitHub is working out whether it can be merged.".into(),
        ),
        MergeState::Clean => return None,
    })
}

/// How a part of what merging turns on stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stands {
    Good,
    Waits,
    Bad,
}

/// What merging `pull`, an open one, turns on, in a few words each: its reviews, its checks, and
/// its base.
fn stands(pull: &PullRequest) -> Vec<(Stands, String)> {
    let approved = pull.reviewers.iter().filter(|r| r.approves()).count();
    let against: Vec<&str> = (pull.reviewers.iter())
        .filter(|r| r.against())
        .map(|r| r.name.split(" (").next().unwrap_or_default())
        .collect();
    let wanted = pull.rules.approvals as usize;
    let reviews = match against[..] {
        [name] => Some((Stands::Bad, format!("{name} requested changes"))),
        [_, ..] => Some((
            Stands::Bad,
            format!("{} reviewers requested changes", against.len()),
        )),
        [] if approved < wanted => {
            Some((Stands::Waits, format!("{approved} of {wanted} approvals")))
        }
        [] if approved == 1 => Some((Stands::Good, "1 approval".into())),
        [] if approved > 0 => Some((Stands::Good, format!("{approved} approvals"))),
        [] if pull.reviewers.iter().any(|r| r.state.is_none()) => {
            Some((Stands::Waits, "review requested".into()))
        }
        [] => None,
    };
    let mut ranks = [0; 3];
    for check in &pull.checks {
        ranks[super::conversation::check_rank(&check.state)] += 1;
    }
    let of = match pull.checks.len() {
        1 => "1 check".to_owned(),
        all => format!("{all} checks"),
    };
    let checks = match ranks {
        [0, 0, 0] => None,
        [0, 0, _] => Some((Stands::Good, format!("{of} passed"))),
        [0, running, _] => Some((Stands::Waits, format!("{running} of {of} to finish"))),
        [failed, _, _] => Some((Stands::Bad, format!("{failed} of {of} failed"))),
    };
    let base = &pull.base_ref;
    let base = pull.merge_state.map(|state| match state {
        MergeState::Conflicts => (Stands::Bad, format!("conflicts with {base}")),
        MergeState::Behind => (Stands::Waits, format!("behind {base}")),
        MergeState::Unknown => (Stands::Waits, "looking for conflicts".into()),
        _ => (Stands::Good, format!("no conflicts with {base}")),
    });
    [reviews, checks, base].into_iter().flatten().collect()
}

/// Buttons in a row named `name`; none without any.
fn row(name: &'static str, buttons: Vec<AnyElement>, muted: gpui::Hsla) -> Option<AnyElement> {
    (!buttons.is_empty()).then(|| {
        h_flex()
            .debug_selector(move || format!("actions-{name}"))
            .items_start()
            .gap_2()
            .child(
                // As high as a button, so that the name is beside the first line of them.
                h_flex()
                    .flex_none()
                    .w(px(84.))
                    .h_6()
                    .text_xs()
                    .text_color(muted)
                    .child(name),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .children(buttons),
            )
            .into_any_element()
    })
}

/// What GitHub will do on its own with `pull`, when auto-merge is on.
fn auto_merge_note(pull: &PullRequest) -> Option<String> {
    let auto = pull
        .auto_merge
        .as_ref()
        .filter(|_| pull.state == PullState::Open)?;
    let how = match auto.method {
        MergeMethod::Merge => "merge",
        MergeMethod::Squash => "squash and merge",
        MergeMethod::Rebase => "rebase and merge",
    };
    let by = auto.by.as_ref();
    let by = by.map_or_else(String::new, |by| format!(" (turned on by {by})"));
    Some(format!(
        "Auto-merge is on{by}: GitHub will {how} it when its requirements are met."
    ))
}

/// Whether `pull`'s branch is behind its base, and has no conflicts to resolve first.
fn can_update_branch(pull: &PullRequest) -> bool {
    pull.state == PullState::Open
        && pull.merge_state != Some(MergeState::Conflicts)
        && (pull.can_update_branch || pull.merge_state == Some(MergeState::Behind))
}

/// Whether merging `pull` waits on something that auto-merge can wait for.
pub(super) fn can_merge_when_ready(pull: &PullRequest) -> bool {
    pull.state == PullState::Open
        && !pull.draft
        && pull.can_enable_auto_merge
        && matches!(
            pull.merge_state,
            Some(MergeState::Blocked | MergeState::Behind)
        )
}

/// The branch `pull` is checked out as: its head branch's name, after the owner of the fork it
/// is from when it is from one.
pub fn checkout_branch(pull: &PullRequest) -> String {
    match &pull.head_repository {
        Some(head) if !pull.own_branch() => {
            let owner = head.split('/').next().unwrap_or(head);
            format!("{owner}/{}", pull.head_ref)
        }
        _ => pull.head_ref.clone(),
    }
}

/// What became of checking out the pull request's branch.
enum Reached<T> {
    Done(T),
    /// It is not checked out: that leaves this many commits, up to this one, on no branch.
    Leaves(String, usize),
}

/// Does `work`, which checks out `head`, unless that leaves commits on no branch other than those
/// up to `known`.
fn unless_left<T>(
    repo: &Repo,
    head: &str,
    known: Option<String>,
    work: impl FnOnce() -> Result<T, String>,
) -> Result<Reached<T>, String> {
    match repo
        .leaves(head)
        .filter(|(at, _)| Some(at) != known.as_ref())
    {
        Some((at, count)) => Ok(Reached::Leaves(at, count)),
        None => work().map(Reached::Done),
    }
}

/// Asks whether to leave the `count` commits up to `at` on no branch by checking out `branch`,
/// then does `go`, told that they are known.
fn ask_to_leave(
    branch: &str,
    (at, count): (String, usize),
    go: impl FnOnce(&mut DiffView, String, &mut Window, &mut Context<DiffView>) -> Result<(), String>
    + 'static,
    window: &mut Window,
    cx: &mut Context<DiffView>,
) {
    let (title, detail) = crate::branches::leave_question(count, branch);
    let them = if count == 1 { "it" } else { "them" };
    let detail = format!(
        "{detail} Cancel and make a branch at {} first to keep {them}.",
        crate::short_rev(&at)
    );
    let answers = ["Leave", "Cancel"];
    let answer = window.prompt(PromptLevel::Warning, &title, Some(&detail), &answers, cx);
    cx.spawn_in(window, async move |this, cx| {
        if answer.await == Ok(0) {
            let _ = this.update_in(cx, |this, window, cx| {
                let result = go(this, at, window, cx);
                this.report(result, cx);
            });
        }
    })
    .detach();
}

/// Asks whether to stash the changes in the way of checking out `branch`, then does. `known` as
/// for [`unless_left`].
fn ask_to_stash(
    branch: &str,
    known: Option<String>,
    window: &mut Window,
    cx: &mut Context<DiffView>,
) {
    let title = format!("Stash your changes and switch to {branch}?");
    let detail = Some(crate::branches::SWITCH_LOSES);
    let answers = ["Stash and Switch", "Cancel"];
    let answer = window.prompt(PromptLevel::Warning, &title, detail, &answers, cx);
    cx.spawn_in(window, async move |this, cx| {
        if answer.await == Ok(0) {
            let _ = this.update_in(cx, |this, window, cx| {
                let result = this.check_out_after(true, known, window, cx);
                this.report(result, cx);
            });
        }
    })
    .detach();
}

impl DiffView {
    /// Opens the pull request's actions panel under its header, in place of the box submitting
    /// the review, or closes it.
    pub fn show_actions(&mut self, open: bool, cx: &mut Context<Self>) {
        self.pr.actions_open = open;
        self.pr.merging = None;
        self.drop_unedited_merge(cx);
        self.pr.closing = false;
        self.pr.reverting = false;
        self.deleting_branch = false;
        self.pr.rebasing_branch = false;
        self.pr.rebasing = None;
        if open {
            self.pr.finishing = false;
            self.pr.discarding = false;
            self.read_unpushed(cx);
        }
        cx.notify();
    }

    /// Reads off the UI thread how many commits the pull request's branch here has that
    /// GitHub's lacks.
    fn read_unpushed(&mut self, cx: &mut Context<Self>) {
        let Some(pull) = &self.pull else {
            return;
        };
        let (branch, head) = (checkout_branch(pull), pull.head_oid.clone());
        let (repo, of) = (self.repo.clone(), head.clone());
        let read = cx.background_spawn(async move { repo.unpushed(&branch, &of) });
        cx.spawn(async move |this, cx| {
            let unpushed = read.await;
            let _ = this.update(cx, |this, cx| {
                // Of the head shown since, when it was read again.
                if this.pull.as_ref().is_some_and(|p| p.head_oid == head) {
                    this.pr.unpushed = unpushed;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Merges the pull request's base into its branch in the work tree
    /// (`Repo::merge_pull_base`) off the UI thread, then asks the window to show the conflicts
    /// it stopped for. Without any, the notice says it is merged and has to be pushed.
    pub fn resolve_conflicts(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.resolve_leaving(None, window, cx)
    }

    /// [`Self::resolve_conflicts`], with `known` as for [`unless_left`].
    fn resolve_leaving(
        &mut self,
        known: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let pull = self.pull.clone().ok_or("not a pull request")?;
        if pull.state != PullState::Open {
            return Err("the pull request is not open".into());
        }
        let branch = checkout_branch(&pull);
        let base = pull.base_ref.clone();
        let doing = self.begin(format!("Merging {base} into {branch} here..."), cx)?;
        let (repo, into) = (self.repo.clone(), branch.clone());
        let merged = crate::busy::transfer(doing, cx, async move {
            unless_left(&repo, &pull.head_oid, known, || {
                repo.merge_pull_base(&into, &pull)
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let merged = merged.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pr.acting = None;
                match merged {
                    Ok(Reached::Leaves(at, count)) => {
                        let go =
                            |this: &mut Self, at, window: &mut Window, cx: &mut Context<Self>| {
                                this.resolve_leaving(Some(at), window, cx)
                            };
                        ask_to_leave(&branch, (at, count), go, window, cx)
                    }
                    Ok(Reached::Done(true)) => {
                        this.pr.actions_open = false;
                        this.notice = Some(format!(
                            "merging {base} into {branch}: resolve the conflicts and continue, \
                             then push it from Actions"
                        ));
                        cx.emit(super::ShowConflicts);
                    }
                    Ok(Reached::Done(false)) => {
                        this.notice = Some(format!(
                            "{branch} has {base} merged, with no conflicts left"
                        ));
                        this.read_unpushed(cx);
                    }
                    Err(error) => this.pr.sync_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Pushes the pull request's branch here to GitHub (`Repo::push_pull`) off the UI thread,
    /// then reads the pull request again.
    pub fn push_pull(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let pull = self.pull.clone().ok_or("not a pull request")?;
        let branch = checkout_branch(&pull);
        let pushing = self.begin(format!("Pushing {branch}..."), cx)?;
        let (repo, from) = (self.repo.clone(), branch.clone());
        let pushed =
            crate::busy::transfer(pushing, cx, async move { repo.push_pull(&from, &pull) });
        cx.spawn_in(window, async move |this, cx| {
            let pushed = pushed.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pr.acting = None;
                match pushed {
                    Ok(()) => {
                        this.pr.actions_open = false;
                        this.pr.unpushed = None;
                        this.read_again(window, cx);
                        // After the refresh, which clears the notice.
                        this.say_done(format!("pushed {branch}"), cx);
                    }
                    Err(error) => this.pr.sync_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Asks to confirm merging by `method` (its button then merges), with its commit's title
    /// and message to edit, or stops asking with `None`.
    pub fn ask_merge(
        &mut self,
        method: Option<MergeMethod>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pr.merging = method;
        cx.notify();
        let Some(method) = method else {
            return self.drop_unedited_merge(cx);
        };
        // What was edited for this method stays, as after a merge GitHub refused.
        let filled = self.pr.merge_filled.as_ref();
        if filled.is_some_and(|(of, _)| *of == method) && self.merge_edited(cx) {
            return;
        }
        let message = self.pull.as_ref().and_then(|p| p.message_for(method));
        self.pr.merge_filled = message.cloned().map(|message| {
            (self.pr.merge_title).update(cx, |input, cx| {
                input.set_value(message.headline, window, cx);
            });
            (self.pr.merge_body).update(cx, |input, cx| {
                input.set_value(message.body, window, cx);
            });
            // As the boxes hold them, to tell an edit from how they are shown.
            (method, self.merge_written(cx))
        });
    }

    /// Forgets what the merge was asked with, but for a message that was edited: that is there
    /// again when it is asked for next.
    fn drop_unedited_merge(&mut self, cx: &App) {
        if !self.merge_edited(cx) {
            self.pr.merge_filled = None;
            self.pr.delete_branch = false;
        }
    }

    /// The commit title and message as the boxes hold them.
    fn merge_written(&self, cx: &App) -> MergeMessage {
        MergeMessage {
            headline: self.pr.merge_title.read(cx).value().to_string(),
            body: self.pr.merge_body.read(cx).value().to_string(),
        }
    }

    /// Whether the commit title or message was edited and not sent.
    pub(super) fn merge_edited(&self, cx: &App) -> bool {
        let filled = self.pr.merge_filled.as_ref();
        filled.is_some_and(|(_, filled)| *filled != self.merge_written(cx))
    }

    /// Does `action` to the pull request on GitHub, as the user, then reads it again. When
    /// GitHub refuses, the error is shown. A merge expects the head shown, so it fails if the
    /// branch has moved since.
    pub fn pull_action(
        &mut self,
        action: PullAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        let runs = failed_runs(&pull.checks);
        let failed = runs.len();
        if action == PullAction::RerunFailed && runs.is_empty() {
            return Err("no failed check can be run again".into());
        }
        let about = self.about_pull(cx).cloned();
        let has = |what: fn(&About) -> bool| about.as_ref().is_some_and(what);
        let allowed = match (action, pull.state) {
            (PullAction::Revert, PullState::Merged) => has(|a| a.can_revert),
            (PullAction::RestoreBranch, PullState::Merged | PullState::Closed) => {
                has(|a| a.deleted.is_some())
            }
            (PullAction::DeleteBranch, PullState::Merged) => pull.head_ref_id.is_some(),
            (PullAction::Enqueue, PullState::Open) => {
                !pull.draft && has(|a| a.has_queue && a.queued.is_none())
            }
            (PullAction::Dequeue, PullState::Open) => has(|a| a.queued.is_some()),
            (PullAction::RerunFailed, _) => true,
            (PullAction::Merge(_), PullState::Open) => !pull.draft,
            (PullAction::Close, PullState::Open) => true,
            (PullAction::Reopen, PullState::Closed) => true,
            (PullAction::Ready, PullState::Open) => pull.draft,
            (PullAction::UpdateBranch(_), PullState::Open) if can_update_branch(pull) => true,
            (PullAction::UpdateBranch(_), PullState::Open) => {
                return Err("the branch cannot be updated".into());
            }
            (PullAction::AutoMerge(_), PullState::Open) if can_merge_when_ready(pull) => true,
            (PullAction::AutoMerge(_), PullState::Open) => {
                return Err("auto-merge cannot be turned on".into());
            }
            (PullAction::DisableAutoMerge, PullState::Open)
                if pull.auto_merge.is_some() && pull.can_disable_auto_merge =>
            {
                true
            }
            (PullAction::DisableAutoMerge, PullState::Open) => {
                return Err("auto-merge cannot be turned off".into());
            }
            (PullAction::Draft, PullState::Open) => !pull.draft,
            _ => false,
        };
        if !allowed {
            let state = match (pull.state, pull.draft) {
                (PullState::Open, true) => "a draft",
                (PullState::Open, false) => "open",
                (PullState::Merged, _) => "merged",
                (PullState::Closed, _) => "closed",
            };
            return Err(format!("the pull request is {state}"));
        }
        let (id, head) = (pull.id.clone(), pull.head_oid.clone());
        let message = match action {
            PullAction::Merge(method) | PullAction::AutoMerge(method) => (self.pr.merge_filled)
                .as_ref()
                .filter(|(of, _)| *of == method)
                .map(|_| self.merge_written(cx)),
            _ => None,
        };
        if message
            .as_ref()
            .is_some_and(|m| m.headline.trim().is_empty())
        {
            return Err("the commit title is empty".into());
        }
        let merge = matches!(action, PullAction::Merge(_));
        let delete = pull.head_ref_id.clone();
        let branch = delete.clone();
        let stays = self.pr.stack.keeps_branch();
        let delete = delete.filter(|_| merge && self.pr.delete_branch && !stays);
        let (of, base) = (pull.head_ref.clone(), pull.base_ref.clone());
        let repository = pull.repository.clone();
        // A merge GitHub makes later deletes no branch.
        let kept_later = matches!(action, PullAction::AutoMerge(_)) && self.pr.delete_branch;
        let deleting = delete.is_some();
        // One in a stack on GitHub is merged, or queued, with those below it.
        let stacked = self.pr.stack.place.is_some();
        let below = super::stack::numbers(self.pr.stack.merges_with())
            .filter(|_| merge || action == PullAction::Enqueue);
        let with = below.map_or(String::new(), |below| format!(", with {below}"));
        let (number, timer) = (pull.number, cx.background_executor().clone());
        let deleted = about.and_then(|about| about.deleted);
        let pulls = format!("{}/pull", repository.url());
        let (what, into) = self.merged_what();
        let doing = match action.doing((&what, &into), &pull.base_ref) {
            // Which already names those below it.
            doing if merge => format!("{doing}..."),
            doing => format!("{doing}{with}..."),
        };
        let doing = self.begin(doing, cx)?;
        // From a box of the panel, which is not shown meanwhile.
        self.refocus(window, cx);
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let sent = crate::busy::change(doing, cx, async move {
            let mut client = connect.client()?;
            let mut opened = None;
            let mut moved = Vec::new();
            let mut merged = Merging::Merged;
            let attempt = async {
                match action {
                    PullAction::Revert => opened = Some(client.revert(&id)?),
                    PullAction::DeleteBranch => {
                        let branch = branch.ok_or("it has no branch to delete")?;
                        moved =
                            client.delete_merged_branch(&repository, &id, &branch, &of, &base)?;
                    }
                    PullAction::RestoreBranch => {
                        client.restore_branch(&deleted.ok_or("its branch was not deleted")?)?;
                    }
                    PullAction::Enqueue if stacked => {
                        client.merge_stacked(&repository, number, &head, None, None)?;
                    }
                    PullAction::Enqueue => client.enqueue(&id, &head)?,
                    PullAction::Dequeue => client.dequeue(&id)?,
                    PullAction::Merge(method) if stacked => {
                        let message = (message.as_ref()).map(|m| (&*m.headline, &*m.body));
                        let by = Some(method);
                        merged = client.merge_stacked(&repository, number, &head, by, message)?;
                        for _ in 0..STACK_TRIES {
                            let Merging::Pending(asked) = &merged else {
                                break;
                            };
                            timer.timer(STACK_WAIT).await;
                            // Only a refusal ends it: GitHub goes on merging whether or not it is
                            // asked how far it is.
                            let look = match client.merging(&repository, number, asked) {
                                Ok(now) => {
                                    merged = now;
                                    continue;
                                }
                                Err(error) => (client.pull_look(&repository, &id), error),
                            };
                            match look {
                                (Ok(look), _) if action.is_done(&look) => merged = Merging::Merged,
                                (_, error) if Failure::of(&error) == Failure::Refused => {
                                    return Err(error);
                                }
                                _ => {}
                            }
                        }
                    }
                    PullAction::Merge(method) => {
                        let message = (message.as_ref()).map(|m| (&*m.headline, &*m.body));
                        client.merge(&id, method, &head, message)?;
                    }
                    PullAction::Close => client.set_open(&id, false)?,
                    PullAction::Reopen => client.set_open(&id, true)?,
                    PullAction::Ready => client.ready_for_review(&id)?,
                    PullAction::UpdateBranch(by) => client.update_branch(&id, &head, by)?,
                    PullAction::AutoMerge(method) => {
                        let message = (message.as_ref()).map(|m| (&*m.headline, &*m.body));
                        client.enable_auto_merge(&id, method, &head, message)?;
                    }
                    PullAction::DisableAutoMerge => client.disable_auto_merge(&id)?,
                    PullAction::Draft => client.convert_to_draft(&id)?,
                    PullAction::RerunFailed => {
                        // One that is refused, as too old to run again, does not keep the rest.
                        let refused: Vec<String> = (runs.into_iter())
                            .filter_map(|run| client.rerun_failed_jobs(&repository, run).err())
                            .collect();
                        if let Some(why) = refused.first() {
                            return Err(match failed - refused.len() {
                                0 => why.clone(),
                                started => format!("{started} of {failed} runs started; {why}"),
                            });
                        }
                    }
                }
                Ok::<(), String>(())
            }
            .await;
            // When GitHub's answer was lost, what it shows says whether it was done.
            if let Err(error) = attempt {
                let unknown = Failure::of(&error) == Failure::Unknown;
                let look = match unknown {
                    true => client.pull_look(&repository, &id).ok(),
                    false => None,
                };
                match look {
                    Some(look) if action.is_done(&look) => {}
                    _ => return Err(error),
                }
            }
            // One not merged yet still needs its branch. The merge stands whether or not it goes.
            let delete = delete.filter(|_| merged == Merging::Merged);
            let kept = match delete {
                None => None,
                Some(branch) => match client
                    .delete_merged_branch(&repository, &id, &branch, &of, &base)
                    .map(|numbers| moved = numbers)
                {
                    Err(error) if Failure::of(&error) == Failure::Unknown => {
                        let gone = client.pull_look(&repository, &id).map(|l| l.head_ref_gone);
                        let may = format!("merged; its branch may have been deleted: {error}");
                        (gone != Ok(true)).then_some(may)
                    }
                    other => other
                        .err()
                        .map(|error| format!("merged; could not delete the branch: {error}")),
                },
            };
            Ok::<_, String>((kept, moved, opened, merged))
        });
        // What comes of it is said also when its tab is closed meanwhile.
        let kept = cx.entity();
        cx.spawn_in(window, async move |this, cx| {
            let _kept = kept;
            let result = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update_in(cx, |this, window, cx| {
                this.pr.acting = None;
                this.pr.merging = None;
                this.pr.closing = false;
                this.pr.reverting = false;
                this.deleting_branch = false;
                this.pr.rebasing_branch = false;
                match result {
                    Ok((kept, moved, opened, merged)) => {
                        // At once: reading it again takes a moment, and may be held.
                        if let Some(pull) = this.pull.as_mut()
                            && merged == Merging::Merged
                        {
                            action.show_done(pull);
                        }
                        this.pr.actions_open = false;
                        // Of a merge still to come it is what that is asked with.
                        if action.settles_merge() {
                            this.pr.merge_filled = None;
                            this.pr.delete_branch = false;
                        }
                        this.read_again(window, cx);
                        let done = match merged {
                            Merging::Merged => action.done(),
                            Merging::Queued => PullAction::Enqueue.done(),
                            Merging::Pending(_) => "taken by GitHub, which is still merging it",
                        };
                        let mut done = format!("the pull request was {done}{with}");
                        let moved = super::stack::listed(moved.into_iter());
                        let moved = moved.zip(this.pull.as_ref().map(|p| &p.base_ref));
                        let moved =
                            moved.map(|(moved, base)| format!("{moved} opened into {base}"));
                        let waits = deleting && merged != Merging::Merged;
                        let (deleting, kept_later) = (deleting && !waits, kept_later || waits);
                        // After the refresh, which clears the notice.
                        match kept {
                            Some(why) => this.notice = Some(why),
                            None if deleting => {
                                let and = match moved {
                                    Some(moved) => format!(", its branch deleted, and {moved}"),
                                    None => ", and its branch deleted".into(),
                                };
                                this.say_done(format!("{done}{and}"), cx)
                            }
                            None if kept_later => {
                                this.say_done(format!("{done}; its branch is not deleted"), cx)
                            }
                            None => match opened {
                                Some(number) => {
                                    this.say_done(format!("#{number} reverts it: opening it"), cx);
                                    let link = format!("{pulls}/{number}");
                                    let open = crate::links::FollowLink { link };
                                    window.dispatch_action(Box::new(open), cx);
                                }
                                None => {
                                    if let Some(moved) = moved {
                                        done.push_str(&format!(", and {moved}"));
                                    }
                                    this.say_done(done, cx)
                                }
                            },
                        }
                    }
                    Err(error) => {
                        // What it is of may not be as shown: pushed to or merged meanwhile, or
                        // some of it done.
                        this.read_again(window, cx);
                        let may = format!("the pull request may have been {}", action.done());
                        this.say_failed(action.verb(), &may, &error);
                    }
                }
                if let Some(said) = this.pr.sync_error.clone().or(this.notice.clone()) {
                    cx.emit(super::ChangeSaid(said));
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Switches the work tree to the pull request's branch at its head ([`checkout_branch`],
    /// `Repo::check_out_pull`), off the UI thread; the notice says what was done, or the error why
    /// not. When that would lose changes, it offers to stash them first.
    pub fn check_out_pull(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.check_out_after(false, None, window, cx)
    }

    /// [`Self::check_out_pull`], with `stash` once the changes in the work tree are set aside.
    /// `known` as for [`unless_left`].
    fn check_out_after(
        &mut self,
        stash: bool,
        known: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let pull = self.pull.clone().ok_or("not a pull request")?;
        let branch = checkout_branch(&pull);
        let doing = self.begin(format!("Checking out {branch}..."), cx)?;
        let (repo, to) = (self.repo.clone(), branch.clone());
        let left = known.clone();
        let done = crate::busy::transfer(doing, cx, async move {
            unless_left(&repo, &pull.head_oid, left, || {
                if stash {
                    repo.stash(&format!("before switching to {to}"))?;
                }
                repo.check_out_pull(&to, &pull)
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = done.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pr.acting = None;
                match done {
                    Ok(Reached::Leaves(at, count)) => {
                        let go = move |this: &mut Self,
                                       at,
                                       window: &mut Window,
                                       cx: &mut Context<Self>| {
                            this.check_out_after(stash, Some(at), window, cx)
                        };
                        ask_to_leave(&branch, (at, count), go, window, cx)
                    }
                    Ok(Reached::Done(Switched::Done(what))) => {
                        this.pr.actions_open = false;
                        this.say_done(what, cx);
                    }
                    Ok(Reached::Done(Switched::WouldLose)) => {
                        ask_to_stash(&branch, known, window, cx)
                    }
                    Ok(Reached::Done(Switched::InFolder(folder))) => {
                        let folder = crate::start::home_relative(&folder);
                        let said =
                            format!("could not check out: {branch} is checked out in {folder}");
                        this.pr.sync_error = Some(said)
                    }
                    Err(error) => {
                        this.pr.sync_error = Some(format!("could not check out: {error}"))
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Checks the pull request's branch out in a folder of its own beside the repository's
    /// (`Repo::check_out_pull_beside`), off the UI thread, and shows that in a window.
    pub fn check_out_beside(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let pull = self.pull.clone().ok_or("not a pull request")?;
        let branch = checkout_branch(&pull);
        let doing = self.begin(format!("Checking out {branch} in a new folder..."), cx)?;
        let repo = self.repo.clone();
        let done = crate::busy::transfer(doing, cx, async move {
            repo.check_out_pull_beside(&branch, &pull)
        });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let folder = this.update(cx, |this, cx| {
                this.pr.acting = None;
                cx.notify();
                match done {
                    Ok((folder, said)) => {
                        this.pr.actions_open = false;
                        this.say_done(said, cx);
                        Some(folder)
                    }
                    Err(error) => {
                        this.pr.sync_error = Some(format!("could not check out: {error}"));
                        None
                    }
                }
            });
            let Ok(Some(folder)) = folder else {
                return;
            };
            let shown = cx.update(|cx| crate::start::show_folder(folder, cx));
            if let Err(error) = shown.await {
                let _ = this.update(cx, |this, cx| {
                    this.pr.sync_error = Some(format!("could not open the folder: {error}"));
                    cx.notify();
                });
            }
        })
        .detach();
        Ok(())
    }

    /// Requests the review of the reviewer with user node id `user` again, as the user. Once
    /// GitHub has it, they show as requested; when GitHub refuses, the error is shown.
    pub fn request_review(&mut self, user: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        if !pull
            .reviewers
            .iter()
            .any(|r| r.user_id.as_deref() == Some(user))
        {
            return Err(format!("no reviewer {user}"));
        }
        let id = pull.id.clone();
        self.pr.sync_error = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let (user, sent_user) = (user.to_owned(), user.to_owned());
        let sent = crate::busy::spawn("Requesting a review...", cx, async move {
            connect.client()?.request_review(&id, &sent_user)
        });
        cx.spawn(async move |this, cx| {
            let result = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        let reviewers = this.pull.as_mut().map(|p| &mut p.reviewers);
                        for reviewer in reviewers.into_iter().flatten() {
                            if reviewer.user_id.as_deref() == Some(user.as_str()) {
                                reviewer.still_against = reviewer.against();
                                reviewer.state = None;
                            }
                        }
                    }
                    Err(error) => {
                        this.pr.sync_error = Some(format!("could not request the review: {error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// The header's chip saying what stands in the way of merging `pull`, which opens the
    /// actions panel.
    pub(super) fn merge_chip(
        &self,
        pull: &PullRequest,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (Some(word), why) = merge_note(pull)? else {
            return None;
        };
        let theme = cx.theme();
        let color = match pull.merge_state {
            Some(MergeState::Conflicts) => theme.red,
            _ => theme.warning,
        };
        Some(
            h_flex()
                .id("merge-state")
                .debug_selector(move || format!("merge-{word}"))
                .flex_none()
                .gap_1()
                .px(px(6.))
                .py(px(1.))
                .rounded_full()
                .bg(crate::chrome::tint(color, 0.15))
                .text_color(color)
                .text_xs()
                .cursor_pointer()
                .child(Icon::from(IconName::TriangleAlert).xsmall())
                .child(word)
                .tooltip(move |window, cx| {
                    gpui::component::tooltip::Tooltip::new(why.clone()).build(window, cx)
                })
                .on_click(cx.listener(|this, _, _, cx| this.show_actions(true, cx)))
                .into_any_element(),
        )
    }

    /// The header's chip saying that GitHub will merge `pull`, which opens the actions panel.
    pub(super) fn auto_merge_chip(
        &self,
        pull: &PullRequest,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let why = auto_merge_note(pull)?;
        let color = cx.theme().info;
        Some(
            h_flex()
                .id("auto-merge")
                .debug_selector(|| "auto-merge".into())
                .flex_none()
                .gap_1()
                .px(px(6.))
                .py(px(1.))
                .rounded_full()
                .bg(crate::chrome::tint(color, 0.15))
                .text_color(color)
                .text_xs()
                .cursor_pointer()
                .child("auto-merge")
                .tooltip(move |window, cx| {
                    gpui::component::tooltip::Tooltip::new(why.clone()).build(window, cx)
                })
                .on_click(cx.listener(|this, _, _, cx| this.show_actions(true, cx)))
                .into_any_element(),
        )
    }

    /// The header's Actions button, opening the actions panel.
    pub(super) fn actions_button(&self, cx: &mut Context<Self>) -> Button {
        let open = self.pr.actions_open;
        Button::new("pull-actions")
            .outline()
            .small()
            .label("Actions")
            .icon(IconName::ChevronDown)
            .selected(open)
            .disabled(self.pr.acting.is_some())
            .tooltip("Merge, close, or check out the pull request")
            .on_click(cx.listener(move |this, _, _, cx| this.show_actions(!open, cx)))
    }

    /// The actions panel: how the pull request stands, then a row each to merge it (each way
    /// asking to confirm), change it (ready, draft, base, closed), and work on it here, as its
    /// state allows. Not while one of them is under way, which the header says in its place.
    pub(super) fn actions_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = self.pr.actions_open && self.pr.acting.is_none();
        let pull = self.pull.as_ref().filter(|_| shown)?;
        let act = |id: &'static str, label: String, action: PullAction, cx: &mut Context<Self>| {
            Button::new(id).small().label(label).on_answer(cx.listener(
                move |this, _, window, cx| {
                    let result = this.pull_action(action, window, cx);
                    this.report(result, cx);
                },
            ))
        };
        // GitHub refuses a merge with conflicts from anyone; what else blocks one can be passed
        // over by some.
        let conflicts = pull.merge_state == Some(MergeState::Conflicts);
        let methods = match pull.merge_methods.as_slice() {
            [] => &[MergeMethod::Squash, MergeMethod::Merge, MergeMethod::Rebase],
            methods => methods,
        };
        let merging = self.pr.merging.filter(|_| !conflicts);
        let about = self.about_pull(cx).cloned().unwrap_or_default();
        let queued = about.queued.filter(|_| pull.state == PullState::Open);
        // A base with a queue is merged into through it; past it is for those let to.
        let queues = about.has_queue && queued.is_none();
        let ready = pull.state == PullState::Open && !pull.draft && queued.is_none();
        let mergeable = ready && pull.may_merge();
        let not_yours = (ready && !pull.may_merge()).then(|| {
            div()
                .debug_selector(|| "not-yours".into())
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(format!(
                    "Only those who can write to {}/{} can merge it.",
                    pull.repository.owner, pull.repository.name
                ))
        });
        let enqueue = (mergeable && queues && merging.is_none()).then(|| {
            act(
                "enqueue",
                "Add to merge queue".into(),
                PullAction::Enqueue,
                cx,
            )
            .debug_selector(|| "enqueue".into())
            .primary()
            .disabled(conflicts)
        });
        let dequeue = queued.map(|_| {
            act(
                "dequeue",
                "Take out of the queue".into(),
                PullAction::Dequeue,
                cx,
            )
            .debug_selector(|| "dequeue".into())
        });
        let queue_note = queued.map(|place| {
            let place = match place {
                0 => String::new(),
                place => format!(", number {place}"),
            };
            div()
                .debug_selector(|| "queue-note".into())
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(format!(
                    "It is in the merge queue of {}{place}.",
                    pull.base_ref
                ))
        });
        let restore = about.deleted.as_ref().map(|deleted| {
            let label = format!("Restore branch {}", deleted.branch);
            act("restore-branch", label, PullAction::RestoreBranch, cx)
                .debug_selector(|| "restore-branch".into())
        });
        // Opening a pull request asks first.
        let revert = (about.can_revert && pull.state == PullState::Merged).then(|| {
            if !self.pr.reverting {
                return h_flex().child(
                    Button::new("revert")
                        .debug_selector(|| "revert".into())
                        .small()
                        .label("Revert")
                        .tooltip("Open a pull request that takes back its changes")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pr.reverting = true;
                            cx.notify();
                        })),
                );
            }
            let label = "Confirm: open a pull request that reverts it".to_string();
            h_flex()
                .gap_2()
                .child(
                    act("confirm-revert", label, PullAction::Revert, cx)
                        .debug_selector(|| "confirm-revert".into())
                        .danger(),
                )
                .child(
                    Button::new("keep-merged")
                        .ghost()
                        .small()
                        .label("Not yet")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pr.reverting = false;
                            cx.notify();
                        })),
                )
        });
        // A merged pull request whose branch is still there, which the viewer may delete. Asked
        // about first, as reverting is, and not while others of its stack on GitHub are opened
        // into it.
        let standing = super::stack::numbers(self.pr.stack.standing());
        let stays = self.pr.stack.keeps_branch();
        let kept_branch = pull.state == PullState::Merged && pull.head_ref_id.is_some() && !stays;
        let delete_branch = kept_branch.then(|| {
            if !self.deleting_branch {
                return h_flex().child(
                    Button::new("delete-merged-branch")
                        .debug_selector(|| "delete-merged-branch".into())
                        .small()
                        .label("Delete branch")
                        .tooltip("Delete the branch of the pull request from GitHub")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.deleting_branch = true;
                            cx.notify();
                        })),
                );
            }
            let label = match &standing {
                Some(moved) => format!(
                    "Confirm: delete the branch, and open {moved} into {}",
                    pull.base_ref
                ),
                None => "Confirm: delete the branch".to_string(),
            };
            h_flex()
                .gap_2()
                .child(
                    act("confirm-delete-branch", label, PullAction::DeleteBranch, cx)
                        .debug_selector(|| "confirm-delete-branch".into())
                        .danger(),
                )
                .child(
                    Button::new("keep-branch")
                        .ghost()
                        .small()
                        .label("Not yet")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.deleting_branch = false;
                            cx.notify();
                        })),
                )
        });
        // The branch it is opened into was merged: its base goes there next.
        let landed = self.pr.stack.landed.as_ref();
        let landed = landed.filter(|_| pull.state == PullState::Open && pull.can_edit);
        let follow = landed.filter(|_| merging.is_none()).map(|landed| {
            let base = landed.base_ref.clone();
            Button::new("follow-base")
                .debug_selector(|| "follow-base".into())
                .small()
                .primary()
                .label(format!("Change base to {base}"))
                .tooltip(format!("#{} was merged into it", landed.number))
                .loading(self.pending("follow-base"))
                .disabled(self.pr.acting.is_some())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.pr.rebasing = Some(base.clone());
                    let result = this.change_base(window, cx);
                    this.pressed("follow-base", result, cx);
                }))
        });
        let merged = self.merged_what();
        let merge = mergeable.then(|| match merging {
            Some(method) => h_flex()
                .gap_2()
                .items_center()
                .child(
                    act(
                        "confirm-merge",
                        format!("Confirm: {}", merges(method, (&merged.0, &merged.1))),
                        PullAction::Merge(method),
                        cx,
                    )
                    .danger(),
                )
                .children(can_merge_when_ready(pull).then(|| {
                    let action = PullAction::AutoMerge(method);
                    act("merge-when-ready", "Merge when ready".into(), action, cx)
                        .debug_selector(|| "merge-when-ready".into())
                        .primary()
                        .tooltip("Turn on auto-merge")
                }))
                .child(
                    Button::new("keep-open")
                        .ghost()
                        .small()
                        .label("Not yet")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.ask_merge(None, window, cx)),
                        ),
                ),
            None => h_flex()
                .gap_2()
                .children(methods.iter().copied().enumerate().map(|(i, method)| {
                    let button = Button::new(("merge", i))
                        .debug_selector(move || format!("merge-{i}"))
                        .small()
                        .label(merge_button(method, self.commit_count()))
                        .disabled(conflicts)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.ask_merge(Some(method), window, cx);
                        }));
                    match i == 0 && !conflicts && !queues && landed.is_none() {
                        true => button.primary(),
                        false => button,
                    }
                })),
        });
        let commit = merging.filter(|method| {
            let filled = self.pr.merge_filled.as_ref();
            filled.is_some_and(|(of, _)| of == method)
        });
        let commit = commit.map(|_| {
            v_flex()
                .debug_selector(|| "merge-message".into())
                .gap_1()
                .child(Input::new(&self.pr.merge_title))
                .child(Textarea::new(&self.pr.merge_body))
        });
        // Those opened into the branch are opened into its base first, but for those of its
        // stack on GitHub, which moves them by itself.
        let deletes = merging.and(pull.head_ref_id.as_ref());
        let kept_for = deletes.and(standing.as_ref()).filter(|_| stays);
        let kept_for = kept_for.map(|standing| {
            div()
                .debug_selector(|| "branch-kept".into())
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(format!("Its branch is kept for {standing}."))
        });
        let delete = deletes.filter(|_| !stays).map(|_| {
            let label = "Delete the branch after merging";
            let checkbox = Checkbox::new("delete-branch")
                .label(match &standing {
                    Some(moved) => format!("{label}, and open {moved} into {}", pull.base_ref),
                    None => label.to_string(),
                })
                .checked(self.pr.delete_branch)
                .on_click(cx.listener(|this, delete: &bool, _, cx| {
                    this.pr.delete_branch = *delete;
                    cx.notify();
                }));
            h_flex().child(
                div()
                    .debug_selector(|| "delete-branch".into())
                    .child(checkbox),
            )
        });
        let state = match (pull.state, pull.draft) {
            (PullState::Open, true) if pull.may_edit() => {
                Some(act("ready", "Ready for review".into(), PullAction::Ready, cx).primary())
            }
            (PullState::Closed, _) if pull.may_close() => {
                Some(act("reopen", "Reopen".into(), PullAction::Reopen, cx))
            }
            _ => None,
        };
        // Closing asks first.
        let closes = pull.state == PullState::Open && pull.may_close();
        let close = closes.then(|| match self.pr.closing {
            false => h_flex().child(
                Button::new("close-pull")
                    .debug_selector(|| "close-pull".into())
                    .ghost()
                    .small()
                    .label("Close")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pr.closing = true;
                        cx.notify();
                    })),
            ),
            true => h_flex()
                .gap_2()
                .child(
                    act(
                        "confirm-close-pull",
                        "Confirm: close".into(),
                        PullAction::Close,
                        cx,
                    )
                    .debug_selector(|| "confirm-close-pull".into())
                    .danger(),
                )
                .child(
                    Button::new("keep-pull-open")
                        .ghost()
                        .small()
                        .label("Not yet")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pr.closing = false;
                            cx.notify();
                        })),
                ),
        });
        // The base merged into a branch of a stack on GitHub leaves the stack one it cannot merge.
        let stacked = self.pr.stack.place.is_some();
        let rebase = (can_update_branch(pull) && stacked).then(|| {
            let url = pull.url.clone();
            Button::new("rebase-stack")
                .debug_selector(|| "rebase-stack".into())
                .small()
                .icon(IconName::ExternalLink)
                .label("Rebase the stack on GitHub")
                .tooltip("Its page there has a button that rebases each branch on the one below")
                .on_click(move |_, _, cx| cx.open_url(&url))
        });
        let base = &pull.base_ref;
        let update = (can_update_branch(pull) && !stacked).then(|| {
            // A rebase replaces the branch's commits, so it asks first.
            if self.pr.rebasing_branch {
                let label = format!("Confirm: rebase the branch onto {base}");
                let action = PullAction::UpdateBranch(UpdateMethod::Rebase);
                return h_flex()
                    .gap_2()
                    .child(
                        act("confirm-rebase", label, action, cx)
                            .debug_selector(|| "confirm-rebase".into())
                            .danger(),
                    )
                    .child(
                        Button::new("keep-branch")
                            .debug_selector(|| "keep-branch".into())
                            .ghost()
                            .small()
                            .label("Not yet")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pr.rebasing_branch = false;
                                cx.notify();
                            })),
                    );
            }
            let label = "Update branch".to_string();
            let action = PullAction::UpdateBranch(UpdateMethod::Merge);
            h_flex()
                .gap_2()
                .child(
                    act("update-branch", label, action, cx)
                        .debug_selector(|| "update-branch".into())
                        .tooltip(format!(
                            "Merge {base} into the pull request's branch on GitHub"
                        )),
                )
                .child(
                    Button::new("rebase-branch")
                        .debug_selector(|| "rebase-branch".into())
                        .ghost()
                        .small()
                        .label("Rebase branch")
                        .tooltip(format!(
                            "Put the branch's commits on top of {base} on GitHub, as new commits"
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pr.rebasing_branch = true;
                            cx.notify();
                        })),
                )
        });
        let disable = (pull.state == PullState::Open
            && pull.auto_merge.is_some()
            && pull.can_disable_auto_merge)
            .then(|| {
                let label = "Turn off auto-merge".to_string();
                act(
                    "disable-auto-merge",
                    label,
                    PullAction::DisableAutoMerge,
                    cx,
                )
                .debug_selector(|| "disable-auto-merge".into())
            });
        let drafts = pull.state == PullState::Open && !pull.draft && pull.may_edit();
        let draft = drafts.then(|| {
            let label = "Convert to draft".to_string();
            act("convert-to-draft", label, PullAction::Draft, cx)
                .debug_selector(|| "convert-to-draft".into())
                .ghost()
        });
        let base =
            (pull.state == PullState::Open && pull.can_edit).then(|| match &self.pr.rebasing {
                None => h_flex().child(
                    Button::new("change-base")
                        .debug_selector(|| "change-base".into())
                        .ghost()
                        .small()
                        .label("Change base")
                        .tooltip(format!("It is opened into {}", pull.base_ref))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let result = this.choose_base(cx);
                            this.report(result, cx);
                        })),
                ),
                Some(base) => h_flex()
                    .gap_2()
                    .child(
                        Button::new("confirm-base")
                            .debug_selector(|| "confirm-base".into())
                            .small()
                            .danger()
                            .label(format!("Confirm: change the base to {base}"))
                            .on_answer(cx.listener(|this, _, window, cx| {
                                let result = this.change_base(window, cx);
                                this.report(result, cx);
                            })),
                    )
                    .child(
                        Button::new("keep-base")
                            .ghost()
                            .small()
                            .label("Not yet")
                            .on_click(cx.listener(|this, _, _, cx| this.ask_base(None, cx))),
                    ),
            });
        let auto = auto_merge_note(pull).map(|why| {
            div()
                .debug_selector(|| "auto-merge-note".into())
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(why)
        });
        let branch = checkout_branch(pull);
        // Commits here that GitHub lacks may be the conflicts resolved: pushing them is next.
        let open = pull.state == PullState::Open;
        let unpushed = self.pr.unpushed.filter(|_| open);
        let push = unpushed.map(|count| {
            let commits = if count == 1 { "commit" } else { "commits" };
            Button::new("push-pull")
                .debug_selector(|| "push-pull".into())
                .small()
                .primary()
                .label(format!("Push {count} {commits}"))
                .tooltip(format!("Push {branch} here to the pull request's branch"))
                .on_click(cx.listener(|this, _, window, cx| {
                    let result = this.push_pull(window, cx);
                    this.report(result, cx);
                }))
        });
        let resolve = (open && conflicts).then(|| {
            let button = Button::new("resolve-conflicts")
                .debug_selector(|| "resolve-conflicts".into())
                .small()
                .label("Resolve conflicts")
                .tooltip(format!(
                    "Check out {branch}, merge {} into it, and show the conflicts",
                    pull.base_ref
                ))
                .on_click(cx.listener(|this, _, window, cx| {
                    let result = this.resolve_conflicts(window, cx);
                    this.report(result, cx);
                }));
            if unpushed.is_none() {
                button.primary()
            } else {
                button
            }
        });
        let checkout = Button::new("check-out")
            .ghost()
            .small()
            .icon(IconName::GitBranch)
            .label(format!(
                "Check out {}",
                crate::chrome::cut_name(&branch, 32)
            ))
            .tooltip(format!(
                "Switch the work tree to the pull request's branch {branch}, moved forward to its \
                 newest commit"
            ))
            .on_click(cx.listener(|this, _, window, cx| {
                let result = this.check_out_pull(window, cx);
                this.report(result, cx);
            }));
        let beside = Button::new("check-out-beside")
            .debug_selector(|| "check-out-beside".into())
            .ghost()
            .small()
            .icon(IconName::Folder)
            .label("In a new folder")
            .tooltip(
                "Check the branch out in a folder beside this one and open that in a window. \
                 Your work tree stays as it is",
            )
            .on_click(cx.listener(|this, _, _, cx| {
                let result = this.check_out_beside(cx);
                this.report(result, cx);
            }));
        let on = self.pr.server.wanted();
        let server = Button::new("pull-server")
            .ghost()
            .small()
            .label(match on {
                true => "Stop language server",
                false => "Start language server",
            })
            .tooltip(
                "Real definitions, references, hovers, and errors in the pull request's code, \
                 read in a copy beside your work tree",
            )
            .on_click(cx.listener(|this, _, window, cx| {
                let result = this.toggle_pull_server(window, cx);
                this.report(result, cx);
            }));
        let tests = Button::new("run-tests")
            .ghost()
            .small()
            .label("Run tests")
            .tooltip("Run the tests of the pull request's code, in a copy beside your work tree")
            .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::RunTests), cx));
        let cancel = Button::new("close-actions")
            .ghost()
            .xsmall()
            .icon(IconName::X)
            .tooltip("Hide the actions")
            .on_click(cx.listener(|this, _, _, cx| this.show_actions(false, cx)));
        let theme = cx.theme();
        let (good, waits, bad) = (theme.success, theme.warning, theme.red);
        let (muted, fg) = (theme.muted_foreground, theme.foreground);
        let stands = if open { stands(pull) } else { Vec::new() };
        let stands = stands.into_iter().map(|(stands, text)| {
            let (icon, color) = match stands {
                Stands::Good => (IconName::CircleCheck, good),
                Stands::Waits => (IconName::Clock, waits),
                Stands::Bad => (IconName::CircleX, bad),
            };
            h_flex()
                .gap_1()
                .child(Icon::new(icon).xsmall().text_color(color))
                .child(text)
        });
        // Beside the first row, whichever that is.
        let cancel = div().absolute().top_0().right_3().child(cancel);
        let heading = open.then(|| {
            h_flex().pr_8().child(
                h_flex()
                    .debug_selector(|| "standing".into())
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .gap_x_4()
                    .gap_y_1()
                    .text_sm()
                    .text_color(fg)
                    .children(stands),
            )
        });
        // The line above says as much of these.
        let said = [MergeState::Conflicts, MergeState::Unknown].map(Some);
        let note = merge_note(pull).filter(|_| !said.contains(&pull.merge_state));
        let note = note.map(|(_, why)| {
            let why = match pull.merge_state {
                Some(MergeState::Unstable) => {
                    "It can be merged now: the checks left are not required.".to_owned()
                }
                _ => why,
            };
            div()
                .debug_selector(|| "merge-note".into())
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(why)
        });
        // Those that come and go as GitHub answers are after the others of their row, which stay
        // in their place under the mouse.
        let merging = [
            enqueue.map(IntoElement::into_any_element),
            dequeue.map(IntoElement::into_any_element),
            merge.map(IntoElement::into_any_element),
            follow.map(IntoElement::into_any_element),
            push.map(IntoElement::into_any_element),
            resolve.map(IntoElement::into_any_element),
            disable.map(IntoElement::into_any_element),
            revert.map(IntoElement::into_any_element),
            delete_branch.map(IntoElement::into_any_element),
            restore.map(IntoElement::into_any_element),
        ];
        let changing = [
            state.map(IntoElement::into_any_element),
            draft.map(IntoElement::into_any_element),
            base.map(IntoElement::into_any_element),
            close.map(IntoElement::into_any_element),
            update.map(IntoElement::into_any_element),
            rebase.map(IntoElement::into_any_element),
        ];
        let merging: Vec<_> = merging.into_iter().flatten().collect();
        let changing: Vec<_> = changing.into_iter().flatten().collect();
        let working = vec![
            checkout.into_any_element(),
            beside.into_any_element(),
            server.into_any_element(),
            tests.into_any_element(),
        ];
        Some(
            v_flex()
                .gap_1()
                .px_3()
                .pb_2()
                .max_w(px(900.))
                .relative()
                .children(heading)
                .children(commit)
                .children(delete)
                .children(kept_for)
                .children(row("Merge", merging, muted))
                .children(row("Pull request", changing, muted))
                .children(row("Local", working, muted))
                // Under the buttons, which do not move as these come and go.
                .children(note)
                .children(not_yours)
                .children(auto)
                .children(queue_note)
                .children(mergeable.then(|| self.stack_note(cx)).flatten())
                .child(cancel)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_merge_says_how_many_commits_it_takes() {
        let buttons = |count| {
            [MergeMethod::Merge, MergeMethod::Squash, MergeMethod::Rebase]
                .map(|method| merge_button(method, count))
        };
        assert_eq!(
            buttons(3),
            [
                "Merge 3 commits",
                "Squash 3 commits and merge",
                "Rebase 3 commits and merge"
            ]
        );
        assert_eq!(buttons(1)[1], "Squash 1 commit and merge");
        assert_eq!(
            buttons(0),
            ["Merge commit", "Squash and merge", "Rebase and merge"]
        );
        assert_eq!(
            merges(MergeMethod::Squash, (&commits_or_it(3), "main")),
            "squash 3 commits into main"
        );
        assert_eq!(
            merges(MergeMethod::Rebase, (&commits_or_it(1), "main")),
            "rebase 1 commit onto main"
        );
        assert_eq!(
            merges(MergeMethod::Merge, (&commits_or_it(0), "main")),
            "merge it into main"
        );
    }

    #[test]
    fn forks_check_out_under_their_owner() {
        let mut pull: PullRequest = serde_json::from_value(serde_json::json!({
            "id": "PR_1", "repository": {"owner": "o", "name": "n"}, "number": 1,
            "title": "t", "body": "", "url": "u", "state": "open", "draft": false,
            "author": null, "base_ref": "main", "head_ref": "fix", "base_oid": "a",
            "head_oid": "b", "head_repository": "O/N", "additions": 0, "deletions": 0,
            "files": [], "threads": []
        }))
        .unwrap();
        assert_eq!(
            checkout_branch(&pull),
            "fix",
            "the same repository, any case"
        );
        pull.head_repository = Some("them/n".into());
        assert_eq!(checkout_branch(&pull), "them/fix");
        pull.head_repository = None;
        assert_eq!(checkout_branch(&pull), "fix", "a deleted fork");
    }

    #[test]
    fn what_merging_turns_on_is_said_in_a_few_words() {
        let read = |with: serde_json::Value| -> Vec<(Stands, String)> {
            let mut pull = serde_json::json!({
                "id": "PR_1", "repository": {"owner": "o", "name": "n"}, "number": 1,
                "title": "t", "body": "", "url": "u", "state": "open", "draft": false,
                "author": null, "base_ref": "main", "head_ref": "fix", "base_oid": "a",
                "head_oid": "b", "head_repository": "o/n", "additions": 0, "deletions": 0,
                "files": [], "threads": []
            });
            let fields = pull.as_object_mut().unwrap();
            fields.extend(with.as_object().unwrap().clone());
            let mut pull: PullRequest = serde_json::from_value(pull).unwrap();
            let requested = pull.reviewers.iter().any(|r| r.state.is_none());
            pull.rules.approvals = if requested {
                0
            } else {
                pull.reviewers.len() as u64
            };
            stands(&pull)
        };
        let said = |all: &[(Stands, &str)]| -> Vec<(Stands, String)> {
            (all.iter())
                .map(|(stands, text)| (*stands, (*text).to_owned()))
                .collect()
        };
        let by = |name: &str, state: &str| serde_json::json!({"name": name, "state": state});
        let check = |state: &str| serde_json::json!({"name": state, "state": state, "url": null});
        assert_eq!(read(serde_json::json!({})), said(&[]), "none asked for");
        assert_eq!(
            read(serde_json::json!({"reviewers": [{"name": "ann", "state": null}]})),
            said(&[(Stands::Waits, "review requested")])
        );
        assert_eq!(
            read(serde_json::json!({
                "reviewers": [by("ann (Ann)", "approved"), by("bob", "commented")],
                "checks": [check("success"), check("pending"), check("skipped")],
                "merge_state": "behind",
            })),
            said(&[
                (Stands::Waits, "1 of 2 approvals"),
                (Stands::Waits, "1 of 3 checks to finish"),
                (Stands::Waits, "behind main"),
            ])
        );
        assert_eq!(
            read(serde_json::json!({
                "reviewers": [by("ann", "approved"), by("bob (Bob)", "changes_requested")],
                "checks": [check("failure"), check("pending")],
                "merge_state": "conflicts",
            })),
            said(&[
                (Stands::Bad, "bob requested changes"),
                (Stands::Bad, "1 of 2 checks failed"),
                (Stands::Bad, "conflicts with main"),
            ])
        );
        assert_eq!(
            read(serde_json::json!({
                "reviewers": [by("ann", "approved"), by("bob", "approved")],
                "checks": [check("success")],
                "merge_state": "clean",
            })),
            said(&[
                (Stands::Good, "2 approvals"),
                (Stands::Good, "1 check passed"),
                (Stands::Good, "no conflicts with main"),
            ])
        );
    }
}
