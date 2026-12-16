//! Small pieces drawn the same way across views: a path as a breadcrumb, a chip, and an avatar.

use std::path::{Path, PathBuf};

use gpui::assets::IconName;
use gpui::component::native_menu::NativeMenu;
use gpui::component::{ActiveTheme, Icon, Sizable, h_flex};
use gpui::{
    App, Hsla, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};

/// `path` (from the repository at `root`) as its directories, muted, each followed by a
/// chevron, then its file name. Clicking a part shows it in the file tree (`RevealPath`); a
/// right-click offers to copy the path, absolute or from the root, or to reveal the file.
pub fn breadcrumb(root: &Path, path: &Path, cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (muted, fg) = (theme.muted_foreground, theme.foreground);
    let parts: Vec<String> = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let last = parts.len().saturating_sub(1);
    let (absolute, relative) = (root.join(path), path.to_path_buf());
    h_flex()
        .id("breadcrumb")
        .min_w_0()
        .gap_1()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            let text = |path: &Path| crate::CopyText {
                text: path.to_string_lossy().into_owned(),
            };
            let reveal = crate::RevealPath {
                path: relative.clone(),
                dir: false,
            };
            NativeMenu::new()
                .menu("Copy Path", Box::new(text(&absolute)))
                .menu("Copy Relative Path", Box::new(text(&relative)))
                .separator()
                .menu("Reveal in File Tree", Box::new(reveal))
                .show(event.position, window, cx);
            cx.stop_propagation();
        })
        .children(parts.into_iter().enumerate().map(move |(at, part)| {
            let to: PathBuf = path.components().take(at + 1).collect();
            let dir = at != last;
            let name = div()
                .id(("crumb", at))
                .flex_none()
                .cursor_pointer()
                .hover(|d| d.underline())
                .child(part)
                .on_click(move |_, window, cx| {
                    let reveal = crate::RevealPath {
                        path: to.clone(),
                        dir,
                    };
                    window.dispatch_action(Box::new(reveal), cx);
                });
            if !dir {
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
/// The keys a text box takes to send what is written, `secondary-enter`, as the platform
/// writes them, muted beside its buttons.
pub fn send_hint(cx: &App) -> impl IntoElement + use<> {
    let keys = match cx.platform_info().os {
        gpui::OperatingSystem::Mac => "\u{2318}\u{21a9}",
        _ => "ctrl-enter",
    };
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(keys)
}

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

/// A round badge with the first letter of `name`, in a color that name always gets.
pub fn avatar(name: &str) -> impl IntoElement + use<> {
    let hue = name.bytes().fold(0u32, |hash, b| {
        hash.wrapping_mul(31).wrapping_add(u32::from(b))
    }) % 360;
    let initial: String = name
        .chars()
        .next()
        .map_or_else(|| "?".into(), |c| c.to_uppercase().collect());
    div()
        .flex_none()
        .size(px(18.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .bg(gpui::hsla(hue as f32 / 360., 0.45, 0.45, 1.))
        .text_color(gpui::white())
        .child(initial)
}
