//! Fetching, pulling, and pushing the shown repository's branch (GITOPS-3), from the Git menu
//! and the counts in the file tree's header.

use detente_core::git::{Head, Repo};
use detente_core::operation::Started;
use detente_core::remotes::{Push, Pushed};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::{Disableable as _, Sizable as _};
use gpui::{Context, PromptLevel, Window, prelude::*};

use crate::workspace::Workspace;

/// What to do with the branch and its remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sync {
    Fetch,
    Pull,
    /// [`Sync::Pull`] with the changes in its way set aside, and put back after it.
    StashAndPull,
    Push(Push),
}

/// What it came to.
enum Synced {
    /// A fetch or a pull.
    Started(Started),
    Pushed(Pushed),
}

impl Sync {
    /// What is said while it lasts.
    fn label(&self) -> &'static str {
        match self {
            Sync::Fetch => "Fetching...",
            Sync::Pull | Sync::StashAndPull => "Pulling...",
            Sync::Push(_) => "Pushing...",
        }
    }

    fn run(self, repo: &Repo) -> Result<Synced, String> {
        match self {
            Sync::Fetch => repo.fetch().map(Started::Done).map(Synced::Started),
            Sync::Pull => repo.pull().map(Synced::Started),
            Sync::StashAndPull => {
                (repo.with_changes_aside("pull", Repo::pull)).map(Synced::Started)
            }
            Sync::Push(how) => repo.push_branch(how).map(Synced::Pushed),
        }
    }
}

/// How many of the commits a push would replace are named.
const TITLES: usize = 5;

/// `1 commit`, `2 commits`.
pub(crate) fn commits(count: usize) -> String {
    match count {
        1 => "1 commit".into(),
        count => format!("{count} commits"),
    }
}

impl Workspace {
    /// The buttons at the right of the file tree's header: push what the branch is ahead of its
    /// upstream by, or the branch when it is on no remote, and pull what it is behind by. In their
    /// place, push with force when that is only what the branch had before.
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
                    .on_click(cx.listener(move |this, _, window, cx| match &what {
                        Sync::Push(Push::Force) => this.ask_force_of(repo.clone(), window, cx),
                        what => this.sync_of(repo.clone(), what.clone(), window, cx),
                    })),
            )
        };
        let up = IconName::ArrowUp;
        if head.replaced {
            let branch = checkout.label();
            let tip = format!(
                "Push with Force...: {upstream} has {} {branch} had before it was amended, rebased, \
                 or reset",
                commits(head.behind)
            );
            let (icon, force) = (IconName::ArrowUpFromLine, Sync::Push(Push::Force));
            button("tree-force-push", head.ahead, icon, tip, force);
            return buttons;
        }
        if head.ahead > 0 {
            let tip = format!("Push {}: ahead of {upstream}", commits(head.ahead));
            button("tree-push", head.ahead, up, tip, Sync::Push(Push::Plain));
        } else if checkout.unpublished {
            let branch = checkout.label();
            let tip = match &head.upstream {
                Some(upstream) if head.gone => {
                    format!("Push {branch}, whose upstream {upstream} is gone")
                }
                Some(upstream) => {
                    format!("Push {branch} to {upstream}: how far apart they are is not known")
                }
                None => format!("Push {branch}, which has no upstream"),
            };
            button("tree-push", 0, up, tip, Sync::Push(Push::Plain));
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
                    Ok(Synced::Started(Started::WouldLose)) => {
                        let ask = crate::branches::stash_first("pull", "Stash and Pull");
                        ask_sync(ask, Sync::StashAndPull, shown, window, cx)
                    }
                    Ok(Synced::Started(done)) => this.started(done, shown, window, cx),
                    Ok(Synced::Pushed(done)) => this.pushed(done, shown, window, cx),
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

    /// Says what a push did, or asks about what kept it from being done.
    fn pushed(&mut self, done: Pushed, repo: Repo, window: &mut Window, cx: &mut Context<Self>) {
        match done {
            Pushed::Done(said) => self.did(said, repo, window, cx),
            Pushed::OfPull { branch, to, pull } => {
                let title = format!("Push {branch} to {to} as a new branch?");
                let detail = format!(
                    "It was made at the head of {pull}, and nothing says where that is from. Check \
                     Out in the pull request's Actions sets it, and a push then goes there."
                );
                let ask = (title, detail, "Push as New Branch");
                ask_sync(ask, Sync::Push(Push::New), repo, window, cx)
            }
            Pushed::Replaces {
                branch,
                to,
                at,
                commits: gone,
            } => {
                let count = commits(gone.len());
                let title = format!("Replace {count} of {to}?");
                let mut detail = format!("{branch} never had what is lost to others then:");
                for commit in gone.iter().take(TITLES) {
                    detail += &format!("\n{} {}", commit.name, commit.subject);
                }
                if let Some(more) = gone.len().checked_sub(TITLES).filter(|more| *more > 0) {
                    detail += &format!("\nand {more} more");
                }
                let what = Sync::Push(Push::Over(at));
                ask_sync((title, detail, "Replace"), what, repo, window, cx)
            }
        }
    }

    /// Asks whether to replace what the remote's branch has, then pushes.
    pub fn ask_force_push(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Another may be shown by the time it is answered.
        if let Some(repo) = self.git_repo(cx) {
            self.ask_force_of(repo, window, cx);
        }
    }

    fn ask_force_of(&mut self, repo: Repo, window: &mut Window, cx: &mut Context<Self>) {
        let label = "Reading the branch...";
        self.with_repo(repo, label, window, cx, Repo::head, ask_force);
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
         not have are lost to others. It is refused when there are some you have not fetched, and \
         asks about others' that you have."
    );
    let title = format!("Push {branch} with force?");
    let ask = (title, detail, "Push with Force");
    ask_sync(ask, Sync::Push(Push::Force), repo, window, cx)
}

/// Asks a question, with more of it, and does `what` in `repo` when `yes` is the answer.
fn ask_sync(
    (title, detail, yes): (String, String, &'static str),
    what: Sync,
    repo: Repo,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let answers = [yes, "Cancel"];
    let answer = window.prompt(PromptLevel::Warning, &title, Some(&detail), &answers, cx);
    cx.spawn_in(window, async move |this, cx| {
        if answer.await == Ok(0) {
            let _ = this.update_in(cx, |this, window, cx| this.sync_of(repo, what, window, cx));
        }
    })
    .detach();
}
