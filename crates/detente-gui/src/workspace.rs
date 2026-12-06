//! A workspace window (WORKSP-1, WORKSP-3): tabs of code views from any repositories, each with
//! an id unique within the window. Splits into panes (WORKSP-2) are not built yet.

use std::collections::HashMap;

use detente_core::command::{Lines, Style};
use detente_core::git::Repo;
use detente_core::navigate::Location;
use gpui::component::{ActiveTheme, h_flex, v_flex};
use gpui::{Context, Entity, Focusable, Window, div, prelude::*};

use crate::code::CodeView;

pub struct Tab {
    pub id: u64,
    pub view: Entity<CodeView>,
}

pub struct Workspace {
    /// The window's id, unique within the app.
    pub id: u64,
    pub tabs: Vec<Tab>,
    /// The index of the shown tab.
    pub active: usize,
    next_view: u64,
    next_highlight: u64,
    /// The focus highlight `open` placed in each view, by view id; the next open replaces it.
    opened_at: HashMap<u64, u64>,
}

impl Workspace {
    pub fn new(id: u64) -> Self {
        Workspace {
            id,
            tabs: Vec::new(),
            active: 0,
            next_view: 1,
            next_highlight: 1,
            opened_at: HashMap::new(),
        }
    }

    /// Shows `lines` (or the top) of `path` in `repo` at `rev`: in the tab already showing
    /// that file, else in a new tab. `lines` get a focus highlight, replacing the one the last
    /// open placed in that tab. Returns the tab's view id and the highlight's id.
    pub fn open(
        &mut self,
        repo: Repo,
        rev: Option<String>,
        path: std::path::PathBuf,
        lines: Option<Lines>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (u64, Option<u64>) {
        let location = Location {
            path,
            line: lines.map(|l| l.start - 1).unwrap_or(0),
            column: 0,
        };
        let view = self.show(repo, rev, location, window, cx);
        if let Some(old) = self.opened_at.remove(&view) {
            let _ = self.clear(Some(view), Some(old), cx);
        }
        let highlight = lines.and_then(|lines| self.highlight(view, lines, Style::Focus, cx).ok());
        if let Some(id) = highlight {
            self.opened_at.insert(view, id);
        }
        (view, highlight)
    }

    /// The view with id `id`.
    pub fn view(&self, id: u64) -> Option<&Entity<CodeView>> {
        self.tabs.iter().find(|t| t.id == id).map(|t| &t.view)
    }

    /// Highlights `lines` of the file view `view` shows.
    pub fn highlight(
        &mut self,
        view: u64,
        lines: Lines,
        style: Style,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let entity = self.view(view).ok_or(format!("no view {view}"))?.clone();
        let text = entity.read(cx).editor.read(cx).value().to_string();
        if lines.byte_range(&text).is_none() {
            return Err(format!(
                "lines {}-{} are not in the file",
                lines.start, lines.end
            ));
        }
        let id = self.next_highlight;
        self.next_highlight += 1;
        entity.update(cx, |code, cx| code.highlight(id, lines, style, cx));
        Ok(id)
    }

    /// Removes highlight `highlight`, else the highlights of `view`, else every highlight.
    pub fn clear(
        &mut self,
        view: Option<u64>,
        highlight: Option<u64>,
        cx: &mut Context<Self>,
    ) -> Result<usize, String> {
        let views: Vec<Entity<CodeView>> = match view {
            Some(id) => vec![self.view(id).ok_or(format!("no view {id}"))?.clone()],
            None => self.tabs.iter().map(|t| t.view.clone()).collect(),
        };
        let mut count = 0;
        for view in views {
            count += view.update(cx, |code, cx| {
                code.clear_highlights(|h| highlight.is_none_or(|id| h.id == id), cx)
            });
        }
        Ok(count)
    }

    /// Shows `location` in the tab showing its file, else in a new tab.
    fn show(
        &mut self,
        repo: Repo,
        rev: Option<String>,
        location: Location,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> u64 {
        let existing = self.tabs.iter().position(|tab| {
            let view = tab.view.read(cx);
            view.repo().root() == repo.root()
                && view.rev == rev
                && view.location.path == location.path
        });
        let index = match existing {
            Some(index) => {
                self.tabs[index]
                    .view
                    .update(cx, |view, cx| view.navigate(location, window, cx));
                index
            }
            None => {
                let view = cx.new(|cx| CodeView::new(repo, rev, location, window, cx));
                cx.observe(&view, |_, _, cx| cx.notify()).detach();
                let id = self.next_view;
                self.next_view += 1;
                self.tabs.push(Tab { id, view });
                self.tabs.len() - 1
            }
        };
        self.activate(index, window, cx);
        self.tabs[index].id
    }

    /// Shows tab `index` and focuses its editor.
    pub fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        self.active = index;
        let view = tab.view.read(cx);
        window.set_window_title(&view.title());
        let editor = view.editor.focus_handle(cx);
        window.focus(&editor, cx);
        cx.notify();
    }

    /// The shown view.
    pub fn active_view(&self) -> Option<&Entity<CodeView>> {
        self.tabs.get(self.active).map(|tab| &tab.view)
    }
}

fn label(view: &CodeView, cx: &gpui::App) -> String {
    let name = view
        .location
        .path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let rev = view
        .rev
        .as_deref()
        .map(|rev| format!(" @ {rev}"))
        .unwrap_or_default();
    let modified = if view.modified(cx) { " *" } else { "" };
    format!("{name}{rev}{modified}")
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (bg, fg, border, muted, active) = (
            theme.background,
            theme.foreground,
            theme.border,
            theme.muted_foreground,
            theme.list_active,
        );
        let tabs = self.tabs.iter().enumerate().map(|(i, tab)| {
            let shown = i == self.active;
            div()
                .id(("tab", i))
                .px_3()
                .py_1()
                .border_r_1()
                .border_color(border)
                .when(shown, |d| d.bg(active))
                .when(!shown, |d| d.text_color(muted))
                .child(label(tab.view.read(cx), cx))
                .on_click(cx.listener(move |this, _, window, cx| this.activate(i, window, cx)))
        });
        let body = match self.active_view() {
            Some(view) => div().flex_1().min_h_0().child(view.clone()),
            None => div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .text_color(muted)
                .child("nothing open; open files with `detente open PATH`"),
        };
        v_flex()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .when(!self.tabs.is_empty(), |d| {
                d.child(
                    h_flex()
                        .id("tabs")
                        .overflow_x_scroll()
                        .border_b_1()
                        .border_color(border)
                        .children(tabs),
                )
            })
            .child(body)
    }
}
