//! The pull requests of any repository on github.com that ask for the user's review, on the
//! welcome page (WORKSP-14).

use std::time::{Duration, Instant};

use detente_core::github::{Across, Concern, GITHUB};
use gpui::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui::{AnyElement, App, Global, div, prelude::*};

use crate::diff::GitHub;

/// How many are shown.
const SHOWN: usize = 5;
/// How old what was read is when a page drawn has it read again.
const FRESH: Duration = Duration::from_secs(3 * 60);

/// Those read last.
#[derive(Default)]
struct Requests {
    asked: Option<Instant>,
    reading: bool,
    /// Counts the accounts they were read for: a read for another is dropped.
    account: u64,
    /// The latest; `None` until they are read.
    read: Option<Across>,
}

impl Global for Requests {}

/// Has the welcome page show them; without this it asks GitHub nothing.
pub fn init(cx: &mut App) {
    cx.set_global(Requests::default());
}

/// Forgets them, as another account's token is used from now on.
pub fn forget(cx: &mut App) {
    if let Some(account) = cx.try_global::<Requests>().map(|r| r.account + 1) {
        cx.set_global(Requests {
            account,
            ..Requests::default()
        });
        cx.refresh_windows();
    }
}

/// Reads them off the UI thread when [`section`] is to show and they are not fresh.
pub(crate) fn prepare(cx: &mut App) {
    let Some(requests) = cx.try_global::<Requests>() else {
        return;
    };
    if requests.reading || requests.asked.is_some_and(|at| at.elapsed() < FRESH) {
        return;
    }
    let requests = cx.global_mut::<Requests>();
    (requests.asked, requests.reading) = (Some(Instant::now()), true);
    let account = requests.account;
    let connect = cx.default_global::<GitHub>().clone();
    let reading = cx.background_spawn(async move {
        let read = connect.0(GITHUB)?.concerning(&[Concern::Review], SHOWN)?;
        Ok::<_, String>(read.into_iter().next().unwrap_or_default())
    });
    cx.spawn(async move |cx| {
        let read = reading.await;
        cx.update(|cx| {
            let requests = cx.global_mut::<Requests>();
            if requests.account != account {
                return;
            }
            requests.reading = false;
            match read {
                Ok(read) => requests.read = Some(read),
                // Without a token or a connection the page is as it was.
                Err(error) => log::info!("could not read the review requests: {error}"),
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// The requests under a heading; none when there are none, or they could not be read.
pub(crate) fn section(cx: &App) -> Option<AnyElement> {
    let requests = cx.try_global::<Requests>()?;
    let theme = cx.theme();
    let (rows, count) = match &requests.read {
        Some(read) if read.pulls.is_empty() => return None,
        Some(Across {
            pulls: items,
            total,
        }) => {
            let rows = items.iter().enumerate().map(|(at, (repository, item))| {
                let url = item.url.clone();
                crate::pulls::request_row(("welcome-request", at), repository, item, cx)
                    .debug_selector(move || format!("welcome-request-{at}"))
                    .on_click(move |_, _, cx| crate::links::open_all(vec![url.clone()], cx))
            });
            let more = *total > items.len() as u64;
            let count = more.then(|| format!("{} of {total}", items.len()));
            (v_flex().children(rows).into_any_element(), count)
        }
        None if requests.reading => (
            crate::busy::placeholder("welcome-requests-reading", 2).into_any_element(),
            None,
        ),
        None => return None,
    };
    let heading = h_flex()
        .px_2()
        .pb_1()
        .gap_2()
        .text_xs()
        .child(div().font_semibold().child("Waiting for your review"))
        .children(count);
    Some(
        v_flex()
            .debug_selector(|| "welcome-requests".into())
            .w_full()
            .text_color(theme.muted_foreground)
            .child(heading)
            .child(div().text_color(theme.foreground).child(rows))
            .into_any_element(),
    )
}
