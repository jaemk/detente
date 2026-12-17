//! What an agent reads and settles in a conflict window (AGENT-8): the windows open, found by
//! their repository, each conflict's sides and state, and settling one.

use std::path::Path;

use detente_core::command::{ConflictFile, ConflictState, NotText, Outcome, Settled, Take};
use detente_core::resolution::{Choice, Cursor, Region, State};
use gpui::{App, Context, Entity, Global, WeakEntity};

use super::ConflictView;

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
    /// The view's unmerged files and their conflicts, as an [`Outcome::Conflicts`].
    pub fn conflicts_state(&self) -> Outcome {
        let files = (self.session.files.iter().enumerate())
            .map(|(file, resolution)| {
                let conflicts = resolution
                    .conflicts()
                    .enumerate()
                    .filter_map(|(number, region)| {
                        let Region::Conflict { conflict, state } = &resolution.regions[region]
                        else {
                            return None;
                        };
                        Some(ConflictState {
                            conflict: number,
                            line: self.result_line(Cursor { file, region }) + 1,
                            state: settled(state),
                            ours: conflict.ours.clone(),
                            base: conflict.base.clone(),
                            theirs: conflict.theirs.clone(),
                            result: resolution.regions[region].result(),
                        })
                    })
                    .collect();
                ConflictFile {
                    path: resolution.path.clone(),
                    staged: self.staged.contains(&file),
                    conflicts,
                }
            })
            .collect();
        let other = (self.session.other.iter())
            .map(|(path, error)| NotText {
                path: path.clone(),
                reason: error.to_string(),
            })
            .collect();
        Outcome::Conflicts {
            repo: (self.repo.as_ref())
                .map(|repo| repo.root().to_path_buf())
                .unwrap_or_default(),
            operation: self.operation.map(|operation| operation.to_string()),
            open: self.session.open_count(),
            files,
            other,
            status: self.status.clone(),
        }
    }

    /// Settles conflict `number` (among `path`'s conflicts, from 0) with `take`, else with
    /// `text` as its result, ending in a line break when its sides do, as the user would with
    /// the toolbar or the result editor; `Take::Open` reopens it. It is refused while the user
    /// edits its result.
    pub fn take(
        &mut self,
        path: &Path,
        number: usize,
        take: Option<Take>,
        text: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let shown = path.display();
        let Some(file) = self.session.files.iter().position(|f| f.path == path) else {
            if let Some((_, error)) = self.session.other.iter().find(|(p, _)| p == path) {
                return Err(format!("{shown} is not a text conflict: {error}"));
            }
            return Err(format!("{shown} is not an unmerged file here"));
        };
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
        if self.editing.as_ref().is_some_and(|edit| edit.at == at) {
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
        // Shown where it is settled, as a choice of the user's is.
        self.go(Some(at));
        self.set(state);
        cx.notify();
        Ok(())
    }
}
