//! The next steps on the welcome page until a repository was opened (WORKSP-14): signing in to
//! GitHub, and the line that connects an agent.

use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui::{AnyElement, App, div, prelude::*};

/// Connects Claude Code.
pub const CONNECT: &str = "claude mcp add detente -- detente mcp";

/// Whether no repository was opened yet.
fn first_run(cx: &App) -> bool {
    (cx.try_global::<crate::start::RecentFolders>()).is_some_and(|recent| recent.folders.is_empty())
}

/// Reads who is signed in to GitHub, once, when [`steps`] are to show.
pub(crate) fn prepare(cx: &mut App) {
    if first_run(cx) && crate::account::current(cx).is_none() {
        crate::account::ensure(cx);
    }
}

pub(crate) fn steps(cx: &App) -> Option<AnyElement> {
    first_run(cx).then(|| {
        v_flex()
            .debug_selector(|| "first-steps".into())
            .w_full()
            .gap_3()
            .child(sign_in(cx))
            .child(connect(cx))
            .into_any_element()
    })
}

/// A step: its title, what it is for, and what does it.
fn step(title: &'static str, about: &'static str, does: gpui::Div, cx: &App) -> gpui::Div {
    let theme = cx.theme();
    v_flex()
        .p_3()
        .gap_2()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .child(
            div()
                .text_sm()
                .font_semibold()
                .text_color(theme.foreground)
                .child(title),
        )
        .child(div().text_sm().child(about))
        .child(does)
}

fn sign_in(cx: &App) -> gpui::Div {
    let does = match crate::account::current(cx) {
        Some(Ok(account)) => h_flex()
            .debug_selector(|| "signed-in".into())
            .gap_2()
            .text_sm()
            .child(
                Icon::new(IconName::Check)
                    .small()
                    .text_color(cx.theme().success),
            )
            .child(format!("Signed in as {}", account.login)),
        _ => h_flex().child(
            Button::new("first-sign-in")
                .debug_selector(|| "first-sign-in".into())
                .outline()
                .small()
                .label("Sign In to GitHub...")
                .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::SignIn), cx)),
        ),
    };
    let about = "To review pull requests and read issues.";
    step("Sign in to GitHub", about, does, cx)
}

fn connect(cx: &App) -> gpui::Div {
    let theme = cx.theme();
    let line = div()
        .flex_1()
        .min_w_0()
        .truncate()
        .px_2()
        .py_1()
        .rounded_md()
        .bg(theme.muted)
        .text_xs()
        .text_color(theme.foreground)
        .font_family(theme.mono_font_family.clone())
        .child(CONNECT);
    let copy = Button::new("copy-connect")
        .debug_selector(|| "copy-connect".into())
        .outline()
        .small()
        .label("Copy")
        .on_click(|_, window, cx| {
            let text = CONNECT.into();
            window.dispatch_action(Box::new(crate::CopyText { text }), cx)
        });
    let others = Button::new("other-agents")
        .link()
        .xsmall()
        .label("Other agents")
        .on_click(|_, _, cx| cx.open_url(&format!("{}agents.html", crate::DOCS_URL)));
    let does = v_flex()
        .gap_2()
        .child(h_flex().gap_2().child(line).child(copy))
        .child(h_flex().child(others));
    let about = "It shows you code, diffs, and tours here. For Claude Code, run:";
    step("Connect an agent", about, does, cx)
}
