//! Fetching, pulling, and pushing the shown repository's branch (GITOPS-3), from the Git menu
//! and the counts in the file tree's header.

use detente_core::git::Repo;
use detente_core::operation::Started;
use detente_core::remotes::{From, Join, Kept, Push, Pushed};
use detente_core::stack::{StackPush, ToPush};
use detente_core::unsent::listed;
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::{Disableable as _, Sizable as _};
use gpui::{Context, PromptLevel, Window, prelude::*};

use crate::workspace::Workspace;

/// What a question was about, for its answer to be about that too.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Of {
    /// The branch that was checked out.
    branch: String,
    /// Where it was pushed to (`origin/fix`), or what a pull was from, when that was in it.
    to: Option<String>,
    from: Option<String>,
}

impl Of {
    /// Why an answer is not to be followed any more, if so.
    fn check(&self, repo: &Repo) -> Result<(), String> {
        let Of { branch, to, from } = self;
        repo.still_on(Some(branch))?;
        match (to, from) {
            (Some(to), _) if repo.pushes_to()?.1 != *to => {
                Err(format!("{branch} is not pushed to {to} any more"))
            }
            (_, Some(from)) if repo.head()?.upstream.as_ref() != Some(from) => {
                Err(format!("{from} is not the upstream of {branch} any more"))
            }
            _ => Ok(()),
        }
    }
}

/// What is said of a push when the window it was begun in is closed: why it was not done.
fn late(done: &Pushed) -> Option<String> {
    match done {
        Pushed::Done(_) => None,
        Pushed::OfPull { branch, pull, .. } => Some(format!(
            "{branch} was not pushed: it was made at the head of {pull}"
        )),
        Pushed::Refused { branch, to, .. } | Pushed::Replaces { branch, to, .. } => Some(format!(
            "{branch} was not pushed: {to} has commits it does not"
        )),
    }
}

/// What to do with the branch and its remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sync {
    Fetch,
    /// From another remote than the branch's, this branch of it (`origin/fix`) too.
    FetchFrom(String, String),
    /// With how to join what both have, when that was asked.
    Pull(Option<Join>),
    /// From the branch of its name at a remote, which is its upstream from then on.
    PullFrom(String),
    /// [`Sync::Pull`] with the changes in its way set aside, and put back after it.
    StashAndPull(Option<Join>),
    Push(Push),
    /// The branches of a stack, and those the remote does not have yet too when `true`.
    PushStack(StackPush, bool),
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
            Sync::Fetch | Sync::FetchFrom(..) => "Fetching...",
            Sync::Pull(_) | Sync::PullFrom(_) | Sync::StashAndPull(_) => "Pulling...",
            Sync::Push(_) | Sync::PushStack(..) => "Pushing...",
        }
    }

    fn run(self, repo: &Repo) -> Result<Synced, String> {
        match self {
            Sync::Fetch => repo.fetch().map(Started::Done).map(Synced::Started),
            Sync::FetchFrom(remote, to) => (repo.fetch_from(&remote, &to))
                .map(Started::Done)
                .map(Synced::Started),
            Sync::Pull(join) => repo.pull(join).map(Synced::Started),
            Sync::PullFrom(remote) => {
                repo.follow(&remote)?;
                repo.pull(None).map(Synced::Started)
            }
            Sync::StashAndPull(join) => repo
                .with_changes_aside("pull", |repo| repo.pull(join))
                .map(Synced::Started),
            Sync::Push(how) => repo.push_branch(how).map(Synced::Pushed),
            Sync::PushStack(push, new) => (repo.push_stack(&push, new))
                .map(Started::Done)
                .map(Synced::Started),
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
                        what => this.sync_of(repo.clone(), what.clone(), None, window, cx),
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
                Sync::Pull(None),
            );
        }
        buttons
    }

    /// Fetches, pulls, or pushes the shown repository's branch off the UI thread, one at a time,
    /// and says what that did. A pull that stops for conflicts shows them.
    pub fn sync(&mut self, what: Sync, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(repo) = self.git_repo(cx) {
            self.sync_of(repo, what, None, window, cx);
        }
    }

    /// Does `what`, which is the answer to a question about `of` when there was one.
    fn sync_of(
        &mut self,
        repo: Repo,
        what: Sync,
        of: Option<Of>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.syncing {
            self.tell("wait for the fetch, pull, or push under way", cx);
            return;
        }
        self.syncing = true;
        self.forget_failure();
        let shown = repo.clone();
        let join = match what {
            Sync::Pull(join) | Sync::StashAndPull(join) => join,
            _ => None,
        };
        let (label, steps) = (what.label(), matches!(what, Sync::StashAndPull(_)));
        let work = async move {
            let branch = repo.checked_out().unwrap_or_default();
            let done = match of.map_or(Ok(()), |of| of.check(&repo)) {
                Ok(()) => what.run(&repo),
                Err(why) => Err(why),
            };
            // What is asked about next, as a pull that makes it the upstream left it.
            let asks = matches!(
                done,
                Ok(Synced::Started(Started::WouldLose | Started::Apart { .. }))
            );
            let head = asks.then(|| repo.head().ok()).flatten();
            let from = head.and_then(|head| head.upstream);
            let of = Of {
                branch,
                to: None,
                from,
            };
            (done, of)
        };
        let went = |(done, _): &(Result<Synced, _>, Of)| {
            matches!(done, Ok(Synced::Started(Started::Done(_))))
        };
        let done = match steps {
            true => crate::busy::steps(label, true, cx, work, went),
            false => crate::busy::transfer(label, cx, work),
        };
        cx.spawn_in(window, async move |this, cx| {
            let (done, of) = done.await;
            let late = match &done {
                Ok(Synced::Started(done)) => crate::branches::late(done),
                Ok(Synced::Pushed(done)) => late(done),
                Err(error) => Some(error.clone()),
            };
            let late = crate::branches::told_in_front(late, &shown);
            let told = this.update_in(cx, |this, window, cx| {
                this.syncing = false;
                match done {
                    Ok(Synced::Started(Started::WouldLose)) => {
                        let (title, detail, yes) =
                            crate::branches::stash_first("pull", "Stash and Pull");
                        let answers = vec![(yes, Sync::StashAndPull(join))];
                        ask_sync(&title, &detail, answers, (shown, of), window, cx)
                    }
                    Ok(Synced::Started(Started::Apart {
                        branch,
                        upstream,
                        ours,
                        theirs,
                    })) => {
                        let title = format!("Merge or rebase {branch}?");
                        let detail = format!(
                            "{branch} has {} that {upstream} does not have, which has {} that {branch} \
                             does not. Merge adds a commit that joins them. Rebase puts yours on top of \
                             the others. To do one for every pull: `git config pull.rebase false` \
                             merges, `true` rebases.",
                            commits(ours),
                            commits(theirs)
                        );
                        let answers = vec![
                            ("Merge", Sync::Pull(Some(Join::Merge))),
                            ("Rebase", Sync::Pull(Some(Join::Rebase))),
                        ];
                        ask_sync(&title, &detail, answers, (shown, of), window, cx)
                    }
                    Ok(Synced::Started(done)) => this.started(done, shown, window, cx),
                    Ok(Synced::Pushed(done)) => this.pushed(done, shown, window, cx),
                    Err(error) => {
                        this.read_marks_now(cx);
                        this.tell_failed(error, cx)
                    }
                }
            });
            if told.is_err() {
                late(cx);
            }
        })
        .detach();
        cx.notify();
    }

    /// Says what a push did, or asks about what kept it from being done.
    fn pushed(&mut self, done: Pushed, repo: Repo, window: &mut Window, cx: &mut Context<Self>) {
        let of = |branch: &str, to: &str| Of {
            branch: branch.into(),
            to: Some(to.into()),
            from: None,
        };
        match done {
            Pushed::Done(said) => self.did(said, repo, window, cx),
            Pushed::OfPull { branch, to, pull } => {
                let title = format!("Push {branch} to {to} as a new branch?");
                let detail = format!(
                    "It was made at the head of {pull}, and nothing says where that is from. Check \
                     Out in the pull request's Actions sets it, and a push then goes there."
                );
                let of = of(&branch, &format!("{to}/{branch}"));
                let answers = vec![("Push as New Branch", Sync::Push(Push::New))];
                ask_sync(&title, &detail, answers, (repo, of), window, cx)
            }
            Pushed::Refused {
                branch,
                to,
                has,
                from,
            } => {
                let force = "Git > Push with Force... replaces them.";
                let more = format!("It has commits {branch} does not.");
                let fetch = match &from {
                    From::Upstream => Sync::Fetch,
                    From::New(remote) | From::Other(remote) => {
                        Sync::FetchFrom(remote.clone(), to.clone())
                    }
                };
                let (title, detail, answer) = match (has, from) {
                    (Kept::More, From::Upstream) => (
                        format!("Pull from {to} first?"),
                        format!("{more} Pull brings them here, to push again after that. {force}"),
                        ("Pull", Sync::Pull(None)),
                    ),
                    (Kept::More, From::New(remote)) => (
                        format!("Pull from {to} first?"),
                        format!(
                            "{more} Pull makes it the upstream of {branch} and brings them here, \
                             to push again after that. {force}"
                        ),
                        ("Pull", Sync::PullFrom(remote)),
                    ),
                    // Its upstream, which a pull is from, is another branch.
                    (Kept::More, From::Other(_)) => (
                        format!("Fetch from {to} first?"),
                        format!(
                            "{more} Fetch them, and merge {to} (Git > Merge...) to push again \
                             after that. {force}"
                        ),
                        ("Fetch", fetch),
                    ),
                    (Kept::Older, _) => (
                        format!("Replace what {to} has?"),
                        format!(
                            "It has commits {branch} had before it was amended, rebased, or reset."
                        ),
                        ("Push with Force", Sync::Push(Push::Force)),
                    ),
                    (Kept::Unseen, _) => (
                        format!("Fetch from {to} first?"),
                        "It has commits that were not seen here, which would be lost. Fetch them, \
                         and look at them before you replace them."
                            .to_owned(),
                        ("Fetch", fetch),
                    ),
                };
                self.read_marks_now(cx);
                let about = (repo, of(&branch, &to));
                ask_sync(&title, &detail, vec![answer], about, window, cx)
            }
            Pushed::Replaces {
                branch,
                to,
                at,
                commits: gone,
            } => {
                let count = commits(gone.len());
                let title = format!("Replace {count} of {to}?");
                let mut detail =
                    format!("{branch} does not have these, which are gone from {to} then:");
                for commit in gone.iter().take(TITLES) {
                    let (name, author) = (&commit.name, &commit.author);
                    detail += &format!("\n{name} {} (by {author})", commit.subject);
                }
                if let Some(more) = gone.len().checked_sub(TITLES).filter(|more| *more > 0) {
                    detail += &format!("\nand {more} more");
                }
                let answers = vec![("Replace", Sync::Push(Push::Over(at)))];
                ask_sync(
                    &title,
                    &detail,
                    answers,
                    (repo, of(&branch, &to)),
                    window,
                    cx,
                )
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
        self.with_repo(repo, label, window, cx, Repo::pushes_to, ask_force);
    }

    /// Asks whether to push the branch checked out with those of the stack under it, then does.
    pub fn ask_push_stack(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(repo) = self.git_repo(cx) {
            let label = "Reading the branches...";
            self.with_repo(repo, label, window, cx, Repo::stack_to_push, ask_stack);
        }
    }
}

/// Asks whether to push the branches of `push`, or says that there are none.
fn ask_stack(
    this: &mut Workspace,
    push: StackPush,
    repo: Repo,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let StackPush {
        top,
        branches,
        new,
        left,
    } = &push;
    let left = (!left.is_empty()).then(|| {
        let (names, are) = (listed(left), if left.len() == 1 { "is" } else { "are" });
        format!("{names} {are} left out: gone from the remote, or of a pull request")
    });
    if branches.is_empty() && new.is_empty() {
        let said = left.unwrap_or_else(|| format!("{top} and the branches below it are pushed"));
        return this.tell(said, cx);
    }
    let line = |one: &ToPush| {
        let replaced = match one.replaced {
            0 => String::new(),
            count => format!(", replacing {count}"),
        };
        format!(
            "{} to {}: {}{replaced}",
            one.branch,
            one.to,
            commits(one.new)
        )
    };
    let mut detail: Vec<String> = branches.iter().map(line).collect();
    if !new.is_empty() {
        detail.push("Not on the remote yet:".into());
        detail.extend(new.iter().map(line));
    }
    detail.extend(left);
    detail.push("The remote takes all of them, or none.".into());
    let some = |count: usize| match count {
        1 => "1 branch".to_owned(),
        count => format!("{count} branches"),
    };
    let title = match branches.len() {
        0 => format!("Push {} not on the remote yet?", some(new.len())),
        count => format!("Push {} of the stack?", some(count)),
    };
    let of = Of {
        branch: top.clone(),
        to: None,
        from: None,
    };
    let answers = match (branches.is_empty(), new.is_empty()) {
        (true, _) => vec![("Push", Sync::PushStack(push, true))],
        (_, true) => vec![("Push", Sync::PushStack(push, false))],
        _ => vec![
            ("Push", Sync::PushStack(push.clone(), false)),
            ("Push New Ones Too", Sync::PushStack(push, true)),
        ],
    };
    ask_sync(&title, &detail.join("\n"), answers, (repo, of), window, cx)
}

fn ask_force(
    _: &mut Workspace,
    (branch, to): (String, String),
    repo: Repo,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let name = crate::conflicts::repo_name(&repo);
    let detail = format!(
        "It replaces {to} with {branch} of {name}. Commits there that {branch} does not have are \
         gone then. You are asked first about those of others, and it is refused when there are some \
         you have not fetched."
    );
    let title = format!("Push {branch} with force?");
    let answers = vec![("Push with Force", Sync::Push(Push::Force))];
    let of = Of {
        branch,
        to: Some(to),
        from: None,
    };
    ask_sync(&title, &detail, answers, (repo, of), window, cx)
}

/// Asks a question, with more of it, and does in the repository what goes with the answer given,
/// if what it was about is as it was.
fn ask_sync(
    title: &str,
    detail: &str,
    answers: Vec<(&'static str, Sync)>,
    (repo, of): (Repo, Of),
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let mut labels: Vec<&str> = answers.iter().map(|(label, _)| *label).collect();
    labels.push("Cancel");
    let answer = window.prompt(PromptLevel::Warning, title, Some(detail), &labels, cx);
    cx.spawn_in(window, async move |this, cx| {
        let Some((_, what)) = answer.await.ok().and_then(|n| answers.into_iter().nth(n)) else {
            return;
        };
        let _ = this.update_in(cx, |this, window, cx| {
            this.sync_of(repo, what, Some(of), window, cx)
        });
    })
    .detach();
}
