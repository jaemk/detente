//! Starting an agent from a window (AGENT-11), and going on in the user's editor or a terminal
//! (WORKSP-19).

use std::path::Path;
use std::process::Command as Std;
use std::sync::{Arc, Mutex};

use detente_core::command::{Command, Outcome, Request, Target};
use detente_gui::StartAgent;
use detente_gui::instance::{self, Instance};
use detente_gui::start_agent::Terminal;
use detente_gui::workspace::{Link, Workspace};
use detente_gui::your_editor::Editors;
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

/// Sets the settings to `text`.
fn set(cx: &mut TestAppContext, text: &str) {
    let settings = detente_core::settings::Settings::parse(text).unwrap();
    cx.update(|cx| detente_gui::settings::set(settings, cx));
}

#[gpui::test]
fn the_shown_file_opens_in_the_users_editor_at_the_cursor(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let opened = terminals(cx, None);
    let run_in = Arc::new(Mutex::new(Vec::new()));
    let record = run_in.clone();
    cx.update(|cx| {
        cx.set_global(Editors(Arc::new(move |dir: &Path, command: &str| {
            let mut run_in = record.lock().unwrap();
            run_in.push((dir.to_path_buf(), command.to_owned()));
            match run_in.len() {
                3 => Err("could not open the editor: gone".into()),
                _ => Ok(()),
            }
        })));
    });
    let dir = repo();
    let root = dir.path().canonicalize().unwrap();
    std::fs::write(root.join("a.rs"), "one\ntwo\n").unwrap();
    set(cx, "editor = \"code\"");
    let at_two = Command::Open {
        repo: root.clone(),
        path: "a.rs".into(),
        rev: None,
        lines: Some(detente_core::command::Lines { start: 2, end: 2 }),
        pane: None,
    };
    run(cx, None, Target::New, at_two).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let ws = w.workspace.clone();
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let edit = |vcx: &mut VisualTestContext| {
        vcx.dispatch_action(detente_gui::OpenInEditor);
        vcx.run_until_parked();
        vcx.update(|_, cx| ws.update(cx, |ws, _| ws.notice.take()))
    };
    assert_eq!(edit(vcx), None);
    let file = root.join("a.rs").display().to_string();
    let command = format!("code -g '{file}:2'");
    assert_eq!(*run_in.lock().unwrap(), [(root.clone(), command)]);

    // It has what was saved, which is said.
    let code = vcx.update(|_, cx| ws.read(cx).active_view().unwrap().code().unwrap().clone());
    vcx.update(|window, cx| {
        code.update(cx, |code, cx| {
            let editor = code.editor.clone();
            editor.update(cx, |editor, cx| editor.insert("x", window, cx));
        })
    });
    let said = "opened as it was saved, without the edits made here";
    assert_eq!(edit(vcx).as_deref(), Some(said));
    let said = "could not open the editor: gone";
    assert_eq!(edit(vcx).as_deref(), Some(said));
    assert!(opened.lock().unwrap().is_empty());

    // One without a window runs in the terminal of the settings.
    set(cx, "editor = \"nvim\"\n[agent]\nterminal = \"kitty\"");
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    edit(vcx);
    let [terminal, script] = opened.lock().unwrap()[0].clone();
    assert_eq!(terminal, "kitty");
    assert!(script.contains("nvim +2"), "{script}");
    assert_eq!(run_in.lock().unwrap().len(), 3);

    // A file that is not there any more has no other editor.
    std::fs::remove_file(root.join("a.rs")).unwrap();
    assert_eq!(edit(vcx).as_deref(), Some("a.rs is not in the work tree"));
}

#[gpui::test]
fn a_terminal_opens_at_the_repository_or_a_folder(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let opened = terminals(cx, None);
    let dir = repo();
    let folder = dir.path().join("src");
    std::fs::create_dir(&folder).unwrap();
    run(cx, None, Target::New, open(dir.path())).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.dispatch_action(detente_gui::OpenTerminal);
    vcx.dispatch_action(detente_gui::TerminalAt {
        path: folder.clone(),
    });
    vcx.run_until_parked();
    let opened = opened.lock().unwrap();
    let scripts: Vec<&str> = opened.iter().map(|[_, script]| script.as_str()).collect();
    let root = detente_core::git::Repo::discover(dir.path()).unwrap();
    let at = |dir: &Path| detente_core::terminal::shell(dir);
    assert_eq!(scripts, [at(root.root()), at(&folder)]);
}
