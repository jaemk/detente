//! The bar over a file with characters that hide or reorder its code: the editor draws the text as it
//! is, so they can not be marked in place as in a diff.

use detente_core::invisible;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, Sizable, h_flex};
use gpui::{AnyElement, Context, Window, div, prelude::*};

use super::{CodeView, Location};

/// The lines with such characters, as last read or saved.
#[derive(Default)]
pub(super) struct Hidden {
    lines: usize,
    /// Whether the user put the bar away.
    seen: bool,
}

impl Hidden {
    pub(super) fn of(text: &str) -> Self {
        Self {
            lines: invisible::lines(text).len(),
            seen: false,
        }
    }

    /// The same file is `text` now.
    pub(super) fn now(&mut self, text: &str) {
        self.lines = invisible::lines(text).len();
    }
}

impl CodeView {
    /// Goes to the next character that hides or reorders the code, after the last one to the first.
    pub fn next_hidden(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.editor.read(cx);
        let line = editor.cursor_position().line as usize;
        let lines = invisible::lines(&editor.text().to_string());
        let next = lines.iter().find(|(at, _)| *at > line);
        let Some(&(line, column)) = next.or(lines.first()) else {
            self.hidden = Hidden::default();
            cx.notify();
            return;
        };
        let path = self.location.path.clone();
        self.show(Location { path, line, column }, window, cx);
        cx.notify();
    }

    pub(super) fn hidden_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let said = match self.hidden.lines {
            0 => return None,
            _ if self.hidden.seen => return None,
            1 => "A line has hidden characters".to_owned(),
            n => format!("{n} lines have hidden characters"),
        };
        let button = |id: &'static str, label: &'static str| {
            let button = Button::new(id).ghost().xsmall().label(label);
            button.debug_selector(move || id.into())
        };
        Some(
            h_flex()
                .debug_selector(|| "hidden-characters".into())
                .flex_none()
                .flex_wrap()
                .gap_x_2()
                .px_3()
                .py_1()
                .text_sm()
                .bg(crate::chrome::tint(cx.theme().warning, 0.15))
                .child(div().min_w_0().child(format!(
                    "{said}, or ones that reorder the text: the code may not be what it looks like."
                )))
                .child(
                    h_flex()
                        .flex_none()
                        .gap_1()
                        .child(button("next-hidden", "Go to next").on_click(
                            cx.listener(|this, _, window, cx| this.next_hidden(window, cx)),
                        ))
                        .child(button("dismiss-hidden", "Dismiss").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.hidden.seen = true;
                                cx.notify();
                            },
                        ))),
                )
                .into_any_element(),
        )
    }
}
