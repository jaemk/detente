//! The rows of the settings tab: each a setting's name, its control, and what it does, found by
//! what is typed in the box over them, and marked when the file changes the setting.

use detente_core::settings::{Choice, FONT_SIZES, Flag, Settings};
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::switch::Switch;
use gpui::component::tooltip::Tooltip;
use gpui::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _, h_flex, v_flex,
};
use gpui::prelude::*;
use gpui::{Action, AnyElement, App, ElementId, SharedString, div};

use super::{LABEL, wide};
use crate::appearance::SetSetting;

/// The width of a setting's box, and the most its description takes.
pub(super) const BOX: f32 = 360.;
const ABOUT: f32 = 620.;

/// A row of a section.
pub(super) struct Row {
    /// What it is found by, in lowercase. Empty for one that is not a setting: it shows with its
    /// whole section only.
    words: String,
    /// Whether the settings file gives something other than the default.
    pub(super) changed: bool,
    pub(super) element: AnyElement,
}

impl Row {
    pub(super) fn new(words: &str, changed: bool, element: impl IntoElement) -> Row {
        Row {
            words: words.to_lowercase(),
            changed,
            element: element.into_any_element(),
        }
    }

    /// A line of text about the rows near it.
    pub(super) fn note(text: impl Into<SharedString>, cx: &App) -> Row {
        let muted = cx.theme().muted_foreground;
        let text = div().text_sm().text_color(muted).child(text.into());
        Row::new("", false, text)
    }

    /// Whether each of `typed`'s words is in the row's or its section's `title`.
    pub(super) fn matches(&self, title: &str, typed: &str) -> bool {
        let title = title.to_lowercase();
        (typed.split_whitespace()).all(|word| title.contains(word) || self.words.contains(word))
    }
}

/// What a setting is called: its name, its key in the settings file, and what it does.
#[derive(Clone, Copy)]
pub(super) struct Named {
    pub(super) name: &'static str,
    pub(super) key: &'static str,
    pub(super) about: &'static str,
}

pub(super) const fn named(name: &'static str, key: &'static str, about: &'static str) -> Named {
    Named { name, key, about }
}

/// `name`, as wide as those of the other settings, with its `key` in the file on hover.
pub(super) fn label(name: impl Into<SharedString>, key: impl Into<SharedString>) -> AnyElement {
    let (name, key) = (name.into(), key.into());
    div()
        .id(SharedString::from(format!("settings-name-{key}")))
        .flex_none()
        .w(wide(LABEL - 8.))
        .truncate()
        .child(name)
        .tooltip(move |window, cx| Tooltip::new(key.clone()).build(window, cx))
        .into_any_element()
}

/// What a setting does, in the smaller text beside or under its control.
fn about(text: &'static str, cx: &App) -> gpui::Div {
    div()
        .min_w_0()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

/// `control` with `text`, what it is for, under it.
pub(super) fn over_about(control: impl IntoElement, text: &'static str, cx: &App) -> gpui::Div {
    let text = about(text, cx).pl(wide(LABEL)).max_w(wide(LABEL + ABOUT));
    v_flex().gap_1().child(control).child(text)
}

/// `button`, named `id` for tests, writing `choice`.
fn chooses(button: Button, id: String, choice: Choice) -> Button {
    button
        .debug_selector(move || id)
        .on_click(move |_, window, cx| {
            let choice = choice.clone();
            window.dispatch_action(Box::new(SetSetting { choice }), cx);
        })
}

/// The row of the setting `of`, whose control is `control`. `default` writes the default when
/// the setting is something else. `id` names its button for tests.
fn setting(
    of: Named,
    id: &str,
    control: impl IntoElement,
    default: Option<Choice>,
    cx: &App,
) -> Row {
    let Named { name, key, about } = of;
    let changed = default.is_some();
    let reset = default.map(|default| {
        let id = format!("{id}-default");
        let button = Button::new(SharedString::from(id.clone()));
        chooses(button.small().ghost().label("Default"), id, default)
    });
    let row = h_flex()
        .gap_2()
        .child(label(name, key))
        .child(control)
        .children(reset)
        .when(!about.is_empty(), |row| row.child(self::about(about, cx)));
    Row::new(&format!("{name} {key} {about}"), changed, row)
}

/// The row of `flag`, a switch, which gives the default back too.
pub(super) fn flag(
    settings: &Settings,
    flag: Flag,
    id: &'static str,
    name: &'static str,
    about: &'static str,
    cx: &App,
) -> Row {
    let on = flag.get(settings);
    let switch = Switch::new(id).checked(on).on_click(move |on, window, cx| {
        let choice = Choice::Flag(flag, *on);
        window.dispatch_action(Box::new(SetSetting { choice }), cx);
    });
    let switch = div()
        .flex_none()
        .debug_selector(|| id.to_owned())
        .child(switch);
    let key = flag.name();
    let words = format!("{name} {key} {about}");
    let row = h_flex()
        .gap_2()
        .child(label(name, key))
        .child(switch)
        .child(self::about(about, cx));
    Row::new(&words, on != flag.get(&Settings::default()), row)
}

/// One of a row of buttons of which one is `chosen`.
pub(super) fn source_button(id: impl Into<ElementId>, label: &'static str, chosen: bool) -> Button {
    (Button::new(id).small().outline())
        .label(label)
        .selected(chosen)
}

/// One of a setting's few values: what writes it, its name for tests, its label, and whether it
/// is in effect.
pub(super) type OneOf = (Choice, String, &'static str, bool);

/// The row of the setting `of`: a button for each of `options`, the first the default.
pub(super) fn options<const N: usize>(of: Named, options: [OneOf; N], cx: &App) -> Row {
    let changed = options.first().is_some_and(|(.., chosen)| !chosen);
    let buttons = options.map(|(choice, id, label, chosen)| {
        let button = source_button(SharedString::from(id.clone()), label, chosen);
        chooses(button, id, choice)
    });
    let buttons = h_flex().flex_none().gap_1().children(buttons);
    let row = setting(of, of.key, buttons, None, cx);
    Row { changed, ..row }
}

/// The row of the setting `of`: its `value` on a button that opens the list to choose from.
/// `default` writes the default when it is something else.
pub(super) fn chosen(
    of: Named,
    value: String,
    id: &'static str,
    list: impl Action + Clone,
    default: Option<Choice>,
    cx: &App,
) -> Row {
    let button = Button::new(id)
        .small()
        .outline()
        .label(value)
        .dropdown_caret(true)
        .debug_selector(move || id.to_owned())
        .on_click(move |_, window, cx| window.dispatch_action(Box::new(list.clone()), cx));
    let button = h_flex().flex_none().max_w(wide(BOX)).child(button);
    setting(of, id, button, default, cx)
}

/// The row of the setting `of`, a font size and its default: the size, which opens the list of
/// them, between buttons that make it a pixel smaller and larger. `choice` writes one.
pub(super) fn size(
    of: Named,
    (size, default): (u16, u16),
    id: &'static str,
    list: impl Action + Clone,
    choice: fn(u16) -> Choice,
    cx: &App,
) -> Row {
    let step = |name: &str, icon: IconName, to: u16| {
        let id = format!("{id}-{name}");
        let button = Button::new(SharedString::from(id.clone()))
            .small()
            .outline()
            .icon(icon)
            .disabled(!FONT_SIZES.contains(&to));
        chooses(button, id, choice(to))
    };
    let shown = Button::new(id)
        .small()
        .ghost()
        .label(size.to_string())
        .debug_selector(move || id.to_owned())
        .on_click(move |_, window, cx| window.dispatch_action(Box::new(list.clone()), cx));
    let buttons = h_flex()
        .flex_none()
        .gap_1()
        .child(step("smaller", IconName::Minus, size - 1))
        .child(shown)
        .child(step("larger", IconName::Plus, size + 1));
    let default = (size != default).then(|| choice(default));
    setting(of, id, buttons, default, cx)
}
