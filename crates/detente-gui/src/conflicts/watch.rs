//! Reading the unmerged files again when the index changes on disk (CONFLI-1): a file added
//! with git, a step taken or an operation ended outside the view.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use detente_core::git::{self, Repo};
use detente_core::operation::Operation;
use detente_core::resolution::{Cursor, Session};
use detente_core::stash_out::StashApplied;
use gpui::{App, AppContext, Context, Task};

use super::{ConflictView, Undo};

/// How often the index is checked for a change.
const INDEX_POLL: Duration = Duration::from_secs(1);

/// The index file's size and modification time, when it can be read.
pub(super) type Stamp = Option<(u64, SystemTime)>;

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

/// What git keeps beside the index while an operation is in progress. `git merge --quit` leaves the
/// index as it is.
const IN_PROGRESS: [&str; 6] = [
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "rebase-merge",
    "rebase-apply",
    "sequencer",
];

/// The index's stamp, and which of [`IN_PROGRESS`] there are.
pub(super) type Watched = (Stamp, [bool; 6]);

fn watched(index: &Path) -> Watched {
    let there = |name: &str| index.with_file_name(name).exists();
    (stamp(index), IN_PROGRESS.map(there))
}

/// What the view shows of the repository.
pub(super) struct Reading {
    pub session: Result<Session, git::Error>,
    pub operation: Option<Operation>,
    /// The stash whose changes are what conflicts.
    pub stash: Option<StashApplied>,
    /// The names of the sides, and their commits.
    pub sides: (Option<String>, Option<String>),
    pub commits: (Option<String>, Option<String>),
    /// The objects staged for the files the view wrote, by path.
    staged: HashMap<PathBuf, String>,
}

impl Reading {
    /// Reads `repo`, and what is staged for the files `written`. Blocks.
    pub fn of(repo: &Repo, written: &[PathBuf]) -> Reading {
        let staged = |path: &PathBuf| Some((path.clone(), repo.staged_object(path)?));
        Reading {
            session: Session::load(repo),
            operation: repo.operation(),
            stash: repo.stash_applied(),
            sides: repo.side_names(),
            commits: repo.side_commits(),
            staged: written.iter().filter_map(staged).collect(),
        }
    }
}

impl ConflictView {
    /// Checks the index every [`INDEX_POLL`] while the view lives.
    pub(super) fn watch_index(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self.repo.as_ref().and_then(|r| r.index_path().ok()) else {
            return;
        };
        self.index_stamp = Some(watched(&index));
        self.index = Some(index);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(INDEX_POLL).await;
                let checked = this.update(cx, |this, cx| this.check_index(cx));
                match checked {
                    Ok(Some(reading)) => reading.await,
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
        })
        .detach();
    }

    /// Reads the unmerged files again off the UI thread when the index changed since it was
    /// last checked, unless files are being staged or a step is running. The task ends once they
    /// are taken in.
    pub fn check_index(&mut self, cx: &mut Context<Self>) -> Option<Task<()>> {
        if self.busy {
            return None;
        }
        let now = Some(watched(self.index.as_deref()?));
        if now == self.index_stamp {
            return None;
        }
        self.index_stamp = now;
        let repo = self.repo.clone()?;
        let written: Vec<PathBuf> = (self.written.keys())
            .filter_map(|&i| Some(self.session.files.get(i)?.path.clone()))
            .collect();
        let reading = cx.background_spawn(async move { Reading::of(&repo, &written) });
        Some(cx.spawn(async move |this, cx| {
            let reading = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.reread(reading, cx);
                cx.notify();
            });
        }))
    }

    /// Takes in the unmerged files read again. When the operation or a side's commit
    /// changed, they replace those shown. Otherwise each file keeps how its conflicts were
    /// settled unless its versions changed; one no longer unmerged was added with git and leaves
    /// the list, unless the view staged it, and what it staged still is; new ones are added at
    /// the end. A file whose result is being edited is left for a later check.
    pub(super) fn reread(&mut self, reading: Reading, cx: &mut App) {
        // Checked again once what started meanwhile is done.
        if self.busy {
            self.index_stamp = None;
            return;
        }
        let Reading {
            session,
            operation,
            stash,
            sides,
            commits,
            staged,
        } = reading;
        let session = match session {
            Ok(session) => session,
            Err(error) => {
                self.status = error.to_string();
                return;
            }
        };
        // A branch made or moved at a side's commit only names it anew.
        self.sides = sides;
        self.stash = stash;
        if operation != self.operation || commits != self.commits {
            let was = self.operation;
            self.operation = operation;
            self.commits = commits;
            self.replace(session, cx);
            let left = !self.session.files.is_empty() || !self.session.other.is_empty();
            self.status = match (was, operation) {
                (Some(op), None) if left => {
                    format!("the {op} was quit outside the view; {}", self.summary())
                }
                (Some(op), None) => {
                    self.ended_with(op, "ended outside the view");
                    format!("the {op} ended outside the view")
                }
                (Some(_), Some(op)) => {
                    format!("the {op} moved on outside the view; {}", self.summary())
                }
                (None, Some(op)) => format!("{}: {}", self.started(op), self.summary()),
                (None, None) => self.summary(),
            };
            return;
        }
        let editing = self.editing.as_ref().map(|edit| edit.at.file);
        let (mut changed, mut gone) = (Vec::new(), Vec::new());
        for i in 0..self.session.files.len() {
            let file = &self.session.files[i];
            let fresh = session.files.iter().find(|f| f.path == file.path);
            let differs = fresh.is_none_or(|fresh| !fresh.same_versions(file));
            if differs && editing == Some(i) {
                // Checked again once the edit is done.
                self.index_stamp = None;
                continue;
            }
            match fresh {
                None => {
                    // A conflict of it may have been opened again since.
                    let ours = (self.written.get(&i))
                        .is_some_and(|written| written.is_staged(staged.get(&file.path)));
                    if !ours && !self.staged.contains(&i) {
                        let path = file.path.clone();
                        self.keep_untold(Some(&path), cx);
                        gone.push(i);
                    }
                }
                Some(fresh) if differs => {
                    let (path, fresh) = (file.path.clone(), fresh.clone());
                    self.keep_untold(Some(&path), cx);
                    self.session.files[i] = fresh;
                    changed.push(i);
                }
                _ => {}
            }
        }
        if !session.files.is_empty() || !session.other.is_empty() {
            self.ended = None;
        }
        self.forget_undo(|file| changed.contains(&file));
        if !changed.is_empty() {
            self.changes.clear();
        }
        for i in &changed {
            self.staged.remove(i);
            self.written.remove(i);
            self.columns.retain(|(file, _), _| file != i);
            if self.cursor.is_some_and(|c| c.file == *i) {
                self.cursor = None;
            }
        }
        if changed.contains(&self.file) {
            let file = self.file;
            self.file = usize::MAX;
            self.show(file);
        }
        let added: Vec<String> = (gone.iter())
            .map(|&i| self.session.files[i].path.display().to_string())
            .collect();
        for &i in gone.iter().rev() {
            self.remove_file(i);
        }
        let new: Vec<_> = (session.files.into_iter())
            .filter(|f| !self.session.files.iter().any(|old| old.path == f.path))
            .collect();
        let grew = !new.is_empty();
        self.session.files.extend(new);
        self.session.other = session.other;
        if self.file >= self.session.files.len() {
            self.show(0);
        }
        if self.cursor.is_none() {
            let to = self.session.next_open(None);
            self.go(to);
        }
        if !added.is_empty() || !changed.is_empty() || grew {
            self.confirming = None;
            self.status = match added.as_slice() {
                [] => format!("the index changed; {}", self.summary()),
                [one] => format!("{one} was added with git; {}", self.summary()),
                many => format!(
                    "{} files were added with git; {}",
                    many.len(),
                    self.summary()
                ),
            };
        }
    }

    /// Drops what could be undone in the files `gone` names.
    fn forget_undo(&mut self, gone: impl Fn(usize) -> bool) {
        self.undo.retain_mut(|step| match step {
            Undo::States(states) => {
                states.retain(|(c, _)| !gone(c.file));
                !states.is_empty()
            }
            Undo::Regions(file, _) => !gone(*file),
            Undo::Kept(_) => true,
        });
    }

    /// Drops file `i` from the list, and moves what is kept for the files after it down one.
    fn remove_file(&mut self, i: usize) {
        let shift = |j: usize| if j > i { j - 1 } else { j };
        self.session.files.remove(i);
        self.changes.clear();
        self.forget_undo(|file| file == i);
        for step in &mut self.undo {
            match step {
                Undo::States(states) => {
                    for (c, _) in states {
                        c.file = shift(c.file);
                    }
                }
                Undo::Regions(file, _) => *file = shift(*file),
                Undo::Kept(_) => {}
            }
        }
        self.staged = (self.staged.iter())
            .filter(|&&j| j != i)
            .map(|&j| shift(j))
            .collect();
        self.written = (std::mem::take(&mut self.written).into_iter())
            .filter(|(j, _)| *j != i)
            .map(|(j, text)| (shift(j), text))
            .collect();
        self.columns = (std::mem::take(&mut self.columns).into_iter())
            .filter(|((j, _), _)| *j != i)
            .map(|((j, side), column)| ((shift(j), side), column))
            .collect();
        for slot in [&mut self.overwrite, &mut self.markers] {
            *slot = slot.filter(|&j| j != i).map(shift);
        }
        self.cursor = (self.cursor).filter(|c| c.file != i).map(|c| Cursor {
            file: shift(c.file),
            ..c
        });
        if let Some(edit) = &mut self.editing {
            edit.at.file = shift(edit.at.file);
        }
        if self.file == i {
            // Another file's rows.
            self.file = usize::MAX;
            self.show(i.min(self.session.files.len().saturating_sub(1)));
        } else if self.file > i {
            self.file -= 1;
        }
    }
}
