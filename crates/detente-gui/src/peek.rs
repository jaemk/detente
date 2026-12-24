//! A definition shown over the code it was asked from (NAVIGA-4, CONFLI-6): a few lines of it,
//! with keys to step through the others, go to one, or close it. The view it is over keeps its
//! place, its focus, and what its keys do.

use crate::chrome::PathText;
use detente_core::navigate::Location;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, ClickEvent, Div, InteractiveElement, ParentElement, Pixels, Stateful, Styled, Window, div,
    px,
};

/// Lines a peek shows before the definition's, and in all.
const BEFORE: usize = 2;
const LINES: usize = 12;

/// The definitions of an identifier, one of them shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peek {
    /// The identifier peeked at.
    pub name: String,
    /// Its definitions, the shown file's first.
    pub choices: Vec<Location>,
    /// The one shown.
    pub chosen: usize,
    /// Its lines from [`BEFORE`] before it, numbered from 1.
    pub lines: Vec<(usize, String)>,
}

impl Peek {
    pub fn new(name: String, choices: Vec<Location>) -> Peek {
        Peek {
            name,
            choices,
            chosen: 0,
            lines: Vec::new(),
        }
    }

    /// The definition shown.
    pub fn shown(&self) -> Option<&Location> {
        self.choices.get(self.chosen)
    }

    /// Chooses the definition `by` away, around the list. Its lines are to be read.
    pub fn step(&mut self, by: isize) {
        let n = self.choices.len() as isize;
        self.chosen = (self.chosen as isize + by).rem_euclid(n.max(1)) as usize;
    }

    /// Takes the lines to show from the shown definition's file, `None` when it was not read.
    pub fn read(&mut self, text: Option<&str>) {
        let from = self.shown().map_or(0, |to| to.line.saturating_sub(BEFORE));
        self.lines = (text.unwrap_or_default().lines().enumerate())
            .skip(from)
            .take(LINES)
            .map(|(n, line)| (n + 1, line.to_owned()))
            .collect();
    }

    /// The panel, at most `height` high, for its owner to focus, place, and give its actions;
    /// its Close button calls `close`.
    pub(crate) fn panel(
        &self,
        width: Pixels,
        height: Pixels,
        close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> Option<Stateful<Div>> {
        let to = self.shown()?;
        let theme = cx.theme();
        let (border, active, muted, bg) = (
            theme.border,
            theme.list_active,
            theme.muted_foreground,
            theme.popover,
        );
        let line = to.line + 1;
        let header = h_flex()
            .gap_2()
            .px_2()
            .py_1()
            .text_xs()
            .text_color(muted)
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .flex_1()
                    .truncate_path()
                    .child(format!("{}:{line}", to.path.display())),
            )
            .when(self.choices.len() > 1, |d| {
                d.child(format!("{} of {}", self.chosen + 1, self.choices.len()))
            })
            .child("enter to go, up and down for others, esc to close")
            .child(
                Button::new("peek-close")
                    .ghost()
                    .xsmall()
                    .label("Close")
                    .on_click(close),
            );
        let body = v_flex()
            .px_2()
            .py_1()
            .text_xs()
            .font_family(theme.mono_font_family.clone())
            .children(self.lines.iter().map(|(n, text)| {
                h_flex()
                    .gap_2()
                    .when(*n == line, |d| d.bg(active))
                    .child(
                        div()
                            .w(px(32.0))
                            .flex_none()
                            .text_color(muted)
                            .child(n.to_string()),
                    )
                    .child(div().whitespace_nowrap().child(text.clone()))
            }));
        let panel = v_flex()
            .id("peek")
            .key_context(crate::PICKER_CONTEXT)
            .w(width)
            .max_h(height.max(px(80.)))
            .bg(bg)
            .border_1()
            .border_color(border)
            .rounded_md()
            .shadow_md()
            .overflow_hidden()
            .child(header)
            .child(body);
        Some(panel)
    }
}
