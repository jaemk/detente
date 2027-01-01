//! A diff between two revisions that is not one commit's (WORKSP-8), as a branch's from where it
//! left another: it follows those, its files are marked viewed as the work tree's are, and its
//! commits are gone through one by one.

use std::path::Path;

use detente_core::git::{Commit, Repo, is_parent_of};
use gpui::component::ActiveTheme;
use gpui::{AnyElement, Context, Window, prelude::*};

use super::{DiffView, local_viewed, read_hunks};

/// What a diff between two revisions is of, besides its files.
#[derive(Debug, Clone, Default)]
pub(super) struct Between {
    /// The commits the revisions were: the first is the one the base is from.
    at: Vec<Option<String>>,
    /// The commits from one to the other, oldest first.
    pub commits: Vec<Commit>,
}

impl Between {
    /// Reads what there is of the diff from `base` to `rev`, the base where `rev` left `fork`
    /// when there is one; nothing of a diff of the work tree, or of one commit.
    pub fn read(
        repo: &Repo,
        base: &str,
        fork: Option<&str>,
        rev: Option<&str>,
        scope: Option<&Path>,
    ) -> Between {
        let Some(rev) = rev.filter(|rev| !is_parent_of(base, rev)) else {
            return Between::default();
        };
        Between {
            at: ends(repo, fork.unwrap_or(base), rev),
            commits: repo.commits_between(base, rev, scope).unwrap_or_default(),
        }
    }
}

/// Whether `rev` is a commit's whole hash.
fn is_hash(rev: &str) -> bool {
    matches!(rev.len(), 40 | 64) && rev.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The commits that `from` and `to` are now.
fn ends(repo: &Repo, from: &str, to: &str) -> Vec<Option<String>> {
    let names = [from, to].map(|rev| format!("{rev}^{{commit}}"));
    repo.ids(&names).unwrap_or_default()
}

/// What the marks of a diff from `base` to `rev` are kept under: its base for one of the work tree.
pub(super) fn marks_key(base: &str, rev: Option<&str>) -> String {
    rev.map_or_else(|| base.to_owned(), |rev| format!("{base}..{rev}"))
}

/// A diff read again once one of its revisions was another commit.
struct Moved {
    base: String,
    between: Between,
    /// The files marked viewed that are not as they were then.
    marked: Vec<local_viewed::Found>,
}

impl DiffView {
    /// Whether this is a diff between two revisions, and not one commit's, a pull request's, or a
    /// patch's. It also is while it is limited to some of its commits.
    pub(crate) fn between(&self) -> bool {
        self.rev.is_some()
            && self.pull.is_none()
            && self.label.is_none()
            && self.pr.opening.is_none()
            && self.own_commit().is_none()
    }

    /// Whether the diff has commits to go through, or beside it.
    pub(super) fn steps_commits(&self) -> bool {
        let commits = self.pull.is_some() || !self.between.commits.is_empty();
        commits || self.own_commit().is_some()
    }

    /// Whether what is marked viewed and read in it is kept here: in a diff of the work tree, and
    /// in one between two revisions.
    pub(crate) fn keeps_marks(&self) -> bool {
        self.local() || self.between()
    }

    /// The base and the revision as they were asked for: the base with `...` after it when the
    /// diff is from where the branch left it. Of all the changes, while it is limited to some.
    pub(crate) fn asked(&self) -> (String, Option<String>) {
        let full = self.pr.full_range.clone();
        let (base, rev) = full.unwrap_or_else(|| (self.base.clone(), self.rev.clone()));
        let fork = self.fork.as_ref().map(|fork| format!("{fork}..."));
        (fork.unwrap_or(base), rev)
    }

    /// What the diff is of as it was asked for, in words: `main...HEAD`.
    pub(super) fn asked_revs(&self) -> String {
        let (base, rev) = self.asked();
        crate::range(&base, rev.as_deref())
    }

    /// [`Self::revs`], also while it is limited to some of its commits.
    pub(crate) fn whole_revs(&self) -> String {
        match self.between() {
            true => self.asked_revs(),
            false => self.revs(),
        }
    }

    /// What the marks of the diff are kept under.
    pub(super) fn marks_key(&self) -> String {
        let (base, rev) = self.asked();
        marks_key(&base, rev.as_deref())
    }

    /// Takes up the marks kept of the diff.
    pub(super) fn take_local_marks(&mut self, cx: &mut Context<Self>) {
        let (root, key) = (self.repo.root(), self.marks_key());
        self.viewed_marks = local_viewed::marks(root, &key, cx);
        self.read_marks = read_hunks::of_tree(root, &key, cx);
    }

    /// Has the base be where the branch left `fork`, if that is one, also once that is another
    /// commit, and takes up what is marked.
    pub(super) fn take_fork(&mut self, fork: Option<String>, cx: &mut Context<Self>) {
        if fork.is_some() {
            self.fork = fork;
            self.take_local_marks(cx);
        }
        self.find_read();
        self.compare_marked(cx);
    }

    /// Reads whether the files marked viewed in a diff between two revisions are as they were.
    fn compare_marked(&mut self, cx: &mut Context<Self>) {
        let Some(rev) = self.rev.clone().filter(|_| self.between()) else {
            return;
        };
        let marked = self.marked_viewed();
        if marked.is_empty() {
            return;
        }
        let repo = self.repo.clone();
        let read =
            cx.background_spawn(async move { local_viewed::compare(&repo, Some(&rev), marked) });
        cx.spawn(async move |this, cx| {
            let found = read.await;
            let _ = this.update(cx, |this, cx| this.took_marked(found, cx));
        })
        .detach();
    }

    /// Takes what was read for a diff already shown, asked for again: all of its changes show.
    pub(crate) fn take_read(
        &mut self,
        read: super::Read,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pr.limiting = None;
        if let Some((base, rev)) = self.pr.full_range.take() {
            (self.base, self.rev) = (base, rev);
            (self.pr.range_start, self.commit) = (None, None);
            self.close_draft_kept(cx);
        }
        self.between = read.between;
        match self.base == read.base {
            true => self.reload_with(read.files, window, cx),
            false => self.start_from(read.base, Ok(read.files), window, cx),
        }
        self.compare_marked(cx);
    }

    /// Checks at once whether what the diff is of changed, as the user asked (`Refresh`). One
    /// limited to some commits shows all the changes again.
    pub(super) fn check_now(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.keeps_marks() {
            self.say_done("nothing to read again: these changes stay as they are", cx);
            return Ok(());
        }
        self.notice = None;
        self.check_asked = true;
        if self.pr.full_range.is_some() {
            let then = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.check_work_tree(window, cx)
            };
            return self.limit_then(None, then, window, cx);
        }
        self.check_work_tree(window, cx);
        Ok(())
    }

    /// Says that a check the user asked for is done.
    pub(super) fn say_checked(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.check_asked) {
            self.say_done("read again", cx);
        }
    }

    /// Lists the files of a diff between two revisions again once one of them is another commit.
    /// Not while it is limited to some of its commits, or a comment is being written on it.
    pub(super) fn follow_revisions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let busy = self.checking || self.loading.is_some() || self.drafting.is_some();
        let limited = self.pr.full_range.is_some() || self.pr.limiting.is_some();
        let follows = self.between() && !self.between.at.is_empty();
        let Some(rev) = (self.rev.clone()).filter(|_| follows && !busy && !limited) else {
            return;
        };
        // Two whole hashes are always the same commits.
        let fixed = [self.fork.as_ref().unwrap_or(&self.base), &rev];
        if fixed.iter().all(|rev| is_hash(rev)) {
            return self.say_checked(cx);
        }
        self.checking = true;
        let began = cx.background_executor().now();
        let (repo, base, scope) = (self.repo.clone(), self.base.clone(), self.scope.clone());
        let (fork, was) = (self.fork.clone(), self.between.at.clone());
        let marked = self.marked_viewed();
        let read = cx.background_spawn(async move {
            let at = ends(&repo, fork.as_deref().unwrap_or(&base), &rev);
            if at == was {
                return None;
            }
            let base = match &fork {
                Some(fork) => repo.merge_base(fork, &rev).map_err(|e| e.to_string()),
                None => Ok(base),
            };
            let (scope, rev) = (scope.as_deref(), Some(rev.as_str()));
            let read = base.and_then(|base| {
                let files = repo.changed(&base, rev, scope);
                Ok((files.map_err(|e| e.to_string())?, base))
            });
            let (files, base) = match read {
                Ok(read) => read,
                Err(error) => return Some(Err((at, error))),
            };
            let mut between = Between::read(&repo, &base, None, rev, scope);
            between.at = at;
            let moved = Moved {
                marked: local_viewed::compare(&repo, rev, marked),
                between,
                base,
            };
            Some(Ok((moved, files)))
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.checking = false;
                let now = cx.background_executor().now();
                this.check_took = now.saturating_duration_since(began);
                this.say_checked(cx);
                // Something was begun meanwhile: the next check finds them moved again.
                let busy = this.loading.is_some() || this.drafting.is_some();
                let limited = this.pr.full_range.is_some() || this.pr.limiting.is_some();
                let Some(read) = read.filter(|_| !busy && !limited) else {
                    return;
                };
                let (moved, files) = match read {
                    Ok(read) => read,
                    Err((at, error)) => {
                        // Said once: the diff stays as it was until one of them moves again.
                        this.between.at = at;
                        return this.fail(error, cx);
                    }
                };
                (this.base, this.between) = (moved.base, moved.between);
                this.took_marked(moved.marked, cx);
                this.status = Some("new commits; reloaded".into());
                this.show_files(files, window, cx);
            });
        })
        .detach();
    }

    /// The bar over some of the commits of a diff between two revisions.
    pub(super) fn part_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.pull.is_some() {
            return None;
        }
        let part = self.part_shown(cx)?;
        let border = cx.theme().border;
        Some(
            part.debug_selector(|| "part-bar".into())
                .px_3()
                .py_1()
                .text_sm()
                .border_b_1()
                .border_color(border)
                .into_any_element(),
        )
    }
}
