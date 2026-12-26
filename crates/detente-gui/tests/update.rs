//! Updating detente from the window (WORKSP-16), in gpui's headless test platform.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use detente_core::settings::Settings;
use detente_core::update::{Asset, Install, Release, Seen, Version};
use detente_core::wait::CANCELLED;
use detente_gui::update::{Service, Step, Updates};
use detente_gui::workspace::Workspace;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

/// GitHub and the files, answering what the test has put here.
struct Fake {
    running: &'static str,
    newer: Mutex<Result<Vec<Release>, String>>,
    install: Install,
    updated: Mutex<Result<PathBuf, String>>,
    started: Mutex<Vec<(PathBuf, Vec<PathBuf>)>>,
    seen: Mutex<Seen>,
    checks: Mutex<u32>,
}

impl Default for Fake {
    fn default() -> Self {
        Fake {
            running: "0.12.1",
            newer: Mutex::new(Ok(Vec::new())),
            install: Install::App("/Applications/Detente.app".into()),
            updated: Mutex::new(Ok("/new/detente".into())),
            started: Mutex::default(),
            seen: Mutex::default(),
            checks: Mutex::default(),
        }
    }
}

impl Service for Fake {
    fn running(&self) -> Option<Version> {
        Version::parse(self.running)
    }

    fn check(&self) -> Result<Vec<Release>, String> {
        *self.checks.lock().unwrap() += 1;
        self.newer.lock().unwrap().clone()
    }

    fn install(&self) -> Install {
        self.install.clone()
    }

    fn update(&self, release: &Release) -> Result<PathBuf, String> {
        assert_eq!(release.version, version("0.13.0"));
        self.updated.lock().unwrap().clone()
    }

    fn start_after(&self, exe: &Path, folders: &[PathBuf]) -> Result<(), String> {
        let started = (exe.to_owned(), folders.to_vec());
        self.started.lock().unwrap().push(started);
        Ok(())
    }

    fn seen(&self) -> Seen {
        self.seen.lock().unwrap().clone()
    }

    fn keep(&self, seen: &Seen) -> Result<(), String> {
        *self.seen.lock().unwrap() = seen.clone();
        Ok(())
    }
}

fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}

fn release(text: &str) -> Release {
    Release {
        version: version(text),
        notes: format!("- what {text} changed"),
        url: format!("https://github.com/jaemk/detente/releases/tag/v{text}"),
        assets: vec![Asset {
            name: format!("Detente-v{text}.zip"),
            url: String::new(),
            sha256: None,
        }],
    }
}

/// Releases 0.13.0 and 0.12.2.
fn two() -> Mutex<Result<Vec<Release>, String>> {
    Mutex::new(Ok(vec![release("0.13.0"), release("0.12.2")]))
}

fn window<'a>(
    fake: &Arc<Fake>,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        detente_gui::init(cx);
        cx.set_global(Updates::new(fake.clone()));
    });
    let opening =
        cx.update(|cx| cx.spawn(async move |cx| detente_gui::instance::new_window(cx).await));
    let window = cx.foreground_executor().block_test(opening).unwrap();
    let vcx = VisualTestContext::from_window(window.handle, cx).into_mut();
    vcx.run_until_parked();
    (window.workspace, vcx)
}

fn step(ws: &Entity<Workspace>, vcx: &mut VisualTestContext) -> Option<Step> {
    vcx.run_until_parked();
    vcx.update(|_, cx| Some(ws.read(cx).updating.as_ref()?.step.clone()))
}

fn pass(vcx: &mut VisualTestContext, secs: u64) {
    vcx.executor().advance_clock(Duration::from_secs(secs));
    vcx.run_until_parked();
}

fn click(vcx: &mut VisualTestContext, id: &'static str) {
    vcx.run_until_parked();
    let at = vcx.debug_bounds(id).unwrap_or_else(|| panic!("no {id}"));
    vcx.simulate_click(at.center(), Modifiers::default());
    vcx.run_until_parked();
}

#[gpui::test]
fn a_newer_release_is_installed_and_started(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake {
        newer: two(),
        updated: Mutex::new(Err("the disk is full".into())),
        ..Fake::default()
    });
    let (ws, vcx) = window(&fake, cx);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let init = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&root)
        .status();
    assert!(init.unwrap().success());
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_path(&root, window, cx)));
    vcx.run_until_parked();
    vcx.dispatch_action(detente_gui::CheckForUpdates);
    let newer = fake.newer.lock().unwrap().clone().unwrap();
    assert_eq!(step(&ws, vcx), Some(Step::Newer(newer.clone())));
    click(vcx, "update-page");
    assert_eq!(vcx.opened_url(), Some(newer[0].url.clone()));

    click(vcx, "update-start");
    let failed = Step::Failed("the disk is full".into(), newer.clone());
    assert_eq!(step(&ws, vcx), Some(failed));
    // Cancelled, it is offered again.
    *fake.updated.lock().unwrap() = Err(CANCELLED.into());
    click(vcx, "update-start");
    assert_eq!(step(&ws, vcx), Some(Step::Newer(newer)));

    *fake.updated.lock().unwrap() = Ok("/new/detente".into());
    click(vcx, "update-start");
    let installed = Some(Step::Installed(version("0.13.0")));
    assert_eq!(step(&ws, vcx), installed);
    // Asked for again, it is there to start, not to install once more.
    click(vcx, "update-close");
    assert_eq!(step(&ws, vcx), None);
    vcx.dispatch_action(detente_gui::CheckForUpdates);
    assert_eq!(step(&ws, vcx), installed);
    assert_eq!(*fake.checks.lock().unwrap(), 1);

    click(vcx, "update-restart");
    let started = fake.started.lock().unwrap().clone();
    assert_eq!(started, [(PathBuf::from("/new/detente"), vec![root])]);
}

#[gpui::test]
fn nothing_newer_and_a_failed_check_are_said(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::default());
    let (ws, vcx) = window(&fake, cx);
    vcx.dispatch_action(detente_gui::CheckForUpdates);
    assert_eq!(step(&ws, vcx), Some(Step::Latest));
    vcx.simulate_keystrokes("escape");
    assert_eq!(step(&ws, vcx), None);

    *fake.newer.lock().unwrap() = Err("could not reach GitHub".into());
    vcx.dispatch_action(detente_gui::CheckForUpdates);
    let failed = Step::Failed("could not reach GitHub".into(), Vec::new());
    assert_eq!(step(&ws, vcx), Some(failed));
    *fake.newer.lock().unwrap() = Ok(Vec::new());
    click(vcx, "update-start");
    assert_eq!(step(&ws, vcx), Some(Step::Latest));
}

#[gpui::test]
fn the_daily_check_shows_a_release_until_it_is_ignored(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake {
        newer: two(),
        ..Fake::default()
    });
    let (ws, vcx) = window(&fake, cx);
    vcx.update(|_, cx| detente_gui::update::watch(cx));
    assert_eq!(step(&ws, vcx), None);
    let keys = vcx.update(|window, cx| window.focused(cx));
    pass(vcx, 10);
    assert!(matches!(step(&ws, vcx), Some(Step::Newer(_))));
    // What was being typed goes on.
    assert_eq!(vcx.update(|window, cx| window.focused(cx)), keys);
    assert!(fake.seen().checked > 0);

    // Later, or Escape without a click on it first, closes it until the next check.
    for escape in [false, true] {
        match escape {
            true => vcx.simulate_keystrokes("escape"),
            false => click(vcx, "update-close"),
        }
        assert_eq!((step(&ws, vcx), fake.seen().ignored), (None, None));
        fake.seen.lock().unwrap().checked = 0;
        pass(vcx, 20 * 60);
        assert!(matches!(step(&ws, vcx), Some(Step::Newer(_))));
    }
    assert_eq!(*fake.checks.lock().unwrap(), 3);

    click(vcx, "update-ignore");
    assert_eq!(step(&ws, vcx), None);
    assert_eq!(fake.seen().ignored.as_deref(), Some("0.13.0"));
    // Checked today already.
    pass(vcx, 20 * 60);
    assert_eq!(*fake.checks.lock().unwrap(), 3);
    // A day later it is found again, and stays ignored.
    fake.seen.lock().unwrap().checked = 0;
    pass(vcx, 20 * 60);
    assert_eq!(*fake.checks.lock().unwrap(), 4);
    assert_eq!(step(&ws, vcx), None);
    // Asked for, it shows.
    vcx.dispatch_action(detente_gui::CheckForUpdates);
    assert!(matches!(step(&ws, vcx), Some(Step::Newer(_))));
}

#[gpui::test]
fn a_failed_daily_check_says_nothing_and_is_made_again(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake {
        newer: Mutex::new(Err("could not reach GitHub".into())),
        ..Fake::default()
    });
    let (ws, vcx) = window(&fake, cx);
    vcx.update(|_, cx| detente_gui::update::watch(cx));
    pass(vcx, 10);
    assert_eq!((step(&ws, vcx), fake.seen().checked), (None, 0));
    pass(vcx, 30 * 60);
    assert_eq!(*fake.checks.lock().unwrap(), 1);
    pass(vcx, 30 * 60);
    assert_eq!(*fake.checks.lock().unwrap(), 2);
}

#[gpui::test]
fn no_daily_check_when_turned_off_or_for_a_build_between_releases(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake {
        newer: two(),
        ..Fake::default()
    });
    let (ws, vcx) = window(&fake, cx);
    vcx.update(|_, cx| {
        let off = Settings::parse("[update]\ncheck = false").unwrap();
        detente_gui::settings::set(off, cx);
        detente_gui::update::watch(cx);
    });
    pass(vcx, 60 * 60);
    assert_eq!(step(&ws, vcx), None);
    vcx.update(|_, cx| {
        detente_gui::settings::set(Settings::default(), cx);
        cx.set_global(Updates::new(Arc::new(Fake {
            running: "0.12.2-dev",
            newer: two(),
            ..Fake::default()
        })));
    });
    pass(vcx, 60 * 60);
    assert_eq!(step(&ws, vcx), None);
}

#[gpui::test]
fn an_install_from_cargo_shows_its_command(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake {
        newer: two(),
        install: Install::Cargo,
        ..Fake::default()
    });
    let (ws, vcx) = window(&fake, cx);
    vcx.dispatch_action(detente_gui::CheckForUpdates);
    assert!(matches!(step(&ws, vcx), Some(Step::Newer(_))));
    assert!(vcx.debug_bounds("update-start").is_none());
    click(vcx, "update-copy");
    let copied = vcx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("cargo install detente --locked"));
}
