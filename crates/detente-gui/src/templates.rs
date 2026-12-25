//! What a new issue or pull request can start from, as the forms for both offer it: a button for
//! each template, and the question whether one may replace what is written.

use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, Disableable, Selectable, Sizable, h_flex, v_flex};
use gpui::{AnyElement, Context, SharedString, Window, div, prelude::*};

use crate::workspace::Workspace;

/// One thing to start from.
pub(crate) struct Start {
    pub name: SharedString,
    /// What it is for, on hover; may be empty.
    pub about: SharedString,
}

/// Starts from the one at an index. The `bool` is whether it may replace what is written.
pub(crate) type Use = fn(&mut Workspace, usize, bool, &mut Window, &mut Context<Workspace>);

/// Drops the question.
pub(crate) type Keep = fn(&mut Workspace, &mut Context<Workspace>);

/// The buttons of the form named `form` for `starts`, `used` pressed, and under them the
/// question `asked` about one of them. Nothing when there is nothing to choose.
pub(crate) fn choices(
    form: &'static str,
    starts: &[Start],
    used: Option<usize>,
    asked: Option<usize>,
    disabled: bool,
    (start, keep): (Use, Keep),
    cx: &Context<Workspace>,
) -> Option<AnyElement> {
    if starts.is_empty() {
        return None;
    }
    let buttons = starts.iter().enumerate().map(|(i, one)| {
        let id = format!("{form}-template-{i}");
        let button = Button::new(SharedString::from(id.clone()))
            .outline()
            .xsmall()
            .label(one.name.clone())
            .selected(used == Some(i))
            .disabled(disabled)
            .when(!one.about.is_empty(), |b| b.tooltip(one.about.clone()))
            .on_click(cx.listener(move |this, _, window, cx| start(this, i, false, window, cx)));
        div().debug_selector(move || id).child(button)
    });
    let question = asked.and_then(|at| {
        let name = &starts.get(at)?.name;
        let id = format!("{form}-replace");
        let replace = Button::new(SharedString::from(id.clone()))
            .xsmall()
            .label("Replace")
            .on_click(cx.listener(move |this, _, window, cx| start(this, at, true, window, cx)));
        let not = Button::new(SharedString::from(format!("{form}-keep")))
            .xsmall()
            .ghost()
            .label("Not yet")
            .on_click(cx.listener(move |this, _, _, cx| keep(this, cx)));
        Some(
            h_flex()
                .flex_wrap()
                .gap_1()
                .items_center()
                .text_xs()
                .text_color(cx.theme().warning)
                .child(format!("{name}: replace what is written?"))
                .child(div().debug_selector(move || id).child(replace))
                .child(not),
        )
    });
    let row = h_flex().flex_wrap().gap_1().children(buttons);
    Some(
        v_flex()
            .gap_2()
            .child(row)
            .children(question)
            .into_any_element(),
    )
}
