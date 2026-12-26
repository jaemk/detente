//! Updating detente from the window (WORKSP-16): a panel over it with the version running, the
//! latest one, and what changed, opened by Help > Check for Updates... and, when there is a
//! newer release, by the check the app makes once a day.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use detente_core::github_app::now;
use detente_core::update::{self, Install, Release, Seen, Version};
use detente_core::wait::CANCELLED;
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::spinner::Spinner;
use gpui::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui::{
    AnyElement, App, AppContext as _, AsyncApp, ClipboardItem, Context, FocusHandle, Global, Task,
    Window, div, prelude::*, px,
};

use crate::Cancel;
use crate::workspace::Workspace;

/// What updating asks of GitHub and does to the files; tests set their own.
pub trait Service: Send + Sync {
    /// The version running.
    fn running(&self) -> Option<Version>;
    /// The releases newer than it, newest first.
    fn check(&self) -> Result<Vec<Release>, String>;
    /// How it was installed.
    fn install(&self) -> Install;
    /// Puts `release` in its place, and says what to start.
    fn update(&self, release: &Release) -> Result<PathBuf, String>;
    /// Has `exe` start on `folders` once the app has quit.
    fn start_after(&self, exe: &Path, folders: &[PathBuf]) -> Result<(), String>;
    /// What is remembered of the checks.
    fn seen(&self) -> Seen;
    fn keep(&self, seen: &Seen) -> Result<(), String>;
}

/// The detente at this path, as it was when the app started: updated, it is another file.
struct Real(PathBuf);

impl Service for Real {
    fn running(&self) -> Option<Version> {
        Version::running()
    }

    fn check(&self) -> Result<Vec<Release>, String> {
        update::check()
    }

    fn install(&self) -> Install {
        Install::of(&self.0)
    }

    fn update(&self, release: &Release) -> Result<PathBuf, String> {
        self.install().update(&self.0, release)
    }

    #[cfg(unix)]
    fn start_after(&self, exe: &Path, folders: &[PathBuf]) -> Result<(), String> {
        update::start_after(exe, folders).map_err(|e| e.to_string())
    }

    #[cfg(not(unix))]
    fn start_after(&self, _: &Path, _: &[PathBuf]) -> Result<(), String> {
        Err("start it again to use it".into())
    }

    fn seen(&self) -> Seen {
        Seen::path().map_or_else(Seen::default, |path| Seen::load(&path))
    }

    fn keep(&self, seen: &Seen) -> Result<(), String> {
        Seen::path().map_or(Ok(()), |path| seen.save(&path))
    }
}

/// What updates the app, and the release it put in place already, to start.
#[derive(Clone)]
pub struct Updates {
    pub service: Arc<dyn Service>,
    installed: Option<(Version, PathBuf)>,
}

impl Global for Updates {}

impl Updates {
    pub fn new(service: Arc<dyn Service>) -> Self {
        Updates {
            service,
            installed: None,
        }
    }
}

impl Default for Updates {
    fn default() -> Self {
        let exe = update::program();
        // Homebrew links to it from its `bin`.
        Updates::new(Arc::new(Real(exe.canonicalize().unwrap_or(exe))))
    }
}

/// Where updating is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Asking GitHub for the releases.
    Checking,
    /// Nothing is newer.
    Latest,
    /// These are newer, newest first.
    Newer(Vec<Release>),
    /// The first of these is put in place.
    Updating(Vec<Release>),
    /// This version is in place, and is used from the next start.
    Installed(Version),
    /// The check failed, or with releases, the update to the first.
    Failed(String, Vec<Release>),
}

/// The open panel.
pub struct UpdatePanel {
    pub step: Step,
    install: Install,
    running: Option<Version>,
    focus: FocusHandle,
    /// What had the keys before, when the panel took them: they go back to it.
    restore: Option<FocusHandle>,
    _task: Task<()>,
}

/// How long after the app starts it first looks, on its own.
const FIRST: Duration = Duration::from_secs(10);
/// How often it sees whether a check is due.
const EVERY: Duration = Duration::from_secs(10 * 60);
/// How long after a check failed it tries again.
const AGAIN: Duration = Duration::from_secs(60 * 60);

/// Looks for a newer release once a day while the app runs, and opens the panel in the window in
/// front when there is one that was not ignored.
pub fn watch(cx: &mut App) {
    cx.default_global::<Updates>();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(FIRST).await;
        loop {
            let wait = look(cx).await;
            cx.background_executor().timer(wait).await;
        }
    })
    .detach();
}

/// Looks if it is time to, and says how long to wait before the next look.
async fn look(cx: &mut AsyncApp) -> Duration {
    let service = cx.update(|cx| {
        let updates = cx.default_global::<Updates>().clone();
        // A build made between releases is its maker's to update.
        let release = updates.service.running().is_some_and(Version::is_release);
        let wanted = crate::settings::settings(cx).update.check;
        (release && wanted && updates.installed.is_none()).then_some(updates.service)
    });
    let Some(service) = service else {
        return EVERY;
    };
    let asking = cx.background_spawn(async move {
        let seen = service.seen();
        if !seen.due(now()) {
            return None;
        }
        Some((service.check(), service.install(), seen))
    });
    let (newer, install, mut seen) = match asking.await {
        None => return EVERY,
        Some((Err(error), ..)) => {
            log::info!("could not look for a newer release: {error}");
            return AGAIN;
        }
        Some((Ok(newer), install, seen)) => (newer, install, seen),
    };
    cx.update(|cx| {
        if newer.first().is_some_and(|r| !seen.ignores(r.version)) {
            let Some(front) = crate::instance::front(cx) else {
                return EVERY;
            };
            let shown = front.handle.update(cx, |_, _, cx| {
                (front.workspace).update(cx, |ws, cx| ws.show_newer(newer, install, cx))
            });
            // Another panel is open: it shows once that is closed.
            if !shown.unwrap_or(false) {
                return EVERY;
            }
        }
        seen.checked = now();
        keep(&seen, cx);
        EVERY
    })
}

fn keep(seen: &Seen, cx: &mut App) {
    if let Err(error) = cx.default_global::<Updates>().service.keep(seen) {
        log::warn!("could not keep when a release was looked for: {error}");
    }
}

/// What the wait for the download of `version` is called.
fn updating(version: Version) -> String {
    format!("Updating to detente {version}...")
}

impl Workspace {
    /// Shows that `newer` are there, without taking the keys from what is being typed, unless
    /// another panel is open; says whether it did.
    fn show_newer(
        &mut self,
        newer: Vec<Release>,
        install: Install,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.updating.is_some() || self.signing_in.is_some() {
            return false;
        }
        self.updating = Some(UpdatePanel {
            step: Step::Newer(newer),
            install,
            running: cx.default_global::<Updates>().service.running(),
            focus: cx.focus_handle(),
            restore: None,
            _task: Task::ready(()),
        });
        cx.notify();
        true
    }

    /// Opens the panel and looks for a newer release, also one that was ignored. Busy already,
    /// it stays.
    pub fn check_for_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let busy = |step: &Step| matches!(step, Step::Checking | Step::Updating(_));
        if self.updating.as_ref().is_some_and(|p| busy(&p.step)) {
            return;
        }
        let restore = match self.updating.take() {
            Some(panel) if panel.focus.is_focused(window) => panel.restore,
            _ => window.focused(cx),
        };
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let updates = cx.default_global::<Updates>().clone();
        let service = updates.service;
        let (step, task) = match updates.installed {
            Some((version, _)) => (Step::Installed(version), Task::ready(())),
            None => {
                let asked = service.clone();
                let checking = cx.background_spawn(async move { asked.check() });
                let task = cx.spawn(async move |this, cx| {
                    let step = match checking.await {
                        Ok(newer) if newer.is_empty() => Step::Latest,
                        Ok(newer) => Step::Newer(newer),
                        Err(error) => Step::Failed(error, Vec::new()),
                    };
                    let _ = this.update(cx, |this, cx| this.update_is(step, cx));
                });
                (Step::Checking, task)
            }
        };
        self.updating = Some(UpdatePanel {
            step,
            install: service.install(),
            running: service.running(),
            focus,
            restore,
            _task: task,
        });
        cx.notify();
    }

    fn update_is(&mut self, step: Step, cx: &mut Context<Self>) {
        if let Some(panel) = self.updating.as_mut() {
            panel.step = step;
            cx.notify();
        }
    }

    /// Puts the newest release found in place of the one running.
    fn start_update(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.updating.as_mut() else {
            return;
        };
        let (Step::Newer(newer) | Step::Failed(_, newer)) = &panel.step else {
            return;
        };
        let Some(release) = newer.first().cloned() else {
            return;
        };
        let newer = newer.clone();
        let service = cx.default_global::<Updates>().service.clone();
        let version = release.version;
        let work = async move { service.update(&release) };
        // Homebrew is not stopped halfway.
        let working = match panel.install {
            Install::Homebrew { .. } => crate::busy::spawn(updating(version), cx, work),
            _ => crate::busy::transfer(updating(version), cx, work),
        };
        panel.step = Step::Updating(newer.clone());
        panel._task = cx.spawn(async move |this, cx| {
            let done = working.await;
            let _ = this.update(cx, |this, cx| {
                let step = match done {
                    Ok(exe) => {
                        cx.default_global::<Updates>().installed = Some((version, exe));
                        Step::Installed(version)
                    }
                    Err(error) if error == CANCELLED => Step::Newer(newer),
                    Err(error) => Step::Failed(error, newer),
                };
                this.update_is(step, cx)
            });
        });
        cx.notify();
    }

    /// Closes the panel, and does not open it again on its own for the release it shows.
    fn ignore_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Step::Newer(newer)) = self.updating.as_ref().map(|p| &p.step)
            && let Some(release) = newer.first()
        {
            let version = release.version.to_string();
            let mut seen = cx.default_global::<Updates>().service.seen();
            seen.ignored = Some(version);
            keep(&seen, cx);
        }
        self.close_update(window, cx);
    }

    /// Closes the panel, unless it is updating.
    pub fn close_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let closes = |panel: &mut UpdatePanel| !matches!(panel.step, Step::Updating(_));
        let Some(panel) = self.updating.take_if(closes) else {
            return;
        };
        if let Some(restore) = &panel.restore {
            window.focus(restore, cx);
        }
        cx.notify();
    }

    /// The panel over the window, when open.
    pub fn render_update(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let panel = self.updating.as_ref()?;
        let theme = cx.theme();
        let (muted, border, danger) = (theme.muted_foreground, theme.border, theme.danger);
        let running = panel
            .running
            .map_or("detente".to_owned(), |v| v.to_string());
        let button = |id: &'static str, label: &'static str| {
            Button::new(id)
                .debug_selector(move || id.into())
                .small()
                .label(label)
        };
        let close = |label: &'static str| {
            button("update-close", label)
                .ghost()
                .on_click(cx.listener(|this, _, window, cx| this.close_update(window, cx)))
        };
        let start = |label: &'static str| {
            button("update-start", label)
                .primary()
                .on_click(cx.listener(|this, _, _, cx| this.start_update(cx)))
        };
        let page = |newer: &[Release]| {
            let url = match newer.first() {
                Some(release) => release.url.clone(),
                None => update::RELEASES_URL.to_owned(),
            };
            button("update-page", "View on GitHub")
                .ghost()
                .on_click(move |_, _, cx| cx.open_url(&url))
        };
        let versions = |latest: Version| {
            let line = |name: &'static str, version: String| {
                h_flex()
                    .gap_2()
                    .child(div().w(px(110.)).text_color(muted).child(name))
                    .child(version)
            };
            v_flex()
                .child(line("Your version", running.clone()))
                .child(line("Latest version", latest.to_string()))
        };
        let notes = |newer: &[Release]| {
            let several = newer.len() > 1;
            let of =
                |(at, release): (usize, &Release)| {
                    let title = format!("detente {}", release.version);
                    let title = div().font_weight(gpui::FontWeight::BOLD).child(title);
                    v_flex().gap_1().children(several.then_some(title)).child(
                        crate::markdown::github(("update-notes", at), &release.notes, &release.url),
                    )
                };
            v_flex()
                .id("update-notes")
                .max_h(px(320.))
                .overflow_y_scroll()
                .gap_3()
                .p_2()
                .text_sm()
                .border_1()
                .border_color(border)
                .rounded_md()
                .children(newer.iter().enumerate().map(of))
        };
        let body = v_flex().gap_3().p_4();
        let body = match &panel.step {
            Step::Checking => body
                .child(
                    h_flex()
                        .gap_2()
                        .text_color(muted)
                        .child(Spinner::new().small())
                        .child("Asking GitHub for the releases..."),
                )
                .child(h_flex().child(close("Cancel"))),
            Step::Latest => body
                .child(format!(
                    "You have detente {running}. There is no newer release."
                ))
                .child(h_flex().child(close("Close"))),
            Step::Newer(newer) => {
                let release = newer.first()?;
                let can = panel.install.updates(release);
                let command = panel.install.command();
                let how = match (&command, can) {
                    (Some(command), true) => Some(format!("Update runs `{command}`.")),
                    (Some(command), false) => Some(format!("To update, run `{command}`.")),
                    (None, true) => None,
                    (None, false) => Some("This release has no build for this machine.".into()),
                };
                let copy = command.filter(|_| !can).map(|command| {
                    button("update-copy", "Copy Command")
                        .primary()
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(command.clone()))
                        })
                });
                body.child(versions(release.version))
                    .child(notes(newer))
                    .children(how.map(|how| div().text_sm().text_color(muted).child(how)))
                    .child(
                        h_flex()
                            .gap_2()
                            .children(can.then(|| start("Update")))
                            .children(copy)
                            .child(button("update-ignore", "Ignore").outline().on_click(
                                cx.listener(|this, _, window, cx| this.ignore_update(window, cx)),
                            ))
                            .child(page(newer))
                            .child(close("Later")),
                    )
            }
            Step::Updating(newer) => {
                let release = newer.first()?;
                let label = updating(release.version);
                let far = crate::busy::progress(&label, cx);
                let text = match far {
                    Some(far) => format!("{label} {far}"),
                    None => label.clone(),
                };
                let cancel = crate::busy::cancel_button("update-cancel", vec![label], cx);
                body.child(versions(release.version)).child(
                    h_flex()
                        .gap_2()
                        .text_color(muted)
                        .child(Spinner::new().small())
                        .child(text)
                        .children(cancel),
                )
            }
            Step::Installed(version) => body
                .child(format!(
                    "detente {version} is installed. Restart detente to use it."
                ))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            button("update-restart", "Restart")
                                .primary()
                                .on_click(|_, _, cx| restart(cx)),
                        )
                        .child(close("Later")),
                ),
            Step::Failed(error, newer) => {
                let again = match newer.is_empty() {
                    false => start("Try Again"),
                    true => button("update-start", "Try Again").primary().on_click(
                        cx.listener(|this, _, window, cx| this.check_for_updates(window, cx)),
                    ),
                };
                body.child(div().text_color(danger).child(error.clone()))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(again)
                            .child(page(newer))
                            .child(close("Close")),
                    )
            }
        };
        let width = px(560.);
        let shown = crate::chrome::panel("update", "Update detente", width, &panel.focus, cx)
            .on_action(cx.listener(|this, _: &Cancel, window, cx| this.close_update(window, cx)))
            .child(body);
        Some(crate::chrome::over_window(shown, width, window))
    }
}

/// Quits, after asking about work that would be lost, and starts the release put in place on
/// the repositories the windows show.
fn restart(cx: &mut App) {
    crate::guard::quit_then(cx, |cx| {
        let updates = cx.default_global::<Updates>().clone();
        if let Some((_, exe)) = updates.installed {
            let mut folders: Vec<PathBuf> = Vec::new();
            for workspace in crate::instance::workspaces(cx) {
                let root = workspace.read(cx).repository().map(Path::to_owned);
                folders.extend(root.filter(|root| !folders.contains(root)));
            }
            if let Err(error) = updates.service.start_after(&exe, &folders) {
                log::error!("could not start {}: {error}", exe.display());
            }
        }
        cx.quit();
    });
}
