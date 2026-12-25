//! Whose account github.com is asked as, and where its token comes from (ARCH-3): shown in the
//! list of pull requests and in the settings tab, where it signs out.

use std::sync::Arc;

use detente_core::github::{self, Account, GITHUB, Lacking};
use detente_core::settings::TokenSource;
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui::{
    AnyElement, App, AppContext as _, Context, Global, PromptLevel, SharedString, Task, Window,
    div, prelude::*,
};

use crate::workspace::Workspace;

/// What the account is read with; tests set their own.
pub trait Service: Send + Sync {
    fn read(&self, settings: &detente_core::settings::GitHub) -> Result<Account, String>;
    /// Removes the token from the keychain.
    fn sign_out(&self) -> Result<(), String>;
    /// Has the requests use the token as it is now, not one read before.
    fn used(&self, cx: &mut App);
}

struct Real;

impl Service for Real {
    fn read(&self, settings: &detente_core::settings::GitHub) -> Result<Account, String> {
        github::account(settings, GITHUB)
    }

    fn sign_out(&self) -> Result<(), String> {
        github::delete_token(GITHUB).map(drop)
    }

    fn used(&self, cx: &mut App) {
        cx.set_global(crate::diff::GitHub::default());
        crate::requests::forget(cx);
    }
}

/// The account, once read. Without this global (in tests), none is read.
struct Accounts {
    service: Arc<dyn Service>,
    read: Option<Result<Account, String>>,
    reading: Option<Task<()>>,
}

impl Global for Accounts {}

/// Has the account read when it is first to be shown: reading it may ask for the keychain.
pub fn init(cx: &mut App) {
    init_with(Arc::new(Real), cx);
}

pub fn init_with(service: Arc<dyn Service>, cx: &mut App) {
    cx.set_global(Accounts {
        service,
        read: None,
        reading: None,
    });
}

/// Reads the account unless it is known, with nothing lacking, or being read.
pub(crate) fn ensure(cx: &mut App) {
    recheck(cx);
    if let Some(accounts) = cx.try_global::<Accounts>()
        && !matches!(accounts.read, Some(Ok(_)))
        && accounts.reading.is_none()
    {
        read(cx);
    }
}

/// Reads the account again while the GitHub App lacks permissions: they may be accepted by now.
pub(crate) fn recheck(cx: &mut App) {
    if !lacking(cx).is_empty() && cx.global::<Accounts>().reading.is_none() {
        read(cx);
    }
}

/// Reads the account again, when it was read before: another token is used now.
pub(crate) fn changed(cx: &mut App) {
    let Some(accounts) = cx.try_global::<Accounts>() else {
        return;
    };
    let service = accounts.service.clone();
    let known = accounts.read.is_some() || accounts.reading.is_some();
    service.used(cx);
    if known {
        read(cx);
    }
}

fn read(cx: &mut App) {
    let settings = crate::settings::settings(cx).github;
    let service = cx.global::<Accounts>().service.clone();
    let reading = cx.background_spawn(async move { service.read(&settings) });
    let task = cx.spawn(async move |cx| {
        let read = reading.await;
        cx.update(|cx| {
            let accounts = cx.global_mut::<Accounts>();
            (accounts.read, accounts.reading) = (Some(read), None);
            cx.refresh_windows();
        });
    });
    // One being read is dropped: it is of the token used before.
    cx.global_mut::<Accounts>().reading = Some(task);
}

/// The account, once read, or why it could not be.
pub fn current(cx: &App) -> Option<&Result<Account, String>> {
    cx.try_global::<Accounts>()?.read.as_ref()
}

/// Whether `gh` has a token to use in place of the one in use.
pub(crate) fn gh_has_another(cx: &App) -> bool {
    matches!(current(cx), Some(Ok(account)) if account.gh)
}

/// Where the GitHub App, when its token is used, was not given every permission.
fn lacking(cx: &App) -> &[Lacking] {
    match current(cx) {
        Some(Ok(account)) => &account.lacking,
        _ => &[],
    }
}

/// A button for each account the GitHub App lacks permissions on, to accept them on GitHub.
pub(crate) fn accept_buttons(cx: &App) -> Vec<Button> {
    let button = |(n, lacking): (usize, &Lacking)| {
        let url = lacking.url.clone();
        Button::new(("accept-permissions", n))
            .debug_selector(move || format!("accept-permissions-{n}"))
            .outline()
            .label(SharedString::from(format!(
                "Accept Permissions on {}...",
                lacking.account
            )))
            .tooltip(format!("{}: accept them on GitHub", lacking.said()))
            .on_click(move |_, _, cx| cx.open_url(&url))
    };
    lacking(cx).iter().enumerate().map(button).collect()
}

/// Where `account`'s token comes from, e.g. "through the GitHub App".
fn from(account: &Account, cx: &App) -> String {
    match (account.source, account.app) {
        (_, true) => "through the GitHub App".into(),
        (TokenSource::Gh, _) => "with gh's token".into(),
        (TokenSource::Env, _) => {
            let name = crate::settings::settings(cx).github.token_env;
            format!("with the token in {name}")
        }
        _ => "with the token in the keychain".into(),
    }
}

/// The account's login for the list of pull requests, which opens the settings.
pub(crate) fn chip(cx: &App) -> Option<AnyElement> {
    let account = current(cx)?.as_ref().ok()?;
    let mut how = format!("Signed in as {} {}", account.login, from(account, cx));
    for lacking in &account.lacking {
        how.push_str(&format!("\n{}", lacking.said()));
    }
    let lacks = !account.lacking.is_empty();
    Some(
        Button::new("account")
            .debug_selector(|| "account".into())
            .ghost()
            .xsmall()
            .label(SharedString::from(account.login.clone()))
            .when(lacks, |button| button.text_color(cx.theme().warning))
            .tooltip(how)
            .on_click(|_, window, cx| {
                window.dispatch_action(Box::new(crate::ShowGitHubSettings), cx);
            })
            .into_any_element(),
    )
}

/// The account's row in the settings: whose it is, with a button to sign in or out.
pub(crate) fn row(cx: &App) -> Option<AnyElement> {
    let accounts = cx.try_global::<Accounts>()?;
    let sign_in = || {
        Button::new("settings-sign-in")
            .debug_selector(|| "settings-sign-in".into())
            .small()
            .outline()
            .label("Sign In to GitHub...")
            .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::SignIn), cx))
    };
    let row = h_flex().gap_2();
    Some(match &accounts.read {
        None => row
            .text_color(cx.theme().muted_foreground)
            .child("Reading whose token is used...")
            .into_any_element(),
        Some(Err(error)) => crate::sign_in::error_line("settings-sign-in", error, None, cx),
        Some(Ok(account)) => {
            let kept = account.source == TokenSource::Keychain;
            let sign_out = Button::new("settings-sign-out")
                .debug_selector(|| "settings-sign-out".into())
                .small()
                .outline()
                .label("Sign Out...")
                .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::SignOut), cx));
            let row = row
                .child(
                    div()
                        .debug_selector(|| "settings-account".into())
                        .child(format!(
                            "Signed in as {} {}",
                            account.login,
                            from(account, cx)
                        )),
                )
                .child(match kept {
                    true => sign_out,
                    false => sign_in(),
                });
            let lacks =
                (account.lacking.iter().zip(accept_buttons(cx))).map(|(lacking, accept)| {
                    let warning = cx.theme().warning;
                    h_flex()
                        .gap_2()
                        .child(div().text_color(warning).child(lacking.said()))
                        .child(accept.small())
                });
            v_flex()
                .gap_2()
                .child(row)
                .children(lacks)
                .into_any_element()
        }
    })
}

impl Workspace {
    /// Removes github.com's token from the keychain, after asking.
    pub fn sign_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let app = matches!(current(cx), Some(Ok(account)) if account.app);
        let detail = match app {
            true => {
                "The GitHub App's token is removed from the keychain. The app stays authorized on \
                 GitHub until it is revoked there."
            }
            false => {
                "The token is removed from the keychain, and has to be given again to be used."
            }
        };
        let asking = window.prompt(
            PromptLevel::Warning,
            "Sign out of GitHub?",
            Some(detail),
            &["Sign Out", "Cancel"],
            cx,
        );
        let service = match cx.try_global::<Accounts>() {
            Some(accounts) => accounts.service.clone(),
            None => Arc::new(Real),
        };
        cx.spawn(async move |this, cx| {
            if asking.await != Ok(0) {
                return;
            }
            let removed = cx.background_spawn(async move { service.sign_out() }).await;
            let _ = this.update(cx, |this, cx| {
                match removed {
                    Ok(()) => this.tell_done("signed out of GitHub", cx),
                    Err(error) => this.tell(format!("could not sign out: {error}"), cx),
                }
                changed(cx);
            });
        })
        .detach();
    }
}
