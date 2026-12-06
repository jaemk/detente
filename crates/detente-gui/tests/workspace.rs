//! Commands executed against workspace windows in gpui's headless test platform (ARCH-6,
//! WORKSP-1, WORKSP-3, WORKSP-4).

// Drawn byte ranges are compared as lists of ranges.
#![allow(clippy::single_range_in_vec_init)]

use std::path::{Path, PathBuf};
use std::process::Command as Std;

use detente_core::command::{Command, Lines, Outcome, Request, Style, Target};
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
    Ok(Outcome::Opened {
        window,
        view,
        highlight: None,
    })
}

fn highlighted(window: u64, view: u64, highlight: u64) -> Result<Outcome, String> {
    Ok(Outcome::Opened {
        window,
        view,
        highlight: Some(highlight),
    })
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
        highlighted(1, 1, 1)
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

fn lines(start: usize, end: usize) -> Lines {
    Lines { start, end }
}

/// A highlight as `(id, path, lines, style)`.
type Mark = (u64, PathBuf, Lines, Style);

/// The highlights of view `view` in the first window, and the byte ranges drawn.
fn highlights(cx: &mut TestAppContext, view: u64) -> (Vec<Mark>, Vec<std::ops::Range<usize>>) {
    cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        let code = window.workspace.read(cx).view(view).unwrap().read(cx);
        let list = code
            .highlights
            .iter()
            .map(|h| (h.id, h.path.clone(), h.lines, h.style))
            .collect();
        (list, code.decorated(cx))
    })
}

#[gpui::test]
fn opening_at_lines_moves_the_focus_highlight(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    // a.rs is "one\ntwo\nthree\nfour\n".
    let first = run(
        cx,
        Target::Focused,
        open(d, "a.rs", None, Some(lines(2, 3))),
    );
    assert_eq!(first, highlighted(1, 1, 1));
    assert_eq!(
        highlights(cx, 1),
        (
            vec![(1, "a.rs".into(), lines(2, 3), Style::Focus)],
            vec![4..13]
        )
    );
    let again = run(
        cx,
        Target::Focused,
        open(d, "a.rs", None, Some(lines(4, 4))),
    );
    assert_eq!(again, highlighted(1, 1, 2));
    assert_eq!(
        highlights(cx, 1),
        (
            vec![(2, "a.rs".into(), lines(4, 4), Style::Focus)],
            vec![14..18]
        ),
        "the earlier open's highlight is replaced"
    );
}

#[gpui::test]
fn highlights_are_added_and_cleared(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let highlight = |view, start, end, style| Command::Highlight {
        view,
        lines: lines(start, end),
        style,
    };
    let clear = |view, highlight| Command::Clear { view, highlight };
    assert_eq!(
        run(cx, Target::Focused, highlight(1, 1, 1, Style::Info)),
        Err("no window is open".into())
    );
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();

    let added = |id| Ok(Outcome::Highlighted { highlight: id });
    assert_eq!(
        run(cx, Target::Focused, highlight(1, 1, 1, Style::Warning)),
        added(1)
    );
    assert_eq!(
        run(cx, Target::Window(1), highlight(1, 3, 3, Style::Error)),
        added(2)
    );
    assert_eq!(
        run(cx, Target::Focused, highlight(2, 1, 1, Style::Added)),
        added(3)
    );
    assert_eq!(
        run(cx, Target::Focused, highlight(2, 5, 6, Style::Info)),
        Err("lines 5-6 are not in the file".into())
    );
    assert_eq!(
        run(cx, Target::Focused, highlight(9, 1, 1, Style::Info)),
        Err("no view 9".into())
    );
    assert_eq!(highlights(cx, 1).1, vec![0..3, 8..13]);

    let cleared = |count| Ok(Outcome::Cleared { count });
    assert_eq!(run(cx, Target::Focused, clear(None, Some(2))), cleared(1));
    assert_eq!(highlights(cx, 1).1, vec![0..3]);
    assert_eq!(run(cx, Target::Focused, clear(Some(2), None)), cleared(1));
    assert!(highlights(cx, 2).0.is_empty());
    run(cx, Target::Focused, highlight(2, 1, 1, Style::Removed)).unwrap();
    assert_eq!(run(cx, Target::Focused, clear(None, None)), cleared(2));
    assert_eq!(highlights(cx, 1), (Vec::new(), Vec::new()));
}

#[gpui::test]
fn highlights_follow_their_file(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(
        cx,
        Target::Focused,
        Command::Highlight {
            view: 1,
            lines: lines(1, 1),
            style: Style::Focus,
        },
    )
    .unwrap();
    let view = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        (
            window.handle,
            window.workspace.read(cx).view(1).unwrap().clone(),
        )
    });
    let (handle, view) = view;
    let go = |path: &str| detente_core::navigate::Location {
        path: path.into(),
        line: 0,
        column: 0,
    };
    cx.update(|cx| {
        handle
            .update(cx, |_, window, cx| {
                view.update(cx, |code, cx| code.navigate(go("b.rs"), window, cx))
            })
            .unwrap()
    });
    assert!(highlights(cx, 1).1.is_empty(), "b.rs has no highlights");
    cx.update(|cx| {
        handle
            .update(cx, |_, window, cx| {
                view.update(cx, |code, cx| code.go_back(window, cx))
            })
            .unwrap()
    });
    assert_eq!(
        highlights(cx, 1).1,
        vec![0..3],
        "back on a.rs, its highlight returns"
    );
}
