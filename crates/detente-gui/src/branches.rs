//! Branches (GITOPS-4) and stashes (GITOPS-7) of the shown repository, picked, named, and acted
//! on in the palette's list.

use std::path::PathBuf;

use detente_core::branches::{self, Applied, Branch, Deleted, Left, Stash, Switched};
use detente_core::git::Repo;
use detente_core::operation::{Operation, Started};
use gpui::{App, AsyncApp, Context, PromptLevel, SharedString, Task, Window};

use crate::palette::{Entry, Typed};
use crate::workspace::Workspace;

/// What to do with the branches or stashes of this repository, which another may be shown in
/// place of meanwhile: the choice made in a list.
#[derive(Debug, Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct GitChoice(pub Choice, pub Repo);

#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    /// Check it out.
    Switch(Branch),
    /// Make a branch of this name at a revision, or `HEAD`, and check it out.
    Create(String, Option<String>),
    /// Ask for a new name for this branch.
    AskRename(String),
    Rename(String, String),
    /// Delete this branch, also with this many commits that no other has.
    Delete(String, usize),
    /// Remove the folder this branch is checked out in, then delete it.
    DeleteWithFolder(String, PathBuf, usize),
    /// Ask for the name of a branch to make at this revision.
    NameAt(String),
    /// Say what moving the branch checked out (its name) to this revision leaves behind, and ask.
    AskReset(String, String),
    /// Move it there, keeping what the commits left behind changed when `true`, if it is as it was.
    Reset(String, bool, Left),
    /// Take back this commit, the last one of this branch, or of none, keeping what it changed.
    UndoCommit(String, Option<String>),
    /// Ask for the name of a tag to make at this revision.
    TagAt(String),
    Tag(String, String),
    DeleteTag(String),
    /// Check out this commit, and no branch.
    Detach(String),
    /// Do one of [`Choice::Switch`], [`Choice::Create`], and [`Choice::Detach`], leaving the
    /// commits up to this one, which are on no branch.
    Leave(String, Box<Choice>),
    /// Start this operation with this branch or commit (GITOPS-5).
    Start(Operation, String, On),
    /// List the commits from this one on, to rebase them as they are edited.
    Edit(String),
    /// Set the changes aside, as this message.
    Stash(String),
    /// [`Choice::Stash`], then another.
    StashThen(String, Box<Choice>),
    /// List what can be done with it.
    Stashed(Stash),
    ShowStash(Stash),
    /// Make its changes again, dropping it then when `true`.
    ApplyStash(Stash, bool),
    DropStash(Stash),
}

/// What an operation is started on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct On {
    /// The branch, or none, that has to be what is checked out still, when that matters.
    pub still: Option<Option<String>>,
    /// Whether the changes in its way are set aside, and put back after it.
    pub stash: bool,
    /// Whether a rebase moves the other branches at its commits along, once that was asked.
    pub along: Option<bool>,
}

/// What starting an operation came to.
enum Begun {
    Started(Started),
    /// Nothing yet: these branches are at the commits to rebase.
    Under(Vec<String>),
}

/// What checking something out came to.
enum Out {
    Switched(Switched),
    /// Nothing yet: this many commits, up to this one, are on no branch.
    Leaves(String, usize),
}

/// The entry that makes `choice` in `repo`.
fn entry(repo: &Repo, choice: Choice, title: impl Into<String>, doc: impl Into<String>) -> Entry {
    Entry::new(
        GitChoice(choice, repo.clone()),
        title,
        Some(doc.into()).filter(|d| !d.is_empty()),
    )
}

/// `text` as a name, with a dash for each run of spaces: git takes none.
fn dashed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join("-")
}

/// Makes an entry with `make` of a new name typed, to be beside those named `names`, or says why
/// it cannot be one. A name that ends in `/` or `.` has the rest of it still to come.
fn named(names: Vec<String>, make: impl Fn(&str) -> Entry + 'static) -> Typed {
    Box::new(move |text| {
        let name = dashed(text);
        if name.ends_with(['/', '.']) {
            return None;
        }
        let allowed =
            branches::refuse_name(&name).and_then(|()| branches::refuse_taken(&names, &name));
        Some(match allowed {
            Ok(()) => make(&name),
            Err(why) => Entry::refused(why),
        })
    })
}

/// The names of the local ones of `all`, which a new one's cannot be.
fn local_names(all: &[Branch]) -> Vec<String> {
    let local = all.iter().filter(|b| b.remote.is_none());
    local.map(|b| b.name.clone()).collect()
}

/// What is said while changes are set aside.
const STASHING: &str = "Stashing the changes...";

/// What is said over the offer to stash the changes a switch would lose.
pub(crate) const SWITCH_LOSES: &str =
    "Switching would overwrite some of them. Git > Stashes... brings them back.";

/// What is asked before `to` is checked out when that leaves `count` commits on no branch
/// (`Repo::leaves`).
pub(crate) fn leave_question(count: usize, to: &str) -> (String, String) {
    let (made, are) = match count {
        1 => ("It was made", "It is"),
        _ => ("They were made", "They are"),
    };
    (
        format!("Leave {} on no branch?", crate::remotes::commits(count)),
        format!(
            "{made} with no branch checked out. {are} not listed any more once {to} is, and git \
             deletes such commits in time."
        ),
    )
}

/// What is asked when changes that are not committed keep git from `doing` something: whether to
/// set them aside for it, which is `yes`.
pub(crate) fn stash_first(doing: &str, yes: &'static str) -> (String, String, &'static str) {
    (
        format!("Stash your changes and {doing}?"),
        "They are in its way. They are put back once it is done, and stay in Git > Stashes... when \
         it stops for conflicts."
            .into(),
        yes,
    )
}

/// What is said over the question whether to move `count` branches along.
fn move_along(count: usize) -> String {
    let (are, stay) = match count {
        1 => ("It is at a commit", "Left, it keeps the commit it is at."),
        _ => (
            "They are at commits",
            "Left, they keep the commits they are at.",
        ),
    };
    format!(
        "{are} to rebase, as the branches of a stack are. {stay} `git config rebase.updateRefs \
         true` always moves such branches, `false` never does."
    )
}

fn about(branch: &Branch) -> String {
    let place = match &branch.folder {
        Some(folder) => format!("in {}, ", crate::start::home_relative(folder)),
        None if branch.current => "checked out, ".to_owned(),
        None => String::new(),
    };
    format!("{place}{}: {}", branch.age, branch.subject)
}

/// Which branches are listed, and for what.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Switch,
    Rename,
    Delete,
    /// Into the one checked out.
    Merge,
    /// To put the one checked out on.
    Rebase,
}

/// Asks whether to move `branch` to `rev`, and what to do with the changes of the commits it
/// then leaves behind.
fn ask_reset(
    branch: String,
    rev: String,
    left: Left,
    repo: Repo,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let title = format!("Reset {branch} to {}?", crate::short_rev(&rev));
    let commits = crate::remotes::commits(left.commits);
    let mut detail = match left.commits {
        0 => format!("It moves {branch} forward."),
        _ => format!("{commits} of {branch} will no longer be in it."),
    };
    if left.alone > 0 {
        let alone = match left.alone == left.commits {
            true if left.commits == 1 => "It is".into(),
            true => "They are".into(),
            false if left.alone == 1 => "1 is".into(),
            false => format!("{} are", left.alone),
        };
        detail += &format!(" {alone} on no other branch.");
    }
    if left.commits > 0 {
        detail += " Keep Changes leaves what they changed staged in the work tree.";
    }
    detail += match left.commits {
        0 => " Changes that are not committed stay, no longer staged.",
        _ => " Changes that are not committed stay; Drop Changes unstages them.",
    };
    let answers: &[&str] = match left.commits {
        0 => &["Reset", "Cancel"],
        _ => &["Keep Changes", "Drop Changes", "Cancel"],
    };
    let answer = window.prompt(PromptLevel::Warning, &title, Some(&detail), answers, cx);
    cx.spawn_in(window, async move |this, cx| {
        let keep = match (answer.await, left.commits) {
            (Ok(0), 1..) => true,
            (Ok(0), 0) | (Ok(1), 1..) => false,
            _ => return,
        };
        let _ = this.update_in(cx, |this, window, cx| {
            this.git_choice(Choice::Reset(rev, keep, left), repo, window, cx)
        });
    })
    .detach();
}

/// What is said of `done` when the window it was begun in is closed: what is left to look at.
pub(crate) fn late(done: &Started) -> Option<String> {
    match done {
        Started::Done(_) => None,
        Started::StashKept(said) | Started::StashConflicts(said) => Some(said.clone()),
        Started::Conflicts => Some("there are conflicts to resolve".into()),
        Started::WouldLose | Started::Apart { .. } => Some("it was not begun".into()),
    }
}

/// Says in the window in front what was `late` to be said of `repo` in the one it was begun in.
pub(crate) fn told_in_front(late: Option<String>, repo: &Repo) -> impl FnOnce(&AsyncApp) + use<> {
    let late = late.map(|said| format!("{}: {said}", crate::conflicts::repo_name(repo)));
    move |cx| {
        if let Some(late) = late {
            cx.update(|cx| crate::instance::tell_in_front(late, cx));
        }
    }
}

impl Workspace {
    /// The repository git commands act on: that of the shown view, else the window's.
    pub(crate) fn git_repo(&mut self, cx: &mut Context<Self>) -> Option<Repo> {
        let repo = self.shown_repo(cx);
        if repo.is_none() {
            self.tell("no repository is shown", cx);
        }
        repo
    }

    /// Runs `work` on `repo` off the UI thread, saying `label` while it lasts, then `done` with
    /// what it made.
    pub(crate) fn with_repo<T: Send + 'static>(
        &mut self,
        repo: Repo,
        label: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&Repo) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, T, Repo, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.forget_failure();
        let working = crate::busy::spawn(label, cx, async move {
            let made = work(&repo);
            (made, repo)
        });
        self.once_worked(working, |_| None, window, cx, done)
    }

    /// Does `done` with what `working` made of its repository, or says why it did not. When this
    /// window is closed by then, an error is said in another, or what `late` has to say.
    fn once_worked<T: Send + 'static>(
        &mut self,
        working: Task<(Result<T, String>, Repo)>,
        late: fn(&T) -> Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, T, Repo, &mut Window, &mut Context<Self>) + 'static,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let (made, repo) = working.await;
            let late = match &made {
                Ok(made) => late(made),
                Err(error) => Some(error.clone()),
            };
            let late = told_in_front(late, &repo);
            let told = this.update_in(cx, |this, window, cx| match made {
                Ok(made) => done(this, made, repo, window, cx),
                Err(error) => this.tell_failed(error, cx),
            });
            if told.is_err() {
                late(cx);
            }
        })
        .detach();
    }

    /// Lists the shown repository's branches to do `pick` with the one chosen. When switching,
    /// a name typed that no branch has makes one.
    pub fn pick_branch(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.git_repo(cx) else {
            return;
        };
        let placeholder = match pick {
            Pick::Switch => "Switch to a branch, or type a new one's name",
            Pick::Rename => "The branch to rename",
            Pick::Delete => "The branch to delete",
            Pick::Merge => "The branch to merge into the one checked out",
            Pick::Rebase => "The branch to rebase the one checked out onto",
        };
        let from = repo.clone();
        self.palette_read(
            placeholder,
            "no branches match",
            move || from.branch_list().map_err(|e| e.to_string()),
            move |all| {
                let listed: Vec<String> = (all.iter())
                    .flat_map(|b| [b.name.clone(), b.rev()])
                    .collect();
                let names = local_names(&all);
                let entries = (all.into_iter())
                    .filter(|b| match pick {
                        Pick::Switch => !b.twin,
                        Pick::Rename => b.remote.is_none(),
                        Pick::Delete => b.remote.is_none() && !b.current,
                        Pick::Merge | Pick::Rebase => !b.current,
                    })
                    .map(|b| {
                        let (rev, doc) = (b.rev(), about(&b));
                        let choice = match pick {
                            Pick::Switch => Choice::Switch(b),
                            Pick::Rename => Choice::AskRename(b.name),
                            Pick::Delete => Choice::Delete(b.name, 0),
                            Pick::Merge => Choice::Start(Operation::Merge, b.short, On::default()),
                            Pick::Rebase => {
                                Choice::Start(Operation::Rebase, b.short, On::default())
                            }
                        };
                        entry(&repo, choice, rev, doc)
                    })
                    .collect();
                let make = named(names, move |name| {
                    let create = Choice::Create(name.into(), None);
                    let title = format!("New branch {name}");
                    entry(&repo, create, title, "from what is checked out")
                });
                // One listed is switched to.
                let new = move |text: &str| {
                    let new = !listed.contains(&dashed(text));
                    new.then(|| make(text)).flatten()
                };
                let new: Option<Typed> = (pick == Pick::Switch).then(|| Box::new(new) as _);
                Ok((entries, new))
            },
            window,
            cx,
        );
    }

    /// Asks for the name of a branch to make at `from`, or `HEAD`.
    pub fn name_branch(
        &mut self,
        from: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(repo) = self.git_repo(cx) {
            self.name_branch_of(repo, from, window, cx);
        }
    }

    fn name_branch_of(
        &mut self,
        repo: Repo,
        from: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = match &from {
            None => "from what is checked out".to_owned(),
            Some(from) => format!("at {}", from.get(..8).unwrap_or(from)),
        };
        let read = repo.clone();
        self.palette_read(
            "The new branch's name",
            "type a name",
            move || read.branch_list().map_err(|e| e.to_string()),
            move |all| {
                let make = named(local_names(&all), move |name| {
                    let create = Choice::Create(name.into(), from.clone());
                    entry(&repo, create, format!("New branch {name}"), at.clone())
                });
                Ok((Vec::new(), Some(make)))
            },
            window,
            cx,
        );
    }

    /// Asks what to stash the changes as.
    pub fn ask_stash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.git_repo(cx) else {
            return;
        };
        let entries = vec![entry(
            &repo,
            Choice::Stash(String::new()),
            "Stash without a message",
            "staged changes and untracked files too",
        )];
        let make = move |message: &str| {
            let stash = Choice::Stash(message.into());
            Some(entry(
                &repo,
                stash,
                format!("Stash as \"{message}\""),
                "staged changes and untracked files too",
            ))
        };
        self.palette_show(entries, "A message for the stash", "", window, cx);
        self.palette_types("", Box::new(make), window, cx);
    }

    /// Lists the stashes.
    pub fn list_stashes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.git_repo(cx) else {
            return;
        };
        let from = repo.clone();
        self.palette_read(
            "A stash",
            "no stashes match",
            move || from.stashes().map_err(|e| e.to_string()),
            move |all| {
                if all.is_empty() {
                    return Err("there are no stashes".into());
                }
                let entries = (all.into_iter())
                    .map(|stash| {
                        let (title, age) = (stash.message.clone(), stash.age.clone());
                        entry(&repo, Choice::Stashed(stash), title, age)
                    })
                    .collect();
                Ok((entries, None))
            },
            window,
            cx,
        );
    }

    /// Does what was chosen in one of the lists, in `repo`.
    pub fn git_choice(
        &mut self,
        choice: Choice,
        repo: Repo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match choice {
            Choice::Switch(branch) if branch.current => {
                self.tell(format!("{} is checked out", branch.name), cx)
            }
            Choice::Switch(Branch {
                folder: Some(folder),
                ..
            }) => self.show_in_window(folder, cx),
            Choice::Switch(_) | Choice::Create(..) | Choice::Detach(_) => {
                self.check_out(choice, None, repo, window, cx)
            }
            Choice::Leave(at, choice) => self.check_out(*choice, Some(at), repo, window, cx),
            Choice::AskRename(from) => {
                let (read, text) = (repo.clone(), from.clone());
                self.palette_read(
                    "The branch's new name",
                    "type another name",
                    move || read.branch_list().map_err(|e| e.to_string()),
                    move |all| {
                        let mut names = local_names(&all);
                        names.retain(|name| *name != from);
                        let old = from.clone();
                        let make = named(names, move |to| {
                            let rename = Choice::Rename(from.clone(), to.into());
                            entry(&repo, rename, format!("Rename {from} to {to}"), "")
                        });
                        let other = move |text: &str| (text != old).then(|| make(text)).flatten();
                        Ok((Vec::new(), Some(Box::new(other))))
                    },
                    window,
                    cx,
                );
                self.palette_text(text, window, cx);
            }
            Choice::Rename(from, to) => {
                let work = move |repo: &Repo| repo.rename_branch(&from, &to);
                self.with_repo(repo, "Renaming the branch...", window, cx, work, Self::did);
            }
            Choice::Delete(name, alone) => {
                let of = name.clone();
                let work = move |repo: &Repo| repo.delete_branch(&of, alone);
                self.with_repo(
                    repo,
                    "Deleting the branch...",
                    window,
                    cx,
                    work,
                    |this, done, repo, window, cx| this.deleted(name, done, repo, window, cx),
                );
            }
            Choice::DeleteWithFolder(name, folder, alone) => {
                let of = name.clone();
                let work = move |repo: &Repo| repo.delete_with_folder(&of, &folder, alone);
                self.with_repo(
                    repo,
                    "Removing the folder...",
                    window,
                    cx,
                    work,
                    |this, done, repo, window, cx| this.deleted(name, done, repo, window, cx),
                );
            }
            Choice::NameAt(rev) => self.name_branch_of(repo, Some(rev), window, cx),
            Choice::AskReset(branch, rev) => {
                let read = {
                    let rev = rev.clone();
                    let branch = branch.clone();
                    move |repo: &Repo| {
                        let left = repo.left_by(&rev)?;
                        repo.still_on(Some(&branch)).map(|()| left)
                    }
                };
                self.with_repo(
                    repo,
                    "Reading the commits...",
                    window,
                    cx,
                    read,
                    move |_, left, repo, window, cx| ask_reset(branch, rev, left, repo, window, cx),
                );
            }
            Choice::Reset(rev, keep, left) => {
                let work = move |repo: &Repo| repo.reset_to(&rev, keep, &left);
                self.with_repo(repo, "Resetting...", window, cx, work, Self::did);
            }
            Choice::UndoCommit(oid, on) => {
                let work = move |repo: &Repo| {
                    repo.still_on(on.as_deref())?;
                    let undone = repo.undo_commit(&oid)?;
                    // There are none when it changed nothing.
                    let changes = crate::diff::Read::new(repo, "HEAD", None, None).ok();
                    Ok((undone, changes))
                };
                let label = "Undoing the commit...";
                self.with_repo(repo, label, window, cx, work, Self::undid_commit);
            }
            Choice::TagAt(rev) => {
                let at = format!("at {}", crate::short_rev(&rev));
                let read = repo.clone();
                self.palette_read(
                    "The new tag's name",
                    "type a name",
                    move || read.tag_names().map_err(|e| e.to_string()),
                    move |names| {
                        let make = named(names, move |name| {
                            let tag = Choice::Tag(name.into(), rev.clone());
                            entry(&repo, tag, format!("New tag {name}"), at.clone())
                        });
                        Ok((Vec::new(), Some(make)))
                    },
                    window,
                    cx,
                );
            }
            Choice::Tag(name, rev) => {
                let work = move |repo: &Repo| repo.create_tag(&name, &rev);
                self.with_repo(repo, "Making the tag...", window, cx, work, Self::did);
            }
            Choice::DeleteTag(name) => {
                let work = move |repo: &Repo| repo.delete_tag(&name);
                self.with_repo(repo, "Deleting the tag...", window, cx, work, Self::did);
            }
            Choice::Start(op, rev, on) => self.start(op, rev, on, repo, window, cx),
            Choice::Edit(from) => self.edit_commits(Some(from), window, cx),
            Choice::Stash(message) => self.stash(message, None, repo, window, cx),
            Choice::StashThen(message, next) => self.stash(message, Some(*next), repo, window, cx),
            Choice::Stashed(stash) => {
                let entries = vec![
                    entry(
                        &repo,
                        Choice::ShowStash(stash.clone()),
                        "Show what it changes",
                        "without its untracked files",
                    ),
                    entry(
                        &repo,
                        Choice::ApplyStash(stash.clone(), true),
                        "Apply and drop it",
                        "kept when it conflicts",
                    ),
                    entry(
                        &repo,
                        Choice::ApplyStash(stash.clone(), false),
                        "Apply it",
                        "and keep it",
                    ),
                    entry(
                        &repo,
                        Choice::DropStash(stash),
                        "Drop it",
                        "its changes are lost",
                    ),
                ];
                self.palette_show(entries, "What to do with the stash", "", window, cx);
            }
            // From the commit they were made on, its first parent.
            Choice::ShowStash(stash) => {
                self.show_commit(repo.root().to_path_buf(), stash.oid, None, window, cx)
            }
            Choice::ApplyStash(stash, drop) => {
                let work = move |repo: &Repo| repo.apply_stash(&stash.oid, drop);
                self.with_repo(
                    repo,
                    "Applying the stash...",
                    window,
                    cx,
                    work,
                    |this, done, repo, window, cx| match done {
                        Applied::Done(said) => this.did(said, repo, window, cx),
                        Applied::Conflicts => this.show_conflicts_of(repo, window, cx),
                    },
                );
            }
            Choice::DropStash(stash) => {
                let work = move |repo: &Repo| repo.drop_stash(&stash.oid);
                self.with_repo(repo, "Dropping the stash...", window, cx, work, Self::did);
            }
        }
    }

    /// Takes the last commit back, once asked when it is pushed.
    pub fn ask_undo_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.git_repo(cx) else {
            return;
        };
        let read = |repo: &Repo| {
            let (oid, message) = repo.last_commit().ok_or("there is no commit to undo")?;
            let subject = message.lines().next().unwrap_or_default().to_owned();
            let undo = Choice::UndoCommit(oid, repo.checked_out().ok());
            Ok((undo, subject, repo.is_pushed()))
        };
        let ask = |this: &mut Self,
                   (choice, subject, pushed): (Choice, String, bool),
                   repo,
                   window: &mut Window,
                   cx: &mut Context<_>| {
            if !pushed {
                return this.git_choice(choice, repo, window, cx);
            }
            let detail = format!(
                "\"{subject}\" is pushed. Without it here, the branch has to be pushed with force."
            );
            let title = "Undo the last commit?".to_owned();
            this.ask_choice(title, detail, "Undo Commit", (choice, repo), window, cx)
        };
        self.with_repo(repo, "Reading the commit...", window, cx, read, ask);
    }

    /// Shows the changes of the commit taken back, with its message in the box to commit them
    /// with.
    fn undid_commit(
        &mut self,
        ((said, message), changes): ((String, String), Option<crate::diff::Read>),
        repo: Repo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if changes.is_some() {
            let base = "HEAD".to_owned();
            let (of, front) = (repo.clone(), None);
            let shown = self.open_diff_read(of, None, base, None, changes, front, window, cx);
            let diff = shown.ok().and_then(|id| self.diff(id)).cloned();
            if let Some(diff) = diff {
                diff.update(cx, |diff, cx| diff.commit_undone(message, window, cx));
            }
        }
        self.did(said, repo, window, cx)
    }

    /// Shows `folder`, which has the branch to switch to, in a window.
    pub(crate) fn show_in_window(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let shown = cx.update(|cx| crate::start::show_folder(folder, cx));
            if let Err(error) = shown.await {
                let _ = this.update(cx, |this, cx| this.tell_failed(error, cx));
            }
        })
        .detach()
    }

    /// Says that branch `name` is deleted, or asks about what stands in the way of it.
    fn deleted(
        &mut self,
        name: String,
        done: Deleted,
        repo: Repo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, detail, yes, choice) = match done {
            Deleted::Done(said) => return self.did(said, repo, window, cx),
            Deleted::Unmerged(count) => {
                let commits = crate::remotes::commits(count);
                let detail = format!("It has {commits} no other branch has.");
                let choice = Choice::Delete(name.clone(), count);
                (format!("Delete {name}?"), detail, "Delete", choice)
            }
            Deleted::InFolder(folder, alone) => {
                let lost = match alone {
                    0 => String::new(),
                    n => format!(
                        "It has {} no other branch has. ",
                        crate::remotes::commits(n)
                    ),
                };
                let detail = format!(
                    "{lost}It is checked out in {}. The files git ignores there go too. With \
                     changes that are not committed, both are kept.",
                    crate::start::home_relative(&folder)
                );
                let title = format!("Delete {name} and its folder?");
                let choice = Choice::DeleteWithFolder(name, folder, alone);
                (title, detail, "Delete Both", choice)
            }
        };
        self.ask_choice(title, detail, yes, (choice, repo), window, cx)
    }

    /// Asks `title`, and does `choice` in its repository when `yes` is the answer.
    fn ask_choice(
        &mut self,
        title: String,
        detail: String,
        yes: &'static str,
        (choice, repo): (Choice, Repo),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_choices(title, detail, vec![(yes, choice)], repo, window, cx)
    }

    /// Asks `title`, and does the choice that goes with the answer in `repo`.
    fn ask_choices(
        &mut self,
        title: String,
        detail: String,
        answers: Vec<(&'static str, Choice)>,
        repo: Repo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut labels: Vec<&str> = answers.iter().map(|(label, _)| *label).collect();
        labels.push("Cancel");
        let answer = window.prompt(PromptLevel::Warning, &title, Some(&detail), &labels, cx);
        cx.spawn_in(window, async move |this, cx| {
            let chosen = answer.await.ok().and_then(|n| answers.into_iter().nth(n));
            if let Some((_, choice)) = chosen {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.git_choice(choice, repo, window, cx)
                });
            }
        })
        .detach();
    }

    /// Stashes the changes as `message`, then does `next`, once asked whether to save the files
    /// that have unsaved edits, when some have.
    fn stash(
        &mut self,
        message: String,
        next: Option<Choice>,
        repo: Repo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = repo.root().to_path_buf();
        let unsaved = crate::files::unsaved_files(&root, cx);
        if unsaved.is_empty() {
            return self.stash_now(message, next, repo, window, cx);
        }
        let (files, view) = (unsaved.into_iter().collect(), cx.weak_entity());
        let then = move |saved: Result<bool, String>, window: &mut Window, cx: &mut App| {
            let _ = view.update(cx, |this, cx| match saved {
                Ok(_) => this.stash_now(message, next, repo, window, cx),
                Err(error) => this.tell_failed(error, cx),
            });
        };
        crate::guard::ask_to_save("Stash", (root, files), "", window, cx, then)
    }

    fn stash_now(
        &mut self,
        message: String,
        next: Option<Choice>,
        repo: Repo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let work = move |repo: &Repo| repo.stash(&message);
        let done =
            move |this: &mut Self, said, repo, window: &mut Window, cx: &mut Context<_>| match next
            {
                Some(next) => this.git_choice(next, repo, window, cx),
                None => this.did(said, repo, window, cx),
            };
        self.with_repo(repo, STASHING, window, cx, work, done)
    }

    /// Starts `op` with `rev` `on` what it was asked for. Asks whether a rebase moves the branches
    /// at its commits along, and whether to set changes in its way aside, and does what was
    /// answered.
    fn start(
        &mut self,
        op: Operation,
        rev: String,
        on: On,
        repo: Repo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (label, yes) = match op {
            Operation::Merge => ("Merging...", "Stash and Merge"),
            Operation::Rebase => ("Rebasing...", "Stash and Rebase"),
            Operation::CherryPick => ("Cherry-picking...", "Stash and Cherry-Pick"),
            Operation::Revert => ("Reverting...", "Stash and Revert"),
            Operation::Am => ("Applying...", "Stash and Apply"),
        };
        let of = rev.clone();
        self.forget_failure();
        let On {
            still,
            stash,
            along,
        } = on;
        let start = move |repo: &Repo| match along {
            Some(along) => repo.rebase_onto(&of, along),
            None => repo.start_operation(op, &of),
        };
        let onto = (op == Operation::Rebase && along.is_none()).then(|| rev.clone());
        let work = async move {
            let begin = || {
                if let Some(branch) = &still {
                    repo.still_on(branch.as_deref())?;
                }
                let under = onto.map(|onto| repo.could_move_along(&onto));
                if let Some(Ok(under)) = under
                    && !under.is_empty()
                {
                    return Ok(Begun::Under(under));
                }
                let done = match stash {
                    true => repo.with_changes_aside(op.command(), start),
                    false => start(&repo),
                };
                done.map(Begun::Started)
            };
            let now = repo.checked_out().ok();
            (begin().map(|done| (done, now)), repo)
        };
        let working = match stash {
            true => crate::busy::steps(label, false, cx, work, |(done, _)| {
                matches!(done, Ok((Begun::Started(Started::Done(_)), _)))
            }),
            false => crate::busy::spawn(label, cx, work),
        };
        self.once_worked(
            working,
            |(done, _)| match done {
                Begun::Started(done) => late(done),
                Begun::Under(_) => late(&Started::WouldLose),
            },
            window,
            cx,
            move |this, (done, now), repo, window, cx| {
                let again = |stash, along| {
                    let still = Some(now.clone());
                    let on = On {
                        still,
                        stash,
                        along,
                    };
                    Choice::Start(op, rev.clone(), on)
                };
                match done {
                    Begun::Started(Started::WouldLose) => {
                        let (title, detail, yes) = stash_first(op.command(), yes);
                        let answers = vec![(yes, again(true, along))];
                        this.ask_choices(title, detail, answers, repo, window, cx)
                    }
                    Begun::Started(done) => this.started(done, repo, window, cx),
                    Begun::Under(under) => {
                        let title = format!("Move {} along?", detente_core::unsent::listed(&under));
                        let (detail, answers) = (
                            move_along(under.len()),
                            vec![
                                ("Move Along", again(stash, Some(true))),
                                ("Leave", again(stash, Some(false))),
                            ],
                        );
                        this.ask_choices(title, detail, answers, repo, window, cx)
                    }
                }
            },
        );
    }

    /// Says what starting an operation or a pull came to, or shows the conflicts it stopped for,
    /// or left in the changes that were not committed.
    pub(crate) fn started(
        &mut self,
        done: Started,
        repo: Repo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match done {
            Started::Done(said) => self.did(said, repo, window, cx),
            // It stays, as an error does, until it is read.
            Started::StashKept(said) => {
                self.read_marks_now(cx);
                self.tell_failed(said, cx)
            }
            Started::Conflicts => {
                self.read_marks_now(cx);
                self.show_conflicts_of(repo, window, cx)
            }
            Started::StashConflicts(said) => {
                self.read_marks_now(cx);
                self.show_conflicts_of(repo, window, cx);
                self.tell_failed(said, cx)
            }
            // Asked about where it was begun, or in its way again since.
            Started::WouldLose => {
                self.tell_failed("changes that are not committed are in the way", cx)
            }
            // As above, of a pull with the changes set aside.
            Started::Apart {
                branch, upstream, ..
            } => {
                let why = format!("{branch} and {upstream} both have commits the other does not");
                self.tell_failed(format!("could not pull: {why}"), cx)
            }
        }
    }

    /// Fetches a branch made on GitHub, and switches to it.
    pub(crate) fn check_out_linked(
        &mut self,
        of: crate::CheckOutLinked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let crate::CheckOutLinked {
            root,
            repository,
            name,
        } = of;
        let label = format!("Fetching {name}...");
        self.with_repo(
            Repo::at(root),
            label,
            window,
            cx,
            move |repo| repo.branch_on(&repository, &name),
            |this, branch, repo, window, cx| {
                this.check_out(Choice::Switch(branch), None, repo, window, cx)
            },
        )
    }

    /// Says what was done, and reads what is checked out again.
    pub(crate) fn did(&mut self, said: String, _: Repo, _: &mut Window, cx: &mut Context<Self>) {
        self.read_marks_now(cx);
        self.tell_done(said, cx);
    }

    /// Does `choice`, one of [`Choice::Switch`], [`Choice::Create`], and [`Choice::Detach`]. Asks
    /// first when that leaves commits on no branch, unless those are the ones up to `known`.
    fn check_out(
        &mut self,
        choice: Choice,
        known: Option<String>,
        repo: Repo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let to = match &choice {
            Choice::Switch(branch) => branch.name.clone(),
            Choice::Create(name, _) => name.clone(),
            Choice::Detach(rev) => crate::short_rev(rev),
            _ => return,
        };
        let (doing, left) = (choice.clone(), known.clone());
        let work = move |repo: &Repo| {
            let rev = match &doing {
                Choice::Switch(branch) => Some(&branch.short),
                Choice::Detach(rev) => Some(rev),
                // One made where they are has them.
                Choice::Create(_, from) => from.as_ref(),
                _ => None,
            };
            let leaves = rev.and_then(|rev| repo.leaves(rev));
            if let Some((at, count)) = leaves.filter(|(at, _)| left.as_ref() != Some(at)) {
                return Ok(Out::Leaves(at, count));
            }
            let done = match &doing {
                Choice::Switch(branch) => repo.switch_to(branch),
                Choice::Create(name, from) => repo.create_branch(name, from.as_deref()),
                Choice::Detach(rev) => repo.switch_detached(rev),
                _ => return Err("nothing to check out".into()),
            };
            done.map(Out::Switched)
        };
        let label = format!("Switching to {to}...");
        let done =
            move |this: &mut Self, out, repo, window: &mut Window, cx: &mut Context<Self>| {
                let (at, count) = match out {
                    Out::Leaves(at, count) => (at, count),
                    Out::Switched(done) => {
                        let choice = match known {
                            Some(at) => Choice::Leave(at, Box::new(choice)),
                            None => choice,
                        };
                        return this.switched(done, (choice, to), repo, window, cx);
                    }
                };
                let (title, detail) = leave_question(count, &to);
                let them = if count == 1 { "it" } else { "them" };
                let detail = format!(
                    "{detail} New Branch... keeps {them}, up to {}.",
                    crate::short_rev(&at)
                );
                let leave = Choice::Leave(at.clone(), Box::new(choice));
                let answers = vec![("New Branch...", Choice::NameAt(at)), ("Leave", leave)];
                this.ask_choices(title, detail, answers, repo, window, cx)
            };
        self.with_repo(repo, label, window, cx, work, done)
    }

    /// Says what a switch did, or when changes stand in its way, offers to stash them first.
    fn switched(
        &mut self,
        done: Switched,
        (choice, to): (Choice, String),
        repo: Repo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match done {
            Switched::Done(said) => {
                self.read_marks_now(cx);
                self.tell_done(said, cx)
            }
            Switched::InFolder(folder) => self.show_in_window(folder, cx),
            Switched::WouldLose => self.ask_choice(
                format!("Stash your changes and switch to {to}?"),
                SWITCH_LOSES.into(),
                "Stash and Switch",
                (
                    Choice::StashThen(format!("before switching to {to}"), Box::new(choice)),
                    repo,
                ),
                window,
                cx,
            ),
        }
    }
}
