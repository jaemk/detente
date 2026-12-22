//! Limiting a pull request's diff to one commit, a range of commits, or the changes since the
//! viewer's last review (REVIEW-7).

use detente_core::github::Event;
use gpui::{Context, Window};

use super::{DiffView, changed};

impl DiffView {
    /// The pull request's commits in its timeline, oldest first: their oids and headlines.
    pub fn commits(&self) -> Vec<(String, String)> {
        let Some(pull) = &self.pull else {
            return Vec::new();
        };
        pull.timeline
            .iter()
            .filter_map(|item| match &item.event {
                Event::Commit { oid, headline } => Some((oid.clone(), headline.clone())),
                _ => None,
            })
            .collect()
    }

    /// Limits the pull request's diff to `base..rev`, or with `None` shows all its changes
    /// again, keeping the shown file when it is still changed. While limited, review threads
    /// are hidden and new comments refused, since their lines are the full range's.
    pub fn limit(
        &mut self,
        range: Option<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.pull.as_ref().ok_or("not a pull request")?;
        if self.pr.opening.is_some() {
            return Err("the pull request's commits are not here yet".into());
        }
        let full = self
            .pr
            .full_range
            .clone()
            .unwrap_or((self.base.clone(), self.rev.clone()));
        let (base, rev) = match range {
            Some((base, rev)) => (base, Some(rev)),
            None => full.clone(),
        };
        let files = changed(&self.repo, &base, rev.as_deref(), self.scope.as_deref())?;
        self.pr.full_range = ((base.clone(), rev.clone()) != full).then_some(full);
        if self.pr.full_range.is_none() {
            self.pr.range_start = None;
        }
        self.base = base;
        self.rev = rev;
        self.drafting = None;
        let shown = self.path().to_path_buf();
        let selected = files.iter().position(|f| f.path == shown).unwrap_or(0);
        self.files = files;
        self.files_listed(cx);
        self.select(selected, window, cx);
        Ok(())
    }

    /// The commits of the pull request the diff is limited to, oldest first: from the commit
    /// the base is the parent of through the revision. None when it is not limited.
    pub fn limited_commits(&self) -> Vec<String> {
        let commits = self.commits();
        let position =
            |oid: Option<&str>| commits.iter().position(|(c, _)| Some(c.as_str()) == oid);
        let first = position(self.base.strip_suffix('^'));
        match (first, position(self.rev.as_deref())) {
            (Some(first), Some(last)) if self.pr.full_range.is_some() => {
                let shown = first.min(last)..first.max(last) + 1;
                commits[shown].iter().map(|(c, _)| c.clone()).collect()
            }
            _ => Vec::new(),
        }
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
        let to = at(oid).ok_or(format!("{oid} is not a commit of the pull request"))?;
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

    /// Limits the diff to the changes since the commit the viewer last reviewed, to the head
    /// (across force-pushes, comparing the two heads).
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
        let head = pull.head_oid.clone();
        self.limit(Some((reviewed, head)), window, cx)
    }

    /// Limits the diff to the changes since the user last had the pull request open.
    pub fn since_left(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let since = (self.pr.since_left.clone()).ok_or("nothing changed since you were here")?;
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        let head = pull.head_oid.clone();
        self.limit(Some((since.from, head)), window, cx)
    }
}
