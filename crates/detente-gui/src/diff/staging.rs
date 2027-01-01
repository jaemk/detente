//! Staging, discarding, and committing the changes of a work tree diff (GITOPS-1, GITOPS-2):
//! each listed file has a box that says how much of it is staged and stages it, the shown file's
//! staged lines are ticked, and the message to commit them with is written under the list.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use detente_core::history::is_empty_tree;
use detente_core::staging::{
    ChangedLines, ChangedPath, CommitAs, Moved, Staged, StagedAndSubmodules, staged_of,
};
use gpui::component::checkbox::Checkbox;
use gpui::component::input::{Escape, Textarea};
use gpui::component::spinner::Spinner;
use gpui::component::tooltip::Tooltip;

use super::*;
use crate::chrome::Answers as _;

/// What [`DiffView::read_staging`] read the shown file's staged lines from: its path, and the
/// stamps of it and of the index, and the last commit.
type LinesOf = (PathBuf, Stamp, Stamp, Option<String>);

/// A click on what to stage, or to take out of the index, for once the index is not being changed.
enum Waiting {
    Files(Vec<ChangedPath>, bool),
    /// With the file's stamp when they were chosen.
    Lines(ChangedPath, ChangedLines, bool, Stamp),
}

impl Waiting {
    fn put(&self, repo: &Repo) -> Result<(), String> {
        match self {
            Waiting::Files(files, stage) => put(repo, files, *stage),
            Waiting::Lines(file, lines, stage, of) => {
                still(repo, file, *of)?;
                repo.stage_lines(file, lines, *stage)
            }
        }
    }
}

/// Changes to discard, of files, of lines of one, or of a submodule's commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Discard {
    /// A whole file, and whether `HEAD` does not have it: it is deleted.
    File(ChangedPath, bool),
    /// With the file's stamp when they were chosen: they are not those lines once it changes.
    Lines(ChangedPath, ChangedLines, Stamp),
    /// How a submodule is, for the commit `HEAD` has.
    Submodule(PathBuf, Moved),
}

impl Discard {
    /// `the changes of a.rs`, `the new file a.rs`, `3 lines of a.rs`.
    pub fn what(&self) -> String {
        match self {
            Discard::File(file, true) => format!("the new file {}", path_text(&file.path)),
            Discard::File(file, false) => format!("the changes of {}", path_text(&file.path)),
            Discard::Lines(file, lines, _) => {
                let path = path_text(&file.path);
                match lines.removed.len() + lines.added.len() {
                    1 => format!("a changed line of {path}"),
                    count => format!("{count} changed lines of {path}"),
                }
            }
            Discard::Submodule(path, _) => format!("the commit {} is at", path_text(path)),
        }
    }

    /// What is asked first, and the answer that does it.
    fn question(&self) -> (String, &'static str) {
        match self {
            Discard::Submodule(path, moved) => {
                let path = path_text(path);
                match moved {
                    Moved::Behind => (
                        format!("Update {path} to the later commit recorded?"),
                        "Update",
                    ),
                    Moved::Away | Moved::Within => (
                        format!("Update {path} to the commit recorded, and leave its own?"),
                        "Update",
                    ),
                    Moved::Gone => (
                        format!("Check out {path} again, at the commit recorded?"),
                        "Check Out",
                    ),
                }
            }
            _ => (format!("Discard {}?", self.what()), "Discard"),
        }
    }
}

/// What a work tree diff knows of the index, and the commit being written.
pub struct StagingState {
    /// The branch a commit goes to, once read: none when a commit is checked out instead.
    pub branch: Option<Option<String>>,
    /// How much of each changed file is staged.
    pub files: BTreeMap<PathBuf, Staged>,
    /// The submodules that changed.
    submodules: BTreeMap<PathBuf, Moved>,
    /// How much of each file the diff lists is, and the files with something staged that it does
    /// not list ([`DiffView::match_staged`]).
    listed: Vec<Staged>,
    unlisted: Vec<PathBuf>,
    /// The shown file's staged lines, when only some are: `None` when the index has another
    /// text of it.
    pub lines: Option<ChangedLines>,
    lines_of: Option<LinesOf>,
    pub message: Entity<TextareaState>,
    /// The message git prepared, for a merge in progress and the like, which was offered.
    prepared: Option<String>,
    /// Whether that is of a merge and the like, and not of `commit.template`.
    in_progress: bool,
    /// Whether the commit replaces the last one.
    pub amend: bool,
    /// The commit to amend, once read, and whether it is pushed.
    amended: Option<Amended>,
    pub amends_pushed: bool,
    /// The message put in the box when the last commit was undone.
    undone: Option<String>,
    pub signoff: bool,
    /// Whether to commit without the hooks, asked once one refused the commit.
    pub skip_hooks: Option<bool>,
    /// Whether the index or the work tree is being changed, or a commit made.
    pub working: bool,
    /// The wait for the commit being made.
    pub committing: Option<crate::busy::Id>,
    /// How many times that was done: what was read of the index before the last is not taken.
    turn: u64,
    /// What was clicked while it was, for once it is done.
    waiting: Vec<Waiting>,
    /// Whether to commit once the index is read after the change being made to it.
    commit_waits: bool,
    /// Whether the files whose boxes were clicked are staged, shown so until the index is read.
    clicked: BTreeMap<PathBuf, bool>,
    /// Why the last commit was not made, as git or its hook said it.
    pub error: Option<String>,
    /// What is asked to be discarded, until that is confirmed or not.
    pub asking: Option<Discard>,
    /// What was discarded, the last one last, and the patches that put it back.
    pub discarded: Vec<(String, PathBuf)>,
}

/// The commit that Amend was ticked for.
struct Amended {
    /// None when there is none yet.
    commit: Option<String>,
    message: String,
}

impl StagingState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<DiffView>) -> Self {
        let message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 10)
                .placeholder("Commit message")
        });
        cx.subscribe_in(&message, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter {
                secondary: true, ..
            } => {
                let result = this.commit(window, cx);
                this.report(result, cx);
            }
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        StagingState {
            files: BTreeMap::new(),
            branch: None,
            submodules: BTreeMap::new(),
            listed: Vec::new(),
            unlisted: Vec::new(),
            lines: None,
            lines_of: None,
            message,
            prepared: None,
            in_progress: false,
            amend: false,
            amended: None,
            undone: None,
            amends_pushed: false,
            signoff: false,
            skip_hooks: None,
            working: false,
            committing: None,
            turn: 0,
            waiting: Vec::new(),
            commit_waits: false,
            clicked: BTreeMap::new(),
            error: None,
            asking: None,
            discarded: Vec::new(),
        }
    }
}

/// What was read of the index.
pub(super) struct ReadStaging {
    /// [`StagingState::turn`] when it was asked for.
    turn: u64,
    branch: Option<String>,
    files: Result<StagedAndSubmodules, String>,
    /// The shown file's staged lines, when they were read again.
    lines: Option<(LinesOf, Option<ChangedLines>)>,
    prepared: Option<String>,
    /// What `commit.template` has, when none is prepared.
    template: Option<String>,
    /// The last commit, when one is to be amended.
    last: Option<Option<String>>,
}

/// What [`read`] is to read.
pub(super) struct Wanted {
    turn: u64,
    /// The shown file.
    shown: ChangedPath,
    /// What its staged lines were read from.
    known: Option<LinesOf>,
    /// Whether the last commit is to be amended.
    amend: bool,
}

/// Reads what is staged, and the lines that are of the shown file unless they were read from
/// the same as the known ones. Not on the UI thread.
pub(super) fn read(repo: &Repo, wanted: &Wanted) -> ReadStaging {
    let Wanted {
        turn,
        shown,
        known,
        amend,
    } = wanted;
    let files = repo.staged_and_submodules().map_err(|e| e.to_string());
    let part = (files.as_ref()).is_ok_and(|(files, _)| staged_of(files, shown) == Staged::Part);
    let of = part.then(|| {
        let index = repo.index_path().ok().and_then(|at| stamp(&at));
        let work = stamp(&repo.root().join(&shown.path));
        (shown.path.clone(), work, index, repo.head_id())
    });
    let lines = of.filter(|of| known.as_ref() != Some(of)).map(|of| {
        // One that is not text has none.
        let lines = repo.staged_lines(shown).unwrap_or_default();
        (of, lines)
    });
    let prepared = repo.prepared_message();
    ReadStaging {
        turn: *turn,
        branch: repo.branch(),
        files,
        lines,
        template: (prepared.is_none())
            .then(|| repo.message_template())
            .flatten(),
        prepared,
        last: amend.then(|| repo.head_id()),
    }
}

/// Stages `files`, or takes them out of the index.
fn put(repo: &Repo, files: &[ChangedPath], stage: bool) -> Result<(), String> {
    let done = match stage {
        true => repo.stage(files),
        false => repo.unstage(files),
    };
    done.map_err(|e| e.to_string())
}

/// Refuses when `file` is not as it was when its stamp was `of`: its lines are others then, and
/// the diff is about to be read again.
fn still(repo: &Repo, file: &ChangedPath, of: Stamp) -> Result<(), String> {
    match stamp(&repo.root().join(&file.path)) == of {
        true => Ok(()),
        false => Err("the file changed: select its lines again".into()),
    }
}

/// How many lines of `text`'s summary are over the length git's log shows whole.
const SUMMARY: usize = 72;

impl DiffView {
    /// Whether this is a diff of the work tree from `HEAD`, whose changes can be staged.
    pub fn stages(&self) -> bool {
        self.local() && (self.base == "HEAD" || is_empty_tree(&self.base))
    }

    fn changed_path(&self, index: usize) -> Option<ChangedPath> {
        let file = self.files.get(index)?;
        Some(ChangedPath {
            path: file.path.clone(),
            old: file.from.clone(),
        })
    }

    /// What to [`read`] of the index, when this diff's changes can be staged.
    pub(super) fn staging_wanted(&self) -> Option<Wanted> {
        // None is while nothing is changed, or until the one chosen shows.
        let none = ChangedPath {
            path: PathBuf::new(),
            old: None,
        };
        let shown = self.changed_path(self.selected).unwrap_or(none);
        (self.stages()).then(|| Wanted {
            turn: self.staging.turn,
            shown,
            known: self.staging.lines_of.clone(),
            amend: self.staging.amend,
        })
    }

    /// Reads what is staged again, off the UI thread.
    pub(super) fn read_staging(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wanted) = self.staging_wanted() else {
            return;
        };
        let repo = self.repo.clone();
        let reading = cx.background_spawn(async move { read(&repo, &wanted) });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| this.took_staging(read, window, cx));
        })
        .detach();
    }

    /// The turn of staging, which each change to the index made here ends, and whether the last
    /// commit is to be amended.
    pub(super) fn staging_turn(&self) -> (u64, bool) {
        (self.staging.turn, self.staging.amend)
    }

    /// Takes what was read of the index. Returns whether it is as known.
    pub(super) fn took_staging(
        &mut self,
        read: ReadStaging,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // Not an answer from before what is being done now, or was done last.
        if self.staging.working || read.turn != self.staging.turn {
            return false;
        }
        if self.staging.branch.as_ref() != Some(&read.branch) {
            self.staging.branch = Some(read.branch);
            cx.notify();
        }
        self.staging.in_progress = read.prepared.is_some();
        let prepared = read.prepared.or(read.template);
        let mut still = prepared == self.staging.prepared && read.files.is_ok();
        self.took_prepared(prepared, window, cx);
        if let Some(last) = read.last {
            self.amends_still(last, window, cx);
        }
        let clicked = !std::mem::take(&mut self.staging.clicked).is_empty();
        let same = |(files, submodules): &StagedAndSubmodules| {
            *files == self.staging.files && *submodules == self.staging.submodules
        };
        let other = read.files.ok().filter(|read| !same(read));
        if clicked || other.is_some() {
            still = false;
            if let Some(files) = other {
                (self.staging.files, self.staging.submodules) = files;
            }
            self.match_staged();
            cx.notify();
        }
        if let Some((of, lines)) = read.lines
            && of.0 == self.path()
        {
            still = false;
            self.staging.lines_of = Some(of);
            self.staging.lines = lines;
            cx.notify();
        }
        if std::mem::take(&mut self.staging.commit_waits) {
            let result = match self.pr.sync_error.is_some() {
                // What was to be committed is not staged.
                true => Ok(()),
                false => self.commit(window, cx),
            };
            self.report(result, cx);
        }
        still
    }

    /// Puts the message git prepared in the box, once, unless something is written there, and
    /// takes it away again when what it was for ended elsewhere.
    fn took_prepared(
        &mut self,
        prepared: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if prepared == self.staging.prepared {
            return;
        }
        let own = self.message_written(cx);
        self.staging.prepared = prepared;
        if !own {
            let text = self.staging.prepared.clone().unwrap_or_default();
            (self.staging.message).update(cx, |state, cx| state.set_value(text, window, cx));
        }
    }

    /// Unticks Amend once `last`, the last commit, is not the one it was ticked for: another would
    /// be replaced, and its message lost.
    fn amends_still(&mut self, last: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let of = self.staging.amended.as_ref().map(|of| &of.commit);
        let Some(of) = of.filter(|of| **of != last) else {
            return;
        };
        let of = of.as_deref().and_then(|of| of.get(..8));
        let of = of.unwrap_or("what was").to_owned();
        self.stop_amending(window, cx);
        self.say_done(format!("Amend is off: {of} is not the last commit now"), cx);
    }

    /// Unticks Amend, and takes the message of the commit away as it was given.
    fn stop_amending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.staging.amend = false;
        self.staging.amends_pushed = false;
        if let Some(of) = self.staging.amended.take()
            && of.message == *self.staging.message.read(cx).value()
        {
            (self.staging.message).update(cx, |state, cx| state.set_value("", window, cx));
        }
        cx.notify();
    }

    /// Reads what is staged once the last commit was undone, and puts its `message` in the box,
    /// unless something is written there: over that of the commit undone before it.
    pub(crate) fn commit_undone(
        &mut self,
        message: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // It was ticked for the commit undone.
        self.stop_amending(window, cx);
        self.read_staging(window, cx);
        let undone = self.staging.undone.take();
        let written = self.staging.message.read(cx).value();
        let message = match undone.filter(|undone| *undone == *written) {
            // The one undone just before is nowhere else.
            Some(undone) => format!("{}\n\n{undone}", message.trim_end()),
            None if self.message_written(cx) => return,
            None => message,
        };
        (self.staging.message).update(cx, |state, cx| state.set_value(&message, window, cx));
        self.staging.undone = Some(message);
    }

    /// Whether the commit message is the user's own: not blank, nor the one git prepared.
    pub(super) fn message_written(&self, cx: &App) -> bool {
        let written = self.staging.message.read(cx).value();
        let written = written.trim();
        !written.is_empty() && self.staging.prepared.as_deref() != Some(written)
    }

    /// Whether closing would lose the commit message: the user's own, or the last commit's as
    /// they changed it to amend that.
    pub(super) fn message_unsent(&self, cx: &App) -> bool {
        let last = (self.staging.amended.as_ref()).map(|of| of.message.trim());
        self.message_written(cx) && (last != Some(self.staging.message.read(cx).value().trim()))
    }

    /// How much of file `index` is staged.
    pub fn staged(&self, index: usize) -> Staged {
        (self.staging.listed.get(index).copied()).unwrap_or(Staged::No)
    }

    /// Matches what is staged to the files listed, once either was read again: every frame asks
    /// for it of each file.
    fn match_staged(&mut self) {
        let staged = &self.staging.files;
        let listed: HashSet<&Path> = (self.files.iter())
            .flat_map(|file| [Some(file.path.as_path()), file.from.as_deref()])
            .flatten()
            .collect();
        let unlisted = (staged.iter())
            .filter(|(_, staged)| matches!(staged, Staged::All | Staged::Part))
            .filter(|(path, _)| !listed.contains(path.as_path()))
            .map(|(path, _)| path.clone())
            .collect();
        let of = (0..self.files.len())
            .filter_map(|index| {
                let file = self.changed_path(index)?;
                Some(match self.staging.clicked.get(&file.path) {
                    Some(true) => Staged::All,
                    Some(false) => Staged::No,
                    None => staged_of(staged, &file),
                })
            })
            .collect();
        (self.staging.listed, self.staging.unlisted) = (of, unlisted);
    }

    /// Takes in another list of files.
    pub(super) fn files_listed(&mut self, cx: &mut Context<Self>) {
        self.match_staged();
        self.find_moves(cx);
        self.find_owners(cx);
    }

    /// Whether changed row `row` of the shown diff is staged.
    pub fn row_staged(&self, row: usize) -> bool {
        let Some(at) = self.diff.rows.get(row) else {
            return false;
        };
        if matches!(at, Row::Same { .. }) || !self.stages() {
            return false;
        }
        match self.staged(self.selected) {
            Staged::All => true,
            Staged::Part => {
                let of = self.staging.lines_of.as_ref();
                of.is_some_and(|(path, ..)| path == self.path())
                    && (self.staging.lines.as_ref()).is_some_and(|lines| lines.has(at))
            }
            Staged::No | Staged::Conflict => false,
        }
    }

    /// The changed rows the selection has, or without one those of the change the cursor is in.
    fn chosen_lines(&self) -> Result<ChangedLines, String> {
        if self.ignore_whitespace {
            return Err("show whitespace changes to stage or discard lines".into());
        }
        let rows = &self.diff.rows;
        let rows = match self.anchor.is_some() {
            true => rows.get(self.selected_rows()).unwrap_or_default(),
            false => {
                let same = |row: &Row| matches!(row, Row::Same { .. });
                let (before, after) = rows.split_at_checked(self.cursor).unwrap_or((rows, &[]));
                let start = before.iter().rposition(same).map_or(0, |at| at + 1);
                match after.iter().position(same).unwrap_or(after.len()) {
                    // It is on a line that did not change, maybe one after a change.
                    0 => &[],
                    end => &rows[start..before.len() + end],
                }
            }
        };
        let lines = ChangedLines::of(rows);
        match lines.is_empty() {
            true => Err("no changed line is selected, or at the cursor".into()),
            false => Ok(lines),
        }
    }

    fn shown_changes(&self) -> Result<ChangedPath, String> {
        if !self.stages() {
            return Err("only the changes of the work tree from HEAD can be staged".into());
        }
        let shown = self.changed_path(self.selected);
        shown.ok_or_else(|| "no changed file is shown".into())
    }

    /// Stages the selected changed lines, or the change the cursor is in; takes them out of the
    /// index when all of them are staged.
    pub fn toggle_staged_lines(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.typed.lines = false;
        let file = self.shown_changes()?;
        if self.staged(self.selected) == Staged::Conflict {
            return Err("it has a conflict: resolve it first".into());
        }
        let lines = self.chosen_lines()?;
        let staged = (0..self.diff.rows.len())
            .filter(|&row| lines.has(&self.diff.rows[row]))
            .all(|row| self.row_staged(row));
        let clicked = Waiting::Lines(file, lines, !staged, self.shown_stamp);
        if self.staging.working {
            self.staging.waiting.push(clicked);
            return Ok(());
        }
        self.change_index(window, cx, move |repo| clicked.put(repo))
    }

    /// Stages all of the files at `indexes`, or takes them out of the index when they are. Shown
    /// as done at once; while the index is being changed, it is done after that.
    pub fn toggle_staged(
        &mut self,
        indexes: &[usize],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.shown_changes()?;
        let staged = indexes.iter().all(|&i| self.staged(i) == Staged::All);
        let conflict = |i: &&usize| self.staged(**i) == Staged::Conflict;
        if let Some(&at) = indexes.iter().find(conflict) {
            let path = self.files[at].path.display();
            return Err(format!("{path} has a conflict: resolve it first"));
        }
        if let [index] = *indexes
            && self.submodule(index) == Some(Moved::Within)
        {
            let path = path_text(&self.files[index].path);
            return Err(format!(
                "{path} only has changes of its own: commit them in it first"
            ));
        }
        let files: Vec<ChangedPath> = (indexes.iter())
            .filter_map(|&i| self.changed_path(i))
            .collect();
        let clicked = files.iter().map(|file| (file.path.clone(), !staged));
        self.staging.clicked.extend(clicked);
        self.match_staged();
        cx.notify();
        if self.staging.working {
            self.staging.waiting.push(Waiting::Files(files, !staged));
            return Ok(());
        }
        self.change_index(window, cx, move |repo| put(repo, &files, !staged))
    }

    /// Ends what [`StagingState::working`] is set for: does what was clicked during it, or reads
    /// the index again.
    fn worked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.staging.working = false;
        self.staging.committing = None;
        self.staging.turn += 1;
        let waiting = std::mem::take(&mut self.staging.waiting);
        if waiting.is_empty() {
            self.read_staging(window, cx);
            return;
        }
        let said = self.pr.sync_error.take();
        let result = self.change_index(window, cx, move |repo| {
            let mut done = Ok(());
            for clicked in &waiting {
                // Each is tried, also after one that failed.
                done = done.and(clicked.put(repo));
            }
            done
        });
        self.report(result, cx);
        // What was done before may have failed: that stays said.
        self.pr.sync_error = said.or(self.pr.sync_error.take());
    }

    /// Runs `change`, which changes the index or the work tree, off the UI thread, then reads
    /// both again.
    fn change_index(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&Repo) -> Result<(), String> + Send + 'static,
    ) -> Result<(), String> {
        self.work_on(None, window, cx, change, |_, (), _| {})
    }

    /// [`Self::change_index`], then `done` with what `work` made. Work that may use the network
    /// has a `label`, shown while it lasts.
    fn work_on<T: Send + 'static>(
        &mut self,
        label: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&Repo) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) -> Result<(), String> {
        if self.staging.working {
            return Err("the last change to the index is not done yet".into());
        }
        self.staging.working = true;
        self.pr.sync_error = None;
        cx.notify();
        let repo = self.repo.clone();
        let work = async move { work(&repo) };
        let working = match label {
            Some(label) => crate::busy::transfer(label, cx, work),
            None => cx.background_spawn(work),
        };
        cx.spawn_in(window, async move |this, cx| {
            let worked = working.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match worked {
                    Ok(made) => done(this, made, cx),
                    Err(error) => this.pr.sync_error = Some(error),
                }
                this.worked(window, cx);
                this.check_work_tree(window, cx);
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Asks whether to discard the selected changed lines, or the change the cursor is in.
    pub fn ask_discard_lines(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.typed.lines = false;
        let lines = Discard::Lines(
            self.shown_changes()?,
            self.chosen_lines()?,
            self.shown_stamp,
        );
        self.ask_discard(lines, cx);
        Ok(())
    }

    /// Asks whether to discard all changes of the file at `index`.
    pub fn ask_discard_file(&mut self, index: usize, cx: &mut Context<Self>) -> Result<(), String> {
        self.shown_changes()?;
        if self.staged(index) == Staged::Conflict {
            return Err("it has a conflict: resolve it first".into());
        }
        let file = self.changed_path(index).ok_or("no such file")?;
        if let Some(moved) = self.submodule(index) {
            if moved == Moved::Within {
                let path = path_text(&file.path);
                return Err(format!(
                    "{path} only has changes of its own: discard them in it"
                ));
            }
            self.ask_discard(Discard::Submodule(file.path, moved), cx);
            return Ok(());
        }
        let new = (self.files.get(index)).is_some_and(|file| file.status == Status::Added);
        self.ask_discard(Discard::File(file, new), cx);
        Ok(())
    }

    fn ask_discard(&mut self, asked: Discard, cx: &mut Context<Self>) {
        self.staging.asking = Some(asked);
        // Why the last one was refused is not about this one.
        self.pr.sync_error = None;
        cx.notify();
    }

    /// Discards what [`Self::ask_discard_lines`] or [`Self::ask_discard_file`] asked about.
    pub fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let asked = self.staging.asking.clone();
        let asked = asked.ok_or("nothing is asked to be discarded")?;
        let what = asked.what();
        let keep = move |this: &mut Self, kept, _: &mut Context<Self>| {
            this.staging.discarded.push((what, kept))
        };
        match asked {
            Discard::File(file, _) => {
                let discard = move |repo: &Repo| repo.discard(&[file]);
                self.work_on(None, window, cx, discard, keep)
            }
            Discard::Lines(file, lines, of) => {
                let discard = move |repo: &Repo| {
                    still(repo, &file, of)?;
                    repo.discard_lines(&file, &lines)
                };
                self.work_on(None, window, cx, discard, keep)
            }
            Discard::Submodule(path, _) => {
                let label = format!("Updating {}...", path.display());
                let update = move |repo: &Repo| repo.update_submodule(&path);
                let done = |this: &mut Self, said, cx: &mut Context<Self>| this.say_done(said, cx);
                self.work_on(Some(label), window, cx, update, done)
            }
        }?;
        self.staging.asking = None;
        Ok(())
    }

    /// Puts what was discarded last back in the work tree. What was before it is offered next.
    pub fn undo_discard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let kept = self.staging.discarded.last().cloned();
        let (_, patch) = kept.ok_or("nothing was discarded here")?;
        let undo = {
            let patch = patch.clone();
            move |repo: &Repo| repo.undiscard(&patch)
        };
        self.work_on(None, window, cx, undo, move |this, (), _| {
            this.staging.discarded.retain(|(_, kept)| *kept != patch);
        })
    }

    /// Sets whether the commit replaces the last one: its message is given to edit when none is
    /// written, and taken away again.
    pub fn set_amend(&mut self, amend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.staging.amend = amend;
        self.staging.amended = None;
        self.staging.amends_pushed = false;
        cx.notify();
        let repo = self.repo.clone();
        let reading = cx.background_spawn(async move {
            let (commit, message) = repo.last_commit().unzip();
            (message.unwrap_or_default(), commit, repo.is_pushed())
        });
        cx.spawn_in(window, async move |this, cx| {
            let (last, commit, pushed) = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.staging.amends_pushed = this.staging.amend && pushed;
                cx.notify();
                let written = this.staging.message.read(cx).value().to_string();
                this.staging.amended = this.staging.amend.then(|| Amended {
                    commit,
                    message: last.clone(),
                });
                let text = match this.staging.amend {
                    true if written.trim().is_empty() => last,
                    false if written == last => String::new(),
                    _ => return,
                };
                (this.staging.message).update(cx, |state, cx| state.set_value(text, window, cx));
            });
        })
        .detach();
    }

    /// How many files have something staged.
    fn staged_count(&self) -> usize {
        (self.staging.listed.iter())
            .filter(|staged| matches!(staged, Staged::All | Staged::Part))
            .count()
    }

    /// The files with something staged that the list does not have: outside the part of the
    /// repository it is of, or put back as `HEAD` has them once staged. A commit takes them too.
    pub fn staged_unlisted(&self) -> &[PathBuf] {
        &self.staging.unlisted
    }

    /// Why nothing can be committed now, when it cannot.
    pub fn uncommittable(&self, cx: &App) -> Option<&'static str> {
        let blank = (self.staging.message.read(cx).value().trim()).is_empty();
        let conflict = self.staging.files.values().any(|s| *s == Staged::Conflict);
        if self.staging.working {
            Some("the index is being changed")
        } else if conflict {
            Some("resolve the conflicts first")
        } else if self.staged_count() == 0
            && self.staged_unlisted().is_empty()
            && !self.staging.amend
            // A merge that keeps every line of `HEAD` is still to be committed.
            && !self.staging.in_progress
        {
            Some("nothing is staged")
        } else if blank {
            Some("the commit needs a message")
        } else {
            None
        }
    }

    /// [`Self::commit_now`], once asked whether to save the files of the commit that have unsaved
    /// edits, when some have. What is saved of one that is staged whole is staged too.
    pub fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.shown_changes().or_else(|error| {
            // Amending the last commit's message needs no change.
            match self.stages() && self.files.is_empty() {
                true => Ok(ChangedPath {
                    path: PathBuf::new(),
                    old: None,
                }),
                false => Err(error),
            }
        })?;
        if self.staging.working && self.staging.committing.is_none() {
            // What was just staged goes with it.
            self.staging.commit_waits = true;
            return Ok(());
        }
        if let Some(why) = self.uncommittable(cx) {
            return Err(why.into());
        }
        let root = self.repo.root().to_path_buf();
        let mut unsaved = crate::files::unsaved_files(&root, cx);
        let of = |path: &PathBuf| self.staging.files.get(path).copied();
        unsaved.retain(|path| matches!(of(path), Some(Staged::All | Staged::Part)));
        if unsaved.is_empty() {
            return self.commit_now(Vec::new(), window, cx);
        }
        let whole: Vec<_> = (unsaved.iter())
            .filter(|path| of(path) == Some(Staged::All))
            .map(|path| ChangedPath {
                path: path.clone(),
                old: None,
            })
            .collect();
        let also = match whole.len() == unsaved.len() {
            true => "",
            false => {
                " A file with only some changes staged is saved, and committed as it is staged."
            }
        };
        let (files, view) = (unsaved.into_iter().collect(), cx.weak_entity());
        let then = move |saved: Result<bool, String>, window: &mut Window, cx: &mut App| {
            let _ = view.update(cx, |this, cx| {
                let again = |saved| if saved { whole } else { Vec::new() };
                let result = saved.and_then(|saved| this.commit_now(again(saved), window, cx));
                this.report(result, cx);
            });
        };
        crate::guard::ask_to_save("Commit", (root, files), also, window, cx, then);
        Ok(())
    }

    /// Commits what is staged, with `again` staged as they are now first, with the message
    /// written, off the UI thread. The message is kept when it fails, as when a hook refuses it.
    fn commit_now(
        &mut self,
        again: Vec<ChangedPath>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        // It may have changed while something was asked.
        if let Some(why) = self.uncommittable(cx) {
            return Err(why.into());
        }
        let message = self.staging.message.read(cx).value().to_string();
        let how = CommitAs {
            amend: self.staging.amend,
            signoff: self.staging.signoff,
            skip_hooks: self.staging.skip_hooks == Some(true),
        };
        let amends = match (how.amend, &self.staging.amended) {
            (true, None) => return Err("the last commit is still being read".into()),
            (true, Some(of)) => of.commit.clone(),
            (false, _) => None,
        };
        self.staging.working = true;
        self.staging.error = None;
        self.pr.sync_error = None;
        cx.notify();
        let (repo, sent) = (self.repo.clone(), message.clone());
        // A hook can take a while: the tests, a formatter. So can a window for a passphrase.
        let (committing, made) = crate::busy::transfer_as("Committing...", cx, async move {
            let was = repo.head_id().filter(|_| how.amend);
            if was != amends {
                let error = "not amended: another commit is the last one now, see the history";
                return Err((error.into(), false));
            }
            put(&repo, &again, true).map_err(|error| (error, false))?;
            let made = repo.commit_staged(&sent, how).map_err(|error| {
                let by_hook = repo.refused_by_hook(&error);
                (error, by_hook)
            });
            made.map(|commit| (repo.parent_or_empty(&commit), commit, was))
        });
        self.staging.committing = Some(committing);
        cx.spawn_in(window, async move |this, cx| {
            let made = made.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match made {
                    Ok((base, commit, was)) => {
                        this.staging.amend = false;
                        this.staging.amended = None;
                        this.staging.skip_hooks = None;
                        this.staging.discarded.clear();
                        this.staging.asking = None;
                        // Not text written since.
                        if this.staging.message.read(cx).value() == message {
                            (this.staging.message)
                                .update(cx, |state, cx| state.set_value("", window, cx));
                        }
                        // The template is for the next one too.
                        this.staging.prepared = None;
                        // As vim's commands leave it, the keys are the diff's again.
                        let box_has =
                            gpui::Focusable::focus_handle(this.staging.message.read(cx), cx);
                        if crate::settings::settings(cx).vim && box_has.is_focused(window) {
                            window.focus(&this.focus, cx);
                        }
                        let short = commit.get(..8).unwrap_or(&commit);
                        let subject = message.trim().lines().next().unwrap_or_default();
                        let said = match was {
                            Some(was) => format!("amended {short} {subject}, was {}", &was[..8]),
                            None => format!("committed {short} {subject}"),
                        };
                        this.say_done(said, cx);
                        let did = crate::activity::Did::Committed {
                            base,
                            subject: subject.to_owned(),
                            commit,
                        };
                        cx.emit(crate::activity::UserDid { path: None, did });
                        this.reload_committed(window, cx);
                    }
                    Err((error, by_hook)) => {
                        this.staging.error = Some(error);
                        this.staging.skip_hooks = by_hook.then_some(false);
                    }
                }
                this.worked(window, cx);
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Lists what is still changed once a commit was made: nothing, when all of it was.
    fn reload_committed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The first commit gives the work tree a `HEAD` to be compared with.
        self.base = "HEAD".into();
        let (repo, scope) = (self.repo.clone(), self.scope.clone());
        let reading =
            cx.background_spawn(async move { repo.changed("HEAD", None, scope.as_deref()) });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(files) => this.show_files(files, window, cx),
                Err(error) => this.fail(error.to_string(), cx),
            });
        })
        .detach();
    }

    /// Goes to the box the commit message is written in.
    pub fn focus_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let message = self.staging.message.clone();
        message.update(cx, |state, cx| state.focus(window, cx));
    }

    /// The box beside a file, or over the list for all of them (`indexes`), that says how much
    /// is staged and stages it.
    pub(super) fn stage_box(
        &self,
        id: impl Into<gpui::ElementId>,
        indexes: Vec<usize>,
        cx: &mut Context<Self>,
    ) -> Button {
        let theme = cx.theme();
        if let [index] = indexes[..]
            && self.staged(index) == Staged::Conflict
        {
            return Button::new(id)
                .ghost()
                .xsmall()
                .icon(Icon::from(IconName::TriangleAlert).text_color(theme.red))
                .tooltip("Conflicts: click to resolve them")
                .on_click(cx.listener(|_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(super::ShowConflicts);
                }));
        }
        let (mut some, mut all) = (false, !indexes.is_empty());
        for &i in &indexes {
            let staged = self.staged(i);
            some |= matches!(staged, Staged::All | Staged::Part);
            all &= staged == Staged::All;
        }
        let (icon, tooltip) = match (all, some) {
            (true, _) => (IconName::SquareCheck, "Staged: click to unstage"),
            (false, true) => (IconName::SquareMinus, "Staged in part: click to stage all"),
            (false, false) if indexes.iter().any(|&i| self.goes_back(i)) => (
                IconName::Square,
                "Stage an earlier commit of the submodule (Stage All leaves it out)",
            ),
            (false, false)
                if indexes
                    .iter()
                    .all(|&i| self.submodule(i) == Some(Moved::Within)) =>
            {
                (
                    IconName::Square,
                    "Changes in the submodule: commit them in it first",
                )
            }
            (false, false) => (IconName::Square, "Stage"),
        };
        let color = match some || all {
            true => theme.success,
            false => theme.muted_foreground,
        };
        Button::new(id)
            .ghost()
            .xsmall()
            .icon(Icon::from(icon).text_color(color))
            .tooltip(tooltip)
            .disabled(indexes.is_empty())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                let result = this.toggle_staged(&indexes, window, cx);
                this.report(result, cx);
            }))
    }

    /// Whether staging file `index` takes a submodule back to an earlier commit than the index
    /// has, as after a pull.
    fn goes_back(&self, index: usize) -> bool {
        self.submodule(index) == Some(Moved::Behind)
    }

    /// How file `index` changed when it is a submodule.
    fn submodule(&self, index: usize) -> Option<Moved> {
        let path = &self.files.get(index)?.path;
        self.staging.submodules.get(path).copied()
    }

    /// `indexes` without the files that are only staged when asked for by themselves, or in the
    /// submodule they are.
    pub(super) fn staged_together(&self, mut indexes: Vec<usize>) -> Vec<usize> {
        let alone = |index| matches!(self.submodule(index), Some(Moved::Behind | Moved::Within));
        indexes.retain(|&index| !alone(index));
        indexes
    }

    /// The button that asks to discard file `index`, or to update it when it is a submodule.
    pub(super) fn discard_button(&self, index: usize, cx: &mut Context<Self>) -> Button {
        let (icon, tooltip) = match self.submodule(index) {
            Some(Moved::Within) => (IconName::Undo2, "Its changes are discarded in it"),
            Some(_) => (IconName::RefreshCw, "Update the submodule..."),
            None => (IconName::Undo2, "Discard its changes..."),
        };
        Button::new(("discard", index))
            .ghost()
            .xsmall()
            .icon(Icon::from(icon).text_color(cx.theme().muted_foreground))
            .tooltip(tooltip)
            .debug_selector(move || format!("discard-{index}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                let result = this.ask_discard_file(index, cx);
                this.report(result, cx);
            }))
    }

    /// What is said over a diff that is not a pull request's, when something is.
    pub(super) fn local_header(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let said = self.header_messages(cx);
        (!said.is_empty()).then(|| {
            v_flex()
                .pt_2()
                .border_b_1()
                .border_color(cx.theme().border)
                .children(said)
                .into_any_element()
        })
    }

    /// What is asked to be discarded, and the offer to put back what was, over the foot of the diff.
    pub(super) fn discards(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        let (muted, warning) = (theme.muted_foreground, theme.warning);
        let line = crate::chrome::said_bar;
        let rows = Some(crate::DIFF_ROWS_CONTEXT);
        let asking = self.staging.asking.as_ref().map(|asked| {
            let (question, yes) = asked.question();
            line(warning)
                .debug_selector(|| "ask-discard".into())
                .child(question)
                .child(
                    Button::new("discard-yes")
                        .danger()
                        .xsmall()
                        .label(yes)
                        .tooltip_with_action(yes, &crate::Confirm, rows)
                        .debug_selector(|| "discard-yes".into())
                        .on_answer(cx.listener(|this, _, window, cx| {
                            let result = this.discard(window, cx);
                            this.report(result, cx);
                        })),
                )
                .child(
                    Button::new("discard-no")
                        .ghost()
                        .xsmall()
                        .label("Cancel")
                        .tooltip_with_action("Cancel", &ClearSelection, Some(crate::DIFF_CONTEXT))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.staging.asking = None;
                            cx.notify();
                        })),
                )
        });
        let discarded = self.staging.discarded.last().map(|(what, _)| {
            line(muted)
                .debug_selector(|| "discarded".into())
                .child(format!("discarded {what}"))
                .child(
                    Button::new("undo-discard")
                        .outline()
                        .xsmall()
                        .label("Put back")
                        .tooltip_with_action("Put back", &crate::PutBackDiscarded, rows)
                        .disabled(self.staging.working)
                        .debug_selector(|| "undo-discard".into())
                        .on_click(cx.listener(|this, _, window, cx| {
                            let result = this.undo_discard(window, cx);
                            this.report(result, cx);
                        })),
                )
                .child(
                    Button::new("forget-discard")
                        .ghost()
                        .xsmall()
                        .icon(IconName::X)
                        .tooltip("Dismiss")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.staging.discarded.clear();
                            cx.notify();
                        })),
                )
        });
        (asking.into_iter().chain(discarded))
            .map(IntoElement::into_any_element)
            .collect()
    }

    /// The branch a commit goes to, over the message.
    fn commit_branch(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let branch = self.staging.branch.as_ref()?;
        let muted = cx.theme().muted_foreground;
        let (said, tip) = match branch {
            Some(name) => (name.clone(), format!("The commit goes to {name}")),
            None => (
                "on no branch".to_owned(),
                "A commit is checked out, and no branch".to_owned(),
            ),
        };
        let row = h_flex()
            .id("commit-branch")
            .debug_selector(|| "commit-branch".into())
            .gap_1()
            .text_xs()
            .text_color(muted)
            .child(Icon::from(IconName::GitBranch).xsmall())
            .child(div().min_w_0().truncate().child(said))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
        Some(row.into_any_element())
    }

    /// The commit message and its button, under the list of changed files.
    pub(super) fn commit_box(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, warning, red) = (theme.muted_foreground, theme.warning, theme.red);
        let text = self.staging.message.read(cx).value().to_string();
        let long = text.lines().next().unwrap_or_default().chars().count();
        let why = self.uncommittable(cx);
        let unlisted = self.staged_unlisted();
        let count = self.staged_count() + unlisted.len();
        let also = unlisted.first().map(|first| match unlisted.len() {
            1 => format!("{} is staged too, not listed here", first.display()),
            n => format!(
                "{} and {} more are staged too, not listed here",
                first.display(),
                n - 1
            ),
        });
        let label = match (self.staging.amend, count) {
            (true, _) => "Amend".to_string(),
            (false, 0) => "Commit".into(),
            (false, 1) => "Commit 1 file".into(),
            (false, count) => format!("Commit {count} files"),
        };
        let conflicts = self.staging.files.values();
        let conflicts = match conflicts.filter(|s| **s == Staged::Conflict).count() {
            0 => None,
            1 => Some("1 file conflicts".to_owned()),
            n => Some(format!("{n} files conflict")),
        };
        let starts = self.staging.working && !text.trim().is_empty() && why.is_some();
        // Said once it takes a while.
        let committing =
            (self.staging.committing).and_then(|id| Some((id, crate::busy::text_of(id, cx)?)));
        v_flex()
            .debug_selector(|| "commit-box".into())
            .on_action(cx.listener(|this, _: &Escape, window, cx| {
                window.focus(&this.focus, cx);
            }))
            // From the boxes to tick as well: the message's own is above.
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                let message = this.staging.message.focus_handle(cx);
                if key.key == "enter" && key.modifiers.secondary(cx) && !message.is_focused(window)
                {
                    cx.stop_propagation();
                    let result = this.commit(window, cx);
                    this.report(result, cx);
                }
            }))
            .flex_none()
            .gap_1p5()
            .p_2()
            .border_t_1()
            .border_color(theme.border)
            .children(conflicts.map(|said| {
                h_flex()
                    .justify_between()
                    .text_sm()
                    .text_color(red)
                    .child(said)
                    .child(
                        Button::new("resolve-conflicts")
                            .outline()
                            .xsmall()
                            .label("Resolve")
                            .debug_selector(|| "resolve-conflicts".into())
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(super::ShowConflicts))),
                    )
            }))
            .children(self.staging.error.clone().map(|error| {
                div()
                    .text_xs()
                    .text_color(red)
                    .child(crate::chrome::Said::new("commit-error", error))
            }))
            .children(self.commit_branch(cx))
            .child(Textarea::new(&self.staging.message))
            .when(long > SUMMARY, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(warning)
                        .child(format!("the first line has {long} characters")),
                )
            })
            .children(also.map(|also| {
                div()
                    .debug_selector(|| "staged-unlisted".into())
                    .text_xs()
                    .text_color(warning)
                    .child(also)
            }))
            .child(
                h_flex()
                    .gap_3()
                    .text_xs()
                    .text_color(muted)
                    .child(
                        Checkbox::new("amend")
                            .label("Amend")
                            .xsmall()
                            .checked(self.staging.amend)
                            .on_click(cx.listener(|this, on: &bool, window, cx| {
                                this.set_amend(*on, window, cx)
                            })),
                    )
                    .when(self.staging.amend && self.staging.amends_pushed, |d| {
                        d.child(
                            div()
                                .id("amends-pushed")
                                .debug_selector(|| "amends-pushed".into())
                                .text_color(warning)
                                .child("already pushed")
                                .tooltip(|window, cx| {
                                    let tip = "The branch has to be pushed with force then";
                                    Tooltip::new(tip).build(window, cx)
                                }),
                        )
                    })
                    .child(
                        Checkbox::new("signoff")
                            .label("Sign off")
                            .xsmall()
                            .checked(self.staging.signoff)
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.staging.signoff = *on;
                                cx.notify();
                            })),
                    )
                    .children(self.staging.skip_hooks.map(|skip| {
                        div().debug_selector(|| "skip-hooks".into()).child(
                            Checkbox::new("skip-hooks")
                                .label("Skip hooks")
                                .xsmall()
                                .checked(skip)
                                .tooltip("Commit without `pre-commit` and `commit-msg`")
                                .on_click(cx.listener(|this, on: &bool, _, cx| {
                                    this.staging.skip_hooks = Some(*on);
                                    cx.notify();
                                })),
                        )
                    })),
            )
            .child(match committing {
                Some((id, said)) => h_flex()
                    .debug_selector(|| "committing".into())
                    .h_6()
                    .gap_2()
                    .text_sm()
                    .text_color(muted)
                    .child(Spinner::new().xsmall().color(muted))
                    .child(div().flex_1().min_w_0().truncate().child(said))
                    .children(crate::busy::cancel_button("commit-cancel", id, cx))
                    .into_any_element(),
                None => Button::new("commit")
                    .primary()
                    .small()
                    .w_full()
                    .label(label)
                    .loading(starts)
                    .disabled(why.is_some())
                    .debug_selector(|| "commit".into())
                    .when_some(why, |b, why| b.tooltip(why))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let result = this.commit(window, cx);
                        this.report(result, cx);
                    }))
                    .into_any_element(),
            })
            .into_any_element()
    }
}
