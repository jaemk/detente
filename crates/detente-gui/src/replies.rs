//! The replies the user saved on GitHub (REVIEW-5), offered over a comment box to write one in it.

use detente_core::github::SavedReply;
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::input::TextareaState;
use gpui::component::{ActiveTheme as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui::{AnyElement, App, Entity, div, prelude::*};

use crate::diff::GitHub;

/// The list over one box.
#[derive(Default)]
pub(crate) struct Replies {
    /// What it lists, while it shows; `None` within until read.
    shown: Option<Option<Result<Vec<SavedReply>, String>>>,
    /// Counts reads: one of a list closed since is dropped.
    turn: u64,
}

/// Shows the list, reading the replies saved on `host`, or closes it.
fn toggle(replies: &Entity<Replies>, host: &str, cx: &mut App) {
    let connect = cx.default_global::<GitHub>().clone();
    let host = host.to_owned();
    replies.update(cx, |this, cx| {
        this.turn += 1;
        cx.notify();
        if this.shown.take().is_some() {
            return;
        }
        this.shown = Some(None);
        let turn = this.turn;
        let read = cx.background_spawn(async move { connect.0(&host)?.saved_replies() });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                if this.turn == turn {
                    this.shown = Some(Some(read));
                    cx.notify();
                }
            });
        })
        .detach();
    });
}

/// The button that lists the replies saved on `host` to write in the box `name`, whose text is
/// `state`, and that list while it shows.
pub(crate) fn offered(
    replies: &Entity<Replies>,
    host: String,
    name: &'static str,
    state: &Entity<TextareaState>,
    cx: &App,
) -> (Option<AnyElement>, Option<AnyElement>) {
    let (id, shown) = (state.entity_id(), replies.read(cx).shown.as_ref());
    let of = replies.clone();
    let page = format!("https://{host}/settings/replies");
    let button = Button::new(("saved-replies", id))
        .ghost()
        .xsmall()
        .icon(IconName::Reply)
        .tooltip("Saved replies")
        .selected(shown.is_some())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            toggle(&of, &host, cx);
        });
    let button = (div().debug_selector(move || format!("saved-replies-{name}"))).child(button);
    let Some(read) = shown else {
        return (Some(button.into_any_element()), None);
    };
    let muted = cx.theme().muted_foreground;
    let said = |text: String| div().text_xs().text_color(muted).child(text);
    let list = match read {
        None => said("Reading...".into()).into_any_element(),
        Some(Err(error)) => said(error.clone())
            .text_color(cx.theme().danger)
            .into_any_element(),
        Some(Ok(saved)) if saved.is_empty() => h_flex()
            .gap_1()
            .child(said("You have no saved replies.".into()))
            .child(
                Button::new(("replies-page", id))
                    .ghost()
                    .xsmall()
                    .label("Open on GitHub")
                    .on_click(move |_, _, cx| cx.open_url(&page)),
            )
            .into_any_element(),
        Some(Ok(saved)) => {
            let hover = cx.theme().list_hover;
            let rows = saved.iter().enumerate().map(|(i, reply)| {
                let (of, state) = (replies.clone(), state.clone());
                let body = reply.body.replace("\r\n", "\n");
                let line = body.lines().next().unwrap_or_default().to_owned();
                h_flex()
                    .id(("saved-reply", i))
                    .debug_selector(move || format!("saved-reply-{name}-{i}"))
                    .gap_2()
                    .px_2()
                    .text_sm()
                    .cursor_pointer()
                    .hover(move |row| row.bg(hover))
                    .child((div().flex_none().max_w_2_3().truncate()).child(reply.title.clone()))
                    .child(said(line).flex_1().min_w_0().truncate())
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        of.update(cx, |this, cx| {
                            this.shown = None;
                            cx.notify();
                        });
                        state.update(cx, |state, cx| {
                            state.replace(body.clone(), window, cx);
                            state.focus(window, cx);
                        });
                    })
            });
            v_flex()
                .id(("saved-list", id))
                .py_1()
                .max_h_48()
                .overflow_y_scroll()
                .border_1()
                .border_color(cx.theme().border)
                .rounded_md()
                .children(rows.collect::<Vec<_>>())
                .into_any_element()
        }
    };
    let list = (div().debug_selector(move || format!("saved-list-{name}"))).child(list);
    (
        Some(button.into_any_element()),
        Some(list.into_any_element()),
    )
}
