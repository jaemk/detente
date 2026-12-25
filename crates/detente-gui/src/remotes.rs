//! Fetching, pulling, and pushing the shown repository's branch (GITOPS-3), from the Git menu
//! and the counts in the file tree's header.

use detente_core::git::Repo;
use detente_core::remotes::Pulled;
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::{Disableable as _, Sizable as _};
use gpui::{Context, PromptLevel, Window, prelude::*};

use crate::workspace::Workspace;

/// What to do with the branch and its remote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sync {
    Fetch,
    Pull,
    Push,
    /// A push replacing what the remote's branch had.
    Force,
}

impl Sync {
    /// What is said while it lasts.
    fn label(self) -> &'static str {
        match self {
            Sync::Fetch => "Fetching...",
            Sync::Pull => "Pulling...",
            Sync::Push | Sync::Force => "Pushing...",
        }
    }

    fn run(self, repo: &Repo) -> Result<Pulled, String> {
        match self {
            Sync::Fetch => repo.fetch().map(Pulled::Done),
            Sync::Pull => repo.pull(),
            Sync::Push => repo.push_branch(false).map(Pulled::Done),
            Sync::Force => repo.push_branch(true).map(Pulled::Done),
        }
    }
}

/// `1 commit`, `2 commits`.
pub(crate) fn commits(count: usize) -> String {
    match count {
        1 => "1 commit".into(),
        count => format!("{count} commits"),
    }
}

impl Workspace {
    /// The buttons at the right of the file tree's header: push what the branch is ahead of its
    /// upstream by, or the branch when it is on no remote, and pull what it is behind by.
    pub(crate) fn sync_buttons(&self, cx: &mut Context<Self>) -> Vec<Button> {
        let checkout = self.tree_repo().and(self.tree.checkout.as_ref());
        let Some(checkout) = checkout else {
            return Vec::new();
        };
        let head = &checkout.head;
        let upstream = head.upstream.as_deref().unwrap_or_default();
        let mut buttons = Vec::new();
        let mut button = |id: &'static str, count: usize, icon, tip: String, what: Sync| {
            buttons.push(
                Button::new(id)
                    .ghost()
                    .xsmall()
                    .compact()
                    .flex_none()
                    .icon(icon)
                    .when(count > 0, |b| b.label(count.to_string()))
                    .tooltip(tip)
                    .disabled(self.syncing)
                    .debug_selector(move || id.into())
                    .on_click(cx.listener(move |this, _, window, cx| this.sync(what, window, cx))),
            )
        };
        let up = IconName::ArrowUp;
        if head.ahead > 0 {
            let tip = format!("Push {}: ahead of {upstream}", commits(head.ahead));
            button("tree-push", head.ahead, up, tip, Sync::Push);
        } else if checkout.unpublished {
            let tip = format!("Push {}, which has no upstream", checkout.label());
            button("tree-push", 0, up, tip, Sync::Push);
        }
        if head.behind > 0 {
            let tip = format!("Pull {}: behind {upstream}", commits(head.behind));
            button(
                "tree-pull",
                head.behind,
                IconName::ArrowDown,
                tip,
                Sync::Pull,
            );
        }
        buttons
    }

    /// Fetches, pulls, or pushes the shown repository's branch off the UI thread, one at a time,
    /// and says what that did. A pull that stops for conflicts shows them.
    pub fn sync(&mut self, what: Sync, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(repo) = self.git_repo(cx) {
            self.sync_of(repo, what, window, cx);
        }
    }

    fn sync_of(&mut self, repo: Repo, what: Sync, window: &mut Window, cx: &mut Context<Self>) {
        if self.syncing {
            self.tell("wait for the fetch, pull, or push under way", cx);
            return;
        }
        self.syncing = true;
        let shown = repo.clone();
        let done = crate::busy::transfer(what.label(), cx, async move { what.run(&repo) });
        cx.spawn_in(window, async move |this, cx| {
            let done = done.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.syncing = false;
                this.read_marks_now(cx);
                match done {
                    Ok(Pulled::Done(said)) => this.tell_done(said, cx),
                    Ok(Pulled::Conflicts) => this.show_conflicts_of(shown, window, cx),
                    Err(error) => this.tell_failed(error, cx),
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Asks whether to replace what the remote's branch has, then pushes.
    pub fn ask_force_push(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Another may be shown by the time it is answered.
        let Some(repo) = self.git_repo(cx) else {
            return;
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            "Replace the remote's branch?",
            Some(
                "Commits there that yours does not have are lost to others. It is refused when it \
                 has commits you have not fetched.",
            ),
            &["Push with Force", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.sync_of(repo, Sync::Force, window, cx)
                });
            }
        })
        .detach();
    }
}
