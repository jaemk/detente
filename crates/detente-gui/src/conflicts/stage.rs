//! Marking files resolved (CONFLI-5): each is written and staged off the UI thread, as git runs
//! more than once for it.

use detente_core::git::Repo;
use detente_core::resolution::{Cursor, FileResolution};
use gpui::{AppContext, Context, Task};

use super::ConflictView;

/// What the view wrote to a file.
#[derive(Clone)]
pub(super) struct Written {
    text: String,
    /// The object staged for it.
    object: Option<String>,
}

impl Written {
    /// Whether it is what `object`, staged now, is of.
    pub(super) fn is_staged(&self, object: Option<&String>) -> bool {
        self.object.is_some() && self.object.as_ref() == object
    }
}

/// A file to write and stage, resolved as it was when that was asked for.
pub(super) struct Staging {
    /// Its index in the session.
    at: usize,
    file: FileResolution,
    /// What the view last wrote to it, which is not an edit by hand.
    written: Option<Written>,
    /// Whether to write over edits by hand.
    overwrite: bool,
    /// Whether to show it when it is not staged.
    show: bool,
}

/// What became of a file to stage.
enum Staged {
    /// Written and staged.
    Written(Written),
    /// Edited and added outside the view: left as it is.
    Added,
}

/// Why a file was not staged.
enum Refusal {
    /// It was edited by hand and is still unmerged.
    Edited,
    /// It was written, and git did not add it.
    NotAdded(Written, String),
    Failed(String),
}

impl<E: std::error::Error> From<E> for Refusal {
    fn from(error: E) -> Self {
        Refusal::Failed(error.to_string())
    }
}

impl Staging {
    fn run(&self, repo: &Repo) -> Result<Staged, Refusal> {
        let target = repo.root().join(&self.file.path);
        let ours = (self.written.as_ref()).is_some_and(|written| {
            std::fs::read_to_string(&target).is_ok_and(|found| found == written.text)
        });
        if !self.overwrite && !ours && self.file.edited_by_hand(repo)? {
            return match repo.unmerged()?.contains(&self.file.path) {
                true => Err(Refusal::Edited),
                false => Ok(Staged::Added),
            };
        }
        let text = self.file.result_for_work_tree(repo);
        detente_core::files::write_over(&target, &text)?;
        if let Err(error) = repo.add(&self.file.path) {
            let written = Written { text, object: None };
            return Err(Refusal::NotAdded(written, error.to_string()));
        }
        let object = repo.staged_object(&self.file.path);
        Ok(Staged::Written(Written { text, object }))
    }
}

impl ConflictView {
    /// Writes the shown file and stages it, when it has no open conflicts (CONFLI-5), then
    /// goes to the next open conflict, when a later file or an earlier one has one. A file
    /// edited by hand is overwritten only when marked resolved a second time.
    pub fn mark_resolved(&mut self, cx: &mut Context<Self>) {
        let file = self.file;
        let marking = self.mark_file(file, cx);
        cx.spawn(async move |this, cx| {
            if marking.await.is_err() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let last = Cursor {
                    file,
                    region: usize::MAX,
                };
                if this.file == file
                    && let Some(next) = this.session.next_open(Some(last))
                {
                    this.go(Some(next));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Marks file `i` resolved as [`Self::mark_resolved`] does the shown one; the status says
    /// what happened, and why when it failed. Refused while a step is running.
    pub(super) fn mark_file(
        &mut self,
        i: usize,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.busy {
            return Task::ready(Err("a step is still running".into()));
        }
        self.confirming = None;
        if i >= self.session.files.len() {
            return Task::ready(Ok(()));
        }
        match self.staging(i, self.overwrite == Some(i), self.markers == Some(i)) {
            Ok(file) => self.stage(vec![file], cx),
            Err(why) => {
                self.status.clone_from(&why);
                Task::ready(Err(why))
            }
        }
    }

    /// File `i` to stage, when it has no open conflicts. One edited by hand and still unmerged
    /// is written only with `overwrite`, and a result with a conflict marker left in it only
    /// with `markers` (CONFLI-8); each refusal records the file for the next mark.
    fn staging(&mut self, i: usize, overwrite: bool, markers: bool) -> Result<Staging, String> {
        if self.editing_whole(Some(i)) {
            return Err(self.status.clone());
        }
        let file = &self.session.files[i];
        let path = file.path.display();
        if !file.is_resolved() {
            return Err(format!("{path} still has open conflicts"));
        }
        if !markers && let Some(line) = file.stray_marker() {
            self.markers = Some(i);
            return Err(format!(
                "{path} has a conflict marker on line {line}; mark resolved again to save it as \
                 it is"
            ));
        }
        if self.repo.is_none() {
            return Err(format!("{path}: no repository to write to"));
        }
        Ok(Staging {
            at: i,
            file: file.clone(),
            written: self.written.get(&i).cloned(),
            overwrite,
            show: false,
        })
    }

    /// The resolved files that are not staged, for continuing: `None` when that cannot go on,
    /// as a conflict is open or left to keep a side of, or a file is to be marked again. The
    /// status says why, and with `show` that file is shown.
    pub(super) fn settled(&mut self, show: bool) -> Option<Vec<Staging>> {
        if self.session.open_count() > 0 {
            self.status = format!("{}; resolve them before continuing", self.summary());
            return None;
        }
        if let Some((path, _)) = self.session.other.first() {
            let more = match self.session.other.len() {
                1 => String::new(),
                n => format!(" and {} more", n - 1),
            };
            self.status = format!("keep a side of {}{more} before continuing", path.display());
            return None;
        }
        let mut files = Vec::new();
        for i in 0..self.session.files.len() {
            if self.staged.contains(&i) {
                continue;
            }
            match self.staging(i, false, false) {
                Ok(file) => files.push(Staging { show, ..file }),
                Err(why) => {
                    self.refuse(i, why, show);
                    return None;
                }
            }
        }
        Some(files)
    }

    /// Stages what continuing stages first. Refused with the status, which says why; the file
    /// that stands in the way is shown, unless the view is to `stay` as it is.
    pub(crate) fn stage_resolved(
        &mut self,
        stay: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.busy {
            return Task::ready(Err("a step is still running".into()));
        }
        match self.steppable(cx).and_then(|_| self.settled(!stay)) {
            Some(files) => self.stage(files, cx),
            None => Task::ready(Err(self.status.clone())),
        }
    }

    /// Writes and stages `files` in order off the UI thread, up to the first one refused. The
    /// view is busy meanwhile, and the status then says what came of it.
    pub(super) fn stage(
        &mut self,
        files: Vec<Staging>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let Some(repo) = self.repo.clone().filter(|_| !files.is_empty()) else {
            return Task::ready(Ok(()));
        };
        self.busy = true;
        self.status = match files.as_slice() {
            [one] => format!("staging {}...", one.file.path.display()),
            many => format!("staging {} files...", many.len()),
        };
        let staging = cx.background_spawn(async move {
            let mut done = Vec::new();
            for file in files {
                let staged = file.run(&repo);
                let refused = staged.is_err();
                done.push((file, staged));
                if refused {
                    break;
                }
            }
            done
        });
        cx.spawn(async move |this, cx| {
            let done = staging.await;
            let taken = this.update(cx, |this, cx| {
                this.busy = false;
                cx.notify();
                (done.into_iter()).try_for_each(|(file, staged)| this.take_staged(file, staged))
            });
            taken.unwrap_or_else(|_| Err("the conflict tab was closed".into()))
        })
    }

    /// Takes in what became of `asked`; the status says it.
    fn take_staged(
        &mut self,
        asked: Staging,
        staged: Result<Staged, Refusal>,
    ) -> Result<(), String> {
        let i = asked.at;
        let path = asked.file.path.display();
        let why = match staged {
            Ok(staged) => {
                self.overwrite = None;
                self.markers = None;
                let status = match staged {
                    Staged::Written(written) => {
                        self.written.insert(i, written);
                        format!("{path} resolved and staged; {}", self.summary())
                    }
                    Staged::Added => format!("{path} was added with git; left as it is"),
                };
                // A choice made meanwhile is not in what was staged.
                if self.session.files.get(i) == Some(&asked.file) {
                    self.staged.insert(i);
                    self.status = status;
                }
                return Ok(());
            }
            Err(Refusal::Edited) => {
                self.overwrite = Some(i);
                format!(
                    "{path} was edited by hand; mark resolved again to overwrite it, or `git add` \
                     it to keep the edits"
                )
            }
            Err(Refusal::NotAdded(written, error)) => {
                self.written.insert(i, written);
                format!("{path} was written, but not staged: {error}")
            }
            Err(Refusal::Failed(error)) => format!("{path}: {error}"),
        };
        self.refuse(i, why.clone(), asked.show);
        Err(why)
    }

    /// Says `why` file `i` was not staged, and with `show` shows it, to mark it resolved again.
    fn refuse(&mut self, i: usize, why: String, show: bool) {
        if show && self.file != i {
            self.select_file(i);
        }
        self.status = why;
    }
}
