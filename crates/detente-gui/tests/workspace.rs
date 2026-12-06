//! Commands executed against workspace windows in gpui's headless test platform (ARCH-6,
//! WORKSP-1, WORKSP-3).

use std::path::{Path, PathBuf};
use std::process::Command as Std;

use detente_core::command::{Command, Lines, Outcome, Request, Target};
use detente_gui::instance::{self, Instance};
use gpui::TestAppContext;

fn git(dir: &Path, args: &[&str]) {
    let ok = Std::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "init.defaultBranch=main"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

/// A repository with `a.rs` (changed in the work tree) and `b.rs`.
fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    std::fs::write(d.join("a.rs"), "one\ntwo\nthree\n").unwrap();
    std::fs::write(d.join("b.rs"), "b\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    std::fs::write(d.join("a.rs"), "one\ntwo\nthree\nfour\n").unwrap();
    dir
}

fn open(repo: &Path, path: impl Into<PathBuf>, rev: Option<&str>, lines: Option<Lines>) -> Command {
    Command::Open {
        repo: repo.to_path_buf(),
        path: path.into(),
        rev: rev.map(str::to_owned),
        lines,
    }
}

fn run(cx: &mut TestAppContext, target: Target, command: Command) -> Result<Outcome, String> {
    let request = Request {
        id: 1,
        target,
        command,
    };
    let result = cx.update(|cx| instance::execute(request, cx));
    cx.run_until_parked();
    result
}

fn opened(window: u64, view: u64) -> Result<Outcome, String> {
    Ok(Outcome::Opened { window, view })
}

/// A tab as `(view id, path, rev, line)`.
type Tab = (u64, PathBuf, Option<String>, usize);

/// Each window's tabs, and the shown tab.
fn tabs(cx: &mut TestAppContext) -> Vec<(Vec<Tab>, usize)> {
    cx.update(|cx| {
        let windows = cx
            .try_global::<Instance>()
            .map(|i| i.windows.clone())
            .unwrap_or_default();
        windows
            .iter()
            .map(|w| {
                let ws = w.workspace.read(cx);
                let tabs = ws
                    .tabs
                    .iter()
                    .map(|t| {
                        let v = t.view.read(cx);
                        (
                            t.id,
                            v.location.path.clone(),
                            v.rev.clone(),
                            v.location.line,
                        )
                    })
                    .collect();
                (tabs, ws.active)
            })
            .collect()
    })
}

#[gpui::test]
fn open_fills_tabs_in_the_focused_window(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let pong = run(cx, Target::Focused, Command::Ping);
    assert!(matches!(pong, Ok(Outcome::Pong { .. })));

    let lines = Some(Lines { start: 2, end: 3 });
    assert_eq!(
        run(cx, Target::Focused, open(d, "a.rs", None, lines)),
        opened(1, 1)
    );
    assert_eq!(
        run(cx, Target::Focused, open(d, d.join("b.rs"), None, None)),
        opened(1, 2),
        "absolute paths are taken relative to the repository"
    );
    assert_eq!(
        run(cx, Target::Focused, open(d, "a.rs", Some("HEAD"), None)),
        opened(1, 3),
        "another revision is another tab"
    );
    assert_eq!(
        run(cx, Target::Window(1), open(d, "a.rs", None, None)),
        opened(1, 1),
        "the tab showing a file is reused"
    );
    let a = || PathBuf::from("a.rs");
    assert_eq!(
        tabs(cx),
        [(
            vec![
                (1, a(), None, 0),
                (2, "b.rs".into(), None, 0),
                (3, a(), Some("HEAD".into()), 0),
            ],
            0
        )]
    );
}

#[gpui::test]
fn new_windows_and_window_ids(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    assert_eq!(
        run(cx, Target::New, open(d, "a.rs", None, None)),
        opened(1, 1)
    );
    assert_eq!(
        run(cx, Target::New, open(d, "b.rs", None, None)),
        opened(2, 1)
    );
    assert_eq!(
        run(cx, Target::Window(1), open(d, "b.rs", None, None)),
        opened(1, 2)
    );
    assert_eq!(
        run(cx, Target::Window(9), open(d, "b.rs", None, None)),
        Err("no window 9".into())
    );
    assert_eq!(tabs(cx).len(), 2);
}

#[gpui::test]
fn bad_paths_are_refused(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let missing = run(cx, Target::Focused, open(d, "nope.rs", None, None)).unwrap_err();
    assert!(missing.starts_with("nope.rs: "), "{missing}");
    let elsewhere = tempfile::tempdir().unwrap();
    let outside = run(
        cx,
        Target::Focused,
        open(d, elsewhere.path().join("x"), None, None),
    );
    assert!(outside.unwrap_err().contains("is not in"));
    assert!(tabs(cx).is_empty(), "no window opens for a refused command");
}

#[gpui::test]
fn lines_move_the_cursor(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(
        cx,
        Target::Focused,
        open(d, "a.rs", None, Some(Lines { start: 3, end: 3 })),
    )
    .unwrap();
    assert_eq!(tabs(cx)[0].0[0].3, 2);
}
