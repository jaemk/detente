//! A definition shown over the code it was asked from (NAVIGA-4, CONFLI-6): a few lines of it,
//! with keys to step through the others, go to one, or close it. The view it is over keeps its
//! place, its focus, and what its keys do.

use std::sync::Arc;

use crate::chrome::PathText;
use crate::excerpt::{self, Around, Colors};
use detente_core::navigate::Location;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Anchor, App, Bounds, ClickEvent, Context, Div, InteractiveElement, ParentElement, Pixels,
    Stateful, Styled, Window, div, px,
};

/// Lines a peek shows before the definition's, and in all.
const BEFORE: usize = 2;
const LINES: usize = 16;

/// Where a panel about `line` goes within `area`: which of its corners is there, the height, and
/// the room it has. Below the line, or above it when it is in the lower half; at the top when the
/// line is out of view.
pub(crate) fn beside(
    line: Option<Bounds<Pixels>>,
    area: Bounds<Pixels>,
) -> (Anchor, Pixels, Pixels) {
    let line = line.filter(|at| at.top() >= area.top() && at.bottom() <= area.bottom());
    match line {
        Some(at) if at.bottom() > area.center().y => {
            (Anchor::BottomLeft, at.top(), at.top() - area.top())
        }
        Some(at) => (Anchor::TopLeft, at.bottom(), area.bottom() - at.bottom()),
        None => (Anchor::TopLeft, area.top(), area.size.height),
    }
}

/// The definitions of an identifier, one of them shown.
pub struct Peek {
    /// The identifier peeked at.
    pub name: String,
    /// Its definitions, the shown file's first.
    pub choices: Vec<Location>,
    /// The one shown.
    pub chosen: usize,
    /// The text of its file, once read.
    text: Option<Arc<str>>,
    pub(crate) colors: Colors,
}

impl Peek {
    pub fn new(name: String, choices: Vec<Location>) -> Peek {
        Peek {
            name,
            choices,
            chosen: 0,
            text: None,
            colors: Colors::default(),
        }
    }

    /// The definition shown.
    pub fn shown(&self) -> Option<&Location> {
        self.choices.get(self.chosen)
    }

    /// Chooses the definition `by` away, around the list. Its lines are to be read.
    pub fn step(&mut self, by: isize) {
        let n = self.choices.len() as isize;
        let from = self.shown().map(|to| to.path.clone());
        self.chosen = (self.chosen as isize + by).rem_euclid(n.max(1)) as usize;
        // The lines of the one left are not the ones of another file.
        if self.shown().map(|to| &to.path) != from.as_ref() {
            self.text = None;
        }
    }

    /// Takes the text of the shown definition's file, `None` when it was not read. `colors` finds
    /// this peek's in the view.
    pub(crate) fn read<V: 'static>(
        &mut self,
        text: Option<String>,
        colors: fn(&mut V) -> Option<&mut Colors>,
        cx: &mut Context<V>,
    ) {
        self.text = text.map(Arc::from);
        if let (Some(text), Some(to)) = (&self.text, self.choices.get(self.chosen)) {
            self.colors.read(&to.path, text, colors, cx);
        }
    }

    fn around(&self) -> Around {
        Around {
            line: self.shown().map_or(0, |to| to.line),
            before: BEFORE,
            count: LINES,
        }
    }

    /// The lines shown, numbered from 1.
    pub fn lines(&self) -> Vec<(usize, String)> {
        let text = self.text.as_deref().unwrap_or_default();
        (excerpt::around(text, self.around()).into_iter())
            .map(|(number, bytes)| (number, text[bytes].to_owned()))
            .collect()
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
        let (border, muted, bg) = (theme.border, theme.muted_foreground, theme.popover);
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
                    .child(format!("{}:{line}", crate::chrome::path_text(&to.path))),
            )
            .when(self.choices.len() > 1, |d| {
                d.child(format!("{} of {}", self.chosen + 1, self.choices.len()))
            })
            .child(div().ml_2().child(match self.choices.len() {
                1 => "enter to go, esc to close",
                _ => "enter to go, up and down for others, esc to close",
            }))
            .child(
                Button::new("peek-close")
                    .ghost()
                    .xsmall()
                    .label("Close")
                    .on_click(close),
            );
        let text = self.text.as_deref().unwrap_or_default();
        let named = |line: &str| crate::code::word_matches(line, &self.name);
        let lines = excerpt::draw((&to.path, text), self.around(), &self.colors, named, cx);
        let body = v_flex()
            .py_1()
            .text_sm()
            .font_family(theme.mono_font_family.clone())
            .children(lines);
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
