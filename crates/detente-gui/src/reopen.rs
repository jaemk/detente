//! Tabs that were closed, to show again (WORKSP-2).

use std::path::PathBuf;

use detente_core::git::Repo;
use detente_core::github::{PullRequest, Repository};
use detente_core::navigate::Location;
pub use detente_core::recent::Reopen;
use gpui::{AppContext as _, Context, Entity, Window};

use crate::code::CodeView;
use crate::diff::DiffView;
use crate::restore::Waiting;
use crate::workspace::{View, Workspace};

/// How many closed tabs are kept.
const KEPT: usize = 20;

/// A closed tab: what it showed, and where it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closed {
    pub pane: u64,
    pub index: usize,
    pub what: Kept,
}

/// What a closed tab showed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    Again(Reopen),
    /// The conflicts of the work tree at this root, as they are when it is opened again.
    Conflicts(PathBuf),
}

impl Kept {
    /// What `view` shows, when it can be shown again.
    pub(crate) fn of(view: &View, cx: &gpui::App) -> Option<Self> {
        match view {
            View::Conflicts(conflicts) => {
                let root = conflicts.read(cx).repo()?.root().to_path_buf();
                Some(Self::Conflicts(root))
            }
            view => of(view, cx).map(Self::Again),
        }
    }
}

/// What `view` shows, when it can be shown again: conflicts and patches not yet in git cannot.
pub(crate) fn of(view: &View, cx: &gpui::App) -> Option<Reopen> {
    match view {
        View::Code(code) => {
            let code = code.read(cx);
            // A check's log is read from GitHub, not from a file.
            if crate::code::log_of(&code.location.path).is_some() {
                return None;
            }
            Some(Reopen::Code {
                root: code.repo().root().to_path_buf(),
                rev: code.rev.clone(),
                path: code.location.path.clone(),
                line: code.editor.read(cx).cursor_position().line as usize,
            })
        }
        View::Diff(diff) => {
            let diff = diff.read(cx);
            let root = diff.repo().root().to_path_buf();
            match &diff.pull {
                Some(pull) => Some(Reopen::Pull {
                    root,
                    repository: pull.repository.clone(),
                    number: pull.number,
                }),
                // A labeled diff is of a patch, which its base and revision do not give.
                None if diff.label.is_some() => None,
                None => {
                    let (base, rev) = diff.asked();
                    let scope = diff.scope.clone();
                    Some(Reopen::Diff {
                        root,
                        scope,
                        base,
                        rev,
                    })
                }
            }
        }
        View::Conflicts(_) | View::Settings(_) | View::Graph(_) | View::TestRun(_) => None,
        View::Issue(issue) => {
            let issue = issue.read(cx);
            Some(Reopen::Issue {
                root: issue.root().to_path_buf(),
                number: issue.number(),
            })
        }
        View::Run(run) => {
            let run = run.read(cx);
            Some(Reopen::Run {
                root: run.repo().root().to_path_buf(),
                repository: run.repository.clone(),
                id: run.id,
            })
        }
        View::Waiting(waiting) => Some(waiting.read(cx).what.clone()),
    }
}

/// Whether what `what` names is gone: a file deleted, or not at its revision.
fn gone(what: &Reopen) -> bool {
    let Reopen::Code {
        root, rev, path, ..
    } = what
    else {
        return false;
    };
    match rev {
        None => !root.join(path).exists(),
        Some(rev) => Repo::discover(root)
            .and_then(|repo| repo.files(Some(rev)))
            .map_or(true, |files| !files.contains(path)),
    }
}

/// A [`Reopen`] with what it reads from git read.
enum Reading {
    File {
        repo: Repo,
        rev: Option<String>,
        location: Location,
        /// `None` for the view to read and say why not.
        text: Option<String>,
    },
    Diff {
        repo: Repo,
        scope: Option<PathBuf>,
        base: String,
        rev: Option<String>,
        read: Box<crate::diff::Read>,
    },
    Pull {
        repo: Repo,
        repository: Repository,
        number: u64,
    },
    Issue {
        repo: Repo,
        number: u64,
    },
    Run {
        repo: Repo,
        repository: Repository,
        id: u64,
    },
}

impl Reading {
    fn new(what: Reopen) -> Result<Self, String> {
        let discover = |root: &PathBuf| Repo::discover(root).map_err(|e| e.to_string());
        Ok(match what {
            Reopen::Code {
                root,
                rev,
                path,
                line,
            } => {
                let repo = discover(&root)?;
                let text = repo.read(rev.as_deref(), &path).ok();
                let location = Location {
                    path,
                    line,
                    column: 0,
                };
                Self::File {
                    repo,
                    rev,
                    location,
                    text,
                }
            }
            Reopen::Diff {
                root,
                scope,
                base,
                rev,
            } => {
                let repo = discover(&root)?;
                let read = crate::diff::Read::new(&repo, &base, rev.as_deref(), scope.as_deref())?;
                Self::Diff {
                    repo,
                    scope,
                    base,
                    rev,
                    read: Box::new(read),
                }
            }
            Reopen::Pull {
                root,
                repository,
                number,
            } => Self::Pull {
                repo: discover(&root)?,
                repository,
                number,
            },
            Reopen::Run {
                root,
                repository,
                id,
            } => Self::Run {
                repo: discover(&root)?,
                repository,
                id,
            },
            Reopen::Issue { root, number } => Self::Issue {
                repo: discover(&root)?,
                number,
            },
        })
    }
}

impl Workspace {
    /// Keeps the tab closed at `index` of pane `pane`, dropping the oldest past [`KEPT`].
    pub(crate) fn keep_closed(&mut self, pane: u64, index: usize, what: Kept) {
        self.closed.push(Closed { pane, index, what });
        if self.closed.len() > KEPT {
            self.closed.remove(0);
        }
    }

    /// Shows the tab closed last again, where it was (`ReopenTab`).
    pub fn reopen_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Closed { pane, index, what }) = self.closed.pop() else {
            return self.tell("no closed tab to reopen", cx);
        };
        match what {
            Kept::Again(what) => self.reopen(what, Some((pane, index)), window, cx),
            Kept::Conflicts(root) => self.show_conflicts_of(Repo::at(root), window, cx),
        }
    }

    /// Shows `what`, reading git off the UI thread. A tab made for it goes to `at`, a pane and
    /// an index in it, when that pane is still there, else it stays in the focused pane. Ones
    /// asked for in turn are shown in turn.
    pub fn reopen(
        &mut self,
        what: Reopen,
        at: Option<(u64, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reopen_then(what, at, |_, _, _, _| {}, window, cx);
    }

    /// [`Self::reopen`], then `then` with the view showing it.
    pub(crate) fn reopen_then(
        &mut self,
        what: Reopen,
        at: Option<(u64, usize)>,
        then: impl FnOnce(&mut Self, u64, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.reopening.take();
        let reading = cx.background_spawn(async move { Reading::new(what) });
        self.reopening = Some(cx.spawn_in(window, async move |this, cx| {
            if let Some(before) = before {
                before.await;
            }
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match read.and_then(|read| this.show_again(read, at, window, cx)) {
                    Ok(view) => then(this, view, window, cx),
                    Err(error) => this.tell(error, cx),
                }
            });
        }));
    }

    fn show_again(
        &mut self,
        read: Reading,
        at: Option<(u64, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let first_new = self.next_view();
        let view = match read {
            Reading::File {
                repo,
                rev,
                location,
                text,
            } => self.show_text(repo, rev, location, text, None, window, cx)?,
            Reading::Diff {
                repo,
                scope,
                base,
                rev,
                read,
            } => self.open_diff_read(repo, scope, base, rev, Some(*read), None, window, cx)?,
            Reading::Pull {
                repo,
                repository,
                number,
            } => {
                let last = crate::diff::last_shown(repo.root(), &repository, number, cx);
                let (pull, base) = match last {
                    Some((pull, base)) => (pull, Some(base)),
                    None => (PullRequest::unread(repository, number), None),
                };
                self.start_pull(repo, pull, base, window, cx)?
            }
            Reading::Issue { repo, number } => self.reopen_issue_tab(&repo, number, window, cx)?,
            Reading::Run {
                repo,
                repository,
                id,
            } => self.open_run(repo, repository, id, window, cx)?,
        };
        // A tab already showing it stays where it is.
        if let Some((pane, index)) = at
            && view >= first_new
            && self.panes().iter().any(|p| p.id == pane)
        {
            self.move_tab(view, pane, Some(index), window, cx)?;
        }
        Ok(view)
    }

    /// Reads what `tab` waits to show, off the UI thread, and shows it in the tab's place. A tab
    /// whose file or changes are gone closes.
    pub(crate) fn wake(
        &mut self,
        tab: Entity<Waiting>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let what = tab.read(cx).what.clone();
        // One deleted is shown for the edits a crash left of it.
        let edited = matches!(&what, Reopen::Code { root, rev: None, path, .. }
            if crate::unsent::has_file(root, path, cx));
        let reading = cx.background_spawn(async move {
            match !edited && gone(&what) {
                true => None,
                false => Some(Reading::new(what)),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| this.woken(&tab, read, window, cx));
        })
        .detach();
    }

    /// Puts what was `read` for `tab` in its place: nothing when it is gone.
    fn woken(
        &mut self,
        tab: &Entity<Waiting>,
        read: Option<Result<Reading, String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let waits = |view: &View| matches!(view, View::Waiting(w) if w == tab);
        // It may have been closed, or filled by what asked for it, meanwhile.
        let Some((pane, index, id, _)) = self.find_tab(None, cx, |view, _| waits(view)) else {
            return;
        };
        let view = match read.map(|read| read.map(|read| self.view_read(read, window, cx))) {
            Some(Ok(view)) => view,
            failed => {
                if let Some(Err(error)) = failed {
                    let title = tab.read(cx).title.clone();
                    self.tell(format!("{title}: {error}"), cx);
                }
                // It shows nothing to reopen.
                if self.close(id, window, cx).is_ok() {
                    self.closed.pop();
                }
                return;
            }
        };
        let focused = tab.read(cx).focus.is_focused(window);
        if let Some(pane) = self.pane_mut(pane) {
            if focused && pane.active == index {
                window.focus(&view.focus_handle(cx), cx);
            }
            pane.tabs[index].view = view;
        }
        cx.notify();
    }

    /// A view showing what was `read`, not in any pane yet.
    fn view_read(&mut self, read: Reading, window: &mut Window, cx: &mut Context<Self>) -> View {
        match read {
            Reading::File {
                repo,
                rev,
                location,
                text,
            } => {
                let view = cx.new(|cx| match text {
                    Some(text) => CodeView::with_text(repo, rev, location, text, window, cx),
                    None => CodeView::new(repo, rev, location, window, cx),
                });
                self.follow_code(&view, window, cx);
                View::Code(view)
            }
            Reading::Diff {
                repo,
                scope,
                base: _,
                rev,
                read,
            } => {
                let view = cx.new(|cx| DiffView::with_read(repo, scope, rev, *read, window, cx));
                self.follow_diff(&view, window, cx);
                View::Diff(view)
            }
            Reading::Pull {
                repo,
                repository,
                number,
            } => {
                let last = crate::diff::last_shown(repo.root(), &repository, number, cx);
                let (pull, base) = match last {
                    Some((pull, base)) => (pull, Some(base)),
                    None => (PullRequest::unread(repository, number), None),
                };
                let view = cx.new(|cx| DiffView::for_pull(repo, pull, base, window, cx));
                self.follow_diff(&view, window, cx);
                View::Diff(view)
            }
            Reading::Issue { repo, number } => {
                let root = repo.root().to_path_buf();
                let repository = repo.github().ok().map(|(_, repository)| repository);
                let focus = cx.focus_handle();
                let shown =
                    self.new_shown_issue(root.clone(), repository, number, focus, window, cx);
                let view = self.issue_view(shown, cx);
                self.read_issue_at(&root, number, cx);
                View::Issue(view)
            }
            Reading::Run {
                repo,
                repository,
                id,
            } => View::Run(self.run_view(repo, repository, id, window, cx)),
        }
    }
}
