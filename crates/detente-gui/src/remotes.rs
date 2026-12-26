//! Fetching, pulling, and pushing the shown repository's branch (GITOPS-3), from the Git menu
//! and the counts in the file tree's header.

use detente_core::git::{Head, Repo};
use detente_core::operation::Started;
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

    fn run(self, repo: &Repo) -> Result<Started, String> {
        match self {
            Sync::Fetch => repo.fetch().map(Started::Done),
            Sync::Pull => repo.pull(),
            Sync::Push => repo.push_branch(false).map(Started::Done),
            Sync::Force => repo.push_branch(true).map(Started::Done),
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
        let (Some(repo), Some(checkout)) = (self.tree_repo(), &self.tree.checkout) else {
            return Vec::new();
        };
        let head = &checkout.head;
        let upstream = head.upstream.as_deref().unwrap_or_default();
        let mut buttons = Vec::new();
        let mut button = |id: &'static str, count: usize, icon, tip: String, what: Sync| {
            let repo = repo.clone();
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
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.sync_of(repo.clone(), what, window, cx)
                    })),
            )
        };
        let up = IconName::ArrowUp;
        if head.ahead > 0 {
            let tip = format!("Push {}: ahead of {upstream}", commits(head.ahead));
            button("tree-push", head.ahead, up, tip, Sync::Push);
        } else if checkout.unpublished {
            let why = match &head.upstream {
                Some(upstream) => format!("whose upstream {upstream} is gone"),
                None => "which has no upstream".into(),
            };
            let tip = format!("Push {}, {why}", checkout.label());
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
                match done {
                    Ok(done) => this.started(done, shown, window, cx),
                    Err(error) => {
                        this.read_marks_now(cx);
                        this.tell_failed(error, cx)
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Asks whether to replace what the remote's branch has, then pushes.
    pub fn ask_force_push(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Another may be shown by the time it is answered.
        if let Some(repo) = self.git_repo(cx) {
            let label = "Reading the branch...";
            self.with_repo(repo, label, window, cx, Repo::head, ask_force);
        }
    }
}

fn ask_force(
    this: &mut Workspace,
    head: Head,
    repo: Repo,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(branch) = head.branch else {
        return this.tell_failed("could not push: no branch is checked out", cx);
    };
    let name = crate::conflicts::repo_name(&repo);
    let detail = format!(
        "It replaces the remote's branch with {branch} of {name}. Commits there that yours does \
         not have are lost to others. It is refused when there are some you have not fetched."
    );
    let answer = window.prompt(
        PromptLevel::Warning,
        &format!("Push {branch} with force?"),
        Some(&detail),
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
