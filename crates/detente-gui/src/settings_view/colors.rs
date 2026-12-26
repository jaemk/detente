//! The colors of the settings tab: for each theme, a picker and a box of the color's hex, empty
//! for the theme's own.

use std::time::Duration;

use detente_core::settings::{Choice, Color, SYNTAX_KINDS, THEME_COLORS};
use gpui::component::button::Button;
use gpui::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui::component::{ActiveTheme as _, Colorize as _, Selectable as _, Sizable as _, h_flex};
use gpui::prelude::*;
use gpui::{AnyElement, Context, Hsla, Task, Window, div};

use super::fields::{Field, What};
use super::rows::Row;
use super::{LABEL, SettingsView, wide};
use crate::settings::{color_in, theme_of};

/// How long a picker is left alone before its color is written: a drag along one of its sliders
/// gives many.
const SETTLED: Duration = Duration::from_millis(200);

/// How wide a theme's colors are.
const THEME: f32 = 240.;

/// The color a picker was last given, not written yet.
pub(super) struct Picked {
    what: What,
    color: Hsla,
    /// Writes it.
    _settled: Task<()>,
}

/// Every color, by theme: the syntax ones with `syntax`.
pub(super) fn all(syntax: bool) -> impl Iterator<Item = What> {
    let kinds = if syntax { SYNTAX_KINDS } else { &[] };
    let colors = (THEME_COLORS.into_iter().map(Color::Theme))
        .chain(kinds.iter().copied().map(Color::Syntax));
    colors.flat_map(|color| [false, true].map(|dark| What::Color { dark, color }))
}

/// `color` as the settings have it.
fn hex(color: Hsla) -> String {
    color.to_hex().to_lowercase()
}

impl SettingsView {
    /// Has each color's picker and box show the color in effect: the box as what it has when it
    /// is empty.
    pub(super) fn sync_colors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let themes = [theme_of(false, cx), theme_of(true, cx)];
        for field in &mut self.fields {
            let What::Color { dark, color } = field.what else {
                continue;
            };
            let shown = color_in(&themes[usize::from(dark)], color);
            let placeholder = shown.map_or_else(|| "as other text".to_owned(), hex);
            (field.input).update(cx, |input, cx| {
                input.set_placeholder(placeholder, window, cx);
            });
            let picker = field.picker.get_or_insert_with(|| {
                let picker = cx.new(|cx| ColorPickerState::new(window, cx));
                let what = field.what.clone();
                cx.subscribe_in(&picker, window, move |this, _, event, window, cx| {
                    let ColorPickerEvent::Change(picked) = event;
                    if let Some(picked) = *picked {
                        this.picked(what.clone(), picked, window, cx);
                    }
                })
                .detach();
                picker
            });
            picker.update(cx, |picker, cx| {
                // One that is open is being moved.
                if picker.is_open() || picker.value().map(hex) == shown.map(hex) {
                    return;
                }
                match shown {
                    Some(color) => picker.set_value(color, window, cx),
                    None => picker.clear_value(window, cx),
                }
            });
        }
    }

    /// Writes `color` for `what` once its picker is left alone.
    fn picked(&mut self, what: What, color: Hsla, window: &mut Window, cx: &mut Context<Self>) {
        if self.picked.as_ref().is_some_and(|last| last.what != what) {
            self.write_picked(window, cx);
        }
        let settled = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SETTLED).await;
            this.update_in(cx, |this, window, cx| this.write_picked(window, cx))
                .ok();
        });
        self.picked = Some(Picked {
            what,
            color,
            _settled: settled,
        });
    }

    fn write_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Picked { what, color, .. }) = self.picked.take() else {
            return;
        };
        if let What::Color { dark, color: of } = what {
            let choice = Choice::Color {
                dark,
                color: of,
                value: Some(hex(color)),
            };
            self.choose_at(&what, choice, window, cx);
        }
    }

    /// The picker and the box of `field`.
    fn color(field: &Field, cx: &mut Context<Self>) -> AnyElement {
        let id = format!("{}-picker", field.what.id());
        let picker = (field.picker.as_ref()).map(|picker| {
            // Its own border is of its color, which may be the background's.
            div()
                .flex_none()
                .border_1()
                .border_color(cx.theme().border)
                .rounded_md()
                .child(ColorPicker::new(picker).small())
        });
        h_flex()
            .w(wide(THEME))
            .gap_2()
            .child(div().debug_selector(move || id).children(picker))
            .child(Self::boxed(&field.input, field.what.id(), 120.))
            .children(Self::reset(field, String::new(), cx))
            .into_any_element()
    }

    /// The colors of both themes, a row for each.
    pub(super) fn colors(&self, cx: &mut Context<Self>) -> Vec<Row> {
        let muted = cx.theme().muted_foreground;
        let theme = |name: &'static str| div().w(wide(THEME)).text_color(muted).child(name);
        let head = h_flex()
            .gap_2()
            .child(div().w(wide(LABEL - 8.)))
            .child(theme("Light"))
            .child(theme("Dark"));
        let about =
            "As #rgb, #rrggbb, or #rrggbbaa. Empty: the theme's, or the syntax color scheme's.";
        let mut rows = vec![Row::new("", false, head)];
        let fields: Vec<&Field> = (self.fields.iter())
            .filter(|field| matches!(field.what, What::Color { .. }))
            .collect();
        let mut syntax = Vec::new();
        for pair in fields.chunks(2) {
            let Some(What::Color { color, .. }) = pair.first().map(|field| &field.what) else {
                continue;
            };
            let (Color::Theme(name) | Color::Syntax(name)) = *color;
            let row = h_flex()
                .gap_2()
                .child(Self::label(name))
                .children(pair.iter().map(|field| Self::color(field, cx)));
            let error = pair.iter().find_map(|field| field.error.as_ref());
            let words = format!("{name} color colors.light.{name} colors.dark.{name}");
            let changed = pair.iter().any(|field| !field.known.is_empty());
            let row = Row::new(&words, changed, Self::with_error(row, error, cx));
            match color {
                Color::Theme(_) => rows.push(row),
                Color::Syntax(_) => syntax.push(row),
            }
        }
        let show = Button::new("settings-syntax-kinds")
            .small()
            .outline()
            .label("Colors by token kind")
            .selected(self.syntax)
            .debug_selector(|| "settings-syntax-kinds".into())
            .on_click(cx.listener(|this, _, window, cx| {
                this.syntax = !this.syntax;
                this.sync(window, cx);
            }));
        rows.push(Row::note(about, cx));
        let kinds = format!("syntax colors by token kind {}", SYNTAX_KINDS.join(" "));
        rows.push(Row::new(&kinds, false, h_flex().child(show)));
        rows.extend(syntax);
        rows
    }
}
