//! Hunks marked read (REVIEW-3), so a large file can be left half done: they are dimmed, and
//! their lines count in the progress. A hunk is known by its lines, so it stays read when others
//! change. A pull request's marks are kept beside its copy (`detente_core::saved`), a work tree
//! or branch diff's with its files marked viewed.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use detente_core::github::{Repository, Viewed};
use detente_core::saved::{self, ReadHunk};
use gpui::{App, Context, Window};

use super::{DiffView, PullCopies};

/// The marks of one pull request or work tree diff, shared by the views of it.
pub(super) type Marks = Rc<RefCell<Vec<ReadHunk>>>;

/// What marks are of.
#[derive(PartialEq, Eq, Hash)]
enum Of {
    Pull(Repository, u64),
    /// The work tree at a root, or a revision of its repository, changed from a base.
    Tree(PathBuf, String),
}

#[derive(Default)]
struct Kept(HashMap<Of, Marks>);

impl gpui::Global for Kept {}

/// The marks of the work tree at `root`, changed from `base`.
pub(super) fn of_tree(root: &Path, base: &str, cx: &mut App) -> Marks {
    let of = Of::Tree(root.to_path_buf(), base.to_owned());
    if let Some(marks) = cx.default_global::<Kept>().0.get(&of) {
        return marks.clone();
    }
    let marks = Rc::new(RefCell::new(super::local_viewed::kept(root, base, cx).read));
    cx.default_global::<Kept>().0.insert(of, marks.clone());
    marks
}

/// The marks of pull request `number` of `repository`, read from disk the first time.
fn of_pull(repository: &Repository, number: u64, cx: &mut App) -> Marks {
    let of = Of::Pull(repository.clone(), number);
    if let Some(marks) = cx.default_global::<Kept>().0.get(&of) {
        return marks.clone();
    }
    let dir = cx.default_global::<PullCopies>().0.as_ref();
    let read = dir.map(|dir| saved::read_hunks(dir, repository, number));
    let marks = Rc::new(RefCell::new(read.unwrap_or_default()));
    let kept = &mut cx.default_global::<Kept>().0;
    kept.insert(of, marks.clone());
    marks
}

impl DiffView {
    /// Takes up the marks of the pull request shown.
    pub(super) fn take_read_marks(&mut self, cx: &mut App) {
        if let Some(pull) = &self.pull {
            self.read_marks = of_pull(&pull.repository, pull.number, cx);
            self.find_read();
        }
    }

    /// Whether the hunks shown can be marked read: those of a whole pull request or branch, or of
    /// the work tree.
    pub(super) fn marks_read(&self) -> bool {
        let whole = self.pr.full_range.is_none();
        self.local() || whole && (self.pull.is_some() || self.between())
    }

    /// Whether the user who read the shown file's changes has seen it as it is now: they are all
    /// there are, or those since they last did.
    pub(super) fn shows_whole(&self) -> bool {
        let to_head = |full: &(String, Option<String>)| full.1 == self.rev;
        self.marks_read()
            || self.pull.is_none() && !self.between()
            || (self.pr.since.is_some() && self.pr.full_range.as_ref().is_some_and(to_head))
    }

    /// Finds which of the shown file's hunks are marked read, and drops the marks of those it no
    /// longer has.
    pub(super) fn find_read(&mut self) {
        self.read_rows.clear();
        let Some(file) = self.files.get(self.selected).filter(|_| self.marks_read()) else {
            return;
        };
        let mut marks = self.read_marks.borrow_mut();
        if !marks.iter().any(|mark| mark.path == file.path) {
            return;
        }
        let hunks = self.diff.numbered_hunks();
        // Without whitespace, or without rows, the diff does not have them all.
        if !self.ignore_whitespace && !hunks.is_empty() {
            marks.retain(|m| m.path != file.path || hunks.iter().any(|(_, id)| *id == m.hunk));
        }
        let read = |id: u64| (marks.iter()).any(|m| m.hunk == id && m.path == file.path);
        self.read_rows = (hunks.into_iter())
            .filter(|(_, id)| read(*id))
            .map(|(rows, _)| rows)
            .collect();
    }

    /// Whether row `row` is in a hunk marked read.
    pub fn is_read(&self, row: usize) -> bool {
        self.read_rows.iter().any(|rows| rows.contains(&row))
    }

    /// How many of the changed lines of the file at `path` are in hunks marked read.
    pub fn lines_read(&self, path: &Path) -> usize {
        let marks = self.read_marks.borrow();
        let read = marks.iter().filter(|mark| mark.path == path);
        read.map(|mark| mark.lines).sum()
    }

    /// The hunks of the shown file at the cursor, or that the selection touches, with their
    /// numbers.
    pub(super) fn touched_hunks(&self) -> impl Iterator<Item = (Range<usize>, u64)> {
        let selected = self.selected_rows();
        (self.diff.numbered_hunks().into_iter())
            .filter(move |(rows, _)| rows.start < selected.end && selected.start < rows.end)
    }

    /// Marks file `path` viewed, or takes the mark off, and off its changes marked read.
    pub(super) fn check_viewed(
        &mut self,
        path: &Path,
        viewed: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !viewed {
            self.read_marks.borrow_mut().retain(|m| m.path != path);
            self.find_read();
            self.keep_read(cx);
        }
        self.set_viewed(path, viewed, cx)
    }

    /// Marks the hunk at the cursor read, or those the selection touches, and goes to the next
    /// one of the file that is not, around its end: after the last, the file is viewed, and the
    /// next one not viewed shows. When they are all read, the marks are taken off instead.
    pub fn mark_hunk_read(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.marks_read() {
            return Err(
                "only changes of a whole pull request, a branch, or the work tree are marked"
                    .into(),
            );
        }
        let at: Vec<_> = self.touched_hunks().collect();
        let Some((last, _)) = at.last() else {
            return Err("no change at the cursor".into());
        };
        let path = self.path().to_path_buf();
        let mark = at.iter().any(|(rows, _)| !self.is_read(rows.start));
        {
            let mut marks = self.read_marks.borrow_mut();
            marks.retain(|m| m.path != path || !at.iter().any(|(_, id)| *id == m.hunk));
            if mark {
                marks.extend(at.iter().map(|(rows, id)| ReadHunk {
                    path: path.clone(),
                    hunk: *id,
                    lines: rows.len(),
                }));
            }
        }
        self.find_read();
        self.keep_read(cx);
        cx.notify();
        if !mark {
            // A file with a change left to read is not viewed.
            return match self.viewed(&path) {
                Some(Viewed::Viewed) => self.set_viewed(&path, false, cx),
                _ => Ok(()),
            };
        }
        self.clear_selection(cx);
        let (before, after): (Vec<_>, Vec<_>) = (self.diff.hunks().into_iter())
            .filter(|start| !self.is_read(*start))
            .partition(|start| *start < last.start);
        match after.first().or(before.first()) {
            Some(start) => self.jump_to(self.change_from(*start), window, cx),
            None => self.mark_viewed_and_next(window, cx),
        }
        Ok(())
    }

    /// Keeps the marks on disk.
    fn keep_read(&mut self, cx: &mut Context<Self>) {
        if self.keeps_marks() {
            return self.keep_tree_marks(cx);
        }
        let dir = cx.try_global::<PullCopies>().and_then(|dir| dir.0.as_ref());
        let (Some(dir), Some(pull)) = (dir, &self.pull) else {
            return;
        };
        let read = self.read_marks.borrow();
        // Best effort: without it they are lost when the app quits.
        if let Err(error) = saved::keep_read(dir, &pull.repository, pull.number, &read) {
            log::info!("{error}");
        }
    }
}
