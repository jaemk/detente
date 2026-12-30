//! The declarations a diff changes (REVIEW-3): listed for all of its files, and stepped through.

use detente_core::declarations::{Edited, How, in_diff};

use super::*;
use crate::palette::Entry;

/// Goes to the line of the shown diff whose place in the old or new version this is: a changed
/// declaration's first changed line.
#[derive(Debug, Clone, PartialEq, Eq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct GoToChanged {
    pub path: PathBuf,
    pub row: Row,
}

/// Asks the window to offer these, each going to a changed declaration ([`GoToChanged`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListChanged(pub Vec<(GoToChanged, Edited)>);

impl gpui::EventEmitter<ListChanged> for DiffView {}

impl ListChanged {
    pub(crate) fn entries(&self) -> Vec<Entry> {
        (self.0.iter())
            .map(|(go, edited)| {
                let mut title = edited.within.join(" > ");
                if !title.is_empty() {
                    title.push_str(" > ");
                }
                title.push_str(&edited.name);
                let how = match edited.how {
                    How::Added => " added in",
                    How::Changed => " in",
                    How::Removed => " removed from",
                };
                // A section of a Markdown file has its heading's `#`s for a kind.
                let kind = match edited.kind.starts_with('#') {
                    true => "section",
                    false => edited.kind,
                };
                let path = go.path.display();
                let mut doc = format!("{kind}{how} {path},");
                if edited.additions > 0 {
                    doc.push_str(&format!(" +{}", edited.additions));
                }
                if edited.deletions > 0 {
                    doc.push_str(&format!(" -{}", edited.deletions));
                }
                Entry::new(go.clone(), title, Some(doc))
            })
            .collect()
    }
}

/// Where to go in a file once its diff shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Landing {
    Row(Row),
    FirstDeclaration,
    LastDeclaration,
}

impl DiffView {
    /// Lists the declarations the listed files' changes are in, read off the UI thread, for the
    /// window to offer. Files that show no diff until asked (binary, generated, large) are left
    /// out.
    pub fn list_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let files: Vec<_> = (self.listed(cx).into_iter())
            .map(|index| &self.files[index])
            .filter(|file| !self.folds_unseen(file))
            .map(|file| (file.path.clone(), file.from.clone(), self.compute_for(file)))
            .collect();
        let (repo, base, rev) = (self.repo.clone(), self.base.clone(), self.rev.clone());
        let reading = crate::busy::read("Reading the declarations...", cx, async move {
            let read = |(path, from, how): &(PathBuf, Option<PathBuf>, Compute)| {
                let diff = compute(&repo, path, from.as_deref(), &base, rev.as_deref(), *how);
                let Ok(Some(diff)) = diff else {
                    return Vec::new();
                };
                let changed = in_diff(path, &diff).changed.into_iter();
                changed
                    .map(|edited| {
                        let row = diff.rows[edited.row];
                        let path = path.clone();
                        (GoToChanged { path, row }, edited)
                    })
                    .collect()
            };
            Ok(detente_core::threads::each(&files, read).concat())
        });
        cx.spawn_in(window, async move |this, cx| {
            let found = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let found = match found {
                    Ok(found) if found.is_empty() => {
                        return this.say_done("no declaration changed", cx);
                    }
                    Ok(found) => found,
                    Err(error) => return this.report(Err(error), cx),
                };
                // What is chosen runs on what has the keys.
                window.focus(&this.focus, cx);
                cx.emit(ListChanged(found));
            });
        })
        .detach();
    }

    pub(super) fn go_to_changed(
        &mut self,
        go: &GoToChanged,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.files.iter().position(|file| file.path == go.path) {
            Some(index) => self.go_to_landing(index, Landing::Row(go.row), window, cx),
            None => self.say_done(format!("{} did not change", go.path.display()), cx),
        }
    }

    /// Goes to the next changed declaration (`by` 1) or the previous (-1), at its first changed
    /// line; past the file's, on into the next or previous listed file.
    pub fn step_declaration(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.cursor;
        let mut rows = self.changed_rows().into_iter();
        let row = match by < 0 {
            true => rows.rfind(|&row| row < at),
            false => rows.find(|&row| row > at),
        };
        if let Some(row) = row {
            return self.jump_to(self.change_from(row), window, cx);
        }
        let landing = match by < 0 {
            true => Landing::LastDeclaration,
            false => Landing::FirstDeclaration,
        };
        if let Some(index) = self.file_by(by, cx) {
            self.go_to_landing(index, landing, window, cx);
        }
    }

    /// The first changed row of each changed declaration of the shown file.
    fn changed_rows(&self) -> Vec<usize> {
        match self.folded() {
            Some(_) => Vec::new(),
            None => (self.declarations.changed.iter())
                .map(|edited| edited.row)
                .collect(),
        }
    }

    pub(super) fn go_to_landing(
        &mut self,
        index: usize,
        landing: Landing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.landing = Some((index, landing));
        let shown = index == self.selected && self.loading.is_none() && self.loaded;
        match shown {
            true => self.land(window, cx),
            false => self.select_later(index, false, window, cx),
        }
    }

    /// Goes where it was asked to in the file now shown, when it was. A file with no changed
    /// declaration stays at its first change.
    pub(super) fn land(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let landing = self.landing.take();
        let Some((_, landing)) = landing.filter(|&(index, _)| index == self.selected) else {
            return;
        };
        let rows = self.changed_rows();
        let row = match landing {
            Landing::Row(wanted) => self.diff.rows.iter().position(|row| *row == wanted),
            Landing::FirstDeclaration => rows.first().copied(),
            Landing::LastDeclaration => rows.last().copied(),
        };
        if let Some(row) = row {
            self.jump_to(self.change_from(row), window, cx);
        }
    }
}
