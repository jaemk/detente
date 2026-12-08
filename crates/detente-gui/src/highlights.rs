//! The highlights in a workspace window's code views (WORKSP-4), and showing one's lines.

use detente_core::command::{Lines, Style};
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
    pub style: Style,
    pub note: Option<String>,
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
                    style: h.style,
                    note: h.note.clone(),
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
                style: m.style,
                note: m.note.clone(),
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
}
