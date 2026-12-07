//! The settings file and what it turns on and off (WORKSP-7, WORKSP-11, WORKSP-12).

use std::path::Path;
use std::process::Command as Std;
use std::time::{Duration, SystemTime};

use detente_core::command::{Command, Outcome, Request, Target};
use detente_core::settings::{Settings, ThemeChoice};
use detente_gui::{instance, settings};
use gpui::TestAppContext;
use gpui::component::theme::{Theme, ThemeMode};

fn run(cx: &mut TestAppContext, target: Target, command: Command) -> Result<Outcome, String> {
    let request = Request {
        id: 1,
        target,
        session: None,
        command,
    };
    let result = cx.update(|cx| instance::execute(request, cx));
    cx.run_until_parked();
    result
}

fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let ok = Std::new("git")
        .args(["init", "-q"])
        .current_dir(dir.path())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap()
        .success();
    assert!(ok);
    std::fs::write(dir.path().join("a.rs"), "a\n").unwrap();
    dir
}

/// Writes `text` to `path`, dated `seconds` past the epoch so each write reads as a change.
fn write(path: &Path, text: &str, seconds: u64) {
    std::fs::write(path, text).unwrap();
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
        .unwrap();
}

fn mode(cx: &mut TestAppContext) -> ThemeMode {
    cx.update(|cx| Theme::global(cx).mode)
}

#[gpui::test]
fn raise_asks_for_attention_when_the_settings_turn_it_off(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    assert_eq!(
        run(cx, Target::Focused, Command::Raise),
        Err("no window is open".into())
    );
    let dir = repo();
    let open = Command::Open {
        repo: dir.path().to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, Target::Focused, open).unwrap();
    assert_eq!(
        run(cx, Target::Window(1), Command::Raise),
        Ok(Outcome::Raised {
            window: 1,
            raised: true
        })
    );
    cx.update(|cx| {
        settings::set(
            Settings {
                raise: false,
                ..Settings::default()
            },
            cx,
        )
    });
    assert_eq!(
        run(cx, Target::Window(1), Command::Raise),
        Ok(Outcome::Raised {
            window: 1,
            raised: false
        })
    );
}

#[gpui::test]
fn the_settings_file_is_read_again_when_it_changes(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    cx.update(|cx| settings::load(path.clone(), cx));
    assert_eq!(
        cx.update(|cx| settings::settings(cx)),
        Settings::default(),
        "no file is the defaults"
    );
    assert_eq!(mode(cx), ThemeMode::Light);

    write(&path, "theme = \"dark\"\nraise = false\n", 1000);
    assert!(cx.update(settings::reload));
    let read = cx.update(|cx| settings::settings(cx));
    assert_eq!((read.theme, read.raise), (ThemeChoice::Dark, false));
    assert_eq!(mode(cx), ThemeMode::Dark);
    assert!(
        !cx.update(settings::reload),
        "an unchanged file is not read"
    );

    write(&path, "theme = \"purple\"\n", 2000);
    assert!(cx.update(settings::reload));
    let error = cx.update(|cx| cx.global::<settings::AppSettings>().error.clone());
    assert!(error.unwrap().contains("purple"));
    assert_eq!(
        cx.update(|cx| settings::settings(cx)).theme,
        ThemeChoice::Dark,
        "a bad file keeps the settings in effect"
    );

    write(&path, "theme = \"light\"\n", 3000);
    assert!(cx.update(settings::reload));
    assert!(cx.update(|cx| cx.global::<settings::AppSettings>().error.is_none()));
    assert_eq!(mode(cx), ThemeMode::Light);
}
