//! What an agent reads and does in a conflict view (AGENT-8): the windows open, found by
//! their repository, each conflict's sides and state, settling one, marking a file resolved,
//! and the operation's steps.

use std::path::{Path, PathBuf};

use detente_core::command::{
    ConflictFile, ConflictState, NotText, OperationStep, Outcome, Owner, Settled, Take,
};
use detente_core::git::Keep;
use detente_core::resolution::{Choice, Cursor, Region, State};
use gpui::{App, Context, Entity, Global, Task, WeakEntity};

use crate::workspace::{Link, Workspace};

use super::{Asked, ConflictView, ResultEdit, Step, settled_by};

/// The conflict views made, to find a repository's.
#[derive(Default)]
struct ConflictViews {
    views: Vec<WeakEntity<ConflictView>>,
    /// What users made of conflicts that are in no view anymore, for the agent of each.
    untold: Vec<(By, String)>,
}

impl Global for ConflictViews {}

/// Records the view made in `cx` among the conflict views, dropping those gone.
pub(super) fn register(cx: &mut Context<ConflictView>) {
    let view = cx.entity().downgrade();
    let views = &mut cx.default_global::<ConflictViews>().views;
    views.retain(|view| view.upgrade().is_some());
    views.push(view);
    cx.on_release(|view, cx| view.keep_untold(None, cx))
        .detach();
}

/// The open conflict view of the repository whose root is `root`.
pub fn view_of(root: &Path, cx: &App) -> Option<Entity<ConflictView>> {
    let views = &cx.try_global::<ConflictViews>()?.views;
    views.iter().filter_map(WeakEntity::upgrade).find(|view| {
        let repo = view.read(cx).repo.as_ref();
        repo.is_some_and(|repo| repo.root() == root)
    })
}

/// The text whose lines the places in `file` are of while a view has its conflicts: the result, with
/// our side of an open conflict.
pub(crate) fn text_shown(file: &Path, cx: &App) -> Option<String> {
    let views = &cx.try_global::<ConflictViews>()?.views;
    let mut views = views.iter().filter_map(WeakEntity::upgrade);
    views.find_map(|view| {
        let view = view.read(cx);
        let path = file.strip_prefix(view.repo.as_ref()?.root()).ok()?;
        let shown = view.session.files.iter().find(|file| file.path == path)?;
        let texts = shown.regions.iter().map(|region| match region.result() {
            Some(result) => result,
            None => region.ours().to_owned(),
        });
        Some(texts.collect())
    })
}

/// The agent that settled a conflict, which is told when the user settles it otherwise.
#[derive(Debug, Clone, Default)]
pub struct By {
    /// The window of its session, when it had one.
    pub window: Option<u64>,
    /// What its session is called and how it reaches the app: the window it opens later.
    pub session: Option<(String, Link)>,
}

impl By {
    /// Whether window `ws` is the agent's.
    fn is_of(&self, ws: &Workspace) -> bool {
        let held = ws.session.as_ref().map(|held| (&held.name, held.link));
        let session = self.session.as_ref().map(|(name, link)| (name, *link));
        self.window == Some(ws.id) || session.is_some() && session == held
    }
}

/// What an agent settled a conflict with.
pub(super) struct AgentChoice {
    pub(super) state: State,
    /// Why, shown under the result.
    pub(super) note: Option<String>,
    by: By,
    /// Whether the user settled the conflict since, also with the same.
    pub(super) users: bool,
    /// What the agent was last told the conflict is now.
    told: Option<State>,
}

/// What the user made of a conflict an agent settled, as far as it was not told.
struct Overruled {
    /// The file and the number of the conflict in it.
    key: (PathBuf, usize),
    by: By,
    now: State,
    said: String,
}

/// What the user made of the conflicts that the agent of window `ws` settled, as far as it was not
/// told: a sentence for each.
pub(crate) fn overruled(ws: &Workspace, cx: &App) -> Vec<String> {
    let Some(ConflictViews { views, untold }) = cx.try_global() else {
        return Vec::new();
    };
    let shown = (views.iter().filter_map(WeakEntity::upgrade))
        .flat_map(|view| view.read(cx).overruled(false))
        .map(|changed| (changed.by, changed.said));
    (untold.iter().cloned().chain(shown))
        .filter_map(|(by, said)| by.is_of(ws).then_some(said))
        .collect()
}

/// [`overruled`], which the agent is told with this.
pub(crate) fn take_overruled(ws: &Entity<Workspace>, cx: &mut App) -> Vec<String> {
    let said = overruled(ws.read(cx), cx);
    if said.is_empty() {
        return said;
    }
    let untold = std::mem::take(&mut cx.default_global::<ConflictViews>().untold);
    let left = (untold.into_iter()).filter(|(by, _)| !by.is_of(ws.read(cx)));
    let left = left.collect();
    let all = cx.default_global::<ConflictViews>();
    all.untold = left;
    let views: Vec<_> = (all.views.iter()).filter_map(WeakEntity::upgrade).collect();
    for view in views {
        let mut told = view.read(cx).overruled(false);
        told.retain(|changed| changed.by.is_of(ws.read(cx)));
        view.update(cx, |view, _| {
            for changed in told {
                if let Some(choice) = view.by_agent.get_mut(&changed.key) {
                    choice.told = Some(changed.now);
                }
            }
        });
    }
    said
}

/// What an agent that settled a conflict with `state` did, as the result's label says it and as
/// that says on hover (CONFLI-3).
pub(super) fn settled_by_agent(state: &State) -> Option<(&'static str, &'static str)> {
    Some(match state {
        State::Open => return None,
        State::Auto(_) => (
            "agent: wand",
            "the agent used the magic wand: merged by words",
        ),
        State::Chosen(Choice::Ours) => ("agent: ours", "the agent took ours"),
        State::Chosen(Choice::Theirs) => ("agent: theirs", "the agent took theirs"),
        State::Chosen(Choice::OursThenTheirs) => {
            ("agent: ours + theirs", "the agent took ours, then theirs")
        }
        State::Chosen(Choice::TheirsThenOurs) => {
            ("agent: theirs + ours", "the agent took theirs, then ours")
        }
        State::Chosen(Choice::Base) => ("agent: base", "the agent took the base"),
        State::Chosen(Choice::Custom(_)) => ("agent: edited", "the agent wrote this result"),
    })
}

/// `state` within a sentence, `text` being what one written by hand is called.
fn in_words(state: &State, text: &'static str) -> &'static str {
    match state {
        State::Open => "open",
        State::Auto(_) => "the magic wand's merge",
        State::Chosen(Choice::Ours) => "ours",
        State::Chosen(Choice::Theirs) => "theirs",
        State::Chosen(Choice::OursThenTheirs) => "ours, then theirs",
        State::Chosen(Choice::TheirsThenOurs) => "theirs, then ours",
        State::Chosen(Choice::Base) => "the base",
        State::Chosen(Choice::Custom(_)) => text,
    }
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
                let agents = self.agents_choice(file, region);
                let by = match agents {
                    Some(_) => Owner::Agent,
                    None => Owner::User,
                };
                Some(ConflictState {
                    conflict: number,
                    line: self.result_line(Cursor { file, region }) + 1,
                    state: settled(state),
                    by: (*state != State::Open).then_some(by),
                    note: agents.and_then(|choice| choice.note.clone()),
                    ours: conflict.ours.clone(),
                    base: conflict.base.clone(),
                    theirs: conflict.theirs.clone(),
                    result: resolution.regions[region].result(),
                })
            })
            .collect()
    }

    /// The agent's choice for the conflict `at`, when it made one.
    pub(super) fn choice_at(&mut self, at: Cursor) -> Option<&mut AgentChoice> {
        let file = self.session.files.get(at.file)?;
        let number = file.conflicts().position(|region| region == at.region)?;
        self.by_agent.get_mut(&(file.path.clone(), number))
    }

    /// Notes that undoing gave conflict `at` back `state`, the agent's choice when it made it.
    pub(super) fn given_back(&mut self, at: Cursor, state: &State) {
        if let Some(choice) = self.choice_at(at) {
            choice.users = choice.state != *state;
        }
    }

    /// What an agent settled conflict `region` of the session's `file`th file with, while that
    /// stands.
    pub(super) fn agents_choice(&self, file: usize, region: usize) -> Option<&AgentChoice> {
        if self.by_agent.is_empty() {
            return None;
        }
        let resolution = self.session.files.get(file)?;
        let Region::Conflict { state, .. } = resolution.regions.get(region)? else {
            return None;
        };
        let number = resolution.conflicts().position(|r| r == region)?;
        (self.by_agent.get(&(resolution.path.clone(), number)))
            .filter(|choice| !choice.users && choice.state == *state)
    }

    /// What settled region `region` of the session's `file`th file, as the label of its result
    /// says it, and as that says on hover: [`settled_by`], or what an agent chose.
    pub fn settled_label(
        &self,
        file: usize,
        region: usize,
    ) -> Option<(&'static str, &'static str)> {
        match self.agents_choice(file, region) {
            Some(choice) => settled_by_agent(&choice.state),
            None => settled_by(self.session.files.get(file)?.regions.get(region)?),
        }
    }

    /// What conflict `number` of `path` is settled with now, a file that is not a text merge
    /// having one, 0. `None` once the file is not in the view.
    fn state_of(&self, path: &Path, number: usize) -> Option<State> {
        if let Some(file) = self.session.files.iter().find(|f| f.path == path) {
            return match file.regions.get(file.conflicts().nth(number)?)? {
                Region::Conflict { state, .. } => Some(state.clone()),
                _ => None,
            };
        }
        if let Some(kept) = self.kept_rows().find(|kept| kept.path == path) {
            return Some(State::Chosen(match kept.side {
                Keep::Ours => Choice::Ours,
                Keep::Theirs => Choice::Theirs,
            }));
        }
        let listed = self.session.other.iter().any(|(other, _)| other == path);
        listed.then_some(State::Open)
    }

    /// Drops what agents settled in `path`, or everywhere, as its conflicts are gone from the view,
    /// and keeps what the user made of it for each agent not told yet.
    pub(super) fn keep_untold(&mut self, path: Option<&Path>, cx: &mut App) {
        if self.by_agent.is_empty() {
            return;
        }
        let of = |key: &(PathBuf, usize)| path.is_none_or(|path| key.0 == path);
        let mut changed = self.overruled(true);
        changed.retain(|changed| of(&changed.key));
        self.by_agent.retain(|key, _| !of(key));
        if !changed.is_empty() {
            let changed = changed
                .into_iter()
                .map(|changed| (changed.by, changed.said));
            cx.default_global::<ConflictViews>().untold.extend(changed);
        }
    }

    /// What the user made of what agents settled, as far as they were not told, `ended` saying that
    /// it is not to change anymore.
    fn overruled(&self, ended: bool) -> Vec<Overruled> {
        let mut changed: Vec<_> = (self.by_agent.iter())
            .filter_map(|(key, choice)| {
                let (path, number) = key;
                let now = self.state_of(path, *number)?;
                if now == *choice.told.as_ref().unwrap_or(&choice.state) {
                    return None;
                }
                let said = format!(
                    "The user changed conflict {number} of {}, which you settled with {}: it {} {}.",
                    path.display(),
                    in_words(&choice.state, "your text"),
                    if ended { "ended as" } else { "is now" },
                    in_words(
                        &now,
                        match ended {
                            true => "text they wrote",
                            false => "text they wrote (get_conflicts has it, with settled: true)",
                        }
                    ),
                );
                Some(Overruled {
                    key: key.clone(),
                    by: choice.by.clone(),
                    now,
                    said,
                })
            })
            .collect();
        changed.sort_by(|a, b| a.key.cmp(&b.key));
        changed
    }

    /// Notes that agent `by` settled conflict `number` of `path` as it is now, and `note`, why.
    pub fn credit(
        &mut self,
        path: &Path,
        number: usize,
        by: By,
        note: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let key = (path.to_path_buf(), number);
        match self.state_of(path, number) {
            None | Some(State::Open) => {
                self.by_agent.remove(&key);
            }
            Some(state) => {
                let choice = AgentChoice {
                    state,
                    note,
                    by,
                    users: false,
                    told: None,
                };
                self.by_agent.insert(key, choice);
            }
        }
        // The note is part of the row.
        self.rows.remeasure();
        cx.notify();
    }

    /// Shows `path`, else the file shown, at the conflict that has line `line` (1-based) of the
    /// file's result, else where that line is; without one, at its first open conflict.
    pub(crate) fn go_to_place(
        &mut self,
        path: Option<&Path>,
        line: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let file = match (path, &self.repo) {
            (Some(path), Some(repo)) => self.file_of(&crate::instance::within(repo, path)?)?,
            (Some(path), None) => self.file_of(path)?,
            (None, _) => self.file,
        };
        self.select_file(file);
        if let Some(region) = line.and_then(|line| self.region_with(file, line.saturating_sub(1))) {
            match self.session.files[file].regions[region] {
                Region::Conflict { .. } => self.go(Some(Cursor { file, region })),
                _ => self.reveal(region),
            }
        }
        cx.notify();
        Ok(())
    }

    /// The region of file `file` with line `line` (from 0) of its result: the conflict that
    /// starts there, which may be empty, else the one that has it, or the last.
    fn region_with(&self, file: usize, line: usize) -> Option<usize> {
        let (mut start, mut has) = (0, None);
        for (i, region) in self.session.files.get(file)?.regions.iter().enumerate() {
            if start == line && matches!(region, Region::Conflict { .. }) {
                return Some(i);
            }
            if start <= line {
                has = Some(i);
            }
            start += super::result_lines(region);
        }
        has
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
