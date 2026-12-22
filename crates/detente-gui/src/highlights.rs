//! The highlights in a workspace window's code views (WORKSP-4), and showing one's lines.

use detente_core::command::{Columns, Lines, Owner, Style};
use detente_core::navigate::Location;
use gpui::{App, Context, Window};
use std::path::PathBuf;

use crate::workspace::Workspace;

/// A highlight and the view it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub view: u64,
    pub id: u64,
    pub path: PathBuf,
    pub lines: Lines,
    pub columns: Option<Columns>,
    pub style: Style,
    pub owner: Owner,
    pub note: Option<String>,
    /// The bookmark it shows, when it is kept between runs.
    pub bookmark: Option<u64>,
}

impl Workspace {
    /// The highlights in the window's code and diff views, by view then id.
    pub fn listed_highlights(&self, cx: &App) -> Vec<Listed> {
        let mut listed: Vec<Listed> = self
            .tabs()
            .filter_map(|tab| Some((tab.id, tab.view.code()?)))
            .flat_map(|(view, code)| {
                code.read(cx).highlights.iter().map(move |h| Listed {
                    view,
                    id: h.id,
                    path: h.path.clone(),
                    lines: h.lines,
                    columns: h.columns,
                    style: h.style,
                    owner: h.owner,
                    note: h.note.clone(),
                    bookmark: h.bookmark,
                })
            })
            .collect();
        for tab in self.tabs() {
            let Some(diff) = tab.view.diff() else {
                continue;
            };
            listed.extend(diff.read(cx).marks.iter().map(|m| Listed {
                view: tab.id,
                id: m.id,
                path: m.path.clone(),
                lines: m.lines,
                columns: m.columns,
                style: m.style,
                owner: m.owner,
                note: m.note.clone(),
                bookmark: m.bookmark,
            }));
        }
        listed.sort_by_key(|h| (h.view, h.id));
        listed
    }

    /// Shows highlight `id`: activates its view and goes to its first line, remembering where
    /// the view was to go back to.
    pub fn show_highlight(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let found = self
            .listed_highlights(cx)
            .into_iter()
            .find(|h| h.id == id)
            .ok_or(format!("no highlight {id}"))?;
        let (pane, index) = self
            .panes()
            .into_iter()
            .find_map(|p| Some((p.id, p.tabs.iter().position(|t| t.id == found.view)?)))
            .ok_or(format!("no view {}", found.view))?;
        if let Some(diff) = self.diff(found.view).cloned() {
            self.activate(pane, index, window, cx);
            let line = Some(found.lines.start);
            diff.update(cx, |diff, cx| diff.show_file(&found.path, line, window, cx))?;
            cx.notify();
            return Ok(());
        }
        let code = self
            .view(found.view)
            .cloned()
            .ok_or(format!("no view {}", found.view))?;
        self.activate(pane, index, window, cx);
        let to = Location {
            path: found.path,
            line: found.lines.start.saturating_sub(1),
            column: 0,
        };
        code.update(cx, |code, cx| code.navigate(to, window, cx));
        cx.notify();
        Ok(())
    }

    /// Highlights the selected lines of the focused pane's shown view as the user's (WORKSP-4),
    /// in the `info` style, or removes the user's highlight of just those lines. In a diff,
    /// lines of the new version only. Returns the highlight made.
    pub fn toggle_highlight(&mut self, cx: &mut Context<Self>) -> Result<Option<u64>, String> {
        let selected = self.selection(None, cx)?;
        if self.only_old_lines_selected(cx) {
            return Err("the selected lines are not in the new version".into());
        }
        let (view, lines) = (selected.view.view, selected.lines);
        let mine = self.listed_highlights(cx).into_iter().find(|h| {
            h.owner == Owner::User
                && h.view == view
                && h.lines == lines
                && h.path == selected.view.path
        });
        match mine {
            Some(mine) => {
                self.clear(Some(view), Some(mine.id), None, cx)?;
                cx.notify();
                Ok(None)
            }
            None => self.highlight_as_user(view, lines, None, cx).map(Some),
        }
    }

    /// Highlights `lines` of view `view` as the user's, with `note`, in the place of their
    /// highlight of just those lines.
    pub(crate) fn highlight_as_user(
        &mut self,
        view: u64,
        lines: Lines,
        note: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let path = match (self.diff(view), self.view(view)) {
            (Some(diff), _) => diff.read(cx).path().to_path_buf(),
            (None, Some(code)) => code.read(cx).location.path.clone(),
            (None, None) => return Err(format!("no view {view}")),
        };
        let was = self.listed_highlights(cx).into_iter().find(|h| {
            h.owner == Owner::User && h.view == view && h.lines == lines && h.path == path
        });
        let id = self.bookmark(view, lines, note.clone(), cx)?;
        if let Some(was) = was {
            self.clear(Some(view), Some(was.id), None, cx)?;
        }
        let did = crate::activity::Did::Highlighted {
            highlight: id,
            lines,
            style: Style::Info,
            note,
        };
        let path = Some(path);
        self.record_user(view, crate::activity::UserDid { path, did }, cx);
        cx.notify();
        Ok(id)
    }
}
