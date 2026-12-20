//! Tabs that were closed, to show again (WORKSP-2).

use std::path::PathBuf;

use detente_core::git::Repo;
use detente_core::github::{PullRequest, Repository};
use detente_core::navigate::Location;
use gpui::{AppContext as _, Context, Window};

use crate::workspace::{View, Workspace};

/// How many closed tabs are kept.
const KEPT: usize = 20;

/// What a tab showed, enough to show it again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reopen {
    /// A file at `rev` (the work tree when `None`), with the cursor on line `line`, from 0.
    Code {
        root: PathBuf,
        rev: Option<String>,
        path: PathBuf,
        line: usize,
    },
    /// The changes from `base` to `rev` (the work tree when `None`) within `scope`.
    Diff {
        root: PathBuf,
        scope: Option<PathBuf>,
        base: String,
        rev: Option<String>,
    },
    /// A pull request, whose commits are in the work tree `root`.
    Pull {
        root: PathBuf,
        repository: Repository,
        number: u64,
    },
    /// An issue of the repository of the work tree `root`.
    Issue { root: PathBuf, number: u64 },
}

/// A closed tab: what it showed, and where it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closed {
    pub pane: u64,
    pub index: usize,
    pub what: Reopen,
}

impl Reopen {
    /// What `view` shows, when it can be shown again: conflicts and patches not yet in git
    /// cannot.
    pub(crate) fn of(view: &View, cx: &gpui::App) -> Option<Self> {
        match view {
            View::Code(code) => {
                let code = code.read(cx);
                Some(Self::Code {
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
                    Some(pull) => Some(Self::Pull {
                        root,
                        repository: pull.repository.clone(),
                        number: pull.number,
                    }),
                    // A labeled diff is of a patch, which its base and revision do not give.
                    None if diff.label.is_some() => None,
                    None => Some(Self::Diff {
                        root,
                        scope: diff.scope.clone(),
                        base: diff.base.clone(),
                        rev: diff.rev.clone(),
                    }),
                }
            }
            View::Conflicts(_) => None,
            View::Issue(issue) => {
                let issue = issue.read(cx);
                Some(Self::Issue {
                    root: issue.root().to_path_buf(),
                    number: issue.number(),
                })
            }
        }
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
            Reopen::Issue { root, number } => Self::Issue {
                repo: discover(&root)?,
                number,
            },
        })
    }
}

impl Workspace {
    /// Keeps the tab closed at `index` of pane `pane`, dropping the oldest past [`KEPT`].
    pub(crate) fn keep_closed(&mut self, pane: u64, index: usize, what: Reopen) {
        self.closed.push(Closed { pane, index, what });
        if self.closed.len() > KEPT {
            self.closed.remove(0);
        }
    }

    /// Shows the tab closed last again, where it was (`ReopenTab`).
    pub fn reopen_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.closed.pop() {
            Some(closed) => self.reopen(closed.what, Some((closed.pane, closed.index)), window, cx),
            None => self.tell("no closed tab to reopen", cx),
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
}
