//! What an agent reads and does in a conflict view (AGENT-8): the windows open, found by
//! their repository, each conflict's sides and state, settling one, marking a file resolved,
//! and the operation's steps.

use std::path::Path;

use detente_core::command::{
    ConflictFile, ConflictState, NotText, OperationStep, Outcome, Owner, Settled, Take,
};
use detente_core::git::Keep;
use detente_core::resolution::{Choice, Cursor, Region, State};
use gpui::{App, Context, Entity, Global, Task, WeakEntity};

use super::{Asked, ConflictView, ResultEdit, Step};

/// The conflict views made, to find a repository's.
#[derive(Default)]
struct ConflictViews(Vec<WeakEntity<ConflictView>>);

impl Global for ConflictViews {}

/// Records `view` among the conflict views, dropping those gone.
pub(super) fn register(view: WeakEntity<ConflictView>, cx: &mut App) {
    let views = &mut cx.default_global::<ConflictViews>().0;
    views.retain(|view| view.upgrade().is_some());
    views.push(view);
}

/// The open conflict view of the repository whose root is `root`.
pub fn view_of(root: &Path, cx: &App) -> Option<Entity<ConflictView>> {
    let views = &cx.try_global::<ConflictViews>()?.0;
    views.iter().filter_map(WeakEntity::upgrade).find(|view| {
        let repo = view.read(cx).repo.as_ref();
        repo.is_some_and(|repo| repo.root() == root)
    })
}

/// What settled a conflict in `state`.
fn settled(state: &State) -> Settled {
    match state {
        State::Open => Settled::Open,
        State::Auto(_) => Settled::Wand,
        State::Chosen(Choice::Ours) => Settled::Ours,
        State::Chosen(Choice::Theirs) => Settled::Theirs,
        State::Chosen(Choice::OursThenTheirs) => Settled::OursThenTheirs,
        State::Chosen(Choice::TheirsThenOurs) => Settled::TheirsThenOurs,
        State::Chosen(Choice::Base) => Settled::Base,
        State::Chosen(Choice::Custom(_)) => Settled::Text,
    }
}

impl ConflictView {
    /// The view's unmerged files and their conflicts, as an [`Outcome::Conflicts`] of `window`.
    pub fn conflicts_state(&self, window: Option<u64>) -> Outcome {
        let files = (self.session.files.iter().enumerate())
            .map(|(file, resolution)| ConflictFile {
                path: resolution.path.clone(),
                staged: self.staged.contains(&file),
                conflicts: self.file_conflicts(file),
            })
            .collect();
        let other = (self.session.other.iter())
            .map(|(path, error)| NotText {
                path: path.clone(),
                reason: error.message.clone(),
            })
            .collect();
        Outcome::Conflicts {
            window,
            repo: (self.repo.as_ref())
                .map(|repo| repo.root().to_path_buf())
                .unwrap_or_default(),
            operation: self.operation.map(|operation| operation.to_string()),
            open: self.session.left(),
            files,
            other,
            status: self.status.clone(),
            running: self.busy,
        }
    }

    /// The conflicts of the session's `file`th file.
    fn file_conflicts(&self, file: usize) -> Vec<ConflictState> {
        let resolution = &self.session.files[file];
        (resolution.conflicts().enumerate())
            .filter_map(|(number, region)| {
                let Region::Conflict { conflict, state } = &resolution.regions[region] else {
                    return None;
                };
                let by_agent = self.by_agent.get(&(resolution.path.clone(), number));
                let by = match by_agent == Some(state) {
                    true => Owner::Agent,
                    false => Owner::User,
                };
                Some(ConflictState {
                    conflict: number,
                    line: self.result_line(Cursor { file, region }) + 1,
                    state: settled(state),
                    by: (*state != State::Open).then_some(by),
                    ours: conflict.ours.clone(),
                    base: conflict.base.clone(),
                    theirs: conflict.theirs.clone(),
                    result: resolution.regions[region].result(),
                })
            })
            .collect()
    }

    /// Conflict `number` of `path` as it was settled, or `path` as marked resolved without one,
    /// and what is left open, as an [`Outcome::Settled`] of `window`.
    pub fn settled_state(
        &self,
        window: Option<u64>,
        path: &Path,
        number: Option<usize>,
    ) -> Outcome {
        let file = self.session.files.iter().position(|f| f.path == path);
        let conflicts = file.map(|file| self.file_conflicts(file));
        let mut conflicts = conflicts.unwrap_or_default();
        let open_in_file = (conflicts.iter())
            .filter(|conflict| conflict.state == Settled::Open)
            .count();
        Outcome::Settled {
            window,
            path: path.to_path_buf(),
            conflict: number
                .filter(|number| *number < conflicts.len())
                .map(|number| conflicts.swap_remove(number)),
            open_in_file,
            open: self.session.left(),
            status: self.status.clone(),
        }
    }

    /// Refuses conflict `number` of `path` to an agent when the user settled it.
    pub fn check_not_users(&self, path: &Path, number: usize) -> Result<(), String> {
        let file = self.session.files.iter().position(|f| f.path == path);
        let conflicts = file
            .map(|file| self.file_conflicts(file))
            .unwrap_or_default();
        match conflicts.get(number).and_then(|conflict| conflict.by) {
            Some(Owner::User) => Err(format!(
                "the user settled conflict {number} of {}: ask them, then pass replace",
                path.display()
            )),
            _ => Ok(()),
        }
    }

    /// Settles conflict `number` (among `path`'s conflicts, from 0) with `take`, else with
    /// `text` as its result, ending in a line break when its sides do, as the user would with
    /// the toolbar or the result editor; `Take::Open` reopens it. It is refused while the user
    /// edits its result. A file that is not a text conflict has one conflict, settled by taking
    /// ours or theirs: that side's version, or its deletion, is kept and staged. With `stay` the
    /// conflict shown and the current one stay, for a user at work there.
    pub fn take(
        &mut self,
        path: &Path,
        number: usize,
        take: Option<Take>,
        text: Option<String>,
        stay: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let shown = path.display();
        if let Some(i) = self.session.other.iter().position(|(p, _)| p == path) {
            // One conflict, settled by keeping a side (CONFLI-7).
            if number != 0 {
                return Err(format!(
                    "{shown} has 1 conflict; there is no conflict {number}"
                ));
            }
            let side = match (take, text) {
                (Some(Take::Ours), None) => Keep::Ours,
                (Some(Take::Theirs), None) => Keep::Theirs,
                _ => {
                    let (_, error) = &self.session.other[i];
                    return Err(format!(
                        "{shown} is not a text conflict ({}); take ours or theirs",
                        error.message
                    ));
                }
            };
            let kept = self.keep_side(i, side);
            cx.notify();
            return kept;
        }
        let file = self.file_of(path)?;
        let resolution = &self.session.files[file];
        let mut conflicts = (resolution.regions.iter().enumerate()).filter_map(|(i, r)| match r {
            Region::Conflict { conflict, .. } => Some((i, conflict)),
            _ => None,
        });
        let Some((region, conflict)) = conflicts.nth(number) else {
            let count = resolution.conflicts().count();
            return Err(format!(
                "{shown} has {count} conflicts; there is no conflict {number}"
            ));
        };
        let at = Cursor { file, region };
        let edits = |edit: &ResultEdit| edit.at == at || edit.whole && edit.at.file == file;
        if self.editing.as_ref().is_some_and(edits) {
            return Err(format!(
                "the user is editing the result of conflict {number} of {shown}"
            ));
        }
        let state = match (take, text) {
            (Some(_), Some(_)) | (None, None) => return Err("give one of take and text".into()),
            (Some(Take::Open), None) => State::Open,
            (Some(Take::Ours), None) => State::Chosen(Choice::Ours),
            (Some(Take::Theirs), None) => State::Chosen(Choice::Theirs),
            (Some(Take::OursThenTheirs), None) => State::Chosen(Choice::OursThenTheirs),
            (Some(Take::TheirsThenOurs), None) => State::Chosen(Choice::TheirsThenOurs),
            (Some(Take::Base), None) => State::Chosen(Choice::Base),
            (Some(Take::Wand), None) => State::Auto(conflict.combine().ok_or(format!(
                "the magic wand cannot merge conflict {number} of {shown} word by word"
            ))?),
            (None, Some(mut text)) => {
                let ends = [&conflict.ours, &conflict.theirs]
                    .iter()
                    .any(|side| side.ends_with('\n'));
                if ends && !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                State::Chosen(Choice::Custom(text))
            }
        };
        if stay {
            self.settle(at, state);
            self.status = self.summary();
        } else {
            // Shown where it is settled, as a choice of the user's is.
            self.go(Some(at));
            self.set(state);
        }
        // As the file has it, whose line breaks a text takes.
        if let Region::Conflict { state, .. } = &self.session.files[file].regions[region] {
            let settled = state.clone();
            self.by_agent.insert((path.to_path_buf(), number), settled);
        }
        cx.notify();
        Ok(())
    }

    /// The index of unmerged text file `path` (relative to the repository).
    fn file_of(&self, path: &Path) -> Result<usize, String> {
        if let Some(file) = self.session.files.iter().position(|f| f.path == path) {
            return Ok(file);
        }
        let shown = path.display();
        match self.session.other.iter().find(|(p, _)| p == path) {
            Some((_, error)) => Err(format!("{shown} is not a text conflict: {error}")),
            None => Err(format!("{shown} is not an unmerged file here")),
        }
    }

    /// Shows `path`, unless the view is to `stay` as it is, and marks it resolved as the user
    /// would (CONFLI-5): written and staged when no conflict of it is open, and a file edited by
    /// hand only when marked a second time. The task ends once that is done; refused with the
    /// status, which says why.
    pub fn mark_path(
        &mut self,
        path: &Path,
        stay: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let file = match self.file_of(path) {
            Ok(file) => file,
            Err(why) => return Task::ready(Err(why)),
        };
        if !stay {
            self.select_file(file);
        }
        cx.notify();
        self.mark_file(file, cx)
    }

    /// Continues, skips, or aborts the operation in progress as the user would (GITOPS-6),
    /// except that skipping and aborting run without asking. Refused with the status, which
    /// says why; otherwise the step runs off the UI thread, and `running` is set until it ends.
    pub fn run_step(&mut self, step: OperationStep, cx: &mut Context<Self>) -> Result<(), String> {
        if self.busy {
            return Err("a step is still running".into());
        }
        let step = match step {
            OperationStep::Continue => Step::Continue,
            OperationStep::Skip => Step::Skip,
            OperationStep::Abort => Step::Abort,
        };
        // Asked for, so not asked again.
        self.confirming = Some(Asked::Step(step));
        self.step(step, cx);
        cx.notify();
        if !self.busy {
            self.confirming = None;
            return Err(self.status.clone());
        }
        Ok(())
    }
}
