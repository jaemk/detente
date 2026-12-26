//! Going through the places last listed once their list is closed (NAVIGA-2): definitions,
//! references, and the like, or the lines a search everywhere found.

use detente_core::files;

use super::*;

/// The places last listed, in any window.
struct Results {
    repo: Repo,
    rev: Option<String>,
    /// At least one.
    places: Vec<Location>,
    /// What they are: `references to x`.
    what: String,
    /// The one last gone to.
    at: Option<usize>,
    /// The texts the places in the files edited since are of, the same whichever view is told of
    /// an edit first.
    texts: HashMap<PathBuf, Rope>,
}

impl gpui::Global for Results {}

/// One of the places last listed, to go to.
pub(crate) struct Step {
    pub repo: Repo,
    pub rev: Option<String>,
    pub to: Location,
    /// Which of them it is: `3 of 17 references to x`.
    pub said: String,
}

/// The next of the places last listed, or the one before, around at the ends. `None` when none were.
pub(crate) fn step(forward: bool, cx: &mut App) -> Option<Step> {
    if !cx.has_global::<Results>() {
        return None;
    }
    let last = cx.global_mut::<Results>();
    let count = last.places.len();
    let at = match (last.at, forward) {
        (None, true) => 0,
        (None, false) => count - 1,
        (Some(at), true) => (at + 1) % count,
        (Some(at), false) => (at + count - 1) % count,
    };
    last.at = Some(at);
    Some(Step {
        repo: last.repo.clone(),
        rev: last.rev.clone(),
        to: last.places[at].clone(),
        said: format!("{} of {count} {}", at + 1, last.what),
    })
}

/// Has the places last listed in the file at `path` of the work tree at `root` follow its lines, now
/// that a view shows it holding `text`, and `before` until then when it did.
pub(super) fn follow_lines(
    root: &Path,
    path: &Path,
    before: Option<&Rope>,
    text: &Rope,
    cx: &mut App,
) {
    let of_work_tree = |last: &Results| last.rev.is_none() && last.repo.root() == root;
    let listed = (cx.try_global::<Results>())
        .is_some_and(|last| of_work_tree(last) && last.places.iter().any(|at| at.path == path));
    if !listed {
        return;
    }
    let last = cx.global_mut::<Results>();
    let known = last.texts.insert(path.to_owned(), text.clone());
    let before = known.as_ref().or(before);
    let Some(shift) = before.and_then(|before| place::line_shift(before, text)) else {
        return;
    };
    for at in last.places.iter_mut().filter(|at| at.path == path) {
        at.line = shift.nearest(at.line);
    }
}

/// Has the places last listed in the files at or in `from` of the work tree at `root`, moved to `to`,
/// go with them.
pub(crate) fn follow_paths(root: &Path, from: &Path, to: &Path, cx: &mut App) {
    if !cx.has_global::<Results>() {
        return;
    }
    let last = cx.global_mut::<Results>();
    if last.rev.is_some() || last.repo.root() != root {
        return;
    }
    for at in &mut last.places {
        if let Some(path) = files::moved(&at.path, from, to) {
            at.path = path;
        }
    }
    let texts = std::mem::take(&mut last.texts).into_iter();
    last.texts = texts
        .map(|(path, text)| (files::moved(&path, from, to).unwrap_or(path), text))
        .collect();
}

impl CodeView {
    /// Keeps the places listed to go through later, from the choice at `ix`, when they are
    /// [`Listed::what`] to do so with.
    pub(super) fn keep_results(&self, ix: Option<usize>, cx: &mut App) {
        let Some(what) = self.listed.what.clone() else {
            return;
        };
        // A file found by its name is none of the lines.
        if ix.is_some_and(|ix| ix < self.name_matches) || self.choices.len() == self.name_matches {
            return;
        }
        cx.set_global(Results {
            repo: self.repo.clone(),
            rev: self.rev.clone(),
            places: self.choices[self.name_matches..].to_vec(),
            what,
            at: ix.map(|ix| ix - self.name_matches),
            texts: HashMap::new(),
        });
    }

    /// Goes to the next of the places last listed, or the one before, closing the list. False when
    /// there is none, or they are of another revision or repository than the view shows.
    pub fn step_result(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.follow_lines(cx);
        let shown = cx.try_global::<Results>().is_some_and(|last| {
            last.rev == self.rev && last.repo.root() == self.repo.root() && !self.scratch
        });
        let Some(Step { to, said, .. }) = shown.then(|| step(forward, cx)).flatten() else {
            return false;
        };
        self.clear_choices();
        self.close_find();
        let editor = self.editor.focus_handle(cx);
        window.focus(&editor, cx);
        let there = self.here(cx) == to || {
            self.navigate(to.clone(), window, cx);
            self.location == to
        };
        self.status = match there {
            true => said,
            // Its file is gone, say.
            false => format!("{said}: {}", self.status),
        };
        cx.notify();
        true
    }
}
