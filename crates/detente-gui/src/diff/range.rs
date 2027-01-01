//! Limiting a pull request's diff to one commit, a range of commits, or the changes since the
//! viewer's last review (REVIEW-7), and a diff between two revisions to some of its commits
//! (WORKSP-8).

use detente_core::git::Commit;
use detente_core::github::{Event, ReviewThread, Side};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, Sizable, h_flex};
use gpui::{Context, Div, Task, Window, div, prelude::*};

use super::own_commit::Showing;
use super::{DiffView, changed};

/// A range of a pull request's changes being read, to be shown ([`DiffView::limit`]).
pub struct Limiting {
    pub(super) range: (String, Option<String>),
    /// Dropped, it is given up.
    _reading: Task<()>,
}

/// Part of a pull request's changes, or all of them.
enum Range {
    All,
    /// From one commit to another.
    Of(String, String),
    /// Those from an earlier head to a later one, and since when that is, in words.
    Since(String, String, &'static str),
}

/// What the diff is limited to, when that is the changes since an earlier head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SinceShown {
    pub earlier: String,
    /// Since when that is, in words.
    when: &'static str,
    /// How many files are left out, as only the base branch changed them.
    pub left_out: usize,
    /// How many files show the base branch's changes too ([`detente_core::since::Since::mixed`]).
    pub mixed: usize,
}

/// Whether `commit`'s message says more than its subject.
pub(super) fn has_body(commit: &Commit) -> bool {
    commit.message.trim().contains('\n')
}

impl DiffView {
    /// The pull request's commits in its timeline, or those between the two revisions, oldest
    /// first: their oids and headlines.
    pub fn commits(&self) -> Vec<(String, String)> {
        let Some(pull) = &self.pull else {
            let named = |c: &Commit| (c.id.clone(), c.subject().to_owned());
            return self.between.commits.iter().map(named).collect();
        };
        pull.timeline
            .iter()
            .filter_map(|item| match &item.event {
                Event::Commit { oid, headline } => Some((oid.clone(), headline.clone())),
                _ => None,
            })
            .collect()
    }

    /// How many commits the pull request has; 0 while it is not known.
    pub(super) fn commit_count(&self) -> usize {
        let known = self.pull.as_ref().map_or(0, |pull| pull.commits);
        usize::try_from(known)
            .unwrap_or(0)
            .max(self.commits().len())
    }

    /// [`Self::commits`] for a list of them: each one's oid, its subject, and its place among
    /// them, hash, author, and when it was made.
    pub(crate) fn commit_rows(&self) -> Vec<(String, String, String)> {
        if self.pull.is_none() {
            let all = self.between.commits.len();
            let row = |(i, commit): (usize, &Commit)| {
                let made = crate::code::history::date(commit.time);
                let (hash, author) = (&commit.hash, &commit.author);
                let about = format!("{} of {all}: {hash} {author}, {made}", i + 1);
                (commit.id.clone(), commit.subject().to_owned(), about)
            };
            return self.between.commits.iter().enumerate().map(row).collect();
        }
        let timeline = self.pull.iter().flat_map(|pull| &pull.timeline);
        let commits = timeline.filter_map(|item| match &item.event {
            Event::Commit { oid, headline } => Some((item, oid, headline)),
            _ => None,
        });
        let (now, all) = (jiff::Timestamp::now(), self.commits().len());
        let rows = commits.enumerate().map(|(i, (item, oid, headline))| {
            let author = item.actor.as_deref().map(crate::chrome::login);
            let about = format!(
                "{} of {all}: {} {}, {}",
                i + 1,
                crate::short_rev(oid),
                author.unwrap_or("ghost"),
                crate::chrome::when(&item.at, now)
            );
            (oid.clone(), headline.clone(), about)
        });
        rows.collect()
    }

    /// Limits the pull request's diff to `base..rev`, or with `None` shows all its changes
    /// again, keeping the shown file when it is still changed. They are read off the UI thread,
    /// what is shown staying until then; another range asked for meanwhile takes their place.
    /// While limited, only the review threads [`Self::takes_thread`] says show, and new comments
    /// go where they could be.
    pub fn limit(
        &mut self,
        range: Option<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.limit_then(range, |_, _, _| {}, window, cx)
    }

    /// [`Self::limit`], and `then` once those changes show.
    pub(super) fn limit_then(
        &mut self,
        range: Option<(String, String)>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let range = range.map_or(Range::All, |(base, rev)| Range::Of(base, rev));
        self.show_range(range, then, window, cx)
    }

    /// Limits the diff to `range`, and does `then` once it shows ([`Self::limit`]).
    fn show_range(
        &mut self,
        range: Range,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.pull.is_none() && !self.between() {
            return Err("this diff has no commits to go through".into());
        }
        if self.pr.opening.is_some() {
            return Err("the pull request's commits are not here yet".into());
        }
        let full = self
            .pr
            .full_range
            .clone()
            .unwrap_or((self.base.clone(), self.rev.clone()));
        let (fork, head) = full.clone();
        let (base, rev, when) = match range {
            Range::All => (fork.clone(), head.clone(), None),
            Range::Of(base, rev) => (base, Some(rev), None),
            Range::Since(earlier, later, when) => (earlier, Some(later), Some(when)),
        };
        // A head pushed over may have left the base branch at another commit.
        let pull = self.pull.as_ref().filter(|_| rev != head);
        let base_tip = pull.map(|pull| pull.base_oid.clone());
        let full = ((base.clone(), rev.clone()) != full).then_some(full);
        // One commit has its message over the diff, and may have changed nothing.
        let one = (rev.clone().filter(|_| full.is_some()))
            .filter(|rev| detente_core::git::is_parent_of(&base, rev));
        let (repo, scope) = (self.repo.clone(), self.scope.clone());
        let showing = Showing::of(self);
        let (from, to) = (base.clone(), rev.clone());
        let reading = crate::busy::read("Reading the changes...", cx, async move {
            let (to, scope) = (to.as_deref(), scope.as_deref());
            if let (Some(when), Some(to)) = (when, to) {
                let base = base_tip.and_then(|tip| repo.merge_base(&tip, to).ok());
                // Merged, all of it is on the base branch.
                let base = base.filter(|base| base != to);
                let since = repo.since(&from, &base.unwrap_or(fork), to);
                let since = since.map_err(|e| e.to_string())?;
                if since.changed.is_empty() {
                    return Err(match since.left_out {
                        0 => format!("nothing changed {when}"),
                        _ => format!("only the base branch changed {when}"),
                    });
                }
                let shown = showing.compute(&repo, &since.changed, &since.from, Some(to));
                let since_shown = SinceShown {
                    earlier: from,
                    when,
                    left_out: since.left_out,
                    mixed: since.mixed.len(),
                };
                let read = (since.changed, None, shown, showing.path);
                return Ok((read, since.from, Some(since_shown)));
            }
            let files = match &one {
                Some(_) => repo.changed(&from, to, scope).map_err(|e| e.to_string())?,
                None => changed(&repo, &from, to, scope)?,
            };
            let commit = one.and_then(|rev| repo.commit(&rev));
            let shown = showing.compute(&repo, &files, &from, to);
            Ok(((files, commit, shown, showing.path), from, None))
        });
        let range = (base, rev.clone());
        let task = cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pr.limiting = None;
                let ((files, commit, shown, path), base, since) = match read {
                    Ok(read) => read,
                    Err(error) => return this.report(Err(error), cx),
                };
                this.pr.full_range = full;
                if this.pr.full_range.is_none() {
                    this.pr.range_start = None;
                }
                // The message shows until the user hides one.
                let hidden = this.commit.as_ref().is_some_and(has_body) && !this.message_shown;
                this.message_shown = !hidden && commit.as_ref().is_some_and(has_body);
                (this.base, this.rev, this.commit) = (base, rev, commit);
                this.pr.since = since;
                this.close_draft_kept(cx);
                let now = this.path().to_path_buf();
                match shown {
                    None => this.show_files(Vec::new(), window, cx),
                    Some((at, computed)) => {
                        // Another file may have been chosen meanwhile.
                        let other = (now != path)
                            .then(|| files.iter().position(|f| f.path == now))
                            .flatten();
                        this.files = files;
                        this.files_listed(cx);
                        match other {
                            Some(other) => this.select(other, window, cx),
                            None => this.show(at, computed, window, cx),
                        }
                    }
                }
                then(this, window, cx);
            });
        });
        self.pr.limiting = Some(Limiting {
            range,
            _reading: task,
        });
        Ok(())
    }

    /// Whether the diff shown ends at the head all the pull request's changes do. Its new lines
    /// then have the numbers they have there, and review threads on them their place.
    pub(super) fn to_the_head(&self) -> bool {
        (self.pr.full_range.as_ref()).is_none_or(|(_, rev)| *rev == self.rev)
    }

    /// Whether review thread `thread` has its place in the range shown: any does in all the
    /// changes, and in those of part of the pull request, up to its head, one on a file or on
    /// new lines. Old lines are those of another commit there.
    pub(super) fn takes_thread(&self, thread: &ReviewThread) -> bool {
        self.pr.full_range.is_none()
            || self.to_the_head()
                && (thread.file || thread.side == Side::Right && thread.line.is_some())
    }

    /// Whether new comments can be made on what is shown: on any diff but that of a pull
    /// request's earlier commits, whose lines are not the head's.
    pub(super) fn takes_comments(&self) -> bool {
        self.pull.is_none() || self.to_the_head()
    }

    /// The commits of the pull request the diff is limited to, oldest first: from the commit
    /// the base is the parent of through the revision. None when it is not limited.
    pub fn limited_commits(&self) -> Vec<String> {
        match self.pr.full_range {
            Some(_) => self.commits_of(&self.base, self.rev.as_deref()),
            None => Vec::new(),
        }
    }

    /// The pull request's commits from the one `base` is the parent of through `rev`.
    fn commits_of(&self, base: &str, rev: Option<&str>) -> Vec<String> {
        let commits = self.commits();
        let position =
            |oid: Option<&str>| commits.iter().position(|(c, _)| Some(c.as_str()) == oid);
        let first = position(base.strip_suffix('^'));
        match (first, position(rev)) {
            (Some(first), Some(last)) => {
                let shown = first.min(last)..first.max(last) + 1;
                commits[shown].iter().map(|(c, _)| c.clone()).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Limits the diff to the commit after those it is limited to (`by` 1) or before them (-1);
    /// while it shows all the changes, or those since a review, to the first or the last one. A
    /// commit's own diff goes to the one after or before it.
    pub fn step_commit(
        &mut self,
        by: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.pull.is_none() && self.between.commits.is_empty() {
            return self.step_own_commit(by > 0, window, cx);
        }
        // Pressed again before what it led to shows, it goes on from there.
        let shown = match &self.pr.limiting {
            Some(Limiting { range, .. }) => self.commits_of(&range.0, range.1.as_deref()),
            None => self.limited_commits(),
        };
        let commits = self.commits();
        let at = |oid: Option<&String>| commits.iter().position(|(c, _)| Some(c) == oid);
        let to = match (by > 0, shown.is_empty()) {
            (true, true) => Some(0),
            (true, false) => at(shown.last()).map(|last| last + 1),
            (false, true) => commits.len().checked_sub(1),
            (false, false) => at(shown.first()).and_then(|first| first.checked_sub(1)),
        };
        match to.and_then(|to| commits.get(to)) {
            Some((oid, _)) => self.limit_to_commit(&oid.clone(), false, window, cx),
            None if commits.is_empty() => Err("the pull request's commits are not read".into()),
            None => {
                let end = if by > 0 { "last" } else { "first" };
                self.say_done(format!("that was the {end} commit"), cx);
                Ok(())
            }
        }
    }

    /// What the diff is limited to, in words: `commit 2 of 5: 1234567 its subject`, `commits 2-3
    /// of 5`, `since your review: 1234567..89abcde` and what of that is left out, or the two
    /// revisions when it is not some of the pull request's commits.
    pub fn limited_to(&self) -> String {
        if let (Some(since), Some(pull)) = (&self.pr.since, &self.pull) {
            let files = |count| crate::activity::counted(count, "file");
            let base = &pull.base_ref;
            let left_out = (since.left_out > 0)
                .then(|| format!(", without {} only {base} changed", files(since.left_out)));
            let mixed = (since.mixed > 0)
                .then(|| format!(", {} with changes of {base} too", files(since.mixed)));
            return format!(
                "{}: {}{}{}",
                since.when,
                self.revs(),
                left_out.unwrap_or_default(),
                mixed.unwrap_or_default()
            );
        }
        let (commits, shown) = (self.commits(), self.limited_commits());
        let all = commits.len();
        let first = commits
            .iter()
            .position(|(oid, _)| Some(oid) == shown.first());
        match (first, shown.len()) {
            (Some(at), 1) => {
                let (oid, headline) = &commits[at];
                let short = crate::short_rev(oid);
                format!("commit {} of {all}: {short} {headline}", at + 1)
            }
            (Some(at), count) => format!("commits {}-{} of {all}", at + 1, at + count),
            (None, _) => format!("showing {}", self.revs()),
        }
    }

    /// While the diff is limited: to what, the steps to the commits beside it, and All changes.
    pub(super) fn part_shown(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.pr.full_range.as_ref()?;
        let step = |id: &'static str, by: isize, icon, words, action: &dyn gpui::Action| {
            Button::new(id)
                .debug_selector(move || id.into())
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip_with_action(words, action, Some(crate::DIFF_CONTEXT))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let result = this.step_commit(by, window, cx);
                    this.report(result, cx);
                }))
        };
        let steps = (self.commits().len() > 1).then(|| {
            crate::chrome::group(cx)
                .child(step(
                    "previous-commit",
                    -1,
                    IconName::ChevronUp,
                    "Previous commit",
                    &crate::PreviousCommit,
                ))
                .child(step(
                    "next-commit",
                    1,
                    IconName::ChevronDown,
                    "Next commit",
                    &crate::NextCommit,
                ))
        });
        let all = Button::new("all-changes")
            .debug_selector(|| "all-changes".into())
            .outline()
            .xsmall()
            .label("All changes")
            .on_click(cx.listener(|this, _, window, cx| {
                let result = this.limit(None, window, cx);
                this.report(result, cx);
            }));
        let to = div()
            .min_w_0()
            .truncate()
            .text_color(cx.theme().warning)
            .child(self.limited_to());
        Some(h_flex().gap_2().child(to).children(steps).child(all))
    }

    /// Limits the diff to commit `oid`, or with `extend` to the commits from the first one it
    /// is limited to through `oid` (in either order).
    pub fn limit_to_commit(
        &mut self,
        oid: &str,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let commits = self.commits();
        let at = |oid: &str| commits.iter().position(|(c, _)| c == oid);
        let to = at(oid).ok_or_else(|| match self.pull {
            Some(_) => format!("{oid} is not a commit of the pull request"),
            None => format!("{oid} is not a commit of the diff"),
        })?;
        let from = match self.pr.range_start.as_deref().filter(|_| extend) {
            Some(start) => at(start).unwrap_or(to),
            None => to,
        };
        let (first, last) = (from.min(to), from.max(to));
        let start = commits[first].0.clone();
        self.limit(
            Some((format!("{start}^"), commits[last].0.clone())),
            window,
            cx,
        )?;
        self.pr.range_start = Some(if extend {
            commits[from].0.clone()
        } else {
            start
        });
        cx.notify();
        Ok(())
    }

    /// Limits the diff to the changes since the commit the viewer last reviewed, to the head,
    /// also when that was pushed over. What only the base branch changed is left out
    /// ([`detente_core::git::Repo::since`]).
    pub fn since_review(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        let reviewed = pull
            .reviewed_oid
            .clone()
            .ok_or("you have not reviewed this pull request")?;
        if reviewed == pull.head_oid {
            return Err("nothing changed since your review".into());
        }
        if let Some(why) = self.unready(&[reviewed.as_str()]) {
            return Err(why.into());
        }
        let range = Range::Since(reviewed, pull.head_oid.clone(), "since your review");
        self.show_range(range, |_, _, _| {}, window, cx)
    }

    /// Limits the diff to the changes since the user last had the pull request open, as
    /// [`Self::since_review`] does.
    pub fn since_left(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let since = (self.pr.since_left.clone()).ok_or("nothing changed since you were here")?;
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        let range = Range::Since(since.from, pull.head_oid.clone(), "since you were here");
        self.show_range(range, |_, _, _| {}, window, cx)
    }

    /// Limits the diff to what a force-push changed, from the head `before` it to the one
    /// `after`, as [`Self::since_review`] does.
    pub(super) fn in_force_push(
        &mut self,
        (before, after): (String, String),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(why) = self.unready(&[before.as_str(), after.as_str()]) {
            return Err(why.into());
        }
        let range = Range::Since(before, after, "in the force-push");
        self.show_range(range, |_, _, _| {}, window, cx)
    }
}
