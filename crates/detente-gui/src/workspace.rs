//! A workspace window (WORKSP-1, WORKSP-3): tabs of code views from any repositories, each with
//! an id unique within the window. Splits into panes (WORKSP-2) are not built yet.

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
}

impl Workspace {
    pub fn new(id: u64) -> Self {
        Workspace {
            id,
            tabs: Vec::new(),
            active: 0,
            next_view: 1,
        }
    }

    /// Shows `location` of `repo` at `rev`: in the tab already showing that file, else in a
    /// new tab. Returns the tab's view id.
    pub fn open(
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
