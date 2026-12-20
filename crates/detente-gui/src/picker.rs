//! The pill that adds or removes a label or a person of an issue or pull request.

use gpui::assets::IconName;
use gpui::component::{ActiveTheme, Icon, Sizable, h_flex};
use gpui::{App, Div, ElementId, SharedString, Stateful, prelude::*, px};

/// `name` as a pill with `icon` after it and `tip` saying what a click does; the caller adds the
/// click.
pub(crate) fn pill(
    id: impl Into<ElementId>,
    name: &str,
    icon: IconName,
    tip: &'static str,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let (muted, fg, hover) = (theme.muted_foreground, theme.foreground, theme.list_hover);
    h_flex()
        .id(id)
        .gap_1()
        .px(px(6.))
        .rounded_sm()
        .text_xs()
        .bg(muted.opacity(0.15))
        .text_color(fg)
        .cursor_pointer()
        .hover(move |d| d.bg(hover))
        .child(SharedString::from(name.to_owned()))
        .child(Icon::new(icon).xsmall().text_color(muted))
        .tooltip(move |window, cx| gpui::component::tooltip::Tooltip::new(tip).build(window, cx))
}
