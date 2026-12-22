//! Starting an agent from a window (AGENT-11).

use std::path::Path;
use std::process::Command as Std;
use std::sync::{Arc, Mutex};

use detente_core::command::{Command, Outcome, Request, Target};
use detente_gui::StartAgent;
use detente_gui::instance::{self, Instance};
use detente_gui::start_agent::Terminal;
use detente_gui::workspace::{Link, Workspace};
use gpui::{Entity, TestAppContext, VisualTestContext};

fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.rs"), "one\n").unwrap();
    for args in [&["init", "-q"][..], &["add", "."]] {
        let done = Std::new("git")
            .args(args)
            .current_dir(dir.path())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(done.success());
    }
    dir
}

/// Runs `command` as named session `session`'s, on connection `connection`.
fn run(
    cx: &mut TestAppContext,
    session: Option<(&str, bool)>,
    target: Target,
    command: Command,
) -> Result<Outcome, String> {
    let request = Request {
        id: 1,
        target,
        session: session.map(|(name, _)| name.to_owned()),
        named: session.is_some_and(|(_, named)| named),
        command,
    };
    let running =
        cx.update(|cx| cx.spawn(async move |cx| instance::run(Some(1), request, cx).await));
    let done = cx.foreground_executor().block_test(running);
    cx.run_until_parked();
    done
}

fn open(repo: &Path) -> Command {
    Command::Open {
        repo: repo.to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    }
}

/// Every terminal opened: its setting and script. Opening one fails with `error`, if any.
fn terminals(cx: &mut TestAppContext, error: Option<&'static str>) -> Arc<Mutex<Vec<[String; 2]>>> {
    let opened = Arc::new(Mutex::new(Vec::new()));
    let record = opened.clone();
    cx.update(|cx| {
        cx.set_global(Terminal(Arc::new(move |terminal, script| {
            record
                .lock()
                .unwrap()
                .push([terminal.into(), script.into()]);
            error.map_or(Ok(()), |error| Err(error.into()))
        })));
    });
    opened
}

fn start(cx: &mut TestAppContext, window: usize) -> Entity<Workspace> {
    let w = cx.update(|cx| cx.global::<Instance>().windows[window].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    vcx.dispatch_action(StartAgent);
    vcx.run_until_parked();
    w.workspace
}

fn held(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> Option<(String, Link)> {
    cx.update(|cx| {
        let session = ws.read(cx).session.clone()?;
        Some((session.label, session.link))
    })
}

#[gpui::test]
fn an_agent_is_started_in_a_terminal_with_the_window_as_its_own(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let opened = terminals(cx, None);
    cx.update(|cx| {
        let agent = "[agent]\ncommand = \"codex --full\"\nterminal = \"kitty\"\n";
        let settings = detente_core::settings::Settings::parse(agent).unwrap();
        detente_gui::settings::set(settings, cx);
    });
    let dir = repo();
    let name = dir
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_string();
    run(cx, None, Target::New, open(dir.path())).unwrap();

    let ws = start(cx, 0);
    assert_eq!(held(cx, &ws), Some((name.clone(), Link::Named)));
    let script = opened.lock().unwrap()[0].clone();
    assert_eq!(script[0], "kitty");
    assert!(script[1].contains(&format!("DETENTE_SESSION='{name}'")));
    assert!(script[1].contains("-ic 'codex --full'"), "{}", script[1]);
    assert!(script[1].contains(&dir.path().to_string_lossy().to_string()));

    // The agent finds the window by the session's name.
    let find = Command::SessionWindow { name: name.clone() };
    let id = cx.update(|cx| ws.read(cx).id);
    assert_eq!(
        run(cx, Some((&name, true)), Target::Focused, find),
        Ok(Outcome::Session { window: Some(id) })
    );

    // Started again, under the same name; in another window, under one of its own.
    start(cx, 0);
    assert_eq!(held(cx, &ws), Some((name.clone(), Link::Named)));
    run(cx, None, Target::New, open(dir.path())).unwrap();
    let other = start(cx, 1);
    assert_eq!(held(cx, &other), Some((format!("{name} 2"), Link::Named)));
    assert_eq!(opened.lock().unwrap().len(), 3);
}

#[gpui::test]
fn a_window_an_agent_has_is_not_given_to_another(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let opened = terminals(cx, None);
    let dir = repo();
    run(cx, Some(("busy", false)), Target::New, open(dir.path())).unwrap();
    let ws = start(cx, 0);
    let notice = cx.update(|cx| ws.read(cx).notice.clone());
    assert_eq!(
        notice.as_deref(),
        Some("agent session \"busy\" has this window")
    );
    assert!(opened.lock().unwrap().is_empty());
}

#[gpui::test]
fn a_terminal_that_does_not_open_leaves_the_window_as_it_was(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    terminals(cx, Some("no terminal was found"));
    let dir = repo();
    run(cx, None, Target::New, open(dir.path())).unwrap();
    let ws = start(cx, 0);
    let notice = cx.update(|cx| ws.read(cx).notice.clone());
    assert_eq!(notice.as_deref(), Some("no terminal was found"));
    assert_eq!(held(cx, &ws), None);
}
