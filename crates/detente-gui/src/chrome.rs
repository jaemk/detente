//! Small pieces drawn the same way across views: a path as a breadcrumb, and a chip.

use std::path::Path;

use gpui::assets::IconName;
use gpui::component::{ActiveTheme, Icon, Sizable, h_flex};
use gpui::{App, Hsla, IntoElement, ParentElement, SharedString, Styled, div, px};

/// `path` as its directories, muted, each followed by a chevron, then its file name.
pub fn breadcrumb(path: &Path, cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (muted, fg) = (theme.muted_foreground, theme.foreground);
    let parts: Vec<String> = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let last = parts.len().saturating_sub(1);
    h_flex()
        .min_w_0()
        .gap_1()
        .overflow_hidden()
        .children(parts.into_iter().enumerate().map(move |(at, part)| {
            let name = div().flex_none().child(part);
            if at == last {
                h_flex().min_w_0().child(name.text_color(fg))
            } else {
                h_flex()
                    .flex_none()
                    .gap_1()
                    .text_color(muted)
                    .child(name)
                    .child(
                        Icon::from(IconName::ChevronRight)
                            .xsmall()
                            .text_color(muted.opacity(0.6)),
                    )
            }
        }))
}

/// A short label in a rounded fill of `color`, e.g. a revision or a state.
pub fn chip(text: impl Into<SharedString>, color: Hsla) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(6.))
        .rounded_sm()
        .text_xs()
        .bg(color.opacity(0.15))
        .text_color(color)
        .child(text.into())
}
