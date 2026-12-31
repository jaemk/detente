//! Signing in to github.com from the window (ARCH-3): a panel over it with the code to type on
//! GitHub, waiting for it, then the GitHub App to install. An error that says there is no token
//! offers it ([`said`]).

use std::sync::Arc;
use std::time::Duration;

use detente_core::github::{self, GITHUB};
use detente_core::github_app::{self, AppToken, Asking, Code, Polled};
use detente_core::settings::{Choice, TokenSource};
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::spinner::Spinner;
use gpui::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, FocusHandle, Global, SharedString,
    Task, Window, div, prelude::*, px,
};

use crate::Cancel;
use crate::workspace::{View, Workspace};

/// What signing in asks of GitHub and the keychain; tests set their own.
pub trait Service: Send + Sync {
    /// The code to type on GitHub, once the keychain is known to take a token.
    fn start(&self) -> Result<Code, String>;
    fn poll(&self, code: &Code) -> Result<Polled, String>;
    /// Keeps the token, and says whose it is.
    fn keep(&self, token: &AppToken) -> Result<String, String>;
    /// Whether the app is installed on any repository the token reaches.
    fn installed(&self, token: &AppToken) -> bool;
    /// Has the window's requests use the token kept, not one read before.
    fn used(&self, cx: &mut App);
}

struct Real;

impl Service for Real {
    fn start(&self) -> Result<Code, String> {
        github::keychain_ready(GITHUB)?;
        github_app::start(GITHUB, github_app::CLIENT_ID)
    }

    fn poll(&self, code: &Code) -> Result<Polled, String> {
        github_app::poll(GITHUB, github_app::CLIENT_ID, code, github_app::now())
    }

    fn keep(&self, token: &AppToken) -> Result<String, String> {
        let login = github::viewer_login(GITHUB, &token.token).map_err(|why| match why {
            github::Unconfirmed::Refused(said) | github::Unconfirmed::Unasked(said) => said,
        })?;
        github::store_token(GITHUB, &token.to_stored())?;
        Ok(login)
    }

    fn installed(&self, token: &AppToken) -> bool {
        // Not known, it is not asked for.
        github::installations(GITHUB, &token.token).map_or(true, |i| i.count > 0)
    }

    fn used(&self, cx: &mut App) {
        cx.set_global(crate::diff::GitHub::default());
        crate::requests::forget(cx);
    }
}

#[derive(Clone)]
pub struct SigningIn(pub Arc<dyn Service>);

impl Global for SigningIn {}

impl Default for SigningIn {
    fn default() -> Self {
        SigningIn(Arc::new(Real))
    }
}

/// How often, and for how long, the app is looked for once signed in.
const INSTALL_EVERY: Duration = Duration::from_secs(5);
const INSTALL_ASKS: u32 = 180;

/// Where signing in is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Asking GitHub for a code.
    Starting,
    /// Waiting for the code to be typed on GitHub.
    Code {
        code: String,
        uri: String,
    },
    /// Signed in as this user, and waiting for the app to be installed.
    Install {
        login: String,
    },
    Done {
        login: String,
    },
    Failed(String),
}

/// The open panel.
pub struct SignInPanel {
    pub step: Step,
    focus: FocusHandle,
    /// What had the keys before: they go back to it.
    restore: Option<FocusHandle>,
    _task: Task<()>,
}

/// How an error that signing in to github.com would mend names the command for it. One of
/// another host names that too, and one of a token the settings take from elsewhere does not
/// name it.
const LOGIN: &str = ": run `detente auth login`";

/// How an error that installing the GitHub App would mend names where that is.
const INSTALL: &str = ": install the GitHub App at ";

/// Whether signing in to github.com would mend `error`.
pub fn offers(error: &str) -> bool {
    error.contains(LOGIN)
}

/// Whether another token might mend `error`: signing in, or the app installed.
pub fn of_token(error: &str) -> bool {
    offers(error) || error.contains(INSTALL)
}

/// The button for where the GitHub App cannot be installed: `gh`'s token when it has one, else
/// the page on the others.
fn other_token(cx: &App) -> Button {
    let button = |id: &'static str, label: &'static str| {
        Button::new(id)
            .debug_selector(move || id.into())
            .outline()
            .label(label)
    };
    if !crate::account::gh_has_another(cx) {
        return button("other-token", "Use Another Token...")
            .tooltip("What to use where the GitHub App cannot be installed")
            .on_click(|_, _, cx| cx.open_url(github::OTHER_TOKENS));
    }
    button("use-gh", "Use gh's Token")
        .tooltip("Ask GitHub with gh's token from now on")
        .on_click(|_, window, cx| {
            let choice = Choice::TokenSource(TokenSource::Gh);
            window.dispatch_action(Box::new(crate::appearance::SetSetting { choice }), cx);
        })
}

/// `error` as the window says it: with buttons to sign in, or to install the GitHub App, accept
/// the permissions it lacks, or use another token, in place of the commands for a terminal, when
/// that would mend it.
pub fn said(id: &'static str, error: &str, cx: &App) -> (SharedString, Option<AnyElement>) {
    let button = |id: &'static str, label: &'static str| {
        Button::new(id)
            .debug_selector(move || id.into())
            .outline()
            .xsmall()
            .label(label)
    };
    if let Some((what, _)) = error.split_once(LOGIN) {
        let button = button(id, "Sign In to GitHub...")
            .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::SignIn), cx));
        return (what.to_owned().into(), Some(button.into_any_element()));
    }
    let Some((what, rest)) = error.split_once(INSTALL) else {
        return (error.to_owned().into(), None);
    };
    let url = rest.split([',', ' ']).next().unwrap_or(rest).to_owned();
    // The app's page on github.com is of github.com's token.
    let github = url.starts_with("https://github.com/");
    let lacking = github.then(|| crate::account::accept_buttons(cx));
    let buttons = h_flex()
        .gap_1()
        .flex_none()
        .children(lacking.into_iter().flatten().map(|b| b.xsmall()))
        .child(
            button("install-app", "Install the GitHub App...")
                .on_click(move |_, _, cx| cx.open_url(&url)),
        )
        .children(github.then(|| other_token(cx).xsmall()));
    (what.to_owned().into(), Some(buttons.into_any_element()))
}

/// `error` in a side panel, in small red text, with [`said`]'s buttons under it, and one
/// opening `page` on GitHub, which shows what could not be read.
pub fn error_line(id: &'static str, error: &str, page: Option<String>, cx: &App) -> AnyElement {
    let (text, button) = said(id, error, cx);
    let open = page.map(|url| {
        let id = SharedString::from(format!("{id}-page"));
        Button::new(id.clone())
            .debug_selector(move || id.to_string())
            .outline()
            .xsmall()
            .label("Open on GitHub")
            .on_click(move |_, _, cx| cx.open_url(&url))
    });
    let buttons = (button.is_some() || open.is_some())
        .then(|| h_flex().flex_wrap().gap_1().children(button).children(open));
    v_flex()
        .items_start()
        .gap_1()
        .text_xs()
        .child(div().text_color(cx.theme().danger).child(text))
        .children(buttons)
        .into_any_element()
}

/// Has every window read again what it could not for want of a token, once this update is over:
/// one of them is being updated.
pub(crate) fn everywhere(cx: &mut App) {
    cx.defer(|cx| {
        let windows = cx.try_global::<crate::instance::Instance>();
        let windows = windows.map_or_else(Vec::new, |open| {
            let open = open.windows.iter();
            open.map(|w| (w.handle, w.workspace.clone())).collect()
        });
        for (handle, workspace) in windows {
            let _ = handle.update(cx, |_, window, cx| {
                workspace.update(cx, |ws, cx| ws.signed_in(window, cx))
            });
        }
    });
}

impl Workspace {
    /// Opens the panel signing in to github.com and asks for a code. Open already, it stays.
    pub fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ended = |step: &Step| matches!(step, Step::Failed(_) | Step::Done { .. });
        if (self.signing_in.as_ref()).is_some_and(|panel| !ended(&panel.step)) {
            return;
        }
        let restore = match self.signing_in.take() {
            Some(panel) => panel.restore,
            None => window.focused(cx),
        };
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let service = cx.default_global::<SigningIn>().0.clone();
        let elsewhere = elsewhere(&crate::settings::settings(cx).github);
        let task = cx.spawn_in(window, async move |this, cx| {
            let to = async |step: Step, cx: &mut gpui::AsyncWindowContext| {
                this.update(cx, |this, cx| {
                    if let Some(panel) = this.signing_in.as_mut() {
                        panel.step = step;
                        cx.notify();
                    }
                })
                .is_ok()
            };
            let token = {
                let starter = service.clone();
                let starting = cx.background_spawn(async move {
                    elsewhere.map_or(Ok(()), Err)?;
                    starter.start()
                });
                match starting.await {
                    Err(error) => Err(error),
                    Ok(code) => {
                        let step = Step::Code {
                            code: code.user_code.clone(),
                            uri: code.uri.clone(),
                        };
                        if !to(step, cx).await {
                            return;
                        }
                        answered(service.clone(), code, cx).await
                    }
                }
            };
            let token = match token {
                Ok(token) => token,
                Err(error) => {
                    to(Step::Failed(in_window(&error)), cx).await;
                    return;
                }
            };
            let (keeper, kept) = (service.clone(), token.clone());
            let keeping = cx.background_spawn(async move {
                let login = keeper.keep(&kept)?;
                Ok::<_, String>((login, keeper.installed(&kept)))
            });
            let (login, mut installed) = match keeping.await {
                Ok(kept) => kept,
                Err(error) => {
                    to(Step::Failed(in_window(&error)), cx).await;
                    return;
                }
            };
            // What could not be read without a token is read now.
            let _ = this.update(cx, |_, cx| {
                service.used(cx);
                crate::account::changed(cx);
                everywhere(cx)
            });
            let asked = !installed;
            for _ in 0..INSTALL_ASKS {
                if installed {
                    break;
                }
                let login = login.clone();
                if !to(Step::Install { login }, cx).await {
                    return;
                }
                cx.background_executor().timer(INSTALL_EVERY).await;
                let (service, token) = (service.clone(), token.clone());
                installed = (cx.background_spawn(async move { service.installed(&token) })).await;
            }
            if asked && installed {
                let _ = this.update(cx, |_, cx| everywhere(cx));
            }
            to(Step::Done { login }, cx).await;
        });
        self.signing_in = Some(SignInPanel {
            step: Step::Starting,
            focus,
            restore,
            _task: task,
        });
        cx.notify();
    }

    /// Reads again what failed for want of a token, and what may now list more.
    pub(crate) fn signed_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.notice.take_if(|notice| of_token(notice));
        let failed = |list: &crate::pulls::PullList| {
            let search = list.search.as_ref().and_then(|s| s.error.as_deref());
            let errors = [
                list.error.as_deref(),
                list.for_you.error.as_deref(),
                list.inbox.error.as_deref(),
                search,
            ];
            errors.into_iter().flatten().any(of_token)
        };
        if !self.pull_list.as_ref().is_some_and(failed) || self.refresh_list(window, cx).is_err() {
            self.reread_lists(cx);
        }
        let diffs = self.tabs().filter_map(|tab| tab.view.diff().cloned());
        for diff in diffs.collect::<Vec<_>>() {
            diff.update(cx, |diff, cx| diff.signed_in(window, cx));
        }
        let runs = self.tabs().filter_map(|tab| match &tab.view {
            View::Run(run) => Some(run.clone()),
            _ => None,
        });
        for run in runs.collect::<Vec<_>>() {
            run.update(cx, |run, cx| {
                if run.error.as_deref().is_some_and(of_token) {
                    run.read(false, cx);
                }
            });
        }
        self.issues_signed_in(cx);
        cx.notify();
    }

    /// Closes the panel, which ends the sign in unless GitHub has given the token.
    pub fn close_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.signing_in.take() else {
            return;
        };
        if let Some(restore) = &panel.restore {
            window.focus(restore, cx);
        }
        cx.notify();
    }

    /// The panel over the window, when open.
    pub fn render_sign_in(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let panel = self.signing_in.as_ref()?;
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let width = px(440.);
        let waiting = |label: &'static str| {
            h_flex()
                .gap_2()
                .text_color(muted)
                .child(Spinner::new().small())
                .child(label)
        };
        let close = |label: &'static str| {
            Button::new("sign-in-close")
                .debug_selector(|| "sign-in-close".into())
                .small()
                .ghost()
                .label(label)
                .on_click(cx.listener(|this, _, window, cx| this.close_sign_in(window, cx)))
        };
        let body = v_flex().gap_3().p_4();
        let body = match &panel.step {
            Step::Starting => body
                .child(waiting("Asking GitHub for a code..."))
                .child(h_flex().child(close("Cancel"))),
            Step::Code { code, uri } => {
                let uri_open = uri.clone();
                body.child(format!("Enter this code at {uri}:"))
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                div()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_2xl()
                                    .child(code.clone()),
                            )
                            .child(
                                crate::chrome::CopyButton::new("sign-in-copy", code.clone())
                                    .label("Copy"),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("sign-in-open")
                                    .debug_selector(|| "sign-in-open".into())
                                    .primary()
                                    .small()
                                    .label("Copy and Open GitHub")
                                    .on_click({
                                        let code = code.clone();
                                        move |_, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                code.clone(),
                                            ));
                                            cx.open_url(&uri_open);
                                        }
                                    }),
                            )
                            .child(close("Cancel")),
                    )
                    .child(waiting("Waiting for GitHub..."))
            }
            Step::Install { login } => {
                let url = github_app::install_url(GITHUB, github_app::SLUG);
                body.child(format!("Signed in as {login}."))
                    .child(div().text_color(muted).child(
                        "Install the GitHub App on the repositories to review. Until it is, \
                         private ones cannot be read and nothing can be posted. Where an \
                         organization does not allow it, use another token.",
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("sign-in-install")
                                    .debug_selector(|| "sign-in-install".into())
                                    .primary()
                                    .small()
                                    .label("Choose Repositories on GitHub")
                                    .on_click(move |_, _, cx| cx.open_url(&url)),
                            )
                            .child(other_token(cx).small())
                            .child(close("Later")),
                    )
                    .child(waiting("Waiting for it to be installed..."))
            }
            Step::Done { login } => body
                .child(format!("Signed in as {login}."))
                .child(h_flex().child(close("Close"))),
            Step::Failed(error) => body
                .child(div().text_color(theme.danger).child(error.clone()))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("sign-in-again")
                                .debug_selector(|| "sign-in-again".into())
                                .primary()
                                .small()
                                .label("Try Again")
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.sign_in(window, cx)),
                                ),
                        )
                        .child(close("Close")),
                ),
        };
        let shown = crate::chrome::panel("sign-in", "Sign in to GitHub", width, &panel.focus, cx)
            .on_action(cx.listener(|this, _: &Cancel, window, cx| this.close_sign_in(window, cx)))
            .child(body);
        Some(crate::chrome::over_window(shown, width, window))
    }
}

/// Asks until the code is typed on GitHub, or no longer works.
async fn answered(
    service: Arc<dyn Service>,
    code: Code,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<AppToken, String> {
    let mut asking = Asking::new(code.interval);
    let mut waited = Duration::ZERO;
    while waited < code.expires_in {
        cx.background_executor().timer(asking.wait).await;
        waited += asking.wait;
        let (service, code) = (service.clone(), code.clone());
        let answer = (cx.background_spawn(async move { service.poll(&code) })).await;
        if let Some(ended) = asking.answered(answer) {
            return ended;
        }
    }
    Err(asking.expired())
}

/// Why signing in would change nothing: the settings take github.com's token from elsewhere.
fn elsewhere(github: &detente_core::settings::GitHub) -> Option<String> {
    let from = match github.token {
        TokenSource::Auto | TokenSource::Keychain => return None,
        TokenSource::Gh => "`gh auth token`".to_owned(),
        TokenSource::Env => format!("the variable {}", github.token_env),
    };
    Some(format!(
        "the settings take the GitHub token from {from}: set `token = \"auto\"` in `[github]` to \
         sign in here"
    ))
}

/// `error` without what it says to run again in a terminal.
fn in_window(error: &str) -> String {
    error
        .replace(": run `detente auth login` again", "")
        .replace("run this again", "try again")
}

#[cfg(test)]
mod tests {
    use super::*;
    use detente_core::settings::Settings;

    #[gpui::test]
    fn errors_signing_in_would_mend_offer_it(cx: &mut gpui::TestAppContext) {
        for (error, shown) in [
            (
                "could not reply: no GitHub token: run `detente auth login` or `gh auth login`",
                Some("could not reply: no GitHub token"),
            ),
            (
                "no GitHub token in the keychain: run `detente auth login` or `detente auth \
                 set-token`",
                Some("no GitHub token in the keychain"),
            ),
            (
                "the GitHub sign in expired: run `detente auth login`",
                Some("the GitHub sign in expired"),
            ),
            (
                "could not refresh: GitHub does not take the token any more (401 Unauthorized: \
                 Bad credentials): run `detente auth login`",
                Some(
                    "could not refresh: GitHub does not take the token any more (401 \
                     Unauthorized: Bad credentials)",
                ),
            ),
            (
                "no GitHub token: run `detente auth login --host ghe.example.com`",
                None,
            ),
            ("no GitHub token in GITHUB_TOKEN", None),
        ] {
            let (text, button) = cx.update(|cx| said("b", error, cx));
            assert_eq!(text.as_ref(), shown.unwrap_or(error));
            assert_eq!(button.is_some(), shown.is_some(), "{error}");
            assert_eq!(offers(error), shown.is_some(), "{error}");
            assert_eq!(of_token(error), shown.is_some(), "{error}");
        }
    }

    #[test]
    fn a_failure_names_no_command_to_run_again() {
        assert_eq!(
            in_window("the code expired: run `detente auth login` again"),
            "the code expired"
        );
        assert_eq!(
            in_window("locked: unlock the keychain and run this again"),
            "locked: unlock the keychain and try again"
        );
    }

    #[test]
    fn a_token_from_elsewhere_is_said() {
        let of = |text: &str| elsewhere(&Settings::parse(text).unwrap().github);
        assert_eq!(of(""), None);
        assert_eq!(of("[github]\ntoken = \"keychain\""), None);
        assert!(of("[github]\ntoken = \"gh\"").is_some_and(|s| s.contains("`gh auth token`")));
        let env = of("[github]\ntoken = \"env\"\ntoken_env = \"TOK\"").unwrap();
        assert!(env.contains("the variable TOK"), "{env}");
    }
}
