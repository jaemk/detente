//! The side panel listing the highlights in a workspace window's code views (WORKSP-4), where
//! clicking one shows its lines.

use detente_core::command::{Lines, Style};
use detente_core::navigate::Location;
use gpui::component::{ActiveTheme, h_flex, v_flex};
use gpui::{AnyElement, App, Context, Window, div, prelude::*};
use std::path::PathBuf;

use crate::code::style_color;
use crate::workspace::Workspace;

/// A highlight and the view it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub view: u64,
    pub id: u64,
    pub path: PathBuf,
    pub lines: Lines,
    pub style: Style,
}

fn label(style: Style) -> &'static str {
    match style {
        Style::Focus => "focus",
        Style::Info => "info",
        Style::Warning => "warning",
        Style::Error => "error",
        Style::Added => "added",
        Style::Removed => "removed",
    }
}

impl Workspace {
    /// The highlights in the window's code views, by view then id.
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
                })
            })
            .collect();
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

    /// The panel listing the window's highlights, if there are any.
    pub(crate) fn highlight_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let listed = self.listed_highlights(cx);
        if listed.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let (muted, active) = (theme.muted_foreground, theme.list_active);
        let count = listed.len();
        let rows: Vec<AnyElement> = listed
            .into_iter()
            .map(|h| {
                let id = h.id;
                let color = style_color(h.style, cx.theme());
                let lines = if h.lines.start == h.lines.end {
                    format!("{}", h.lines.start)
                } else {
                    format!("{}-{}", h.lines.start, h.lines.end)
                };
                h_flex()
                    .id(("highlight", id))
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .hover(|d| d.bg(active))
                    .child(div().w(gpui::px(3.)).h_4().flex_none().bg(color))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .child(format!("{}:{lines}", h.path.display())),
                    )
                    .child(div().text_xs().text_color(muted).child(label(h.style)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Err(error) = this.show_highlight(id, window, cx) {
                            log::warn!("{error}");
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        Some(
            v_flex()
                .id("highlights")
                .flex_1()
                .min_h_0()
                .gap_1()
                .p_3()
                .overflow_y_scroll()
                .child(
                    h_flex()
                        .justify_between()
                        .text_sm()
                        .text_color(muted)
                        .child("Highlights")
                        .child(format!("{count}")),
                )
                .children(rows)
                .into_any_element(),
        )
    }
}
