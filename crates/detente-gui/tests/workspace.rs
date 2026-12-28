//! Commands executed against workspace windows in gpui's headless test platform (ARCH-6,
//! WORKSP-1 to WORKSP-4).

// Drawn byte ranges are compared as lists of ranges.
#![allow(clippy::single_range_in_vec_init)]

use std::path::{Path, PathBuf};
use std::process::Command as Std;

use detente_core::command::{
    Columns, Command, Direction, Highlighted, Layout, Lines, Outcome, Owner, Pane, Request, Split,
    Style, Target, ViewInfo,
};
use detente_core::recent::SavedNode;
use detente_gui::code::CodeView;
use detente_gui::instance::{self, Instance};
use detente_gui::workspace::{Link, View, Workspace};
use gpui::{Entity, TestAppContext, VisualTestContext};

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
        pane: None,
    }
}

fn run(cx: &mut TestAppContext, target: Target, command: Command) -> Result<Outcome, String> {
    run_for(None, cx, target, command)
}

/// Runs `command` as [`run`] does, sent by agent session `session` when given.
fn run_for(
    session: Option<&str>,
    cx: &mut TestAppContext,
    target: Target,
    command: Command,
) -> Result<Outcome, String> {
    let request = Request {
        id: 1,
        target,
        session: session.map(Into::into),
        named: false,
        command,
    };
    let running = cx
        .update(|cx| cx.spawn(async move |cx| detente_gui::instance::run(None, request, cx).await));
    let result = cx.foreground_executor().block_test(running);
    cx.run_until_parked();
    result
}

fn opened(window: u64, view: u64) -> Result<Outcome, String> {
    Ok(Outcome::Opened {
        window,
        view,
        highlight: None,
        held: false,
        edits: Default::default(),
    })
}

fn highlighted(window: u64, view: u64, highlight: u64) -> Result<Outcome, String> {
    Ok(Outcome::Opened {
        window,
        view,
        highlight: Some(highlight),
        held: false,
        edits: Default::default(),
    })
}

/// A tab as `(view id, path, rev, line)`.
type Tab = (u64, PathBuf, Option<String>, usize);

/// Each window's tabs in its first pane, and the shown tab.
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
                let pane = ws.panes()[0];
                let tabs = pane
                    .tabs
                    .iter()
                    .map(|t| {
                        let v = t.view.code().unwrap().read(cx);
                        (
                            t.id,
                            v.location.path.clone(),
                            v.rev.clone(),
                            v.location.line,
                        )
                    })
                    .collect();
                (tabs, pane.active)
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

    // A command refused in a new window leaves none behind, and its id to the next.
    let missing = run(cx, Target::New, open(d, "nope.rs", None, None));
    assert!(missing.is_err());
    let open_windows = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let alive = cx.windows();
            let instance = cx.global::<Instance>();
            instance
                .windows
                .iter()
                .filter(|w| alive.contains(&w.handle))
                .count()
        })
    };
    assert_eq!(open_windows(cx), 2);
    assert_eq!(
        run(cx, Target::New, open(d, "a.rs", None, None)),
        opened(3, 1)
    );
    assert_eq!(open_windows(cx), 3);

    // The focused target is the window focused last, when none is now.
    let first = cx.update(|cx| cx.global::<Instance>().windows[0].handle);
    let vcx = VisualTestContext::from_window(first, cx).into_mut();
    vcx.update(|window, _| window.activate_window());
    vcx.deactivate_window();
    assert_eq!(cx.update(|cx| cx.active_window()), None);
    assert_eq!(
        run(cx, Target::Focused, open(d, "b.rs", None, None)),
        opened(1, 2),
        "its tab of b.rs"
    );

    // A closed window leaves the list (and its views go) without waiting for a command.
    let vcx = VisualTestContext::from_window(first, cx).into_mut();
    vcx.update(|window, _| window.remove_window());
    vcx.run_until_parked();
    assert_eq!(cx.update(|cx| cx.global::<Instance>().windows.len()), 2);
}

#[gpui::test]
fn the_first_window_says_what_went_wrong_before_it(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let why = "could not read the environment of /bin/zsh";
    cx.update(|cx| detente_gui::instance::say_first(Some(why.into()), cx));
    for path in ["a.rs", "b.rs"] {
        run(cx, Target::New, open(dir.path(), path, None, None)).unwrap();
    }
    let said = cx.update(|cx| {
        let windows = &cx.global::<Instance>().windows;
        let notice = |w: &instance::WorkspaceWindow| w.workspace.read(cx).notice.clone();
        windows.iter().map(notice).collect::<Vec<_>>()
    });
    assert_eq!(said, [Some(why.to_owned()), None]);
}

#[gpui::test]
fn window_ids_continue_from_the_last_run(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("window");
    std::fs::write(&file, "41\n").unwrap();
    cx.update(|cx| instance::continue_window_ids(file.clone(), cx));
    assert_eq!(
        run(cx, Target::New, open(dir.path(), "a.rs", None, None)),
        opened(42, 1)
    );
    assert_eq!(detente_core::recent::load_window(&file), 42);
}

#[gpui::test]
fn start_opens_a_repository_as_detente_path_does(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let repo = repo();
    let file = repo.path().join("b.rs");
    let started = run(
        cx,
        Target::Focused,
        Command::Start {
            path: Some(file),
            from: None,
        },
    );
    assert_eq!(started, Ok(Outcome::Starting));
    cx.run_until_parked();
    let shown = tabs(cx);
    assert_eq!(shown.len(), 1, "a window opened");
    let (tabs, active) = &shown[0];
    let tab = tabs.get(*active);
    assert_eq!(tab.map(|t| t.1.clone()), Some(PathBuf::from("b.rs")));
}

#[gpui::test]
fn a_plain_start_opens_the_welcome_page(cx: &mut TestAppContext) {
    use detente_gui::start::RecentFolders;
    cx.update(detente_gui::init);
    let repo = repo();
    cx.update(|cx| {
        cx.set_global(RecentFolders {
            file: None,
            folders: vec![std::fs::canonicalize(repo.path()).unwrap()],
        })
    });
    let start = |cx: &mut TestAppContext, path: Option<PathBuf>| {
        let started = run(cx, Target::Focused, Command::Start { path, from: None });
        assert_eq!(started, Ok(Outcome::Starting));
        cx.run_until_parked();
        cx.update(|cx| cx.global::<Instance>().windows.last().unwrap().clone())
    };
    let notice = |cx: &mut TestAppContext, w: &instance::WorkspaceWindow| {
        cx.update(|cx| w.workspace.read(cx).notice.clone())
    };
    let plain = start(cx, None);
    assert_eq!(notice(cx, &plain), None);

    // A folder outside a repository says so, over the page.
    let outside = tempfile::tempdir().unwrap();
    let refused = start(cx, Some(outside.path().to_path_buf()));
    let why = notice(cx, &refused).expect("why it did not open");
    assert!(why.ends_with(" is not in a git repository"), "{why}");

    let vcx = VisualTestContext::from_window(refused.handle, cx).into_mut();
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("welcome").is_some(), "the page stays");
    let recent = vcx.debug_bounds("recent-0").expect("the recent repository");
    vcx.simulate_click(recent.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    let (tabs, notice) = vcx.update(|_, cx| {
        let ws = refused.workspace.read(cx);
        (ws.panes()[0].tabs.len(), ws.notice.clone())
    });
    assert_eq!((tabs, notice), (1, None), "a click opens it in the window");
}

#[gpui::test]
fn open_path_shows_a_file_or_says_why_not_in_its_window(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let repo = repo();
    let outside = tempfile::tempdir().unwrap();
    // An empty window, as File > New Window makes.
    cx.update(|cx| cx.dispatch_action(&detente_gui::NewWindow));
    cx.run_until_parked();
    let window = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let open_path = |cx: &mut TestAppContext, path: PathBuf| {
        let workspace = window.workspace.clone();
        cx.update(|cx| {
            window
                .handle
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| ws.open_path(&path, window, cx))
                })
                .unwrap()
        });
        cx.run_until_parked();
    };
    open_path(cx, outside.path().to_path_buf());
    let notice = cx.update(|cx| window.workspace.read(cx).notice.clone());
    assert!(
        notice.is_some_and(|n| !n.is_empty()),
        "a folder outside a repository is refused"
    );
    open_path(cx, repo.path().join("b.rs"));
    let shown = tabs(cx);
    assert_eq!(shown.len(), 1, "in the same window");
    let (tabs, active) = &shown[0];
    assert_eq!(
        tabs.get(*active).map(|t| t.1.clone()),
        Some(PathBuf::from("b.rs"))
    );
    let notice = |cx: &mut TestAppContext| cx.update(|cx| window.workspace.read(cx).notice.clone());
    assert_eq!(notice(cx), None, "opening clears what stopped the last one");
    open_path(cx, outside.path().to_path_buf());
    assert!(notice(cx).is_some(), "said over the tabs");
}

#[gpui::test]
fn the_directories_above_a_file_give_way_to_its_name(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let path = format!("{}/its_own_name.rs", ["a_directory"; 12].join("/"));
    std::fs::create_dir_all(dir.path().join(&path).parent().unwrap()).unwrap();
    std::fs::write(dir.path().join(&path), "one\n").unwrap();
    run(cx, Target::Focused, open(dir.path(), &path, None, None)).unwrap();
    let window = cx.update(|cx| cx.global::<Instance>().windows[0].handle);
    let vcx = VisualTestContext::from_window(window, cx).into_mut();
    let mut file = |width: f32| {
        vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(800.)));
        vcx.run_until_parked();
        let dirs = ["crumb-0", "crumb-11"].map(|dir| vcx.debug_bounds(dir));
        (vcx.debug_bounds("breadcrumb-file").unwrap(), dirs)
    };
    let (wide, [first, last]) = file(3000.);
    assert!(first.is_some() && last.is_some());
    let (narrow, [first, last]) = file(800.);
    assert_eq!(wide.size, narrow.size);
    assert!(narrow.right() < gpui::px(800.), "{narrow:?}");
    // Those with no room are left out whole, from the root on.
    assert_eq!(first, None);
    assert!(last.is_some_and(|last| last.right() < narrow.left()));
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
    // A relative path is from the root, and may not climb out of it.
    std::fs::write(elsewhere.path().join("x"), "secret\n").unwrap();
    let name = elsewhere.path().file_name().unwrap().to_string_lossy();
    let climbing = format!("src/../../{name}/x");
    let climbed = run(cx, Target::Focused, open(d, climbing.as_str(), None, None));
    assert!(climbed.unwrap_err().contains("is not in"));
    assert!(tabs(cx).is_empty(), "no window opens for a refused command");
    // Within the root, `.` and `..` are allowed.
    run(cx, Target::Focused, open(d, "./src/../a.rs", None, None)).unwrap();
    let shown = cx.update(|cx| {
        let w = cx.global::<Instance>().windows[0].clone();
        let ws = w.workspace.read(cx);
        ws.views(cx)[0].path.clone()
    });
    assert_eq!(shown, PathBuf::from("a.rs"));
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
        columns: None,
        style,
        path: None,
    };
    let clear = |view, highlight| Command::Clear {
        view,
        highlight,
        owner: None,
    };
    assert_eq!(
        run(cx, Target::Focused, highlight(1, 1, 1, Style::Info)),
        Err("no window is open".into())
    );
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();

    let added = |id| {
        Ok(Outcome::Highlighted {
            highlight: id,
            path: None,
        })
    };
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
        Err("line 5 is not in b.rs, which has 1 line".into())
    );
    assert_eq!(
        run(cx, Target::Focused, highlight(9, 1, 1, Style::Info)),
        Err("no view 9; the window has 1 (a.rs @ work tree), 2 (b.rs @ work tree)".into())
    );
    assert_eq!(highlights(cx, 1).1, vec![0..3, 8..13]);

    // With columns, only those characters of the lines.
    let columns = |start, end| Command::Highlight {
        view: 1,
        lines: lines(3, 3),
        columns: Some(Columns { start, end }),
        style: Style::Info,
        path: None,
    };
    assert_eq!(run(cx, Target::Focused, columns(2, 4)), added(4));
    assert_eq!(highlights(cx, 1).1, vec![0..3, 8..13, 9..11]);
    // Whole lines are banded across the editor; only the columns are filled.
    let (bands, fills) = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        let code = window.workspace.read(cx).view(1).unwrap().read(cx);
        (code.bands(cx), code.fills(cx))
    });
    assert_eq!(bands, vec![0..=0, 2..=2]);
    assert_eq!(fills, vec![9..11]);
    assert_eq!(
        run(cx, Target::Focused, columns(4, 4)),
        Err("columns 4-4 are not a range of characters in lines 3-3".into())
    );
    match run(cx, Target::Focused, Command::ListHighlights) {
        Ok(Outcome::Highlights { highlights, .. }) => {
            let listed: Vec<_> = highlights
                .iter()
                .map(|h| (h.highlight, h.columns))
                .collect();
            let narrowed = Some(Columns { start: 2, end: 4 });
            assert_eq!(listed, vec![(1, None), (2, None), (4, narrowed), (3, None)]);
        }
        other => panic!("{other:?}"),
    }
    let clear_one = clear(None, Some(4));
    assert_eq!(
        run(cx, Target::Focused, clear_one),
        Ok(Outcome::Cleared { count: 1 })
    );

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
fn annotations_are_listed_below_the_editor_and_cleared(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let annotate = |start, end, note: &str, style| Command::Annotate {
        view: 1,
        lines: lines(start, end),
        note: note.into(),
        style,
        path: None,
    };
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let added = |id| {
        Ok(Outcome::Highlighted {
            highlight: id,
            path: None,
        })
    };
    assert_eq!(
        run(cx, Target::Focused, annotate(3, 3, "Third", None)),
        added(1)
    );
    assert_eq!(
        run(cx, Target::Focused, annotate(1, 1, "  ", None)),
        Err("the note is empty".into())
    );
    assert_eq!(
        run(
            cx,
            Target::Focused,
            annotate(1, 2, "First *two*\nlines", Some(Style::Warning))
        ),
        added(2)
    );
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let notes = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let ws = w.workspace.read(cx);
            let code = ws.view(1).unwrap().read(cx);
            code.notes()
                .into_iter()
                .map(|h| (h.lines, h.style, h.note.clone().unwrap()))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        notes(cx),
        vec![
            (lines(1, 2), Style::Warning, "First *two*\nlines".into()),
            (lines(3, 3), Style::Info, "Third".into()),
        ]
    );
    let summaries = cx.update(|cx| {
        let ws = w.workspace.read(cx);
        ws.activity.iter().map(|e| e.summary()).collect::<Vec<_>>()
    });
    assert_eq!(
        summaries,
        [
            "open a.rs",
            "annotate a.rs:3 Third",
            "annotate a.rs:1-2 First two"
        ]
    );
    assert_eq!(
        run(
            cx,
            Target::Focused,
            Command::Clear {
                view: None,
                highlight: Some(2),
                owner: None,
            }
        ),
        Ok(Outcome::Cleared { count: 1 })
    );
    assert_eq!(notes(cx), vec![(lines(3, 3), Style::Info, "Third".into())]);

    // `list_highlights` reads them, by view then id.
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    let highlight = Command::Highlight {
        view: 2,
        lines: lines(1, 1),
        columns: None,
        style: Style::Error,
        path: None,
    };
    assert_eq!(run(cx, Target::Focused, highlight), added(3));
    let listed = |highlight, view, path: &str, at, style, note: Option<&str>| Highlighted {
        highlight,
        view,
        path: path.into(),
        lines: at,
        columns: None,
        style,
        owner: Owner::Agent,
        note: note.map(Into::into),
    };
    assert_eq!(
        run(cx, Target::Focused, Command::ListHighlights),
        Ok(Outcome::Highlights {
            window: 1,
            highlights: vec![
                listed(1, 1, "a.rs", lines(3, 3), Style::Info, Some("Third")),
                listed(3, 2, "b.rs", lines(1, 1), Style::Error, None),
            ],
        })
    );

    // The user highlights the selected lines (the cursor's here), as their own.
    let workspace = cx.update(|cx| cx.global::<Instance>().windows[0].workspace.clone());
    let toggle = |cx: &mut TestAppContext| {
        cx.update(|cx| workspace.update(cx, |ws, cx| ws.toggle_highlight(cx)))
    };
    let highlights =
        |cx: &mut TestAppContext| match run(cx, Target::Focused, Command::ListHighlights) {
            Ok(Outcome::Highlights { highlights, .. }) => highlights,
            other => panic!("{other:?}"),
        };
    assert_eq!(toggle(cx), Ok(Some(4)));
    let mine = Highlighted {
        owner: Owner::User,
        ..listed(4, 2, "b.rs", lines(1, 1), Style::Info, None)
    };
    assert_eq!(highlights(cx).last(), Some(&mine));
    // The activity list has it, as the user's.
    let last = cx.update(|cx| {
        let entry = workspace.read(cx).activity.last().unwrap().clone();
        (entry.owner, entry.summary())
    });
    assert_eq!(last, (Owner::User, "highlight b.rs:1".into()));
    // The gutter labels the agent's with its id and the user's with a dot.
    let badges = cx.update(|cx| {
        let view = workspace.read(cx).view(2).unwrap().clone();
        view.read(cx).badges(cx)
    });
    assert_eq!(badges, [(1, "3".into()), (1, "\u{2022}".into())]);
    // Clearing the agent's leaves it.
    let clear = |owner| Command::Clear {
        view: None,
        highlight: None,
        owner,
    };
    assert_eq!(
        run(cx, Target::Focused, clear(Some(Owner::Agent))),
        Ok(Outcome::Cleared { count: 2 })
    );
    assert_eq!(highlights(cx), vec![mine]);
    assert_eq!(toggle(cx), Ok(None), "again removes it");
    assert_eq!(highlights(cx), vec![]);
    assert_eq!(toggle(cx), Ok(Some(5)));
    assert_eq!(
        run(cx, Target::Focused, clear(Some(Owner::User))),
        Ok(Outcome::Cleared { count: 1 })
    );
}

fn pane(id: Option<u64>, views: &[u64], active: Option<u64>) -> Layout {
    Layout::Pane(Pane {
        pane: id,
        views: views.to_vec(),
        active,
    })
}

fn row(children: Vec<Layout>) -> Layout {
    Layout::Split(Split {
        split: Direction::Row,
        children,
    })
}

fn column(children: Vec<Layout>) -> Layout {
    Layout::Split(Split {
        split: Direction::Column,
        children,
    })
}

/// The focused window's layout and focused pane.
fn layout(cx: &mut TestAppContext) -> (Layout, u64) {
    match run(cx, Target::Focused, Command::GetLayout) {
        Ok(Outcome::Layout {
            layout, focused, ..
        }) => (layout, focused),
        other => panic!("{other:?}"),
    }
}

fn set(cx: &mut TestAppContext, layout: Layout) -> Result<Outcome, String> {
    run(cx, Target::Focused, Command::SetLayout { layout })
}

#[gpui::test]
fn layouts_split_windows_into_panes(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    assert_eq!(
        run(cx, Target::Focused, Command::GetLayout),
        Err("no window is open".into())
    );
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "a.rs", Some("HEAD"), None)).unwrap();
    assert_eq!(layout(cx), (pane(Some(1), &[1, 2, 3], Some(3)), 1));
    let Ok(Outcome::Layout { window, views, .. }) = run(cx, Target::Focused, Command::GetLayout)
    else {
        panic!()
    };
    assert_eq!(window, 1);
    let repo = views[2].repo.clone();
    assert_eq!(
        std::fs::canonicalize(&repo).unwrap(),
        std::fs::canonicalize(d).unwrap()
    );
    assert_eq!(
        views[2],
        ViewInfo {
            view: 3,
            repo,
            path: "a.rs".into(),
            rev: Some("HEAD".into()),
            base: None,
            agent: false,
            shows: None,
            edits: Default::default(),
        }
    );

    // Two panes side by side; the new one gets a new id.
    let split = row(vec![
        pane(Some(1), &[1, 3], Some(1)),
        pane(None, &[2], None),
    ]);
    let Ok(Outcome::Layout { layout: set_to, .. }) = set(cx, split) else {
        panic!()
    };
    let expected = row(vec![
        pane(Some(1), &[1, 3], Some(1)),
        pane(Some(2), &[2], Some(2)),
    ]);
    assert_eq!(set_to, expected);
    assert_eq!(
        layout(cx),
        (expected, 1),
        "the pane showing view 3 keeps focus"
    );

    // Open reuses a tab in any pane and focuses it; with a pane, only that pane's.
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    assert_eq!(layout(cx).1, 2);
    let into = |pane| Command::Open {
        repo: d.to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: Some(pane),
    };
    assert_eq!(run(cx, Target::Focused, into(2)), opened(1, 4));
    assert_eq!(run(cx, Target::Focused, into(9)), Err("no pane 9".into()));
    assert_eq!(
        layout(cx).0,
        row(vec![
            pane(Some(1), &[1, 3], Some(1)),
            pane(Some(2), &[2, 4], Some(4)),
        ])
    );

    // Refused layouts change nothing.
    let refused = [
        (pane(None, &[1, 2, 3], None), "view 4 is not placed"),
        (pane(None, &[1, 2, 3, 4, 1], None), "view 1 is placed twice"),
        (pane(None, &[1, 2, 3, 4, 9], None), "no view 9"),
        (pane(Some(7), &[1, 2, 3, 4], None), "no pane 7"),
        (
            pane(None, &[1, 2, 3, 4], Some(8)),
            "view 8 is not in its pane",
        ),
        (
            row(vec![pane(None, &[1, 2, 3, 4], None), pane(None, &[], None)]),
            "a pane needs at least one view",
        ),
        (
            row(vec![
                pane(Some(1), &[1, 2], None),
                pane(Some(1), &[3, 4], None),
            ]),
            "pane 1 is placed twice",
        ),
        (row(vec![]), "a split needs at least one child"),
    ];
    for (layout, error) in refused {
        assert_eq!(set(cx, layout), Err(error.into()));
    }
    assert_eq!(layout(cx).1, 2);

    // Back to one pane; a split of one child is that child.
    set(cx, row(vec![pane(None, &[4, 3, 2, 1], None)])).unwrap();
    assert_eq!(layout(cx), (pane(Some(3), &[4, 3, 2, 1], Some(4)), 3));
}

#[gpui::test]
fn agents_are_told_of_unsaved_edits_and_of_files_changed_under_them(cx: &mut TestAppContext) {
    use detente_core::command::UnsavedFile;
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let show = open(d, "a.rs", None, None);
    run(cx, Target::Focused, show.clone()).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let ws = w.workspace.clone();
    let edit = |cx: &mut TestAppContext, text: &str| {
        let text = text.to_owned();
        let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
        vcx.update(|window, cx| {
            let editor = ws.read(cx).view(1).unwrap().read(cx).editor.clone();
            editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
        });
        vcx.run_until_parked();
    };
    let root = cx.update(|cx| {
        ws.read(cx)
            .view(1)
            .unwrap()
            .read(cx)
            .repo()
            .root()
            .to_owned()
    });
    // As each answer that has the view gives it, which are all alike.
    let told = |cx: &mut TestAppContext| {
        let Ok(Outcome::Opened { edits, .. }) = run(cx, Target::Focused, show.clone()) else {
            panic!()
        };
        let Ok(Outcome::Layout { views, .. }) = run(cx, Target::Focused, Command::GetLayout) else {
            panic!()
        };
        assert_eq!(views[0].edits, edits);
        cx.update(|cx| {
            let ws = ws.read(cx);
            assert_eq!(ws.selection(Some(1), cx).unwrap().view.edits, edits);
            assert_eq!(ws.visible(cx)[0].view.edits, edits);
        });
        let list = Command::UnsavedFiles { repo: root.clone() };
        let files = run(cx, Target::Focused, list).unwrap();
        let expected = edits.unsaved.then(|| UnsavedFile {
            path: "a.rs".into(),
            edits,
        });
        let expected = Vec::from_iter(expected);
        assert_eq!(files, Outcome::UnsavedFiles { files: expected });
        (edits.unsaved, edits.changed_on_disk)
    };
    assert_eq!(told(cx), (false, false));
    edit(cx, "mine\n");
    assert_eq!(told(cx), (true, false));
    std::fs::write(d.join("a.rs"), "theirs\n").unwrap();
    assert_eq!(told(cx), (true, true));

    // Compare shows the text on disk against the edits.
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.update(|window, cx| {
        let view = ws.read(cx).view(1).unwrap().clone();
        view.update(cx, |view, cx| view.check_disk(window, cx));
    });
    vcx.run_until_parked();
    let at = vcx.debug_bounds("disk-compare").unwrap().center();
    vcx.simulate_click(at, gpui::Modifiers::none());
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let ws = ws.read(cx);
        let diff = ws.diff(2).expect("a diff").read(cx);
        assert_eq!(diff.label.as_deref(), Some("a.rs: on disk -> yours"));
        let paths: Vec<_> = diff.files.iter().map(|file| file.path.clone()).collect();
        assert_eq!(paths, [PathBuf::from("a.rs")]);
        assert!(ws.view(1).unwrap().read(cx).modified(cx));
    });

    edit(cx, "theirs\n");
    assert_eq!(told(cx), (true, true), "saving it is still to do");
}

#[gpui::test]
fn open_in_github_opens_the_selected_lines_at_the_commit(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(d, &["remote", "add", "origin", "git@github.com:o/n.git"]);
    let head = Std::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(d)
        .output()
        .unwrap();
    let head = String::from_utf8(head.stdout).unwrap().trim().to_owned();
    run(
        cx,
        Target::Focused,
        open(d, "a.rs", None, Some(lines(2, 3))),
    )
    .unwrap();
    let handle = cx.update(|cx| cx.global::<Instance>().windows[0].handle);
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.run_until_parked();
    let editor = vcx.update(|_, cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        let view = window.workspace.read(cx).view(1).unwrap().clone();
        view.read(cx).editor.clone()
    });
    // a.rs is "one\ntwo\nthree\nfour\n": lines 2 and 3.
    vcx.update(|_, cx| editor.update(cx, |e, cx| e.set_selected_range(4..13, cx)));

    let key = match detente_gui::SECONDARY {
        "cmd" => "cmd-ctrl-b",
        _ => "ctrl-shift-b",
    };
    vcx.simulate_keystrokes(key);
    assert_eq!(
        vcx.opened_url(),
        Some(format!("https://github.com/o/n/blob/{head}/a.rs#L2-L3"))
    );
    let notice = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let window = cx.global::<Instance>().windows[0].clone();
            window.workspace.read(cx).notice.clone()
        })
    };
    assert_eq!(
        notice(vcx).as_deref(),
        Some("This commit is on no branch of origin: GitHub may not have it."),
        "nothing is pushed"
    );

    // A view of a revision links to that commit; the cursor's line with nothing selected.
    git(d, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    run(cx, Target::Focused, open(d, "b.rs", Some("HEAD"), None)).unwrap();
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.simulate_keystrokes(key);
    assert_eq!(
        vcx.opened_url(),
        Some(format!("https://github.com/o/n/blob/{head}/b.rs#L1"))
    );
    assert_eq!(notice(vcx), None);
    vcx.dispatch_action(detente_gui::CopyGitHubLink);
    assert_eq!(
        vcx.read_from_clipboard().and_then(|c| c.text()),
        Some(format!("https://github.com/o/n/blob/{head}/b.rs#L1"))
    );
    assert_eq!(notice(vcx).as_deref(), Some("copied the link to GitHub"));

    // The file tree's rows link to the file or folder at the commit listed.
    for (path, dir, kind) in [("a.rs", false, "blob"), ("src", true, "tree")] {
        let link = format!("https://github.com/o/n/{kind}/{head}/{path}");
        let path = path.into();
        vcx.dispatch_action(detente_gui::PathInGitHub { path, dir });
        assert_eq!(vcx.opened_url(), Some(link));
    }

    git(d, &["remote", "remove", "origin"]);
    vcx.simulate_keystrokes(key);
    assert!(notice(vcx).unwrap().ends_with("has no github.com remote"));
}

#[gpui::test]
fn a_click_on_a_tab_strip_gives_its_pane_the_keys(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let secondary = detente_gui::SECONDARY;
    // b.rs in a pane on the right; the keys back in a.rs, on the left.
    vcx.simulate_keystrokes(&format!("{secondary}-\\ {secondary}-k {secondary}-left"));
    vcx.run_until_parked();
    assert_eq!(layout(vcx).1, 1);

    // A click right of the right pane's tabs.
    let strip = vcx.debug_bounds("tabs-2").expect("the tab strip");
    let at = gpui::point(strip.right() - gpui::px(4.), strip.center().y);
    vcx.simulate_click(at, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(layout(vcx).1, 2);
    let b = vcx.update(|_, cx| w.workspace.read(cx).view(2).unwrap().clone());
    let keys = vcx.update(|window, cx| {
        let editor = b.read(cx).editor.clone();
        gpui::Focusable::focus_handle(editor.read(cx), cx).contains_focused(window, cx)
    });
    assert!(keys, "b.rs has the keys");
}

#[gpui::test]
fn keys_split_and_close_panes(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "a.rs", Some("HEAD"), None)).unwrap();
    let handle = cx.update(|cx| cx.global::<Instance>().windows[0].handle);
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.run_until_parked();
    let secondary = detente_gui::SECONDARY;

    vcx.simulate_keystrokes(&format!("{secondary}-\\"));
    assert_eq!(
        layout(vcx),
        (
            row(vec![
                pane(Some(1), &[1, 2], Some(2)),
                pane(Some(2), &[3], Some(3)),
            ]),
            2
        ),
        "the shown tab moves to a new pane on the right"
    );
    vcx.simulate_keystrokes(&format!("{secondary}-k {secondary}-left"));
    assert_eq!(layout(vcx).1, 1);
    vcx.simulate_keystrokes(&format!("{secondary}-alt-\\"));
    let column = |children| {
        Layout::Split(Split {
            split: Direction::Column,
            children,
        })
    };
    assert_eq!(
        layout(vcx),
        (
            row(vec![
                column(vec![
                    pane(Some(1), &[1], Some(1)),
                    pane(Some(3), &[2], Some(2)),
                ]),
                pane(Some(2), &[3], Some(3)),
            ]),
            3
        )
    );
    vcx.simulate_keystrokes(&format!("{secondary}-k {secondary}-right"));
    assert_eq!(layout(vcx).1, 2);
    vcx.simulate_keystrokes(&format!("{secondary}-k {secondary}-right"));
    assert_eq!(layout(vcx).1, 1, "focus wraps around");

    // Closing a pane's last tab closes the pane; its split gives way to the other child, and the
    // keys go to the pane that had them before.
    vcx.simulate_keystrokes(&format!("{secondary}-w"));
    assert_eq!(
        layout(vcx),
        (
            row(vec![
                pane(Some(3), &[2], Some(2)),
                pane(Some(2), &[3], Some(3)),
            ]),
            2
        )
    );
    let close = |view| Command::Close { view };
    let gone = run(vcx, Target::Focused, close(7)).unwrap_err();
    assert!(gone.starts_with("no view 7; the window has "), "{gone}");
    run(vcx, Target::Focused, close(3)).unwrap();
    assert_eq!(layout(vcx), (pane(Some(3), &[2], Some(2)), 3));
    run(vcx, Target::Focused, close(2)).unwrap();
    assert_eq!(
        layout(vcx),
        (pane(Some(3), &[], None), 3),
        "the last pane stays"
    );
}

#[gpui::test]
fn a_panes_only_file_is_shown_in_both_when_it_is_split(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let long: String = (1..=300).map(|n| format!("line {n}\n")).collect();
    std::fs::write(d.join("long.txt"), &long).unwrap();
    run(
        cx,
        Target::Focused,
        open(d, "long.txt", None, Some(lines(200, 200))),
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let code = |vcx: &mut VisualTestContext, id| {
        vcx.run_until_parked();
        ws.read_with(vcx, |ws, _| ws.view(id).unwrap().clone())
    };
    // The cursor's line, from 1, and whether it is in view.
    let place = |vcx: &mut VisualTestContext, id| {
        code(vcx, id).read_with(vcx, |v, cx| {
            let line = v.editor.read(cx).cursor_position().line as usize + 1;
            let lines = v.visible_lines(cx).unwrap();
            (line, (lines.start..=lines.end).contains(&line))
        })
    };
    let notice = |vcx: &mut VisualTestContext| ws.read_with(vcx, |ws, _| ws.notice.clone());
    assert_eq!(place(vcx, 1), (200, true));
    vcx.dispatch_action(detente_gui::SplitRight);
    vcx.run_until_parked();
    let both = row(vec![
        pane(Some(1), &[1], Some(1)),
        pane(Some(2), &[2], Some(2)),
    ]);
    assert_eq!(layout(vcx), (both.clone(), 2));
    assert_eq!(place(vcx, 2), (200, true), "where the first is");
    assert_eq!(place(vcx, 1), (200, true));
    // The line over the focused one does not move its text.
    let tops = ["tabs-1", "tabs-2"].map(|id| vcx.debug_bounds(id).unwrap().top());
    assert_eq!(tops[0], tops[1]);

    // With the cursor out of view, the new one is at the lines in view.
    run(vcx, Target::Focused, Command::Close { view: 2 }).unwrap();
    code(vcx, 1).update(vcx, |v, cx| {
        v.editor
            .update(cx, |state, cx| state.scroll_by_y_f64(1e6, cx))
    });
    assert_eq!(place(vcx, 1), (200, false));
    vcx.dispatch_action(detente_gui::SplitDown);
    assert_eq!(place(vcx, 3), (1, true));
    run(vcx, Target::Focused, Command::Close { view: 3 }).unwrap();

    // Two views of a file with unsaved edits would each save over the other.
    let editor = code(vcx, 1).read_with(vcx, |v, _| v.editor.clone());
    vcx.update(|window, cx| editor.update(cx, |state, cx| state.set_value("new\n", window, cx)));
    vcx.dispatch_action(detente_gui::SplitRight);
    assert_eq!(
        notice(vcx).as_deref(),
        Some("save the file first to show it in two panes")
    );
    assert_eq!(layout(vcx).0, pane(Some(1), &[1], Some(1)));

    // A diff alone has nowhere to go.
    vcx.update(|window, cx| editor.update(cx, |state, cx| state.set_value(long, window, cx)));
    let diff = Command::OpenDiff {
        repo: d.to_path_buf(),
        path: None,
        base: None,
        rev: Some("HEAD".into()),
        pane: None,
        lines: None,
    };
    run(vcx, Target::Focused, diff).unwrap();
    run(vcx, Target::Focused, Command::Close { view: 1 }).unwrap();
    vcx.dispatch_action(detente_gui::SplitRight);
    assert_eq!(
        notice(vcx).as_deref(),
        Some("the pane has one tab; open another to split")
    );
    assert_eq!(ws.read_with(vcx, |ws, _| ws.panes().len()), 1);
}

#[gpui::test]
fn selections_are_read_with_their_text(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let get = |view| Command::GetSelection { view };
    assert_eq!(
        run(cx, Target::Focused, get(None)),
        Err("no window is open".into())
    );
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    run(
        cx,
        Target::Focused,
        open(d, "a.rs", None, Some(lines(3, 3))),
    )
    .unwrap();
    let selection = |cx: &mut TestAppContext, view| match run(cx, Target::Focused, get(view)) {
        Ok(Outcome::Selection { window, selection }) => (
            window,
            selection.view.view,
            selection.view.path,
            selection.lines,
            selection.text,
        ),
        other => panic!("{other:?}"),
    };
    let columns = |cx: &mut TestAppContext| match run(cx, Target::Focused, get(None)) {
        Ok(Outcome::Selection { selection, .. }) => selection.columns.map(|c| (c.start, c.end)),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        selection(cx, None),
        (1, 2, "a.rs".into(), lines(3, 3), String::new()),
        "the cursor's line in the focused view"
    );
    assert_eq!(columns(cx), Some((1, 1)), "the cursor's column");

    // a.rs is "one\ntwo\nthree\nfour\n".
    let editor = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        let view = window.workspace.read(cx).view(2).unwrap().clone();
        view.read(cx).editor.clone()
    });
    cx.update(|cx| editor.update(cx, |e, cx| e.set_selected_range(4..13, cx)));
    assert_eq!(
        selection(cx, None),
        (1, 2, "a.rs".into(), lines(2, 3), "two\nthree".into())
    );
    assert_eq!(columns(cx), Some((1, 6)), "to after the last character");
    cx.update(|cx| editor.update(cx, |e, cx| e.set_selected_range(5..8, cx)));
    assert_eq!(columns(cx), Some((2, 4)), "to the line's end");
    assert_eq!(selection(cx, None).4, "wo\n");
    assert_eq!(selection(cx, None).3, lines(2, 2));
    assert_eq!(selection(cx, Some(1)).1, 1, "another view by id");
    assert_eq!(
        run(cx, Target::Focused, get(Some(9))),
        Err("no view 9; the window has 1 (b.rs @ work tree), 2 (a.rs @ work tree)".into())
    );
    run(cx, Target::Focused, Command::Close { view: 1 }).unwrap();
    run(cx, Target::Focused, Command::Close { view: 2 }).unwrap();
    assert_eq!(
        run(cx, Target::Focused, get(Some(9))),
        Err("no view 9; the window has none".into())
    );
    assert_eq!(
        run(cx, Target::Focused, get(None)),
        Err("nothing is open".into())
    );
}

#[gpui::test]
fn views_are_focused_and_scrolled_and_what_is_in_view_read(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let focus = |view, pane| Command::Focus { view, pane };
    let Ok(Outcome::Layout { layout, .. }) = run(cx, Target::Focused, focus(Some(1), None)) else {
        panic!("focus");
    };
    assert_eq!(layout, pane(Some(1), &[1, 2], Some(1)));
    assert_eq!(
        run(cx, Target::Focused, focus(Some(9), None)),
        Err("no view 9; the window has 1 (b.rs @ work tree), 2 (a.rs @ work tree)".into())
    );
    assert_eq!(
        run(cx, Target::Focused, focus(None, Some(9))),
        Err("no pane 9".into())
    );

    let scroll = |view, lines| Command::Scroll {
        view,
        lines: Some(lines),
        path: None,
    };
    assert_eq!(
        run(
            cx,
            Target::Focused,
            Command::Scroll {
                view: 2,
                lines: None,
                path: Some("a.rs".into()),
            }
        ),
        Err("view 2 is not a diff".into())
    );
    run(cx, Target::Focused, scroll(2, lines(3, 4))).unwrap();
    assert_eq!(tabs(cx)[0].0[1].3, 2, "the cursor is on the first line");
    assert_eq!(tabs(cx)[0].1, 0, "the shown view stays");
    assert_eq!(
        run(cx, Target::Focused, scroll(2, lines(9, 9))),
        Err("line 9 is not in a.rs, which has 4 lines".into())
    );

    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    VisualTestContext::from_window(w.handle, cx).run_until_parked();
    let Ok(Outcome::Visible { window, panes }) = run(cx, Target::Focused, Command::GetVisible)
    else {
        panic!("visible");
    };
    assert_eq!(window, 1);
    let shown: Vec<_> = panes
        .iter()
        .map(|p| (p.pane, p.view.view, p.view.path.clone(), p.lines))
        .collect();
    assert_eq!(shown, [(1, 1, PathBuf::from("b.rs"), Some(lines(1, 1)))]);
}

#[gpui::test]
fn messages_to_the_agent_carry_the_selection_until_read(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(
        cx,
        Target::Focused,
        open(d, "a.rs", None, Some(lines(3, 3))),
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let read = |vcx: &mut VisualTestContext| {
        let request = Request {
            id: 1,
            target: Target::Focused,
            session: None,
            named: false,
            command: Command::GetMessages,
        };
        match vcx.update(|_, cx| instance::execute(request, cx)) {
            Ok(Outcome::Messages { messages, .. }) => messages,
            other => panic!("{other:?}"),
        }
    };

    vcx.simulate_keystrokes(&format!("{}-alt-m", detente_gui::SECONDARY));
    vcx.run_until_parked();
    assert!(vcx.update(|_, cx| ws.read(cx).composing.is_some()));
    vcx.simulate_input("is this right?");
    // The key in the note box sends it.
    vcx.simulate_keystrokes(&format!("{}-enter", detente_gui::SECONDARY));
    assert!(vcx.update(|_, cx| ws.read(cx).composing.is_none()));

    // A second, dropped.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.compose_message(window, cx)));
    vcx.simulate_input("never mind");
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.cancel_message(window, cx)));

    // Awaiting their count leaves them to be read.
    let counted = |vcx: &mut VisualTestContext| {
        let check = Request {
            id: 2,
            target: Target::Window(1),
            session: None,
            named: false,
            command: Command::CountMessages,
        };
        let awaited = Command::Await {
            check: Box::new(check.command.clone()),
            timeout_ms: 0,
        };
        run(vcx, check.target, awaited)
    };
    let one = Ok(Outcome::MessageCount {
        window: 1,
        count: 1,
    });
    assert_eq!(counted(vcx), one);
    assert_eq!(counted(vcx), one);

    let messages = read(vcx);
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].note, "is this right?");
    let selection = messages[0].selection.clone().unwrap();
    assert_eq!(
        (selection.view.path, selection.lines),
        (PathBuf::from("a.rs"), lines(3, 3)),
        "the cursor's line when nothing is selected"
    );
    assert!(read(vcx).is_empty(), "reading clears them");
    let sent = vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.send_message(window, cx)));
    assert_eq!(sent, Err("no message is being written".into()));

    // Once an agent session holds the window, another one without a window of its own does
    // not take its messages through the focused window.
    let as_session = |session: &str, target: Target, command: Command| Request {
        id: 1,
        target,
        session: Some(session.into()),
        named: false,
        command,
    };
    let claim = as_session("a", Target::Window(1), Command::GetVisible);
    cx.update(|cx| instance::execute_on(1, claim, cx)).unwrap();
    let claimed = vcx.update(|_, cx| ws.read(cx).session.as_ref().map(|s| s.label.clone()));
    assert_eq!(claimed.as_deref(), Some("a"));
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.compose_message(window, cx)));
    vcx.simulate_input("for a");
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.send_message(window, cx)))
        .unwrap();
    let other = as_session("b", Target::Focused, Command::GetMessages);
    let taken = cx.update(|cx| instance::execute_on(2, other, cx));
    assert_eq!(taken, Err(NO_WINDOW_YET.into()));
    let own = as_session("a", Target::Window(1), Command::GetMessages);
    match cx.update(|cx| instance::execute_on(1, own, cx)) {
        Ok(Outcome::Messages { messages, .. }) => assert_eq!(messages[0].note, "for a"),
        other => panic!("{other:?}"),
    }
}

const NO_WINDOW_YET: &str = "the session has no window yet for the user to write in; call open, \
                             ask, tour, or add_findings first";

#[gpui::test]
fn a_session_without_a_window_is_told_how_to_get_one_for_messages(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let messages = |session, cx: &mut TestAppContext| {
        run_for(session, cx, Target::Focused, Command::GetMessages)
    };
    assert_eq!(messages(Some("a"), cx), Err(NO_WINDOW_YET.into()));
    assert_eq!(messages(None, cx), Err("no window is open".into()));
}

#[gpui::test]
fn a_session_is_advised_once_how_to_wait(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let on = |connection, target, command, cx: &mut TestAppContext| {
        let request = Request {
            id: 1,
            target,
            session: Some("s".into()),
            named: false,
            command,
        };
        let running = cx.update(|cx| {
            cx.spawn(async move |cx| instance::run(Some(connection), request, cx).await)
        });
        cx.foreground_executor().block_test(running).unwrap()
    };
    let first = |connection, id, cx: &mut TestAppContext| match on(
        connection,
        Target::Window(id),
        Command::Advise,
        cx,
    ) {
        Outcome::Advised { first } => first,
        other => panic!("{other:?}"),
    };
    let made = open(dir.path(), "a.rs", None, None);
    on(7, Target::New, made.clone(), cx);
    assert!(first(7, 1, cx));
    assert!(!first(7, 1, cx));
    on(7, Target::New, made, cx);
    assert!(first(7, 2, cx), "another window");
    // The next agent that takes the window is told again.
    cx.update(|cx| instance::connection_closed(7, cx));
    assert!(first(8, 1, cx));
}

#[gpui::test]
fn a_view_is_found_by_the_file_it_shows(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("a.rs"), "changed\n").unwrap();
    let diff = Command::OpenDiff {
        repo: d.into(),
        path: None,
        base: None,
        rev: None,
        lines: None,
        pane: None,
    };
    let find = |path: &str, cx: &mut TestAppContext| {
        let path = d.join(path);
        match run(cx, Target::Focused, Command::FindView { path }) {
            Ok(Outcome::Found { view }) => Ok(view),
            Ok(other) => panic!("{other:?}"),
            Err(error) => Err(error),
        }
    };
    run(cx, Target::Focused, diff).unwrap();
    assert_eq!(find("a.rs", cx), Ok(1), "a changed file of a diff");
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    assert_eq!(find("a.rs", cx), Ok(3), "the one in front");
    let focus = Command::Focus {
        view: Some(1),
        pane: None,
    };
    run(cx, Target::Focused, focus).unwrap();
    assert_eq!(find("a.rs", cx), Ok(1));
    assert_eq!(find("b.rs", cx), Ok(2), "one behind another tab");
    let missing = find("c.rs", cx).unwrap_err();
    assert!(missing.starts_with("no view shows "), "{missing}");
    assert!(missing.contains("2 (b.rs @ work tree)"), "{missing}");
}

#[gpui::test]
fn the_message_panel_says_whether_an_agent_waits_for_messages(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let at = Target::Window(1);
    run_for(Some("a"), cx, Target::New, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let ws = w.workspace.clone();
    let claimed = Request {
        id: 1,
        target: at,
        session: Some("a".into()),
        named: false,
        command: Command::GetVisible,
    };
    cx.update(|cx| instance::execute_on(1, claimed, cx))
        .unwrap();
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let reader =
        |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.reader(cx)));
    let write = |vcx: &mut VisualTestContext, text: &str| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.compose_message(window, cx)));
        vcx.simulate_input(text);
    };
    let send = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.send_message(window, cx)))
            .unwrap()
    };
    // As `detente wait message` asks, and again once a wait ends.
    let wait = |vcx: &mut VisualTestContext| {
        let request = Request {
            id: 1,
            target: at,
            session: None,
            named: false,
            command: Command::Await {
                check: Box::new(Command::CountMessages),
                timeout_ms: 30_000,
            },
        };
        let waiting =
            vcx.update(|_, cx| cx.spawn(async move |cx| instance::run(Some(7), request, cx).await));
        vcx.run_until_parked();
        waiting
    };
    let pass = |vcx: &mut VisualTestContext, seconds| {
        vcx.executor()
            .advance_clock(std::time::Duration::from_secs(seconds));
        vcx.run_until_parked();
    };

    assert_eq!(reader(vcx), None, "the panel says when the agent looks");
    write(vcx, "why?");
    assert!(
        reader(vcx)
            .unwrap()
            .starts_with("The agent is not waiting for messages.")
    );

    // It waits, without a break between one wait and the next, until told of a message.
    let waits = Some("An agent is waiting for what you send here.".to_owned());
    let first = wait(vcx);
    assert_eq!(reader(vcx), waits);
    pass(vcx, 31);
    assert!(first.is_ready());
    let second = wait(vcx);
    pass(vcx, 3);
    assert_eq!(reader(vcx), waits);
    send(vcx);
    pass(vcx, 1);
    assert!(second.is_ready());
    let told = Some("The agent was told that you sent something.".to_owned());
    assert_eq!(reader(vcx), told);
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.take_messages(cx)));
    pass(vcx, 3);
    write(vcx, "and this?");
    let not_waiting = "The agent is not waiting for messages.";
    assert!(reader(vcx).unwrap().starts_with(not_waiting));

    // One that is killed waits no longer, and is told of nothing.
    let killed = wait(vcx);
    assert_eq!(reader(vcx), waits);
    vcx.update(|_, cx| instance::connection_gone(7, cx));
    pass(vcx, 1);
    assert!(killed.is_ready());
    assert!(reader(vcx).unwrap().starts_with(not_waiting));
    send(vcx);
    pass(vcx, 1);
    assert!(reader(vcx).unwrap().starts_with(not_waiting));
}

#[gpui::test]
fn an_answer_nobody_waits_for_any_more_stays_to_be_read(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let ask = || Command::Ask {
        question: detente_core::command::Question {
            text: "?".into(),
            options: Vec::new(),
            multiple: false,
            free_text: true,
        },
    };
    let w = {
        run(cx, Target::New, ask()).unwrap();
        cx.update(|cx| cx.global::<Instance>().windows[0].clone())
    };
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let wait = |vcx: &mut VisualTestContext, question| {
        let request = Request {
            id: 1,
            target: Target::Window(1),
            session: None,
            named: false,
            command: Command::Await {
                check: Box::new(Command::GetAnswer { question }),
                timeout_ms: 30_000,
            },
        };
        let running =
            vcx.update(|_, cx| cx.spawn(async move |cx| instance::run(Some(7), request, cx).await));
        vcx.run_until_parked();
        running
    };
    let dismiss = |vcx: &mut VisualTestContext, id| {
        vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.dismiss(id, cx)))
            .unwrap();
        vcx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        vcx.run_until_parked();
        let asked = vcx.update(|_, cx| ws.read(cx).asked());
        asked.iter().map(|item| item.id).collect::<Vec<_>>()
    };

    let waiting = wait(vcx, 1);
    assert_eq!(dismiss(vcx, 1), [0u64; 0], "it was told");
    assert!(waiting.is_ready());
    run(vcx, Target::Window(1), ask()).unwrap();
    let killed = wait(vcx, 2);
    vcx.update(|_, cx| instance::connection_gone(7, cx));
    assert_eq!(dismiss(vcx, 2), [2]);
    assert_eq!(
        vcx.foreground_executor().block_test(killed),
        Err("the connection closed".into())
    );
}

#[gpui::test]
fn messages_from_a_window_of_no_agent_go_to_the_only_one_connected(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let on = |cx: &mut TestAppContext, connection, target, command| {
        let request = Request {
            id: 1,
            target,
            session: Some(format!("s{connection}")),
            named: false,
            command,
        };
        let running = cx.update(|cx| {
            cx.spawn(async move |cx| instance::run(Some(connection), request, cx).await)
        });
        let result = cx.foreground_executor().block_test(running);
        cx.run_until_parked();
        result
    };
    let notes = |cx: &mut TestAppContext, connection, target| match on(
        cx,
        connection,
        target,
        Command::GetMessages,
    ) {
        Ok(Outcome::Messages { messages, .. }) => {
            Ok(messages.into_iter().map(|m| m.note).collect::<Vec<_>>())
        }
        Ok(other) => panic!("{other:?}"),
        Err(error) => Err(error),
    };
    // As `detente wait message --window W` asks.
    let count =
        |cx: &mut TestAppContext, id| match run(cx, Target::Window(id), Command::CountMessages) {
            Ok(Outcome::MessageCount { window, count }) => (window, count),
            other => panic!("{other:?}"),
        };

    run(cx, Target::New, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let say = |vcx: &mut VisualTestContext, text: &str| {
        w.handle
            .update(vcx, |_, window, cx| {
                w.workspace
                    .update(cx, |ws, cx| ws.compose_message(window, cx))
            })
            .unwrap();
        vcx.simulate_input(text);
        w.handle
            .update(vcx, |_, window, cx| {
                w.workspace.update(cx, |ws, cx| ws.send_message(window, cx))
            })
            .unwrap()
            .unwrap();
        vcx.run_until_parked();
    };
    let reader = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| w.workspace.update(cx, |ws, cx| ws.reader(cx)))
            .unwrap()
    };

    say(vcx, "first");
    assert!(vcx.debug_bounds("message-reader").is_some());
    assert_eq!(
        reader(vcx),
        "No agent reads this window: none is connected."
    );

    // An agent with a window of its own hears of it, reads it, and takes no hold of the window.
    on(vcx, 1, Target::New, open(d, "b.rs", None, None)).unwrap();
    assert_eq!(
        reader(vcx),
        "The agent of \"s1\" reads what you send here when it next looks."
    );
    assert_eq!(count(vcx, 2), (2, 1));
    assert_eq!(notes(vcx, 1, Target::Window(2)), Ok(vec!["first".into()]));
    assert_eq!(count(vcx, 2), (2, 0));
    assert!(vcx.update(|_, cx| w.workspace.read(cx).session.is_none()));

    // With two of them it is not told which one the user means.
    on(vcx, 2, Target::New, open(d, "b.rs", None, None)).unwrap();
    say(vcx, "second");
    assert!(reader(vcx).starts_with("No agent reads this window: several are connected"));
    assert_eq!(count(vcx, 2), (2, 0));
    assert_eq!(notes(vcx, 1, Target::Window(2)), Ok(Vec::new()));
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    let refused = notes(vcx, 3, Target::Focused).unwrap_err();
    assert!(
        refused.starts_with("other agents are connected"),
        "{refused}"
    );

    // Nor is what the user wrote to an agent that left another's.
    vcx.update(|_, cx| instance::connection_closed(2, cx));
    vcx.run_until_parked();
    let left = vcx.update(|_, cx| cx.global::<Instance>().windows[2].workspace.clone());
    left.update(vcx, |ws, _| {
        ws.messages.push(detente_core::command::Message {
            note: "for s2".into(),
            selection: None,
        })
    });
    assert_eq!(notes(vcx, 1, Target::Window(2)), Ok(vec!["second".into()]));

    // One that has no window yet reads it as the only one there is.
    vcx.update(|_, cx| instance::connection_closed(1, cx));
    say(vcx, "third");
    assert_eq!(notes(vcx, 3, Target::Focused), Ok(vec!["third".into()]));
}

#[gpui::test]
fn proposed_patches_are_shown_then_applied_or_rejected(cx: &mut TestAppContext) {
    use detente_core::command::ProposalStatus;
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    // a.rs is "one\ntwo\nthree\nfour\n" in the work tree.
    let patch = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,4 +1,4 @@
 one
-two
+TWO
 three
 four
";
    let propose = |patch: &str| Command::ProposePatch {
        repo: d.to_path_buf(),
        patch: patch.into(),
        title: Some("Shout".into()),
    };
    assert_eq!(
        run(cx, Target::Focused, propose(patch)),
        Ok(Outcome::Proposed {
            window: 1,
            proposal: 1,
            view: 1
        })
    );
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let files = cx.update(|cx| {
        let diff = w.workspace.read(cx).diff(1).unwrap().read(cx);
        assert_eq!(diff.revs(), "proposed: Shout");
        diff.files
            .iter()
            .map(|f| f.path.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(files, [PathBuf::from("a.rs")]);
    let a = || std::fs::read_to_string(d.join("a.rs")).unwrap();
    assert_eq!(a(), "one\ntwo\nthree\nfour\n", "not applied yet");
    let status = |cx: &mut TestAppContext, proposal| match run(
        cx,
        Target::Focused,
        Command::GetProposal { proposal },
    ) {
        Ok(Outcome::Proposal { status, error, .. }) => (status, error),
        other => panic!("{other:?}"),
    };
    assert_eq!(status(cx, 1), (ProposalStatus::Pending, None));
    let stale = run(cx, Target::Focused, propose(&patch.replace("-two", "-six")));
    assert!(stale.unwrap_err().starts_with("git apply --check"));

    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();

    // Showing it again after its tab is closed opens the diff anew.
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.close(1, window, cx)?;
            ws.show_proposal(1, window, cx)
        })
    })
    .unwrap();
    vcx.run_until_parked();
    let shown = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        ws.diff(ws.proposals[0].view)
            .map(|diff| diff.read(cx).revs())
    });
    assert_eq!(shown.as_deref(), Some("proposed: Shout"));

    let decide = |vcx: &mut VisualTestContext, id, to| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.decide(id, to, window, cx)))
            .unwrap();
        vcx.run_until_parked();
    };
    decide(vcx, 1, ProposalStatus::Accepted);
    assert_eq!(a(), "one\nTWO\nthree\nfour\n");
    assert!(
        vcx.update(|_, cx| ws.read(cx).diff(1).is_none()),
        "its diff closes"
    );

    let back = patch.replace("-two\n+TWO", "-TWO\n+two");
    run(vcx, Target::Focused, propose(&back)).unwrap();
    decide(vcx, 2, ProposalStatus::Rejected);
    assert_eq!(a(), "one\nTWO\nthree\nfour\n");
    run(
        vcx,
        Target::Focused,
        Command::CancelProposal { proposal: 2 },
    )
    .unwrap();
    assert_eq!(status(vcx, 2).0, ProposalStatus::Rejected, "decided stays");

    // The work tree changes before it is accepted: it stays pending with the error, which an
    // agent waiting for the decision is told once.
    run(vcx, Target::Focused, propose(&back)).unwrap();
    std::fs::write(d.join("a.rs"), "changed\n").unwrap();
    let said =
        |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).proposals[2].said().unwrap());
    for _ in 0..2 {
        decide(vcx, 3, ProposalStatus::Accepted);
        let unread = "The agent reads that when it next asks about the patch";
        assert!(said(vcx).ends_with(unread), "{}", said(vcx));
        let wait = Command::Await {
            check: Box::new(Command::GetProposal { proposal: 3 }),
            timeout_ms: 60_000,
        };
        let told = run(vcx, Target::Focused, wait).unwrap();
        assert!(!told.pending(), "{told:?}");
        let Outcome::Proposal { status: told, .. } = told else {
            panic!("{told:?}");
        };
        assert_eq!(told, ProposalStatus::Failed);
        assert!(said(vcx).contains("the agent was told"), "{}", said(vcx));
        let (pending, error) = status(vcx, 3);
        assert_eq!(pending, ProposalStatus::Pending, "they can try again");
        assert!(error.unwrap().starts_with("git apply"));
    }
    decide(vcx, 3, ProposalStatus::Accepted);
    run(
        vcx,
        Target::Focused,
        Command::CancelProposal { proposal: 3 },
    )
    .unwrap();
    assert_eq!(status(vcx, 3).0, ProposalStatus::Cancelled);
    assert_eq!(a(), "changed\n");
    let last = vcx.update(|_, cx| ws.read(cx).activity.last().unwrap().clone());
    assert_eq!(
        (last.owner, last.summary().as_str()),
        (Owner::Agent, "patch Shout: withdrawn")
    );
}

#[gpui::test]
fn patch_files_are_chosen_and_rejections_say_why(cx: &mut TestAppContext) {
    use detente_core::command::ProposalStatus;
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let patch = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,4 +1,4 @@
 one
-two
+TWO
 three
 four
diff --git a/b.rs b/b.rs
--- a/b.rs
+++ b/b.rs
@@ -1 +1 @@
-b
+B
";
    let propose = Command::ProposePatch {
        repo: d.to_path_buf(),
        patch: patch.into(),
        title: None,
    };
    run(cx, Target::Focused, propose.clone()).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let click = |vcx: &mut VisualTestContext, selector: &'static str| {
        vcx.run_until_parked();
        let at = vcx.debug_bounds(selector).expect(selector).center();
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let read = |name: &str| std::fs::read_to_string(d.join(name)).unwrap();
    let get = |vcx: &mut VisualTestContext, proposal| match run(
        vcx,
        Target::Focused,
        Command::GetProposal { proposal },
    ) {
        Ok(Outcome::Proposal {
            status,
            note,
            files,
            ..
        }) => (status, note, files),
        other => panic!("{other:?}"),
    };

    // Accepting applies the files left checked.
    vcx.update(|_, cx| {
        ws.update(cx, |ws, cx| {
            ws.choose_patch_file(1, Path::new("a.rs"), false, cx)?;
            ws.choose_patch_file(1, Path::new("b.rs"), false, cx)
        })
    })
    .unwrap();
    let accepted = vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.decide(1, ProposalStatus::Accepted, window, cx)
        })
    });
    assert_eq!(accepted, Err("no files of proposal 1 are chosen".into()));
    vcx.update(|_, cx| {
        ws.update(cx, |ws, cx| {
            ws.choose_patch_file(1, Path::new("b.rs"), true, cx)
        })
    })
    .unwrap();
    click(vcx, "accept-patch");
    assert_eq!(
        (read("a.rs"), read("b.rs")),
        ("one\ntwo\nthree\nfour\n".into(), "B\n".into())
    );
    assert_eq!(
        get(vcx, 1),
        (ProposalStatus::Accepted, None, Some(vec!["b.rs".into()]))
    );
    // Undo takes back the same ones.
    click(vcx, "undo-patch");
    assert_eq!(read("b.rs"), "b\n");

    // Reject asks why first, and Enter rejects with it.
    run(vcx, Target::Focused, propose.clone()).unwrap();
    click(vcx, "reject-patch");
    assert_eq!(get(vcx, 2).0, ProposalStatus::Pending);
    click(vcx, "keep-patch");
    assert_eq!(vcx.debug_bounds("keep-patch"), None);
    click(vcx, "reject-patch");
    vcx.simulate_input("not like this");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        get(vcx, 2),
        (ProposalStatus::Rejected, Some("not like this".into()), None)
    );

    // Pressed again with nothing written, it rejects without one.
    run(vcx, Target::Focused, propose).unwrap();
    click(vcx, "reject-patch");
    click(vcx, "reject-patch");
    assert_eq!(get(vcx, 3), (ProposalStatus::Rejected, None, None));

    // The activity has what became of each, after `b.rs` was taken back too.
    let listed: Vec<String> = vcx.update(|_, cx| {
        let entries = ws.read(cx).activity.iter();
        entries.map(|entry| entry.summary()).collect()
    });
    let said = listed.iter().map(|said| said.split_once(": ").unwrap().1);
    assert_eq!(
        said.collect::<Vec<_>>(),
        [
            "accepted 1 of 2 files",
            "undone",
            "rejected: not like this",
            "rejected"
        ]
    );
}

#[gpui::test]
fn what_was_written_of_a_patch_stays_when_the_agent_cancels_it(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let open = Command::Open {
        repo: d.to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, Target::Focused, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let propose = Command::ProposePatch {
        repo: d.to_path_buf(),
        patch: "--- a/a.rs\n+++ b/a.rs\n@@ -1,4 +1,4 @@\n one\n-two\n+TWO\n three\n four\n".into(),
        title: None,
    };
    let cancel = |vcx: &mut VisualTestContext, proposal| {
        run(vcx, Target::Focused, Command::CancelProposal { proposal }).unwrap();
        vcx.run_until_parked();
    };
    let click = |vcx: &mut VisualTestContext, selector: &'static str| {
        vcx.run_until_parked();
        let at = vcx.debug_bounds(selector).expect(selector).center();
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let kept = |vcx: &mut VisualTestContext| {
        vcx.debug_bounds("close-withdrawn").is_some().then(|| {
            let copied = format!("{0}-a {0}-c", detente_gui::SECONDARY);
            vcx.simulate_keystrokes(&copied);
            vcx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
        })
    };
    let file = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let code = ws.read(cx).active_view().unwrap().code().unwrap().clone();
            code.read(cx).editor.read(cx).value().to_string()
        })
    };

    // The note of Reject.
    run(vcx, Target::Focused, propose.clone()).unwrap();
    click(vcx, "reject-patch");
    vcx.simulate_input("not");
    cancel(vcx, 1);
    vcx.simulate_input(" like this");
    assert_eq!(kept(vcx), Some(Some("not like this".into())));
    click(vcx, "close-withdrawn");
    assert_eq!(kept(vcx), None);
    assert_eq!(file(vcx), "one\ntwo\nthree\nfour\n");

    // An edit of it, with another patch waiting.
    run(vcx, Target::Focused, propose.clone()).unwrap();
    run(vcx, Target::Focused, propose.clone()).unwrap();
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.edit_proposal(2, true, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    vcx.simulate_input("mine");
    cancel(vcx, 2);
    let text = kept(vcx).unwrap().unwrap();
    assert!(text.contains("mine"), "{text}");
    assert!(vcx.debug_bounds("accept-patch").is_some());

    // What was written of the other is beside it, and closing the window asks about both.
    let lost = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).loss(cx).text);
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.edit_proposal(3, true, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    vcx.simulate_input("too");
    cancel(vcx, 3);
    assert!(kept(vcx).unwrap().unwrap().contains("too"));
    click(vcx, "close-withdrawn");
    assert!(lost(vcx) && vcx.debug_bounds("close-withdrawn").is_some());
    click(vcx, "close-withdrawn");
    assert!(!lost(vcx));

    // Nothing written, and not there: nothing stays.
    run(vcx, Target::Focused, propose.clone()).unwrap();
    cancel(vcx, 4);
    assert_eq!(kept(vcx), None);
}

#[gpui::test]
fn a_patch_being_applied_refuses_another_decision(cx: &mut TestAppContext) {
    use detente_core::command::ProposalStatus;
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let patch = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,4 +1,4 @@
 one
-two
+TWO
 three
 four
";
    let propose = Command::ProposePatch {
        repo: d.to_path_buf(),
        patch: patch.into(),
        title: None,
    };
    run(cx, Target::Focused, propose).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let decide = |vcx: &mut VisualTestContext, to| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.decide(1, to, window, cx)))
    };

    let outcome = decide(vcx, ProposalStatus::Accepted);
    assert!(matches!(
        outcome,
        Ok(Outcome::Proposal {
            status: ProposalStatus::Pending,
            ..
        })
    ));
    assert_eq!(
        decide(vcx, ProposalStatus::Cancelled),
        Err("git is still working on proposal 1".into())
    );
    vcx.run_until_parked();
    assert!(matches!(
        decide(vcx, ProposalStatus::Cancelled),
        Ok(Outcome::Proposal {
            status: ProposalStatus::Accepted,
            ..
        })
    ));
}

#[gpui::test]
fn a_patch_is_not_applied_over_unsaved_edits(cx: &mut TestAppContext) {
    use detente_core::command::ProposalStatus;
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    // As agents write them: miscounted, and with no newline at the end.
    let propose = Command::ProposePatch {
        repo: d.to_path_buf(),
        patch: "--- a/a.rs\n+++ b/a.rs\n@@ -1,9 +1,9 @@\n one\n-two\n+TWO\n three\n four".into(),
        title: None,
    };
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(cx, Target::Focused, propose).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let code = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        let tab = ws.tabs().find(|tab| tab.id == 1).unwrap();
        tab.view.code().unwrap().clone()
    });
    let click = |vcx: &mut VisualTestContext, selector: &'static str| {
        let at = vcx.debug_bounds(selector).expect(selector).center();
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.run_until_parked();
        vcx.update(|_, cx| ws.update(cx, |ws, _| ws.notice.take()))
    };
    let edit = |vcx: &mut VisualTestContext, text: &str| {
        let text = text.to_owned();
        vcx.update(|window, cx| {
            code.update(cx, |code, cx| {
                (code.editor).update(cx, |editor, cx| editor.set_value(text, window, cx))
            })
        });
        vcx.run_until_parked();
    };
    let read = || std::fs::read_to_string(d.join("a.rs")).unwrap();
    let why = Some("a.rs has unsaved edits: save it first".to_owned());
    let (before, after) = ("one\ntwo\nthree\nfour\n", "one\nTWO\nthree\nfour\n");

    // The agent that waits is told why, with the patch still there to accept.
    let told = |vcx: &mut VisualTestContext| {
        let get = Command::GetProposal { proposal: 1 };
        let wait = Command::Await {
            check: Box::new(get.clone()),
            timeout_ms: 60_000,
        };
        [wait, get].map(|command| match run(vcx, Target::Focused, command) {
            Ok(Outcome::Proposal { status, error, .. }) => (status, error),
            other => panic!("{other:?}"),
        })
    };
    edit(vcx, "mine\n");
    assert_eq!(click(vcx, "accept-patch"), why);
    assert_eq!(read(), before);
    let refused = [ProposalStatus::Failed, ProposalStatus::Pending];
    assert_eq!(told(vcx), refused.map(|status| (status, why.clone())));
    edit(vcx, before);
    assert_eq!(click(vcx, "accept-patch"), None);
    assert_eq!(read(), after);

    // Nor is it taken back over them.
    edit(vcx, "mine\n");
    assert_eq!(click(vcx, "undo-patch"), why);
    assert_eq!(read(), after);
    edit(vcx, after);
    assert_eq!(click(vcx, "undo-patch"), None);
    assert_eq!(read(), before);
}

#[gpui::test]
fn a_patch_that_renames_a_file_waits_for_its_edits_in_another_window(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let propose = Command::ProposePatch {
        repo: d.to_path_buf(),
        patch: "\
diff --git a/a.rs b/c.rs
similarity index 80%
rename from a.rs
rename to c.rs
--- a/a.rs
+++ b/c.rs
@@ -1,4 +1,4 @@
 one
-two
+TWO
 three
 four
"
        .into(),
        title: None,
    };
    run(cx, Target::New, propose).unwrap();
    run(cx, Target::New, open(d, "a.rs", None, None)).unwrap();
    // Sets what the first tab of the second window holds.
    let edit = |cx: &mut TestAppContext, text: &str| {
        let w = cx.update(|cx| cx.global::<Instance>().windows[1].clone());
        let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
        vcx.update(|window, cx| {
            let view = w.workspace.read(cx).panes()[0].tabs[0].view.clone();
            let editor = view.code().unwrap().read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_value(text.to_owned(), window, cx)
            });
        });
        vcx.run_until_parked();
    };
    let click = |cx: &mut TestAppContext, selector: &'static str| {
        let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
        let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
        vcx.run_until_parked();
        let at = vcx.debug_bounds(selector).expect(selector).center();
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.run_until_parked();
        let told = vcx.update(|_, cx| {
            // The bar goes, and the buttons are where they were.
            w.workspace.update(cx, |ws, cx| {
                cx.notify();
                ws.notice.take()
            })
        });
        vcx.run_until_parked();
        told
    };
    let why = Some("a.rs has unsaved edits in another window: save it first".to_owned());

    edit(cx, "mine\n");
    assert_eq!(click(cx, "accept-patch"), why);
    assert!(d.join("a.rs").exists());
    edit(cx, "one\ntwo\nthree\nfour\n");
    assert_eq!(click(cx, "accept-patch"), None);
    assert!(!d.join("a.rs").exists());

    // Taking it back writes the old file again.
    edit(cx, "mine\n");
    assert_eq!(click(cx, "undo-patch"), why);
    edit(cx, "one\ntwo\nthree\nfour\n");
    assert_eq!(click(cx, "undo-patch"), None);
    assert!(d.join("a.rs").exists() && !d.join("c.rs").exists());
}

#[gpui::test]
fn proposed_patches_are_edited_before_they_are_accepted(cx: &mut TestAppContext) {
    use detente_core::command::ProposalStatus;
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let patch = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,4 +1,4 @@
 one
-two
+TWO
 three
 four
";
    run(
        cx,
        Target::Focused,
        Command::ProposePatch {
            repo: d.to_path_buf(),
            patch: patch.into(),
            title: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let get = |vcx: &mut VisualTestContext| match run(
        vcx,
        Target::Focused,
        Command::GetProposal { proposal: 1 },
    ) {
        Ok(Outcome::Proposal {
            status,
            error,
            edited,
            ..
        }) => (status, error, edited),
        other => panic!("{other:?}"),
    };
    let save = |vcx: &mut VisualTestContext, patch: &str| {
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.save_proposal(1, patch.to_owned(), window, cx)
            })
        })
        .unwrap();
        vcx.run_until_parked();
        vcx.update(|_, cx| ws.read(cx).proposals[0].error.clone())
    };
    let editing = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            ws.read(cx).proposals[0]
                .editor
                .as_ref()
                .map(|e| e.read(cx).value().to_string())
        })
    };

    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.edit_proposal(1, true, window, cx)))
        .unwrap();
    assert_eq!(
        editing(vcx).as_deref(),
        Some(patch),
        "the box starts with it"
    );
    let stale = save(vcx, &patch.replace("-two", "-six"));
    assert!(stale.unwrap().starts_with("git apply --check"));
    assert!(editing(vcx).is_some(), "a refused edit stays open");
    assert_eq!(get(vcx).2, None);

    let quiet = patch.replace("+TWO", "+Two");
    assert_eq!(save(vcx, &quiet), None);
    assert_eq!(editing(vcx), None);
    let diff_focused = vcx.update(|window, cx| {
        use gpui::Focusable;
        let diff = ws.read(cx).diff(1).unwrap();
        diff.focus_handle(cx).contains_focused(window, cx)
    });
    assert!(diff_focused, "the focus moves on from the box to the diff");
    // The diff is computed again off the UI thread.
    vcx.run_until_parked();
    let text = vcx.update(|_, cx| ws.read(cx).diff(1).unwrap().read(cx).diff.text.clone());
    assert_eq!(
        text, "one\ntwo\nTwo\nthree\nfour",
        "the diff shows the edit"
    );
    assert_eq!(
        get(vcx),
        (ProposalStatus::Pending, None, Some(quiet.clone()))
    );

    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.decide(1, ProposalStatus::Accepted, window, cx)
        })
    })
    .unwrap();
    vcx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(d.join("a.rs")).unwrap(),
        "one\nTwo\nthree\nfour\n"
    );
    assert_eq!(get(vcx), (ProposalStatus::Accepted, None, Some(quiet)));
    let late =
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.edit_proposal(1, true, window, cx)));
    assert_eq!(late, Err("proposal 1 is decided".into()));
}

#[gpui::test]
fn unsaved_views_are_not_closed(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let (handle, view) = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        (
            window.handle,
            window.workspace.read(cx).view(1).unwrap().clone(),
        )
    });
    cx.update(|cx| {
        handle
            .update(cx, |_, window, cx| {
                let editor = view.read(cx).editor.clone();
                editor.update(cx, |e, cx| e.set_value("changed\n", window, cx));
            })
            .unwrap()
    });
    assert_eq!(
        run(cx, Target::Focused, Command::Close { view: 1 }),
        Err("view 1 has unsaved edits; save them first".into())
    );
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
            columns: None,
            style: Style::Focus,
            path: None,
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

#[gpui::test]
fn the_highlights_panel_shows_each_highlight(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    let mark = |cx: &mut TestAppContext, view, start, end, style| {
        let lines = lines(start, end);
        match run(
            cx,
            Target::Focused,
            Command::Highlight {
                view,
                lines,
                columns: None,
                style,
                path: None,
            },
        ) {
            Ok(Outcome::Highlighted {
                highlight,
                path: None,
            }) => highlight,
            other => panic!("{other:?}"),
        }
    };
    let three = mark(cx, 1, 3, 4, Style::Warning);
    let one = mark(cx, 2, 1, 1, Style::Info);
    let (handle, workspace) = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        (window.handle, window.workspace.clone())
    });
    let listed = cx.update(|cx| workspace.read(cx).listed_highlights(cx));
    let listed: Vec<_> = listed
        .into_iter()
        .map(|h| (h.view, h.id, h.path, h.lines, h.style))
        .collect();
    assert_eq!(
        listed,
        vec![
            (1, three, "a.rs".into(), lines(3, 4), Style::Warning),
            (2, one, "b.rs".into(), lines(1, 1), Style::Info),
        ]
    );

    // View 1 moves to b.rs; showing the a.rs highlight brings its tab and file back.
    let view = cx.update(|cx| workspace.read(cx).view(1).unwrap().clone());
    let b = detente_core::navigate::Location {
        path: "b.rs".into(),
        line: 0,
        column: 0,
    };
    cx.update(|cx| {
        handle
            .update(cx, |_, window, cx| {
                view.update(cx, |code, cx| code.navigate(b, window, cx))
            })
            .unwrap()
    });
    let show = |cx: &mut TestAppContext, id| {
        cx.update(|cx| {
            handle
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| ws.show_highlight(id, window, cx))
                })
                .unwrap()
        })
    };
    show(cx, three).unwrap();
    cx.run_until_parked();
    assert_eq!(
        tabs(cx)[0],
        (
            vec![(1, "a.rs".into(), None, 2), (2, "b.rs".into(), None, 0),],
            0
        ),
        "view 1 is shown at line 3 of a.rs"
    );
    assert_eq!(highlights(cx, 1).1, vec![8..18], "its highlight is drawn");
    cx.update(|cx| {
        handle
            .update(cx, |_, window, cx| {
                view.update(cx, |code, cx| code.go_back(window, cx))
            })
            .unwrap()
    });
    assert_eq!(
        tabs(cx)[0].0[0].1,
        PathBuf::from("b.rs"),
        "back returns to b.rs"
    );
    assert_eq!(show(cx, 99), Err("no highlight 99".into()));
}

#[gpui::test]
fn agent_sessions_title_their_windows_and_are_marked_when_they_disconnect(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let on = |cx: &mut TestAppContext, connection, session: Option<&str>, target, command| {
        let request = Request {
            id: 1,
            target,
            session: session.map(str::to_owned),
            named: false,
            command,
        };
        let running = cx.update(|cx| {
            cx.spawn(async move |cx| {
                detente_gui::instance::run(Some(connection), request, cx).await
            })
        });
        let result = cx.foreground_executor().block_test(running);
        cx.run_until_parked();
        result
    };
    let title = |cx: &mut TestAppContext, window: usize| {
        let handle = cx.update(|cx| cx.global::<Instance>().windows[window].handle);
        VisualTestContext::from_window(handle, cx).window_title()
    };
    let session = |cx: &mut TestAppContext, window: usize| {
        cx.update(|cx| {
            cx.global::<Instance>().windows[window]
                .workspace
                .read(cx)
                .session
                .clone()
                .map(|s| {
                    let connection = match s.link {
                        Link::Connection(c) => Some(c),
                        _ => None,
                    };
                    (s.label, connection)
                })
        })
    };

    // A command without a session (`detente open`) leaves the window to nobody.
    on(cx, 1, None, Target::New, open(d, "a.rs", None, None)).unwrap();
    assert_eq!(session(cx, 0), None);
    // Nor does a session reading the window the user focused, before it has one of its own.
    let selection = Command::GetSelection { view: None };
    on(cx, 9, Some("repo"), Target::Focused, selection).unwrap();
    assert_eq!(session(cx, 0), None);
    // An agent session takes the window it makes, and the one it targets.
    on(
        cx,
        2,
        Some("repo"),
        Target::New,
        open(d, "a.rs", None, None),
    )
    .unwrap();
    assert_eq!(session(cx, 1), Some(("repo".into(), Some(2))));
    assert_eq!(
        title(cx, 1).as_deref(),
        Some("repo - detente: a.rs @ work tree")
    );
    assert_eq!(
        title(cx, 0).as_deref(),
        Some("detente: a.rs @ work tree"),
        "a window of no session has its view's title"
    );
    // Opening another file keeps the label.
    on(
        cx,
        2,
        Some("repo"),
        Target::Window(2),
        open(d, "b.rs", None, None),
    )
    .unwrap();
    assert_eq!(
        title(cx, 1).as_deref(),
        Some("repo - detente: b.rs @ work tree")
    );

    // Another connection closing changes nothing; the session's own marks it.
    cx.update(|cx| instance::connection_closed(1, cx));
    assert_eq!(session(cx, 1), Some(("repo".into(), Some(2))));
    cx.update(|cx| instance::connection_closed(2, cx));
    assert_eq!(session(cx, 1), Some(("repo".into(), None)));
    assert_eq!(
        title(cx, 1).as_deref(),
        Some("repo (disconnected) - detente: b.rs @ work tree")
    );

    // Its next command, on a new connection, takes the window back.
    on(cx, 3, Some("repo"), Target::Window(2), Command::GetLayout).unwrap();
    assert_eq!(session(cx, 1), Some(("repo".into(), Some(3))));
    assert_eq!(
        title(cx, 1).as_deref(),
        Some("repo - detente: b.rs @ work tree")
    );
    assert_eq!(session(cx, 0), None);

    // A label titles the window (`set_label`), and later commands keep it.
    let labeled = Command::DescribeSession {
        label: Some("fix".into()),
        dir: d.into(),
    };
    on(cx, 3, Some("repo"), Target::Window(2), labeled).unwrap();
    on(cx, 3, Some("repo"), Target::Window(2), Command::GetLayout).unwrap();
    assert_eq!(
        title(cx, 1).as_deref(),
        Some("fix - detente: b.rs @ work tree")
    );

    // The views the session opened are marked as the agent's; one opened without a session
    // (`detente open`) in the same window is not, nor is the first window's.
    on(
        cx,
        4,
        None,
        Target::Window(2),
        open(d, "a.rs", Some("HEAD"), None),
    )
    .unwrap();
    let agents = |cx: &mut TestAppContext, window| match on(
        cx,
        4,
        None,
        Target::Window(window),
        Command::GetLayout,
    ) {
        Ok(Outcome::Layout { views, .. }) => views.iter().map(|v| v.agent).collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    assert_eq!(agents(cx, 2), [true, true, false]);
    assert_eq!(agents(cx, 1), [false]);
}

#[gpui::test]
fn the_window_a_session_left_is_found_by_its_name_and_directory(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let on = |cx: &mut TestAppContext, connection, target, command| {
        let request = Request {
            id: 1,
            target,
            session: Some("repo".into()),
            named: false,
            command,
        };
        let running = cx.update(|cx| {
            cx.spawn(async move |cx| instance::run(Some(connection), request, cx).await)
        });
        let result = cx.foreground_executor().block_test(running);
        cx.run_until_parked();
        result
    };
    let describe = |label: Option<&str>| Command::DescribeSession {
        label: label.map(str::to_owned),
        dir: d.into(),
    };
    // What a server that has run for `running` ms is told.
    let left_to = |cx: &mut TestAppContext, dir: &Path, running| {
        let dir = dir.into();
        match on(cx, 9, Target::Focused, Command::LeftWindow { dir, running }) {
            Ok(Outcome::Session { window }) => window,
            other => panic!("{other:?}"),
        }
    };
    let left = |cx: &mut TestAppContext, dir: &Path| left_to(cx, dir, 0);
    let said = |cx: &mut TestAppContext, window: usize| {
        cx.update(|cx| {
            let windows = &cx.global::<Instance>().windows;
            let session = windows[window].workspace.read(cx).session.clone().unwrap();
            session.disconnected()
        })
    };

    on(cx, 1, Target::New, open(d, "a.rs", None, None)).unwrap();
    on(cx, 1, Target::Window(1), describe(Some("fix"))).unwrap();
    assert_eq!(left(cx, d), None, "its session is connected");
    assert_eq!(said(cx, 0), None);

    cx.update(|cx| instance::connection_closed(1, cx));
    assert_eq!(left(cx, d), Some(1));
    assert_eq!(left(cx, &d.join("other")), None);
    assert_eq!(left_to(cx, d, 60_000), None, "one that ran beside it");
    let bar = said(cx, 0).unwrap();
    assert!(bar.starts_with("Agent session \"fix\" disconnected. The next one started in "));

    // The next process takes it back, labeled as it was.
    on(cx, 2, Target::Window(1), describe(None)).unwrap();
    assert_eq!(said(cx, 0), None);
    assert_eq!(left(cx, d), None);
    let label = cx.update(|cx| {
        let session = &cx.global::<Instance>().windows[0]
            .workspace
            .read(cx)
            .session;
        session.as_ref().unwrap().label.clone()
    });
    assert_eq!(label, "fix");

    // Of two left there is no telling which one it is.
    on(cx, 3, Target::New, open(d, "b.rs", None, None)).unwrap();
    on(cx, 3, Target::Window(2), describe(None)).unwrap();
    cx.update(|cx| instance::connection_closed(2, cx));
    cx.update(|cx| instance::connection_closed(3, cx));
    assert_eq!(left(cx, d), None);
}

#[gpui::test]
fn named_sessions_keep_their_window_across_connections_until_ended(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let on =
        |cx: &mut TestAppContext, connection, session: Option<&str>, named, target, command| {
            let request = Request {
                id: 1,
                target,
                session: session.map(str::to_owned),
                named,
                command,
            };
            let running = cx.update(|cx| {
                cx.spawn(async move |cx| {
                    detente_gui::instance::run(Some(connection), request, cx).await
                })
            });
            let result = cx.foreground_executor().block_test(running);
            cx.run_until_parked();
            result
        };
    let find = |cx: &mut TestAppContext, connection, name: &str| {
        let command = Command::SessionWindow { name: name.into() };
        match on(cx, connection, Some(name), true, Target::Focused, command) {
            Ok(Outcome::Session { window }) => window,
            other => panic!("{other:?}"),
        }
    };
    let title = |cx: &mut TestAppContext, window: usize| {
        let handle = cx.update(|cx| cx.global::<Instance>().windows[window].handle);
        VisualTestContext::from_window(handle, cx).window_title()
    };

    assert_eq!(find(cx, 1, "review"), None, "nothing is held yet");
    // An MCP session with the same label is not the named session.
    on(
        cx,
        2,
        Some("review"),
        false,
        Target::New,
        open(d, "a.rs", None, None),
    )
    .unwrap();
    assert_eq!(find(cx, 3, "review"), None);

    // Each command of a named session comes on a connection of its own.
    on(
        cx,
        4,
        Some("review"),
        true,
        Target::New,
        open(d, "b.rs", None, None),
    )
    .unwrap();
    cx.update(|cx| instance::connection_closed(4, cx));
    assert_eq!(
        find(cx, 5, "review"),
        Some(2),
        "the window outlives the connection"
    );
    assert_eq!(
        title(cx, 1).as_deref(),
        Some("review - detente: b.rs @ work tree"),
        "and is not marked disconnected"
    );
    assert_eq!(find(cx, 6, "other"), None, "another name holds nothing");

    // Ending it marks the window disconnected; finding it still finds it, and the next
    // command takes it back.
    let end = Command::EndSession {
        name: "review".into(),
    };
    assert_eq!(
        on(cx, 7, Some("review"), true, Target::Focused, end.clone()),
        Ok(Outcome::Session { window: Some(2) })
    );
    assert_eq!(
        title(cx, 1).as_deref(),
        Some("review (disconnected) - detente: b.rs @ work tree")
    );
    assert_eq!(
        on(cx, 8, Some("review"), true, Target::Focused, end),
        Ok(Outcome::Session { window: None }),
        "an ended session ends nothing more"
    );
    assert_eq!(find(cx, 9, "review"), Some(2));
    on(
        cx,
        10,
        Some("review"),
        true,
        Target::Window(2),
        Command::GetLayout,
    )
    .unwrap();
    assert_eq!(
        title(cx, 1).as_deref(),
        Some("review - detente: b.rs @ work tree")
    );

    // An MCP session's window is not ended by name, nor marked when a named one's connection
    // closes.
    cx.update(|cx| instance::connection_closed(10, cx));
    assert_eq!(
        title(cx, 0).as_deref(),
        Some("review - detente: a.rs @ work tree")
    );
    let end = Command::EndSession {
        name: "review".into(),
    };
    on(cx, 11, Some("review"), true, Target::Focused, end).unwrap();
    assert_eq!(
        title(cx, 0).as_deref(),
        Some("review - detente: a.rs @ work tree")
    );
}

#[gpui::test]
fn back_and_forward_go_through_the_views_shown(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "a.rs", Some("HEAD"), None)).unwrap();
    let (handle, workspace) = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        (window.handle, window.workspace.clone())
    });
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.run_until_parked();
    let secondary = detente_gui::SECONDARY;
    let back = format!("{secondary}-[");
    let forward = format!("{secondary}-]");
    let shown = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let ws = workspace.read(cx);
            let id = ws.shown().unwrap();
            let path = ws.view(id).unwrap().read(cx).location.path.clone();
            (id, path)
        })
    };

    assert_eq!(shown(vcx), (3, "a.rs".into()));
    vcx.simulate_keystrokes(&back);
    assert_eq!(shown(vcx), (2, "b.rs".into()));
    vcx.simulate_keystrokes(&back);
    assert_eq!(shown(vcx), (1, "a.rs".into()));
    vcx.simulate_keystrokes(&back);
    assert_eq!(
        shown(vcx),
        (1, "a.rs".into()),
        "nothing before the first view"
    );
    vcx.simulate_keystrokes(&forward);
    assert_eq!(shown(vcx), (2, "b.rs".into()));

    // Inside a code view, its own history comes first.
    vcx.update(|window, cx| {
        let view = workspace.read(cx).view(2).unwrap().clone();
        view.update(cx, |view, cx| {
            let to = detente_core::navigate::Location {
                path: "a.rs".into(),
                line: 0,
                column: 0,
            };
            view.navigate(to, window, cx)
        })
    });
    assert_eq!(shown(vcx), (2, "a.rs".into()));
    vcx.simulate_keystrokes(&back);
    assert_eq!(shown(vcx), (2, "b.rs".into()), "back within the view");
    vcx.simulate_keystrokes(&back);
    assert_eq!(shown(vcx), (1, "a.rs".into()), "then to the view before");

    // The other keys work too, and closed views are skipped.
    vcx.simulate_keystrokes(&format!("{secondary}-alt-right"));
    assert_eq!(shown(vcx), (2, "b.rs".into()));
    vcx.simulate_keystrokes(&format!("{secondary}-alt-right"));
    assert_eq!(shown(vcx), (2, "a.rs".into()), "forward within the view");
    vcx.simulate_keystrokes(&format!("{secondary}-alt-right"));
    assert_eq!(shown(vcx).0, 3);
    vcx.update(|window, cx| workspace.update(cx, |ws, cx| ws.close(2, window, cx)))
        .unwrap();
    assert_eq!(shown(vcx).0, 3);
    vcx.simulate_keystrokes(&format!("{secondary}-alt-left"));
    assert_eq!(shown(vcx).0, 1, "the closed view is skipped");

    // Showing a view drops what was ahead.
    vcx.update(|window, cx| workspace.update(cx, |ws, cx| ws.activate(1, 1, window, cx)));
    assert_eq!(shown(vcx).0, 3);
    vcx.simulate_keystrokes(&forward);
    assert_eq!(shown(vcx).0, 3, "nothing ahead");
    vcx.simulate_keystrokes(&back);
    assert_eq!(shown(vcx).0, 1);
}

#[gpui::test]
fn back_leaves_the_pane_a_click_went_to(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    for (path, rev) in [("a.rs", None), ("b.rs", None), ("a.rs", Some("HEAD"))] {
        run(cx, Target::Focused, open(d, path, rev, None)).unwrap();
    }
    let views = |views: &[u64], active| pane(None, views, Some(active));
    set(cx, row(vec![views(&[1], 1), views(&[2, 3], 3)])).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let ws = w.workspace.clone();
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let show = |vcx: &mut VisualTestContext, pane: usize| {
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                let pane = ws.panes()[pane].id;
                ws.activate(pane, 0, window, cx);
                ws.visited.clear();
            })
        });
        vcx.run_until_parked();
    };
    let shown = |vcx: &mut VisualTestContext| ws.read_with(vcx, |ws, _| ws.shown());
    let click = |vcx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>| {
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let secondary = detente_gui::SECONDARY;
    let back = format!("{secondary}-[");

    // On a tab behind another there: the one in front was never looked at.
    show(vcx, 0);
    let tab = vcx.debug_bounds("tab-2").expect("the tab of b.rs");
    click(vcx, tab.center());
    assert_eq!(shown(vcx), Some(2));
    vcx.simulate_keystrokes(&back);
    assert_eq!(shown(vcx), Some(1));

    // In the text of the one in front, and from there on its other tab.
    let strip = vcx.debug_bounds("tabs-3").expect("the tab strip");
    let text = gpui::point(strip.center().x, strip.bottom() + gpui::px(120.));
    click(vcx, text);
    assert_eq!(shown(vcx), Some(2));
    let tab = vcx.debug_bounds("tab-3").expect("the tab of a.rs");
    click(vcx, tab.center());
    assert_eq!(shown(vcx), Some(3));
    vcx.simulate_keystrokes(&back);
    assert_eq!(shown(vcx), Some(2));
    vcx.simulate_keystrokes(&back);
    assert_eq!(shown(vcx), Some(1));
}

#[gpui::test]
fn a_file_open_in_two_panes_is_shown_in_the_one_with_the_keys(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.dispatch_action(detente_gui::SplitRight);
    vcx.run_until_parked();
    assert_eq!(layout(vcx).1, 2);
    run(vcx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    assert_eq!(layout(vcx).1, 2);
    run(vcx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    assert_eq!(layout(vcx).1, 2, "not in the first pane");
    let shown = w.workspace.read_with(vcx, |ws, _| ws.shown());
    assert_eq!(shown, Some(2));
}

#[gpui::test]
fn what_is_read_slowly_opens_behind_what_was_opened_since(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(d, &["commit", "-qam", "two"]);
    std::fs::write(d.join("a.rs"), "one\ntwo\nthree\nfour\nfive\n").unwrap();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let ws = w.workspace.clone();
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let repo = detente_core::git::Repo::discover(d).unwrap();
    // What each tab shows, the shown one, and what is told.
    let state = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        ws.read_with(vcx, |ws, cx| {
            let tabs = ws.panes()[0].tabs.iter().map(|tab| match &tab.view {
                View::Diff(diff) => diff.read(cx).base.clone(),
                view => view.label(cx),
            });
            (tabs.collect::<Vec<_>>(), ws.shown(), ws.notice.clone())
        })
    };

    // Of two diffs asked for, only the last opens.
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            for base in ["HEAD~1", "HEAD"] {
                ws.show_changes_from(move |_| Ok(base.into()), window, cx);
            }
            assert_eq!(ws.panes()[0].tabs.len(), 1, "read off the UI thread");
        })
    });
    let tabs = |tabs: &[&str]| tabs.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
    assert_eq!(state(vcx), (tabs(&["a.rs", "HEAD"]), Some(2), None));

    // The file opened while one is read stays in front with the keys.
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.show_changes_from(|_| Ok("HEAD~1".into()), window, cx);
            ws.open(repo.clone(), None, "b.rs".into(), None, None, window, cx)
                .unwrap();
        })
    });
    let (shows, shown, told) = state(vcx);
    assert_eq!(shows, tabs(&["a.rs", "HEAD", "b.rs", "HEAD~1"]));
    assert_eq!(shown, Some(3));
    let told = told.expect("what opened");
    assert!(told.ends_with(" is open in another tab"), "{told}");
    let keys = vcx.update(|window, cx| {
        let editor = ws.read(cx).view(3).unwrap().read(cx).editor.clone();
        gpui::Focusable::focus_handle(editor.read(cx), cx).contains_focused(window, cx)
    });
    assert!(keys, "b.rs has the keys");
    let secondary = detente_gui::SECONDARY;
    vcx.simulate_keystrokes(&format!("{secondary}-["));
    assert_eq!(state(vcx).1, Some(2), "back is as if it had not opened");

    // So does a repository's folder.
    let other = self::repo();
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_path(other.path(), window, cx);
            assert_eq!(ws.panes()[0].tabs.len(), 4);
        })
    });
    let (shows, shown, _) = state(vcx);
    assert_eq!(
        (shows.len(), shown),
        (5, Some(5)),
        "nothing else was opened"
    );
}

#[gpui::test]
fn closing_the_shown_tab_shows_the_one_used_last(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "a.rs", Some("HEAD"), None)).unwrap();
    let (handle, workspace) = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        (window.handle, window.workspace.clone())
    });
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.run_until_parked();
    let shown = |cx: &mut VisualTestContext| cx.update(|_, cx| workspace.read(cx).shown());
    let close = |cx: &mut VisualTestContext, view| {
        cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.close(view, window, cx)))
            .unwrap();
        cx.run_until_parked();
    };
    let notice = |cx: &mut VisualTestContext| cx.update(|_, cx| workspace.read(cx).notice.clone());

    vcx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            let pane = ws.panes()[0].id;
            ws.activate(pane, 0, window, cx);
            ws.activate(pane, 1, window, cx);
        })
    });
    assert_eq!(shown(vcx), Some(2));
    close(vcx, 2);
    assert_eq!(shown(vcx), Some(1), "used last, not the neighbor");

    close(vcx, 3);
    close(vcx, 1);
    vcx.dispatch_action(detente_gui::FileHistory);
    assert_eq!(notice(vcx).as_deref(), Some("no file is shown"));
}

#[gpui::test]
fn tabs_move_between_panes_and_within_one(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "a.rs", Some("HEAD"), None)).unwrap();
    let (handle, workspace) = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        (window.handle, window.workspace.clone())
    });
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.run_until_parked();
    let secondary = detente_gui::SECONDARY;

    vcx.simulate_keystrokes(&format!("{secondary}-\\"));
    assert_eq!(
        layout(vcx).0,
        row(vec![
            pane(Some(1), &[1, 2], Some(2)),
            pane(Some(2), &[3], Some(3))
        ])
    );
    vcx.simulate_keystrokes(&format!("{secondary}-k shift-left"));
    assert_eq!(
        layout(vcx),
        (pane(Some(1), &[1, 2, 3], Some(3)), 1),
        "the emptied pane closes"
    );
    vcx.simulate_keystrokes(&format!("{secondary}-k shift-right"));
    assert_eq!(layout(vcx).1, 1, "with one pane, nothing moves");

    vcx.simulate_keystrokes(&format!("{secondary}-\\"));
    let move_tab = |cx: &mut VisualTestContext, view, to, at| {
        cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.move_tab(view, to, at, window, cx)))
    };
    move_tab(vcx, 1, 3, Some(0)).unwrap();
    assert_eq!(
        layout(vcx),
        (
            row(vec![
                pane(Some(1), &[2], Some(2)),
                pane(Some(3), &[1, 3], Some(1))
            ]),
            3
        ),
        "a tab dropped on another goes before it"
    );
    move_tab(vcx, 1, 3, None).unwrap();
    assert_eq!(
        layout(vcx).0,
        row(vec![
            pane(Some(1), &[2], Some(2)),
            pane(Some(3), &[3, 1], Some(1))
        ]),
        "and on the pane, last"
    );
    move_tab(vcx, 1, 3, Some(0)).unwrap();
    assert_eq!(
        layout(vcx).0,
        row(vec![
            pane(Some(1), &[2], Some(2)),
            pane(Some(3), &[1, 3], Some(1))
        ])
    );
    assert_eq!(move_tab(vcx, 9, 3, None), Err("no view 9".into()));
    assert_eq!(move_tab(vcx, 1, 9, None), Err("no pane 9".into()));
}

#[gpui::test]
fn the_activity_list_keeps_its_latest_entries(cx: &mut TestAppContext) {
    use detente_gui::activity::{ACTIVITY_LIMIT, Did};

    cx.update(detente_gui::init);
    let dir = repo();
    run(cx, Target::Focused, open(dir.path(), "a.rs", None, None)).unwrap();
    let (handle, workspace) = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        (window.handle, window.workspace.clone())
    });
    let record = |cx: &mut TestAppContext, from: usize, to: usize| {
        cx.update(|cx| {
            workspace.update(cx, |ws, cx| {
                for line in from..=to {
                    let did = Did::Opened {
                        lines: Some(lines(line, line)),
                    };
                    ws.record(1, Some("a.rs".into()), did, cx)
                }
            })
        })
    };
    record(cx, 1, ACTIVITY_LIMIT);
    cx.update(|cx| {
        handle
            .update(cx, |_, window, cx| {
                workspace.update(cx, |ws, cx| {
                    ws.show_activity(ACTIVITY_LIMIT - 1, window, cx)
                })
            })
            .unwrap()
    })
    .unwrap();
    // Three more push out the oldest three, and the entry shown keeps its place.
    record(cx, ACTIVITY_LIMIT + 1, ACTIVITY_LIMIT + 3);
    cx.update(|cx| {
        let ws = workspace.read(cx);
        assert_eq!(ws.activity.len(), ACTIVITY_LIMIT);
        assert_eq!(
            ws.activity[0].summary(),
            "open a.rs:4",
            "the open and lines 1-3 went"
        );
        assert_eq!(ws.activity_at, Some(ACTIVITY_LIMIT - 4));
        let shown = &ws.activity[ws.activity_at.unwrap()];
        assert_eq!(shown.summary(), format!("open a.rs:{ACTIVITY_LIMIT}"));
    });

    // The panel follows what is added, until it is scrolled to an older entry.
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.update(|_, cx| {
        workspace.update(cx, |ws, cx| {
            ws.activity_at = None;
            ws.toggle_side_panel(cx);
            cx.notify();
        })
    });
    let drawn = |vcx: &mut VisualTestContext, entry: usize| {
        vcx.run_until_parked();
        let row: &'static str = format!("activity-{entry}").leak();
        vcx.debug_bounds(row).is_some()
    };
    record(vcx, 1, 1);
    assert!(drawn(vcx, ACTIVITY_LIMIT - 1));
    record(vcx, 2, 2);
    assert!(drawn(vcx, ACTIVITY_LIMIT - 1));
    vcx.update(|window, cx| workspace.update(cx, |ws, cx| ws.show_activity(5, window, cx)))
        .unwrap();
    assert!(drawn(vcx, 5));
    record(vcx, 3, 3);
    assert!(drawn(vcx, 5));
    assert!(!drawn(vcx, ACTIVITY_LIMIT - 1));
}

#[gpui::test]
fn the_activity_list_steps_through_what_commands_did(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(
        cx,
        Target::Focused,
        open(d, "a.rs", None, Some(lines(2, 3))),
    )
    .unwrap();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    let highlight = Command::Highlight {
        view: 1,
        lines: lines(1, 1),
        columns: None,
        style: Style::Warning,
        path: None,
    };
    let Ok(Outcome::Highlighted {
        highlight,
        path: None,
    }) = run(cx, Target::Focused, highlight)
    else {
        panic!("not highlighted");
    };
    let (handle, workspace) = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        (window.handle, window.workspace.clone())
    });
    let entries = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let ws = workspace.read(cx);
            let entries = ws
                .activity
                .iter()
                .map(|e| (e.summary(), ws.activity_live(e, cx)))
                .collect::<Vec<_>>();
            (entries, ws.activity_at)
        })
    };
    let live = |summary: &str| (summary.to_owned(), true);
    assert_eq!(
        entries(cx),
        (
            vec![
                live("open a.rs:2-3"),
                live("open b.rs"),
                live("highlight a.rs:1")
            ],
            None
        )
    );
    let step = |cx: &mut TestAppContext, forward| {
        let result = cx.update(|cx| {
            handle
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| ws.step_activity(forward, window, cx))
                })
                .unwrap()
        });
        cx.run_until_parked();
        result
    };
    let shown = |cx: &mut TestAppContext| {
        let (tabs, active) = tabs(cx).remove(0);
        let (_, path, _, line) = tabs[active].clone();
        (path, line)
    };

    step(cx, true).unwrap();
    assert_eq!(shown(cx), ("a.rs".into(), 1), "the open, at its lines");
    // The key steps too.
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.simulate_keystrokes(match detente_gui::SECONDARY {
        "cmd" => "cmd-alt-]",
        _ => "alt-]",
    });
    assert_eq!(entries(vcx).1, Some(1));
    assert_eq!(shown(vcx), ("b.rs".into(), 0));
    step(vcx, true).unwrap();
    assert_eq!(shown(vcx), ("a.rs".into(), 0), "the highlight's line");
    assert_eq!(step(vcx, true), Err("no more activity".into()));

    // In vim mode, [a and ]a step from a code view.
    let vim = |cx: &mut VisualTestContext, on: bool| {
        let settings = detente_core::settings::Settings::parse(&format!("vim = {on}")).unwrap();
        cx.update(|_, cx| detente_gui::settings::set(settings, cx));
        cx.run_until_parked();
    };
    vim(vcx, true);
    vcx.simulate_keystrokes("[ a");
    assert_eq!(entries(vcx).1, Some(1));
    assert_eq!(shown(vcx), ("b.rs".into(), 0));
    vcx.simulate_keystrokes("] a");
    assert_eq!(entries(vcx).1, Some(2));
    vim(vcx, false);

    // A cleared highlight is dimmed and stepped over. A closed view can be opened again.
    run(
        vcx,
        Target::Focused,
        Command::Clear {
            view: None,
            highlight: Some(highlight),
            owner: None,
        },
    )
    .unwrap();
    run(vcx, Target::Focused, Command::Close { view: 2 }).unwrap();
    let (listed, at) = entries(vcx);
    assert_eq!(
        listed.iter().map(|(_, live)| *live).collect::<Vec<_>>(),
        [true, true, false]
    );
    assert_eq!(at, Some(2));
    assert_eq!(tabs(vcx)[0].0.len(), 1);
    step(vcx, false).unwrap();
    assert_eq!(entries(vcx).1, Some(1));
    assert_eq!(tabs(vcx)[0].0.len(), 2, "b.rs is open again");
    assert_eq!(shown(vcx), ("b.rs".into(), 0));
    // Its entry is of the new view.
    let view = vcx.cx.update(|cx| workspace.read(cx).activity[1].view);
    assert_eq!(view, tabs(vcx)[0].0[1].0);
    assert_ne!(view, 2);
    step(vcx, false).unwrap();
    assert_eq!(entries(vcx).1, Some(0));

    cx.update(|cx| workspace.update(cx, |ws, cx| ws.clear_activity(cx)));
    assert_eq!(entries(cx), (Vec::new(), None));
}

#[gpui::test]
fn closing_a_workspace_window_with_unsaved_edits_asks_first(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    run(
        cx,
        Target::Focused,
        open(dir.path(), "a.rs", None, Some(lines(2, 3))),
    )
    .unwrap();
    let handle = cx.update(|cx| cx.global::<Instance>().windows[0].handle);
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.run_until_parked();
    vcx.simulate_input("x");
    assert!(!vcx.simulate_close(), "held back");
    let (_, detail) = vcx.pending_prompt().unwrap();
    assert_eq!(detail, "a.rs has unsaved edits, which closing loses.");
    vcx.simulate_prompt_answer("Cancel");
    vcx.run_until_parked();
    assert_eq!(vcx.read(|cx| cx.windows().len()), 1);
    assert!(!vcx.simulate_close());
    vcx.simulate_prompt_answer("Discard");
    vcx.run_until_parked();
    assert_eq!(vcx.read(|cx| cx.windows().len()), 0);
}

#[gpui::test]
fn the_side_panel_is_resized_and_hidden(cx: &mut TestAppContext) {
    use detente_gui::workspace::{MIN_SIDE_WIDTH, SIDE_WIDTH};
    cx.update(detente_gui::init);
    let dir = repo();
    run(
        cx,
        Target::Focused,
        open(dir.path(), "a.rs", None, Some(lines(2, 3))),
    )
    .unwrap();
    let (handle, workspace) = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        (window.handle, window.workspace.clone())
    });
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.run_until_parked();
    let state = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        workspace.read_with(cx, |ws, _| (ws.side_width, ws.side_panel_hidden()))
    };
    // With only the activity in it, it starts hidden.
    assert_eq!(state(vcx), (SIDE_WIDTH, true));
    vcx.simulate_keystrokes(&format!("{}-alt-b", detente_gui::SECONDARY));
    assert_eq!(state(vcx), (SIDE_WIDTH, false));

    let size = |cx: &mut VisualTestContext, width: f32| {
        cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.set_side_width(width, window, cx)));
        state(cx).0
    };
    assert_eq!(size(vcx, 500.), 500.);
    assert_eq!(
        size(vcx, 10.),
        MIN_SIDE_WIDTH,
        "not narrower than the minimum"
    );
    let window = vcx.update(|window, _| f32::from(window.viewport_size().width));
    assert!(
        size(vcx, 10_000.) <= window * 0.7,
        "leaves most of the window"
    );

    vcx.simulate_keystrokes(&format!("{}-alt-b", detente_gui::SECONDARY));
    assert!(state(vcx).1, "hidden by the key");
    vcx.simulate_keystrokes(&format!("{}-alt-b", detente_gui::SECONDARY));
    assert!(!state(vcx).1, "shown by it again");
}

#[gpui::test]
fn the_panels_narrow_with_the_window(cx: &mut TestAppContext) {
    use detente_gui::tree::{MIN_TREE_WIDTH, TREE_WIDTH};
    use detente_gui::workspace::{MIN_SIDE_WIDTH, SIDE_WIDTH};
    cx.update(detente_gui::init);
    let dir = repo();
    let lines = Some(lines(2, 3));
    run(cx, Target::Focused, open(dir.path(), "a.rs", None, lines)).unwrap();
    let (handle, workspace) = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        (window.handle, window.workspace.clone())
    });
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.simulate_keystrokes(&format!("{}-alt-b", detente_gui::SECONDARY));
    let mut widths = |width: f32| {
        vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(700.)));
        vcx.run_until_parked();
        ["file-tree", "side"].map(|id| f32::from(vcx.debug_bounds(id).unwrap().size.width))
    };
    assert_eq!(widths(1400.), [TREE_WIDTH, SIDE_WIDTH]);
    // The side panel gives way first, then the tree, neither past its least.
    assert_eq!(widths(920.), [TREE_WIDTH, SIDE_WIDTH - 100.]);
    assert_eq!(widths(800.), [TREE_WIDTH - 60., MIN_SIDE_WIDTH]);
    assert_eq!(widths(500.), [MIN_TREE_WIDTH, MIN_SIDE_WIDTH]);
    // They are as wide as they were set once there is room.
    assert_eq!(widths(1400.), [TREE_WIDTH, SIDE_WIDTH]);
    let set = workspace.read_with(vcx, |ws, _| (ws.tree.width, ws.side_width));
    assert_eq!(set, (TREE_WIDTH, SIDE_WIDTH));
}

#[gpui::test]
fn an_agents_window_with_nothing_waiting_hides_its_side_panel(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    run(cx, Target::Focused, open(dir.path(), "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let hidden = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| ws.read(cx).side().unwrap().hidden)
    };
    // Its message section is there with nothing written.
    vcx.update(|_, cx| {
        ws.update(cx, |ws, cx| {
            ws.session = Some(detente_gui::workspace::AgentSession::new(
                "s".into(),
                detente_gui::workspace::Link::Named,
            ));
            cx.notify();
        })
    });
    assert!(!hidden(vcx));
    let key = format!("{}-alt-b", detente_gui::SECONDARY);
    vcx.simulate_keystrokes(&key);
    assert!(hidden(vcx));
    assert!(vcx.debug_bounds("side-waits").is_none());
    // Writing a message shows it, until it is dropped.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.compose_message(window, cx)));
    assert!(!hidden(vcx));
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.cancel_message(window, cx)));
    assert!(hidden(vcx));
    vcx.simulate_keystrokes(&key);
    assert!(!hidden(vcx));
}

#[gpui::test]
fn windows_open_with_the_size_place_and_widths_kept(cx: &mut TestAppContext) {
    use detente_core::recent::{Layout, load_layout, save_layout};
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("layout.json");
    let kept = Layout {
        x: 50.,
        y: 60.,
        width: 1000.,
        height: 700.,
        side_width: Some(420.),
        tree_width: Some(300.),
        conflicts_width: None,
        tree_hidden: false,
        side_hidden: false,
        maximized: false,
        folded: Default::default(),
    };
    save_layout(&file, &kept).unwrap();
    cx.update(|cx| {
        detente_gui::init(cx);
        detente_gui::layout::init_at(file.clone(), cx);
    });
    let dir = repo();
    run(cx, Target::Focused, open(dir.path(), "a.rs", None, None)).unwrap();
    let (handle, workspace) = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        (window.handle, window.workspace.clone())
    });
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.run_until_parked();
    let bounds = vcx.update(|window, _| window.window_bounds().get_bounds());
    assert_eq!(
        (
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height)
        ),
        (50., 60., 1000., 700.)
    );
    let widths = workspace.read_with(vcx, |ws, _| (ws.side_width, ws.tree.width));
    assert_eq!(widths, (420., 300.));

    // A width dragged is written shortly after, once.
    vcx.update(|window, cx| workspace.update(cx, |ws, cx| ws.set_side_width(480., window, cx)));
    vcx.update(|window, cx| workspace.update(cx, |ws, cx| ws.set_tree_width(260., window, cx)));
    assert_eq!(load_layout(&file), Some(kept), "not yet");
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    vcx.run_until_parked();
    let written = load_layout(&file).unwrap();
    assert_eq!(
        (written.side_width, written.tree_width, written.width),
        (Some(480.), Some(260.), 1000.)
    );

    // Another window opens below and right of it, with the widths.
    run(cx, Target::New, open(dir.path(), "a.rs", None, None)).unwrap();
    let (handle, workspace) = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[1].clone();
        (window.handle, window.workspace.clone())
    });
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.run_until_parked();
    let origin = vcx.update(|window, _| window.window_bounds().get_bounds().origin);
    assert_eq!((f32::from(origin.x), f32::from(origin.y)), (78., 88.));
    let widths = workspace.read_with(vcx, |ws, _| (ws.side_width, ws.tree.width));
    assert_eq!(widths, (480., 260.));

    // Panels hidden are hidden in the next window, and a maximized one opens so.
    vcx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.toggle_file_tree(window, cx);
            // The activity alone starts hidden: the first toggle shows it.
            ws.toggle_side_panel(cx);
            ws.toggle_side_panel(cx);
        })
    });
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    vcx.run_until_parked();
    let written = load_layout(&file).unwrap();
    assert!(written.tree_hidden && written.side_hidden);
    run(cx, Target::New, open(dir.path(), "a.rs", None, None)).unwrap();
    let third = cx.update(|cx| cx.global::<Instance>().windows[2].workspace.clone());
    let hidden = third.read_with(cx, |ws, _| (ws.tree.hidden, ws.side_hidden));
    assert_eq!(hidden, (true, true));

    save_layout(
        &file,
        &Layout {
            maximized: true,
            ..kept
        },
    )
    .unwrap();
    let opening = cx.update(|cx| {
        detente_gui::layout::init_at(file.clone(), cx);
        let size = gpui::size(gpui::px(800.), gpui::px(600.));
        detente_gui::layout::window_bounds(size, cx)
    });
    assert!(matches!(opening, gpui::WindowBounds::Maximized(_)));
}

#[gpui::test]
fn agent_moves_wait_while_the_user_is_busy_and_not_following(cx: &mut TestAppContext) {
    use detente_core::settings::Settings;
    use detente_gui::follow::Pending;
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    let (handle, workspace) = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        (window.handle, window.workspace.clone())
    });
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.run_until_parked();
    let state = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let ws = workspace.read(cx);
            let line = |view| ws.view(view).unwrap().read(cx).location.line;
            (ws.shown(), line(1), ws.pending.clone())
        })
    };
    let pending = |view, lines, path: Option<&str>| {
        Some(Pending {
            view,
            lines,
            path: path.map(Into::into),
        })
    };
    let scroll = |view, lines| Command::Scroll {
        view,
        lines: Some(lines),
        path: None,
    };
    let focus = |view| Command::Focus {
        view: Some(view),
        pane: None,
    };

    // A key press makes the user busy; while following, the agent's moves still happen.
    vcx.simulate_keystrokes("alt-[");
    assert!(vcx.update(|_, cx| workspace.read(cx).busy()));
    run(
        vcx,
        Target::Focused,
        open(d, "a.rs", None, Some(lines(2, 2))),
    )
    .unwrap();
    assert_eq!(state(vcx), (Some(1), 1, None));
    run(vcx, Target::Focused, focus(2)).unwrap();

    // Not following: views open and update, but nothing the user sees moves.
    let held = Settings::parse("follow_agent = false").unwrap();
    vcx.update(|_, cx| detente_gui::settings::set(held, cx));
    let moved = run(
        vcx,
        Target::Focused,
        open(d, "a.rs", None, Some(lines(3, 3))),
    );
    assert_eq!(
        moved,
        Ok(Outcome::Opened {
            window: 1,
            view: 1,
            highlight: Some(2),
            held: true,
            edits: Default::default(),
        }),
        "the agent is told its move was held"
    );
    assert_eq!(
        state(vcx),
        (Some(2), 1, pending(1, Some(lines(3, 3)), None))
    );
    let place = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| workspace.read(cx).pending_place(cx))
            .unwrap()
    };
    assert_eq!(place(vcx), "a.rs, line 3");
    let held_layout = |outcome| match outcome {
        Ok(Outcome::Layout { held, .. }) => held,
        other => panic!("{other:?}"),
    };
    assert!(held_layout(run(vcx, Target::Focused, focus(1))));
    assert!(!held_layout(run(vcx, Target::Focused, Command::GetLayout)));
    run(vcx, Target::Focused, open(d, "a.rs", Some("HEAD"), None)).unwrap();
    assert_eq!(
        state(vcx),
        (Some(2), 1, pending(3, None, None)),
        "a new tab"
    );
    assert_eq!(place(vcx), "a.rs (HEAD)");
    assert_eq!(layout(vcx).0, pane(Some(1), &[1, 2, 3], Some(2)));
    // Scrolling the view the user is in waits too.
    assert_eq!(
        run(vcx, Target::Focused, scroll(2, lines(4, 4))),
        Err("line 4 is not in b.rs, which has 1 line".into())
    );
    run(vcx, Target::Focused, scroll(1, lines(4, 4))).unwrap();
    assert_eq!(
        state(vcx),
        (Some(2), 1, pending(1, Some(lines(4, 4)), None))
    );
    run(vcx, Target::Focused, focus(1)).unwrap();
    assert_eq!(
        state(vcx),
        (Some(2), 1, pending(1, Some(lines(4, 4)), None)),
        "focusing the pending view keeps its lines"
    );

    // The key goes there.
    let there = match detente_gui::SECONDARY {
        "cmd" => "cmd-ctrl-g",
        _ => "alt-g",
    };
    vcx.simulate_keystrokes(there);
    assert_eq!(state(vcx), (Some(1), 3, None));
    vcx.simulate_keystrokes(there);
    assert_eq!(state(vcx), (Some(1), 3, None), "nothing pending");

    // A move the window follows drops a pending one.
    run(vcx, Target::Focused, focus(2)).unwrap();
    assert_eq!(state(vcx).2, pending(2, None, None));
    let following = Settings::default();
    vcx.update(|_, cx| detente_gui::settings::set(following, cx));
    run(vcx, Target::Focused, focus(3)).unwrap();
    assert_eq!(state(vcx), (Some(3), 3, None));

    // Held, the agent closing a view the user is not in leaves the focus where it is.
    let held = Settings::parse("follow_agent = false").unwrap();
    vcx.update(|_, cx| detente_gui::settings::set(held, cx));
    let tree_focused = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| workspace.update(cx, |ws, cx| ws.tree_focus(cx).is_focused(window)))
    };
    let view_focused = |vcx: &mut VisualTestContext, id| {
        vcx.update(|window, cx| {
            let ws = workspace.read(cx);
            let tab = ws.tabs().find(|t| t.id == id).unwrap();
            tab.view.focus_handle(cx).is_focused(window)
        })
    };
    vcx.dispatch_action(detente_gui::FocusFileTree);
    vcx.run_until_parked();
    assert!(tree_focused(vcx));
    vcx.update(|_, cx| workspace.update(cx, |ws, _| ws.touched()));
    run(vcx, Target::Focused, Command::Close { view: 2 }).unwrap();
    vcx.run_until_parked();
    assert!(tree_focused(vcx), "the tree keeps the focus");
    // Closing the view the user is in hands the focus on.
    vcx.update(|window, cx| {
        workspace.update(cx, |ws, cx| ws.focus_view(Some(3), None, window, cx))
    })
    .unwrap();
    vcx.run_until_parked();
    assert!(view_focused(vcx, 3));
    vcx.update(|_, cx| workspace.update(cx, |ws, _| ws.touched()));
    run(vcx, Target::Focused, Command::Close { view: 3 }).unwrap();
    vcx.run_until_parked();
    assert!(view_focused(vcx, 1), "to the view shown next");

    // A layout the agent sets leaves the focus where the user has it.
    vcx.dispatch_action(detente_gui::FocusFileTree);
    vcx.run_until_parked();
    vcx.update(|_, cx| workspace.update(cx, |ws, _| ws.touched()));
    let (now, _) = layout(vcx);
    set(vcx, now).unwrap();
    vcx.run_until_parked();
    assert!(tree_focused(vcx), "the tree keeps the focus");

    // One of new panes, the old ones gone, is focused: views open in it.
    let Ok(Outcome::Opened { view: b, .. }) =
        run(vcx, Target::Focused, open(d, "b.rs", None, None))
    else {
        panic!("not opened");
    };
    vcx.update(|_, cx| workspace.update(cx, |ws, _| ws.touched()));
    set(
        vcx,
        row(vec![pane(None, &[1], None), pane(None, &[b], None)]),
    )
    .unwrap();
    vcx.run_until_parked();
    assert!(tree_focused(vcx), "the tree keeps the focus");
    let focused = layout(vcx).1;
    let panes: Vec<u64> =
        vcx.update(|_, cx| workspace.read(cx).panes().iter().map(|p| p.id).collect());
    assert!(panes.contains(&focused), "{focused} in {panes:?}");
    run(vcx, Target::Focused, open(d, "a.rs", None, None)).unwrap();

    // So is another when the agent closes the focused one's last view.
    vcx.update(|_, cx| workspace.update(cx, |ws, _| ws.touched()));
    let shown = vcx.update(|_, cx| workspace.read(cx).shown()).unwrap();
    run(vcx, Target::Focused, Command::Close { view: shown }).unwrap();
    vcx.run_until_parked();
    assert!(tree_focused(vcx), "the tree keeps the focus");
    let focused = layout(vcx).1;
    let panes: Vec<u64> =
        vcx.update(|_, cx| workspace.read(cx).panes().iter().map(|p| p.id).collect());
    assert_eq!(panes, [focused]);
    assert!(vcx.update(|_, cx| workspace.read(cx).shown()).is_some());
}

#[gpui::test]
fn an_agent_s_moves_leave_the_keys_where_the_user_writes(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    let shown = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).shown());
    let held = |outcome| match outcome {
        Ok(Outcome::Opened { held, view, .. }) => (view, held),
        other => panic!("{other:?}"),
    };

    // A file being typed in stays in front, though the window follows the agent.
    vcx.simulate_input("// ");
    let opened = run_for(
        Some("a"),
        vcx,
        Target::Window(1),
        open(d, "b.rs", None, None),
    );
    assert_eq!(held(opened), (2, true));
    assert_eq!(shown(vcx), Some(1));
    vcx.simulate_input("x");
    let text = |vcx: &mut VisualTestContext, view| {
        vcx.update(|_, cx| {
            let code = ws.read(cx).view(view).unwrap().read(cx);
            code.editor.read(cx).text().to_string()
        })
    };
    assert!(text(vcx, 1).starts_with("// xone"), "{}", text(vcx, 1));

    // What is written in the side panel does not hide what the agent shows, and goes on.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.compose_message(window, cx)));
    vcx.simulate_input("is ");
    let opened = run_for(
        Some("a"),
        vcx,
        Target::Window(1),
        open(d, "b.rs", None, None),
    );
    assert_eq!(held(opened), (2, false));
    assert_eq!(shown(vcx), Some(2));
    vcx.simulate_input("it?");
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.send_message(window, cx)))
        .unwrap();
    let sent = vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.take_messages(cx)));
    assert_eq!(sent[0].note, "is it?");
    assert_eq!(text(vcx, 2), "b\n");

    // What the user asks for themself, as in a shell, shows also right after writing.
    vcx.simulate_input("y");
    assert_eq!(text(vcx, 2), "yb\n");
    let opened = run(vcx, Target::Focused, open(d, "a.rs", None, None));
    assert_eq!(held(opened), (1, false));
    assert_eq!(shown(vcx), Some(1));
}

#[gpui::test]
fn the_messages_list_what_was_asked_until_its_result_is_read(cx: &mut TestAppContext) {
    use detente_core::command::{AskedItem, AskedKind, Choice, Question};
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let option = |label: &str| Choice {
        label: label.into(),
        anchor: None,
        patch: None,
    };
    let question = Question {
        text: "Which one?\nThey differ.".into(),
        options: vec![option("a"), option("b")],
        multiple: false,
        free_text: false,
    };
    run(cx, Target::Focused, Command::Ask { question }).unwrap();
    let patch = "--- a/b.rs\n+++ b/b.rs\n@@ -1 +1 @@\n-b\n+c\n";
    let propose = Command::ProposePatch {
        repo: d.to_path_buf(),
        patch: patch.into(),
        title: None,
    };
    run(cx, Target::Focused, propose).unwrap();
    let asked = |cx: &mut TestAppContext, target| match run(cx, target, Command::GetMessages) {
        Ok(Outcome::Messages { asked, .. }) => asked,
        other => panic!("{other:?}"),
    };
    let item = |kind, title: &str, pending| AskedItem {
        kind,
        id: 1,
        title: title.into(),
        pending,
    };
    let patch = item(AskedKind::Patch, "b.rs", true);
    assert_eq!(
        asked(cx, Target::Window(1)),
        [item(AskedKind::Question, "Which one?", true), patch.clone()]
    );
    assert_eq!(asked(cx, Target::Focused), [], "not of a window not named");

    // Answered, it is listed until the agent reads the answer.
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.update(|window, cx| {
        w.workspace.update(cx, |ws, cx| {
            ws.choose(1, 1, window, cx).unwrap();
            ws.submit(1, cx).unwrap();
        })
    });
    assert_eq!(
        asked(vcx, Target::Window(1)),
        [
            item(AskedKind::Question, "Which one?", false),
            patch.clone()
        ]
    );
    run(vcx, Target::Focused, Command::GetAnswer { question: 1 }).unwrap();
    assert_eq!(asked(vcx, Target::Window(1)), [patch]);
}

#[gpui::test]
fn calls_made_at_once_under_a_name_share_a_window(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let call = |cx: &mut TestAppContext, connection, path: &str, lines| {
        let request = Request {
            id: 1,
            target: Target::New,
            session: Some("fix".into()),
            named: true,
            command: open(d, path, None, lines),
        };
        cx.update(|cx| cx.spawn(async move |cx| instance::run(Some(connection), request, cx).await))
    };
    let calls = [call(cx, 1, "a.rs", None), call(cx, 2, "b.rs", None)];
    let window = |outcome| match outcome {
        Ok(Outcome::Opened { window, .. }) => window,
        other => panic!("{other:?}"),
    };
    let windows = calls.map(|call| window(cx.foreground_executor().block_test(call)));
    assert_eq!(windows, [1, 1]);
    assert_eq!(cx.windows().len(), 1);

    // It is one of the sessions where its agent works, above, and below.
    let describe = Command::DescribeSession {
        label: None,
        dir: d.join("src"),
    };
    let describe = Request {
        id: 1,
        target: Target::Window(1),
        session: Some("fix".into()),
        named: true,
        command: describe,
    };
    cx.update(|cx| instance::execute_on(3, describe, cx))
        .unwrap();
    for (dir, named) in [
        (d.to_path_buf(), vec!["fix".to_owned()]),
        (d.join("src/deep"), vec!["fix".to_owned()]),
        (d.join("other"), Vec::new()),
    ] {
        let sessions = run(cx, Target::Focused, Command::SessionsIn { dir });
        assert_eq!(sessions, Ok(Outcome::Sessions { names: named }));
    }
    assert_eq!(tabs(cx)[0].0.len(), 2);

    // An agent's lines are of a file as it read it: past the end it has changed since.
    let past = call(cx, 1, "b.rs", Some(lines(2, 4)));
    let refused = cx.foreground_executor().block_test(past);
    let why = "line 2 is not in b.rs, which has 1 line";
    assert_eq!(refused, Err(why.into()));
}

#[gpui::test]
fn marks_read_for_a_repository_the_tree_moved_from_are_dropped(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let (first, second) = (repo(), repo());
    std::fs::write(second.path().join("new.rs"), "new\n").unwrap();
    run(cx, Target::Focused, open(first.path(), "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    let marks = |vcx: &mut VisualTestContext| -> Vec<(String, char)> {
        vcx.update(|_, cx| {
            (ws.read(cx).tree.marks.iter())
                .map(|(p, m)| (p.display().to_string(), *m))
                .collect()
        })
    };
    let first_root = vcx.update(|_, cx| ws.read(cx).tree_repository(cx)).unwrap();
    assert_eq!(marks(vcx), [("a.rs".to_string(), 'M')]);

    // The tree moves to the second repository while a read of the first's marks runs.
    run(
        vcx,
        Target::Focused,
        open(second.path(), "a.rs", None, None),
    )
    .unwrap();
    vcx.run_until_parked();
    let second_marks = [("a.rs".to_string(), 'M'), ("new.rs".to_string(), '?')];
    assert_eq!(marks(vcx), second_marks);
    let read = Ok([(PathBuf::from("b.rs"), 'D')].into());
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.take_marks(first_root, read, cx)));
    assert_eq!(marks(vcx), second_marks, "the first's marks are dropped");

    // The shown repository's are taken.
    let second_root = vcx.update(|_, cx| ws.read(cx).tree_repository(cx)).unwrap();
    let read = Ok([(PathBuf::from("b.rs"), 'D')].into());
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.take_marks(second_root, read, cx)));
    assert_eq!(marks(vcx), [("b.rs".to_string(), 'D')]);
}

#[gpui::test]
fn the_tree_names_the_branch_checked_out(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(d, &["checkout", "-q", "-b", "topic"]);
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    let checkout =
        |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).tree.checkout.clone());
    let topic = checkout(vcx).expect("read with the files");
    assert_eq!(topic.label(), "topic");
    assert_eq!(topic.describe(), "on branch topic");

    // A revision's files have no checkout.
    run(vcx, Target::Focused, open(d, "b.rs", Some("HEAD"), None)).unwrap();
    vcx.run_until_parked();
    assert_eq!(checkout(vcx), None);

    // Detached: the commit, read again with the marks.
    git(d, &["checkout", "-q", "--detach"]);
    run(vcx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    vcx.run_until_parked();
    let detached = checkout(vcx).unwrap();
    assert_eq!(detached.head.branch, None);
    assert!(
        detached.describe().starts_with("detached at "),
        "{}",
        detached.describe()
    );
}

#[gpui::test]
fn a_window_made_for_a_session_lists_the_files_it_works_on(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::create_dir(d.join("src")).unwrap();
    std::fs::write(d.join("src/lib.rs"), "lib\n").unwrap();
    let question = detente_core::command::Question {
        text: "Which?".into(),
        options: Vec::new(),
        multiple: false,
        free_text: true,
    };
    run_for(Some("s"), cx, Target::New, Command::Ask { question }).unwrap();
    let describe = Command::DescribeSession {
        label: None,
        dir: d.join("src"),
    };
    run_for(Some("s"), cx, Target::Window(1), describe).unwrap();
    let ws = cx.update(|cx| cx.global::<Instance>().windows[0].workspace.clone());
    let (heading, rows) = cx.update(|cx| {
        let ws = ws.read(cx);
        let rows = ws.tree.rows().iter().map(|r| r.name.to_string());
        (ws.tree_heading(), rows.collect::<Vec<_>>())
    });
    let name = d.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(heading, (name, None));
    assert_eq!(rows, ["src", "a.rs", "b.rs"]);
}

#[gpui::test]
fn the_file_tree_lists_the_shown_repository_and_collapses(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::create_dir(d.join("src")).unwrap();
    std::fs::write(d.join("src/lib.rs"), "lib\n").unwrap();
    std::fs::write(d.join("new.rs"), "new\n").unwrap();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let rows = |vcx: &mut VisualTestContext| -> Vec<String> {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            ws.read(cx)
                .tree
                .rows()
                .iter()
                .map(|r| format!("{}{}", "  ".repeat(r.depth), r.name))
                .collect()
        })
    };

    // Directories are closed until a file inside is shown; untracked files are listed.
    assert_eq!(rows(vcx), ["src", "a.rs", "b.rs", "new.rs"]);
    let name = d.file_name().unwrap().to_string_lossy().into_owned();
    let heading = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).tree_heading());
    assert_eq!(
        heading(vcx),
        (name.clone(), None),
        "headed by the repository"
    );
    let marks = |vcx: &mut VisualTestContext| -> Vec<(String, char)> {
        vcx.update(|_, cx| {
            let marks = &ws.read(cx).tree.marks;
            marks
                .iter()
                .map(|(p, m)| (p.display().to_string(), *m))
                .collect()
        })
    };
    assert_eq!(
        marks(vcx),
        [
            ("a.rs".to_string(), 'M'),
            ("new.rs".to_string(), '?'),
            ("src/lib.rs".to_string(), '?')
        ],
        "changed files are marked"
    );

    // An edit on disk is marked once the marks are older than a few seconds, when the window drew
    // before that too.
    std::fs::write(d.join("b.rs"), "edited\n").unwrap();
    vcx.update(|_, cx| ws.update(cx, |_, cx| cx.notify()));
    assert_eq!(marks(vcx).len(), 3, "not read again at once");
    vcx.executor()
        .advance_clock(detente_gui::tree::MARKS_EVERY + std::time::Duration::from_millis(1));
    vcx.run_until_parked();
    assert_eq!(
        marks(vcx)[1],
        ("b.rs".to_string(), 'M'),
        "the edit is marked"
    );
    // They are read again only once the work tree is another.
    let read = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).tree.marks_reads);
    let before = read(vcx);
    let wait = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| ws.update(cx, |_, cx| cx.notify()));
        vcx.executor()
            .advance_clock(detente_gui::tree::MARKS_EVERY + std::time::Duration::from_millis(1));
        vcx.run_until_parked();
    };
    (0..3).for_each(|_| wait(vcx));
    assert_eq!(read(vcx), before);
    git(d, &["add", "b.rs"]);
    wait(vcx);
    assert_eq!(read(vcx), before + 1);
    git(d, &["reset", "-q", "b.rs"]);
    std::fs::write(d.join("b.rs"), "b\n").unwrap();

    // A revision's files are headed by it.
    run(vcx, Target::Focused, open(d, "a.rs", Some("HEAD"), None)).unwrap();
    rows(vcx);
    assert_eq!(heading(vcx), (name.clone(), Some("@ HEAD".into())));
    vcx.simulate_keystrokes("secondary-w");

    // Showing a file opens its directories.
    run(vcx, Target::Focused, open(d, "src/lib.rs", None, None)).unwrap();
    assert_eq!(rows(vcx), ["src", "  lib.rs", "a.rs", "b.rs", "new.rs"]);

    // Refresh lists a new file and keeps the open directories.
    std::fs::write(d.join("src/more.rs"), "more\n").unwrap();
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.refresh_file_tree(cx)));
    assert_eq!(
        rows(vcx),
        ["src", "  lib.rs", "  more.rs", "a.rs", "b.rs", "new.rs"]
    );
    std::fs::remove_file(d.join("src/more.rs")).unwrap();
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.refresh_file_tree(cx)));
    assert_eq!(rows(vcx), ["src", "  lib.rs", "a.rs", "b.rs", "new.rs"]);

    // A directory the user closed stays closed while its file is shown.
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.toggle_tree_dir(Path::new("src"), cx)));
    assert_eq!(rows(vcx), ["src", "a.rs", "b.rs", "new.rs"]);
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.expand_file_tree(cx)));
    assert_eq!(rows(vcx), ["src", "  lib.rs", "a.rs", "b.rs", "new.rs"]);
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.collapse_file_tree(cx)));
    assert_eq!(rows(vcx), ["src", "a.rs", "b.rs", "new.rs"]);

    // Opening a file from the tree shows it.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_from_tree("b.rs".into(), window, cx)));
    vcx.run_until_parked();
    let shown = vcx.update(|_, cx| ws.read(cx).shown());
    let path = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        ws.view(shown.unwrap())
            .unwrap()
            .read(cx)
            .location
            .path
            .clone()
    });
    assert_eq!(path, PathBuf::from("b.rs"));

    // A revision lists its own files.
    run(vcx, Target::Focused, open(d, "a.rs", Some("HEAD"), None)).unwrap();
    assert_eq!(rows(vcx), ["a.rs", "b.rs"]);
    assert!(marks(vcx).is_empty(), "a revision has no changes to mark");

    // The key collapses the tree to a strip and shows it again.
    assert!(!vcx.update(|_, cx| ws.read(cx).tree.hidden));
    vcx.simulate_keystrokes(&format!("{}-b", detente_gui::SECONDARY));
    assert!(vcx.update(|_, cx| ws.read(cx).tree.hidden));
    vcx.simulate_keystrokes(&format!("{}-b", detente_gui::SECONDARY));
    assert!(!vcx.update(|_, cx| ws.read(cx).tree.hidden));

    // With every tab closed the tree keeps listing the repository, so it can still be shown
    // and a file opened from it.
    let views: Vec<u64> = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        ws.panes()
            .iter()
            .flat_map(|p| p.tabs.iter().map(|t| t.id))
            .collect()
    });
    for view in views {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.close(view, window, cx)))
            .unwrap();
    }
    assert_eq!(vcx.update(|_, cx| ws.read(cx).shown()), None);
    let listed = vcx.update(|_, cx| ws.read(cx).tree_repository(cx));
    assert_eq!(
        listed.map(|r| r.canonicalize().unwrap()),
        Some(d.canonicalize().unwrap())
    );
    assert_eq!(rows(vcx), ["a.rs", "b.rs"]);
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_from_tree("b.rs".into(), window, cx)));
    vcx.run_until_parked();
    assert!(vcx.update(|_, cx| ws.read(cx).shown()).is_some());
}

#[gpui::test]
fn a_file_opened_from_the_tree_is_of_the_listed_revision(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", Some("HEAD"), None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    let listed = vcx.update(|_, cx| ws.read(cx).tree_heading());
    assert_eq!(listed.1.as_deref(), Some("@ HEAD"));

    // A work tree file shows; before its list arrives, a row of the revision's is opened.
    let repo = detente_core::git::Repo::discover(d).unwrap();
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open(repo, None, "a.rs".into(), None, None, window, cx)
                .unwrap();
            ws.open_from_tree("b.rs".into(), window, cx);
        })
    });
    vcx.run_until_parked();
    let rev = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        let view = ws.view(ws.shown().unwrap()).unwrap();
        let view = view.read(cx);
        (view.location.path.clone(), view.rev.clone())
    });
    assert_eq!(rev, (PathBuf::from("b.rs"), Some("HEAD".into())));
}

#[gpui::test]
fn the_shown_file_and_path_parts_are_revealed_in_the_tree(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::create_dir_all(d.join("src/deep")).unwrap();
    std::fs::write(d.join("src/deep/lib.rs"), "lib\n").unwrap();
    run(cx, Target::Focused, open(d, "src/deep/lib.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let tree = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let tree = &ws.read(cx).tree;
            let rows: Vec<String> = (tree.rows().iter())
                .map(|r| format!("{}{}", "  ".repeat(r.depth), r.name))
                .collect();
            (rows, tree.cursor.clone(), tree.hidden)
        })
    };
    tree(vcx);
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.collapse_file_tree(cx);
            ws.toggle_file_tree(window, cx);
        })
    });
    assert!(tree(vcx).2, "hidden");

    // The tree is shown, its directories opened, and the cursor put on the file.
    vcx.dispatch_action(detente_gui::RevealInTree);
    assert_eq!(
        tree(vcx),
        (
            vec![
                "src".into(),
                "  deep".into(),
                "    lib.rs".into(),
                "a.rs".into(),
                "b.rs".into()
            ],
            Some(PathBuf::from("src/deep/lib.rs")),
            false
        )
    );

    // A directory of the path bar opens, with the cursor on it; the shown file's other
    // directories stay closed.
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.collapse_file_tree(cx)));
    let reveal = detente_gui::RevealPath {
        root: detente_core::git::Repo::discover(d).unwrap().root().into(),
        path: "src".into(),
        dir: true,
    };
    vcx.dispatch_action(reveal);
    let (rows, cursor, _) = tree(vcx);
    assert_eq!(rows, ["src", "  deep", "a.rs", "b.rs"]);
    assert_eq!(cursor, Some(PathBuf::from("src")));

    // Copy Path puts the text on the clipboard.
    let copy = detente_gui::CopyText {
        text: "src/deep/lib.rs".into(),
    };
    vcx.dispatch_action(copy);
    assert_eq!(
        vcx.read_from_clipboard().and_then(|c| c.text()),
        Some("src/deep/lib.rs".into())
    );
}

/// The first action bound to `keys` in the key contexts `stack`, outermost first.
fn first_bound(vcx: &mut VisualTestContext, stack: &[&str], keys: &'static str) -> Option<String> {
    let stack: Vec<gpui::KeyContext> = stack
        .iter()
        .map(|c| gpui::KeyContext::parse(c).unwrap())
        .collect();
    let keystrokes: Vec<gpui::Keystroke> = keys
        .split(' ')
        .map(|k| gpui::Keystroke::parse(k).unwrap())
        .collect();
    vcx.update(move |_, cx| {
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        let (bindings, _) = keymap.bindings_for_input(&keystrokes, &stack);
        bindings.first().map(|b| b.action().name().to_owned())
    })
}

#[gpui::test]
fn vim_keys_win_over_the_window_and_the_editor(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse("vim = true").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    vcx.run_until_parked();

    let normal = ["Workspace", "Code VimNormal", "Input"];
    let visual = ["Workspace", "Code VimNormal VimVisual", "Input"];
    let pending = ["Workspace", "Code VimPending", "Input"];
    let typing = ["Workspace", "Code VimSearch", "Input"];
    let insert = ["Workspace", "Code VimInsert", "Input"];
    let diff = ["Workspace", "Diff VimDiff"];
    for (stack, keys, action) in [
        (&normal[..], "ctrl-f", "vim::PageForward"),
        (&normal[..], "ctrl-b", "vim::PageBack"),
        (&normal[..], "ctrl-w", "vim::WindowCommand"),
        (&normal[..], "ctrl-w v", "detente::SplitFileRight"),
        (&normal[..], "ctrl-w s", "detente::SplitFileDown"),
        (&normal[..], "ctrl-w l", "detente::FocusPaneRight"),
        (&normal[..], "ctrl-w h", "detente::FocusPaneLeft"),
        (&normal[..], "ctrl-w c", "detente::CloseTab"),
        (&normal[..], "ctrl-[", "vim::Normal"),
        (&visual[..], "ctrl-[", "vim::Normal"),
        (&pending[..], "ctrl-[", "vim::Normal"),
        (&typing[..], "ctrl-[", "vim::Normal"),
        (&normal[..], "ctrl-]", "input::GoToDefinition"),
        (&visual[..], "ctrl-]", "input::GoToDefinition"),
        (&diff[..], "ctrl-f", "detente::PageDown"),
        (&diff[..], "ctrl-w w", "detente::NextPane"),
        (&insert[..], "ctrl-[", "vim::Normal"),
        (&insert[..], "ctrl-w", "input::DeleteToPreviousWordStart"),
        (&insert[..], "ctrl-u", "input::DeleteToBeginningOfLine"),
        (&insert[..], "ctrl-h", "input::Backspace"),
    ] {
        assert_eq!(
            first_bound(vcx, stack, keys).as_deref(),
            Some(action),
            "{keys} in {stack:?}"
        );
    }

    // `ctrl-w` alone waits for a window command and, when none comes, closes nothing.
    let tabs = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            ws.read(cx)
                .panes()
                .iter()
                .map(|p| p.tabs.len())
                .sum::<usize>()
        })
    };
    let panes = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).panes().len());
    assert_eq!((tabs(vcx), panes(vcx)), (2, 1));
    vcx.simulate_keystrokes("ctrl-w");
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    vcx.run_until_parked();
    assert_eq!(tabs(vcx), 2, "the tab stays open");
    vcx.simulate_keystrokes("ctrl-w v");
    vcx.run_until_parked();
    assert_eq!(panes(vcx), 2, "split");
}

#[gpui::test]
fn the_file_tree_is_walked_with_keys_and_lists_deleted_files(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::create_dir(d.join("src")).unwrap();
    std::fs::write(d.join("src/lib.rs"), "lib\n").unwrap();
    std::fs::remove_file(d.join("b.rs")).unwrap();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let state = |vcx: &mut VisualTestContext| -> (Vec<String>, Option<String>) {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let tree = &ws.read(cx).tree;
            let rows = (tree.rows().iter())
                .map(|r| format!("{}{}", "  ".repeat(r.depth), r.name))
                .collect();
            (rows, tree.cursor.as_ref().map(|c| c.display().to_string()))
        })
    };
    let cursor = |vcx: &mut VisualTestContext| state(vcx).1.unwrap();

    // The deleted file is listed, marked.
    assert_eq!(state(vcx).0, ["src", "a.rs", "b.rs"]);
    assert_eq!(
        vcx.update(|_, cx| ws.read(cx).tree.marks.get(Path::new("b.rs")).copied()),
        Some('D')
    );

    // The key gives the tree the keys, at the shown file.
    vcx.simulate_keystrokes(&format!("{}-shift-e", detente_gui::SECONDARY));
    assert_eq!(cursor(vcx), "a.rs");
    vcx.simulate_keystrokes("down");
    assert_eq!(cursor(vcx), "b.rs");
    vcx.simulate_keystrokes("down");
    assert_eq!(cursor(vcx), "b.rs", "the last row stays");
    vcx.simulate_keystrokes("up up");
    assert_eq!(cursor(vcx), "src");

    // Right opens a directory, then goes in; left goes out, then closes it.
    vcx.simulate_keystrokes("right");
    assert_eq!(
        state(vcx),
        (
            vec![
                "src".into(),
                "  lib.rs".into(),
                "a.rs".into(),
                "b.rs".into()
            ],
            Some("src".into())
        )
    );
    vcx.simulate_keystrokes("right");
    assert_eq!(cursor(vcx), "src/lib.rs");
    vcx.simulate_keystrokes("left");
    assert_eq!(cursor(vcx), "src");
    vcx.simulate_keystrokes("left");
    assert_eq!(state(vcx).0, ["src", "a.rs", "b.rs"]);

    // Enter opens a directory, or shows a file; escape gives the keys back to the pane.
    vcx.simulate_keystrokes("enter");
    assert_eq!(state(vcx).0, ["src", "  lib.rs", "a.rs", "b.rs"]);
    vcx.simulate_keystrokes("down enter");
    vcx.run_until_parked();
    let shown_path = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let id = ws.shown().unwrap();
            ws.view(id).map(|v| v.read(cx).location.path.clone())
        })
    };
    assert_eq!(shown_path(vcx), Some(PathBuf::from("src/lib.rs")));
    vcx.simulate_keystrokes("escape");
    vcx.simulate_keystrokes("down");
    assert_eq!(cursor(vcx), "src/lib.rs", "the tree has the keys no more");

    // A deleted file shows as its diff from HEAD.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_from_tree("b.rs".into(), window, cx)));
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        let view = ws.active_view().unwrap().diff().cloned().unwrap();
        let d = view.read(cx);
        (d.path().display().to_string(), d.diff.counts())
    });
    assert_eq!(diff, ("b.rs".into(), (1, 0)));
}

#[gpui::test]
fn a_repository_opens_on_its_changes_else_a_file(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let shown = |cx: &mut TestAppContext| -> (bool, bool) {
        cx.run_until_parked();
        cx.update(|cx| {
            let w = cx.global::<Instance>().windows.last().unwrap().clone();
            let ws = w.workspace.read(cx);
            let view = ws.active_view().unwrap();
            (view.diff().is_some(), view.code().is_some())
        })
    };

    // The work tree has an edit: its diff is shown.
    let repo = detente_core::git::Repo::discover(d).unwrap();
    let opening = cx.update(|cx| detente_gui::start::open_window(repo.clone(), None, cx));
    cx.foreground_executor().block_test(opening).unwrap();
    assert_eq!(shown(cx), (true, false));

    // A file given is shown instead, found from a path outside the root's spelling.
    let file = detente_gui::start::within(&repo, &d.join("./b.rs"));
    assert_eq!(file, Some(PathBuf::from("b.rs")));
    assert_eq!(detente_gui::start::within(&repo, Path::new("/")), None);
    let opening = cx.update(|cx| detente_gui::start::open_window(repo.clone(), file, cx));
    cx.foreground_executor().block_test(opening).unwrap();
    assert_eq!(shown(cx), (false, true));

    // Clean, the first file is shown (this repository has no README).
    git(d, &["commit", "-qam", "two"]);
    let opening = cx.update(|cx| detente_gui::start::open_window(repo, None, cx));
    cx.foreground_executor().block_test(opening).unwrap();
    assert_eq!(shown(cx), (false, true));

    // A repository without files keeps its window open and says why.
    let empty = tempfile::tempdir().unwrap();
    git(empty.path(), &["init", "-q"]);
    let repo = detente_core::git::Repo::discover(empty.path()).unwrap();
    let opening = cx.update(|cx| detente_gui::start::open_window(repo, None, cx));
    cx.foreground_executor().block_test(opening).unwrap();
    cx.run_until_parked();
    let notice = cx.update(|cx| {
        let w = cx.global::<Instance>().windows.last().unwrap().clone();
        w.workspace.read(cx).notice.clone()
    });
    assert!(notice.unwrap().ends_with("has no files"));
}

/// Each pane of the window opened last: what its tabs show, and the shown one.
fn panes_shown(cx: &mut TestAppContext) -> Vec<(Vec<String>, usize)> {
    cx.run_until_parked();
    cx.update(|cx| {
        let w = cx.global::<Instance>().windows.last().unwrap().clone();
        let ws = w.workspace.read(cx);
        ws.panes()
            .iter()
            .map(|pane| {
                let tabs = pane.tabs.iter().map(|tab| {
                    let kind = match &tab.view {
                        View::Code(_) => "code",
                        View::Diff(_) => "diff",
                        View::Waiting(_) => "waiting",
                        _ => "other",
                    };
                    let path = ws.views(cx).into_iter().find(|v| v.view == tab.id);
                    format!("{kind} {}", path.unwrap().path.display())
                });
                (tabs.collect(), pane.active)
            })
            .collect()
    })
}

#[gpui::test]
fn a_repository_opens_on_the_tabs_it_had(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let kept = state.path().join("tabs");
    cx.update(|cx| {
        detente_gui::init(cx);
        detente_gui::restore::init_at(kept.clone(), cx);
    });
    let dir = repo();
    let d = dir.path();
    std::fs::create_dir_all(d.join("src/deep")).unwrap();
    std::fs::write(d.join("src/deep/c.rs"), "c\n").unwrap();
    let repo = detente_core::git::Repo::discover(d).unwrap();
    let saved = || detente_core::recent::load_tabs(&kept, repo.root());
    let open_folder = |cx: &mut TestAppContext, file: Option<PathBuf>| {
        let opening = cx.update(|cx| detente_gui::start::open_window(repo.clone(), file, cx));
        cx.foreground_executor().block_test(opening).unwrap();
        cx.run_until_parked();
        cx.update(|cx| cx.global::<Instance>().windows.last().unwrap().clone())
    };
    let close = |cx: &mut TestAppContext, window: &instance::WorkspaceWindow| {
        window
            .handle
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
    };

    // A window opened on a file keeps nothing.
    let window = open_folder(cx, Some("b.rs".into()));
    close(cx, &window);
    assert_eq!(saved(), None);

    // One opened on the folder writes its tabs shortly after they change.
    let window = open_folder(cx, None);
    let id = window.workspace.read_with(cx, |ws, _| ws.id);
    run(cx, Target::Window(id), open(d, "b.rs", None, None)).unwrap();
    run(
        cx,
        Target::Window(id),
        open(d, "a.rs", None, Some(lines(3, 3))),
    )
    .unwrap();
    window
        .handle
        .update(cx, |_, w, cx| {
            window.workspace.update(cx, |ws, cx| {
                ws.split(Direction::Row, w, cx);
                ws.toggle_tree_dir(Path::new("src"), cx);
                ws.toggle_tree_dir(Path::new("src/deep"), cx);
            })
        })
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    let had = panes_shown(cx);
    assert_eq!(had[0].1, 1);
    assert_eq!(had[0].0[1], "code b.rs");
    assert_eq!(had[1], (vec!["code a.rs".to_owned()], 0));
    let sizes = |saved: &detente_core::recent::SavedTabs| match &saved.layout {
        SavedNode::Split { sizes, .. } => sizes.clone(),
        pane => panic!("not split: {pane:?}"),
    };
    let mut kept_now = saved().unwrap();
    let even = sizes(&kept_now);
    assert_eq!(even.len(), 2);
    assert!(even[0].abs_diff(even[1]) <= 1, "{even:?}");
    let expanded = [PathBuf::from("src"), "src/deep".into()];
    assert_eq!(kept_now.expanded, expanded);
    close(cx, &window);
    // As it is once the divider was dragged.
    let left = (even[0] + even[1]) / 4;
    let dragged = vec![left, even[0] + even[1] - left];
    let SavedNode::Split { sizes: shares, .. } = &mut kept_now.layout else {
        panic!("not split");
    };
    shares.clone_from(&dragged);
    detente_core::recent::save_tabs(&kept, &kept_now).unwrap();

    // Opening the folder again shows them: the diff behind is not read until it is shown.
    let window = open_folder(cx, None);
    let rows = window.workspace.read_with(cx, |ws, _| {
        let paths = ws.tree.rows().iter().map(|row| row.path.clone());
        paths.collect::<Vec<_>>()
    });
    assert!(rows.contains(&"src/deep/c.rs".into()), "{rows:?}");
    let again = panes_shown(cx);
    assert!(again[0].0[0].starts_with("waiting"), "{again:?}");
    assert_eq!(
        (&again[0].0[1], again[0].1, &again[1]),
        (&had[0].0[1], 1, &had[1])
    );
    let (line, focused) = window.workspace.read_with(cx, |ws, cx| {
        let code = ws.panes()[1].tabs[0].view.code().unwrap().read(cx);
        (code.editor.read(cx).cursor_position().line, ws.focused)
    });
    let right = window.workspace.read_with(cx, |ws, _| ws.panes()[1].id);
    assert_eq!((line, focused), (2, right));
    window
        .handle
        .update(cx, |_, w, cx| {
            window.workspace.update(cx, |ws, cx| {
                let left = ws.panes()[0].id;
                ws.activate(left, 0, w, cx);
            })
        })
        .unwrap();
    assert!(panes_shown(cx)[0].0[0].starts_with("diff"));
    // A second window on the folder shows its changes, and leaves the first's tabs as they are.
    let second = open_folder(cx, None);
    let shows = second.workspace.read_with(cx, |ws, cx| {
        let views = ws.tabs().map(|tab| tab.view.diff().is_some());
        (views.collect::<Vec<_>>(), ws.views(cx).len())
    });
    assert_eq!(shows, (vec![true], 1));
    close(cx, &window);
    let kept_first = saved();
    close(cx, &second);
    assert_eq!(saved(), kept_first);
    let now = saved().unwrap();
    // The shares stay, though not to the pixel: a window can open a little wider.
    let share = |sizes: &[u32]| f64::from(sizes[0]) / f64::from(sizes.iter().sum::<u32>());
    let (now_at, was_at) = (share(&sizes(&now)), share(&dragged));
    assert!(
        (now_at - was_at).abs() < 0.01,
        "{:?} {dragged:?}",
        sizes(&now)
    );
    assert_eq!(now.expanded, expanded);

    // A file gone since is left out.
    std::fs::remove_file(d.join("b.rs")).unwrap();
    let window = open_folder(cx, None);
    let left = panes_shown(cx);
    assert_eq!(left[0].0.len(), 1, "{left:?}");
    assert_eq!(left[1], had[1]);
    close(cx, &window);

    // Turned off, the folder opens as it did without them.
    cx.update(|cx| {
        let mut settings = detente_gui::settings::settings(cx);
        settings.restore_tabs = false;
        detente_gui::settings::set(settings, cx);
    });
    open_folder(cx, None);
    assert_eq!(panes_shown(cx).len(), 1);
}

#[gpui::test]
fn what_was_shown_lately_is_listed_to_go_back_to(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("c.rs"), "c\n").unwrap();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let ws = w.workspace.clone();
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let recent = format!("{}-e", detente_gui::SECONDARY);
    // What is listed, and which is chosen.
    let listed = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        ws.read_with(vcx, |ws, _| {
            let palette = ws.palette.as_ref()?;
            let titles = palette.entries.iter().map(|entry| entry.title.clone());
            Some((titles.collect::<Vec<_>>(), palette.chosen))
        })
    };
    let shown = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        ws.read_with(vcx, |ws, cx| {
            let view = ws.active_view().unwrap();
            let line = (view.code()).map(|code| {
                let editor = &code.read(cx).editor;
                editor.read(cx).cursor_position().line
            });
            (view.label(cx), line)
        })
    };

    vcx.simulate_keystrokes(&recent);
    assert_eq!(listed(vcx), None);
    let told = ws.read_with(vcx, |ws, _| ws.notice.clone());
    assert_eq!(
        told.as_deref(),
        Some("nothing else was shown in this window yet")
    );

    for (file, line) in [("b.rs", 1), ("c.rs", 1), ("a.rs", 3)] {
        run(
            vcx,
            Target::Focused,
            open(d, file, None, Some(lines(line, line))),
        )
        .unwrap();
        vcx.run_until_parked();
    }
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            let repo = detente_core::git::Repo::discover(d).unwrap();
            ws.open_diff(repo, None, "HEAD".into(), None, None, window, cx)
        })
    })
    .unwrap();
    vcx.run_until_parked();
    // A tab that is closed is listed too.
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            let tab = |tab: &&detente_gui::workspace::Tab| tab.view.label(cx) == "a.rs";
            let id = ws.panes()[0].tabs.iter().find(tab).unwrap().id;
            ws.close(id, window, cx).unwrap();
        })
    });

    // The last first, without the shown one, each once; the key again goes on.
    vcx.simulate_keystrokes(&recent);
    let titles = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    let files = titles(&["a.rs", "c.rs", "b.rs"]);
    assert_eq!(listed(vcx), Some((files.clone(), 0)));
    vcx.simulate_keystrokes(&recent);
    assert_eq!(listed(vcx), Some((files, 1)));
    vcx.simulate_keystrokes("enter");
    assert_eq!(shown(vcx).0, "c.rs");
    let tabs = ws.read_with(vcx, |ws, _| ws.panes()[0].tabs.len());
    assert_eq!(tabs, 3, "its tab is gone to");

    // One without a tab opens at the line it was left at, and what is typed narrows them.
    vcx.simulate_keystrokes(&recent);
    let before = listed(vcx).unwrap().0;
    assert_eq!(before.len(), 3);
    assert_eq!(before[1..], titles(&["a.rs", "b.rs"]));
    // The path of a file at the root is its name.
    let docs = ws.read_with(vcx, |ws, _| {
        let entries = &ws.palette.as_ref().unwrap().entries;
        entries.iter().map(|e| e.doc.clone()).collect::<Vec<_>>()
    });
    assert_eq!(docs[1..], [None, None]);
    vcx.simulate_input("a.rs");
    vcx.simulate_keystrokes("enter");
    assert_eq!(shown(vcx), ("a.rs".to_owned(), Some(2)));
}

#[gpui::test]
fn a_long_title_has_the_room_the_other_tabs_leave(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("a.rs"), "changed\n").unwrap();
    let subject = "give a title of many words the room that the other tabs leave it";
    git(d, &["commit", "-qam", subject]);
    let diff = Command::OpenDiff {
        repo: d.to_path_buf(),
        path: None,
        base: None,
        rev: Some("HEAD".into()),
        pane: None,
        lines: None,
    };
    run(cx, Target::Focused, diff).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let ws = w.workspace.clone();
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let label = ws.read_with(vcx, |ws, cx| ws.active_view().unwrap().label(cx));
    assert!(label.ends_with(subject), "{label}");
    let width = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.debug_bounds("tab-1").expect("its tab").size.width
    };
    let alone = width(vcx);
    assert!(alone > gpui::px(400.), "{alone:?}");

    for i in 0..16 {
        let name = format!("file{i}.rs");
        std::fs::write(d.join(&name), "one\n").unwrap();
        run(vcx, Target::Focused, open(d, &name, None, None)).unwrap();
    }
    let among = width(vcx);
    assert!(among < alone && among >= gpui::px(200.), "{among:?}");
}

#[gpui::test]
fn save_all_writes_each_file_with_unsaved_edits(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    for file in ["a.rs", "b.rs"] {
        run(cx, Target::Focused, open(d, file, None, None)).unwrap();
    }
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let ws = w.workspace.clone();
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let save_all = format!("{}-k s", detente_gui::SECONDARY);
    let told = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        ws.read_with(vcx, |ws, _| ws.notice.clone())
    };
    vcx.simulate_keystrokes(&save_all);
    assert_eq!(told(vcx).as_deref(), Some("no file has unsaved edits"));

    vcx.update(|window, cx| {
        for view in [1, 2] {
            let code = ws.read(cx).view(view).unwrap().clone();
            let editor = code.read(cx).editor.clone();
            editor.update(cx, |editor, cx| editor.insert("new ", window, cx));
        }
    });
    vcx.simulate_keystrokes(&save_all);
    assert_eq!(told(vcx).as_deref(), Some("saved 2 files"));
    for file in ["a.rs", "b.rs"] {
        let text = std::fs::read_to_string(d.join(file)).unwrap();
        assert!(text.starts_with("new "), "{file}: {text}");
    }
}

#[gpui::test]
fn tabs_are_switched_with_keys(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("c.rs"), "c\n").unwrap();
    for file in ["a.rs", "b.rs", "c.rs"] {
        run(cx, Target::Focused, open(d, file, None, None)).unwrap();
    }
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    let shown = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).panes()[0].active);
    assert_eq!(shown(vcx), 2);
    for (keys, index) in [
        ("secondary-1", 0),
        ("secondary-9", 2),
        ("secondary-2", 1),
        ("ctrl-tab", 2),
        ("ctrl-tab", 0),
        ("ctrl-shift-tab", 2),
        ("secondary-8", 2),
    ] {
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
        assert_eq!(shown(vcx), index, "after {keys}");
    }
    assert_eq!(
        first_bound(
            vcx,
            &["Workspace"],
            match cfg!(target_os = "macos") {
                true => "cmd-p",
                false => "ctrl-p",
            }
        )
        .as_deref(),
        Some("detente::FindEverywhere")
    );

    // `gt` and `gT` in vim's normal mode.
    vcx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse("vim = true").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    vcx.run_until_parked();
    vcx.simulate_keystrokes("g t");
    vcx.run_until_parked();
    assert_eq!(shown(vcx), 0, "gt wraps");
    vcx.simulate_keystrokes("g shift-t");
    vcx.run_until_parked();
    assert_eq!(shown(vcx), 2);
}

#[gpui::test]
fn a_commit_tab_is_named_by_its_hash_and_subject(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(
        d,
        &[
            "commit",
            "-qam",
            "add the fourth line\n\nFour lines read better.",
        ],
    );
    let diff = Command::OpenDiff {
        repo: d.to_path_buf(),
        path: None,
        base: None,
        rev: Some("HEAD".into()),
        pane: None,
        lines: None,
    };
    run(cx, Target::Focused, diff).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    cx.update(|cx| {
        let ws = w.workspace.read(cx);
        let view = ws.active_view().unwrap();
        let View::Diff(diff) = view else {
            panic!("not a diff");
        };
        let diff = diff.read(cx);
        let commit = diff.commit.clone().expect("the commit is read");
        assert_eq!(
            commit.message,
            "add the fourth line\n\nFour lines read better."
        );
        assert_eq!(diff.revs(), format!("{} add the fourth line", commit.hash));
        assert_eq!(
            view.label(cx),
            format!("{} add the fourth line", commit.hash)
        );
    });

    // A diff between other revisions keeps `base..rev`.
    let diff = Command::OpenDiff {
        repo: d.to_path_buf(),
        path: None,
        base: Some("HEAD~1".into()),
        rev: None,
        pane: None,
        lines: None,
    };
    run(cx, Target::Focused, diff).unwrap();
    cx.update(|cx| {
        let ws = w.workspace.read(cx);
        let View::Diff(diff) = ws.active_view().unwrap() else {
            panic!("not a diff");
        };
        assert_eq!(diff.read(cx).commit, None);
        assert_eq!(diff.read(cx).revs(), "HEAD~1..work tree");
    });
}

#[gpui::test]
fn the_start_page_shows_the_keys_bound(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    run(cx, Target::Focused, open(dir.path(), "b.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    vcx.dispatch_action(detente_gui::CloseTab);
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    assert!(
        vcx.update(|_, cx| ws.read(cx).active_view().is_none()),
        "empty"
    );
    let keys = vcx.update(|window, cx| {
        detente_gui::key_text(&detente_gui::OpenFolder, "Workspace", window, cx)
    });
    if cfg!(target_os = "macos") {
        assert!(keys.is_some());
    } else {
        assert_eq!(keys.as_deref(), Some("ctrl-k ctrl-o"));
    }
    // A remapped key shows as remapped.
    vcx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse(
            "[keys.Workspace]\n\"alt-o\" = \"detente::OpenFolder\"\n",
        )
        .unwrap();
        detente_gui::settings::set(settings, cx);
    });
    vcx.run_until_parked();
    let keys = vcx.update(|window, cx| {
        detente_gui::key_text(&detente_gui::OpenFolder, "Workspace", window, cx)
    });
    assert!(keys.is_some_and(|k| k.to_lowercase().contains('o') && k != "ctrl-k ctrl-o"));
}

#[gpui::test]
fn the_command_palette_lists_and_runs_actions(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    let tabs = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).panes()[0].tabs.len());

    vcx.simulate_keystrokes("secondary-shift-p");
    vcx.run_until_parked();
    let close = vcx.update(|_, cx| {
        let palette = ws.read(cx).palette.as_ref().expect("open");
        assert!(
            !palette.entries.iter().any(|e| e.title.starts_with("Vim:")),
            "vim's actions only with vim on"
        );
        for title in [
            "Choose Option 1",
            "Answer Question",
            "Accept Finding",
            "Next Step",
        ] {
            assert!(
                !palette.entries.iter().any(|e| e.title == title),
                "{title} only with a question, a finding, or a tour"
            );
        }
        let entry = palette
            .entries
            .iter()
            .find(|e| e.title == "Close Tab")
            .unwrap();
        (entry.keys.clone(), entry.doc.clone())
    });
    let secondary = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    if !cfg!(target_os = "macos") {
        assert_eq!(close.0.as_deref(), Some(format!("{secondary}-w").as_str()));
    }
    assert_eq!(
        close.1.as_deref(),
        Some("Close the focused pane's shown tab."),
        "without the spec reference"
    );

    // Typing filters; enter runs the best match on the view that had the keys.
    vcx.simulate_input("clos tab");
    vcx.run_until_parked();
    let first = vcx.update(|_, cx| {
        let palette = ws.read(cx).palette.as_ref().unwrap();
        palette.entries[palette.shown[0]].title.clone()
    });
    assert_eq!(first, "Close Tab");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(vcx.update(|_, cx| ws.read(cx).palette.is_none()), "closed");
    assert_eq!(tabs(vcx), 1);

    // Escape closes it, and the keys go back. What ran last is listed first.
    vcx.simulate_keystrokes("secondary-shift-p");
    vcx.run_until_parked();
    let top = vcx.update(|_, cx| {
        let palette = ws.read(cx).palette.as_ref().unwrap();
        let entry = &palette.entries[palette.shown[0]];
        (entry.title.clone(), entry.recent)
    });
    assert_eq!(top, ("Close Tab".to_owned(), true));

    // A word of what a command does finds it, after those with it in their names.
    vcx.simulate_input("theme");
    let shown = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| -> Vec<String> {
            let palette = ws.read(cx).palette.as_ref().unwrap();
            let titles = palette.shown.iter().map(|i| &palette.entries[*i].title);
            titles.cloned().collect()
        })
    };
    assert_eq!(shown(vcx)[0], "Theme");
    vcx.simulate_keystrokes("secondary-a");
    vcx.simulate_input("dark");
    let settings = |text: &str| format!("Find \"{text}\" in Settings");
    assert_eq!(shown(vcx), ["Theme".to_owned(), settings("dark")]);
    // What no command is named is looked for in the settings.
    vcx.simulate_keystrokes("secondary-a");
    vcx.simulate_input("tab width");
    assert_eq!(shown(vcx), [settings("tab width")]);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("settings-tab-width-4").is_some());
    assert!(vcx.debug_bounds("settings-vim").is_none(), "not found");
    vcx.dispatch_action(detente_gui::CloseTab);
    vcx.simulate_keystrokes("secondary-shift-p");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.update(|_, cx| ws.read(cx).palette.is_none()));
    let focused = vcx.update(|window, cx| {
        let view = ws.read(cx).active_view().unwrap().focus_handle(cx);
        view.is_focused(window)
    });
    assert!(focused, "the view has the keys again");
}

#[gpui::test]
fn vim_quit_closes_the_tab(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse("vim = true").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    vcx.run_until_parked();
    let tabs = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).panes()[0].tabs.len());
    let ex = |command: &str, vcx: &mut VisualTestContext| {
        vcx.simulate_keystrokes(":");
        vcx.simulate_input(command);
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
    };
    let b = std::fs::read_to_string(d.join("b.rs")).unwrap();
    vcx.simulate_keystrokes("x");
    vcx.run_until_parked();
    ex("q", vcx);
    assert_eq!(tabs(vcx), 2, "unsaved edits keep the tab");
    ex("q!", vcx);
    assert_eq!(tabs(vcx), 1, ":q! drops them");
    assert_eq!(std::fs::read_to_string(d.join("b.rs")).unwrap(), b);

    let a = std::fs::read_to_string(d.join("a.rs")).unwrap();
    vcx.simulate_keystrokes("x");
    vcx.run_until_parked();
    ex("wq", vcx);
    assert_eq!(tabs(vcx), 0);
    assert_eq!(std::fs::read_to_string(d.join("a.rs")).unwrap(), a[1..]);
}

/// A window on `a.rs` with vim's keys, its one tab, then left for `b.rs` with an `x` typed at the
/// start of `a.rs`.
fn left_unsaved<'a>(
    d: &Path,
    cx: &'a mut TestAppContext,
) -> (
    Entity<Workspace>,
    Entity<CodeView>,
    &'a mut VisualTestContext,
) {
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse("vim = true").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    vcx.run_until_parked();
    let code = vcx.update(|_, cx| w.workspace.read(cx).view(1).unwrap().clone());
    vcx.simulate_keystrokes("i");
    vcx.simulate_input("x");
    vcx.simulate_keystrokes("escape");
    code.update_in(vcx, |code, window, cx| {
        let to = detente_core::navigate::Location {
            path: "b.rs".into(),
            line: 0,
            column: 0,
        };
        code.navigate(to, window, cx);
    });
    vcx.run_until_parked();
    (w.workspace, code, vcx)
}

/// Types the ex command `command`.
fn ex(command: &str, vcx: &mut VisualTestContext) {
    vcx.simulate_keystrokes(":");
    vcx.simulate_input(command);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
}

#[gpui::test]
fn a_file_left_with_unsaved_edits_opens_in_its_tab(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let (ws, code, vcx) = left_unsaved(d, cx);
    let tab = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let views: Vec<_> = ws
                .tabs()
                .map(|t| (t.view.label(cx), t.view.tooltip(cx)))
                .collect();
            views
        })
    };
    let said = |label: &str, tooltip: &str| (label.to_owned(), tooltip.to_owned());
    let left = "b.rs @ work tree\nUnsaved edits in a.rs";
    assert_eq!(tab(vcx), [said("b.rs *", left)]);

    // As a click in the file tree does.
    vcx.dispatch_action(detente_gui::OpenFromTree {
        path: "a.rs".into(),
        beside: false,
        down: false,
        at: None,
        of: None,
    });
    vcx.run_until_parked();
    assert_eq!(tab(vcx), [said("a.rs *", "a.rs @ work tree")]);
    let text = code.read_with(vcx, |v, cx| v.editor.read(cx).text().to_string());
    assert_eq!(text, "xone\ntwo\nthree\nfour\n");
}

#[gpui::test]
fn a_file_with_unsaved_edits_is_not_opened_a_second_time(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("c.rs"), "one\ntwo\nthree\n").unwrap();
    let (ws, code, vcx) = left_unsaved(d, cx);
    let from_tree = |vcx: &mut VisualTestContext, path: &str, beside: bool| {
        vcx.dispatch_action(detente_gui::OpenFromTree {
            path: path.into(),
            beside,
            down: false,
            at: None,
            of: None,
        });
        vcx.run_until_parked();
    };
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let tabs: Vec<String> = ws.tabs().map(|t| t.view.label(cx)).collect();
            let view = ws.active_view().unwrap().code().unwrap().read(cx);
            (tabs, view.editor.read(cx).text().to_string())
        })
    };
    let edited = "xone\ntwo\nthree\nfour\n".to_owned();
    let both = |a: &str, b: &str| vec![a.to_owned(), b.to_owned()];

    // By its name, from another tab.
    from_tree(vcx, "c.rs", false);
    assert_eq!(shown(vcx).0, both("b.rs *", "c.rs"));
    vcx.simulate_keystrokes(&format!("i {}-shift-f", detente_gui::SECONDARY));
    vcx.simulate_input("a.rs");
    vcx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    vcx.run_until_parked();
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(shown(vcx), (both("a.rs *", "c.rs"), edited.clone()));

    // From the tree, where it was left.
    vcx.simulate_keystrokes("j j");
    from_tree(vcx, "c.rs", false);
    from_tree(vcx, "a.rs", false);
    assert_eq!(shown(vcx), (both("a.rs *", "c.rs"), edited.clone()));
    let line = code.read_with(vcx, |v, cx| v.editor.read(cx).cursor_position().line);
    assert_eq!(line, 2);

    // Beside itself it would be shown without them.
    from_tree(vcx, "a.rs", true);
    let (panes, said) = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        (ws.panes().len(), ws.notice.clone())
    });
    assert_eq!(panes, 1);
    assert_eq!(
        said.as_deref(),
        Some("a.rs has unsaved edits: save it first")
    );
}

#[gpui::test]
fn going_back_to_a_file_edited_in_another_tab_leads_there(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let to = |path: &str, line| detente_core::navigate::Location {
        path: path.into(),
        line,
        column: 0,
    };
    std::fs::write(d.join("c.rs"), "one\ntwo\nthree\n").unwrap();
    run(cx, Target::Focused, open(d, "c.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let ws = w.workspace.clone();
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let first = vcx.update(|_, cx| ws.read(cx).view(1).unwrap().clone());
    first.update_in(vcx, |code, window, cx| {
        code.navigate(to("a.rs", 1), window, cx);
        code.navigate(to("b.rs", 0), window, cx);
    });
    vcx.dispatch_action(detente_gui::OpenFromTree {
        path: "a.rs".into(),
        beside: false,
        down: false,
        at: None,
        of: None,
    });
    vcx.run_until_parked();
    vcx.simulate_input("x");
    let active = |cx: &gpui::App| ws.read(cx).active_view().unwrap().code().unwrap().clone();
    let edited = vcx.update(|_, cx| active(cx));
    assert_ne!(edited.entity_id(), first.entity_id());

    first.update_in(vcx, |code, window, cx| code.go_back(window, cx));
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        assert_eq!(active(cx).entity_id(), edited.entity_id());
        let edited = edited.read(cx).editor.read(cx);
        assert_eq!(edited.text().to_string(), "xone\ntwo\nthree\nfour\n");
        assert_eq!(edited.cursor_position().line, 1, "at the place");
        assert_eq!(first.read(cx).location.path, Path::new("b.rs"));
    });
    // From there, back goes on past it.
    first.update_in(vcx, |code, window, cx| code.go_back(window, cx));
    first.read_with(vcx, |v, _| assert_eq!(v.location.path, Path::new("c.rs")));
}

#[gpui::test]
fn vim_quits_a_tab_once_the_files_left_in_it_are_saved_or_dropped(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let a = std::fs::read_to_string(d.join("a.rs")).unwrap();
    let (ws, code, vcx) = left_unsaved(d, cx);
    let shown = |vcx: &mut VisualTestContext| {
        code.read_with(vcx, |v, _| (v.location.path.clone(), v.status.clone()))
    };
    let why = "a.rs has unsaved edits: :w saves them, :q! drops them";
    let asked = (PathBuf::from("a.rs"), why.to_owned());
    for quit in ["q", "q!", "wq"] {
        ex(quit, vcx);
        assert_eq!(shown(vcx), asked, ":{quit}");
        code.update_in(vcx, |code, window, cx| code.go_back(window, cx));
        assert_eq!(shown(vcx).0, Path::new("b.rs"));
    }
    ex("q", vcx);
    ex("q!", vcx);
    assert_eq!(vcx.update(|_, cx| ws.read(cx).tabs().count()), 0);
    assert_eq!(std::fs::read_to_string(d.join("a.rs")).unwrap(), a);
}

#[gpui::test]
fn vim_quits_a_deleted_file_only_when_told_to(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let (ws, code, vcx) = left_unsaved(d, cx);
    std::fs::remove_file(d.join("b.rs")).unwrap();
    code.update_in(vcx, |code, window, cx| code.check_disk(window, cx));
    // Only edits are written.
    ex("wa", vcx);
    let notice = vcx.update(|_, cx| ws.read(cx).notice.clone());
    assert_eq!(notice.as_deref(), Some("saved 1 file"));
    assert!(!d.join("b.rs").exists());
    ex("q", vcx);
    let status = code.read_with(vcx, |v, _| v.status.clone());
    let why = "b.rs was deleted on disk: :w writes it again, :q! drops it";
    assert_eq!(status, why);
    ex("q!", vcx);
    assert_eq!(vcx.update(|_, cx| ws.read(cx).tabs().count()), 0);
    assert!(!d.join("b.rs").exists());
}

#[gpui::test]
fn vim_saves_and_quits_every_file(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let read = |name: &str| std::fs::read_to_string(d.join(name)).unwrap();
    let (ws, _, vcx) = left_unsaved(d, cx);
    vcx.simulate_keystrokes("x");
    let notice = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).notice.clone());
    ex("wa", vcx);
    assert_eq!(notice(vcx).as_deref(), Some("saved 2 files"));
    assert_eq!(
        (read("a.rs"), read("b.rs")),
        ("xone\ntwo\nthree\nfour\n".into(), "\n".into())
    );

    // With unsaved edits the window asks as its close button does, and `!` drops them.
    vcx.simulate_keystrokes("i y escape");
    ex("qa", vcx);
    assert!(vcx.has_pending_prompt());
    vcx.simulate_prompt_answer("Cancel");
    vcx.run_until_parked();
    ex("qa!", vcx);
    assert!(!vcx.has_pending_prompt());
    assert_eq!(vcx.read(|cx| cx.windows().len()), 0);
    assert_eq!(read("b.rs"), "\n");
}

#[gpui::test]
fn vim_writes_over_a_change_on_disk_only_when_told_to(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let read = |name: &str| std::fs::read_to_string(d.join(name)).unwrap();
    let (_, code, vcx) = left_unsaved(d, cx);
    let status = |vcx: &mut VisualTestContext| code.read_with(vcx, |v, _| v.status.clone());
    vcx.simulate_keystrokes("x");
    std::fs::write(d.join("a.rs"), "theirs\n").unwrap();
    std::fs::write(d.join("b.rs"), "theirs\n").unwrap();
    ex("w!", vcx);
    assert_eq!(status(vcx), "saved b.rs");
    assert_eq!(
        (read("a.rs"), read("b.rs")),
        ("theirs\n".into(), "\n".into())
    );

    // Refused for one file, `:xa` keeps the window.
    ex("xa", vcx);
    assert_eq!(status(vcx), "could not save a.rs: changed on disk");
    assert_eq!(vcx.read(|cx| cx.windows().len()), 1);
}

#[gpui::test]
fn the_file_tree_takes_vim_keys(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::create_dir(d.join("src")).unwrap();
    std::fs::write(d.join("src/lib.rs"), "lib\n").unwrap();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse("vim = true").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let cursor = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            ws.read(cx)
                .tree
                .cursor
                .as_ref()
                .map(|c| c.display().to_string())
        })
        .unwrap()
    };
    let rows = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).tree.rows().len());
    vcx.simulate_keystrokes(&format!("{}-shift-e", detente_gui::SECONDARY));
    assert_eq!(cursor(vcx), "a.rs");
    vcx.simulate_keystrokes("j");
    assert_eq!(cursor(vcx), "b.rs");
    vcx.simulate_keystrokes("g g");
    assert_eq!(cursor(vcx), "src");
    vcx.simulate_keystrokes("shift-g");
    assert_eq!(cursor(vcx), "b.rs");
    vcx.simulate_keystrokes("k k l");
    assert_eq!(rows(vcx), 4, "l opens the directory");
    vcx.simulate_keystrokes("l");
    assert_eq!(cursor(vcx), "src/lib.rs");
    vcx.simulate_keystrokes("h h");
    assert_eq!((cursor(vcx), rows(vcx)), ("src".into(), 3), "h closes it");
    vcx.simulate_keystrokes("o");
    assert_eq!(rows(vcx), 4, "o is enter");
}

#[gpui::test]
fn pickers_move_with_ctrl_n_and_ctrl_p(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    run(cx, Target::Focused, open(dir.path(), "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    vcx.simulate_keystrokes("secondary-shift-p");
    vcx.run_until_parked();
    let chosen = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| ws.read(cx).palette.as_ref().unwrap().chosen)
    };
    assert_eq!(chosen(vcx), 0);
    vcx.simulate_keystrokes("ctrl-n ctrl-n");
    assert_eq!(chosen(vcx), 2);
    vcx.simulate_keystrokes("ctrl-p");
    assert_eq!(chosen(vcx), 1);
}

#[gpui::test]
fn the_start_of_a_key_sequence_lists_what_can_follow(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    run(cx, Target::Focused, open(dir.path(), "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse("vim = true").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    vcx.run_until_parked();
    let hint = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).key_hint.clone());
    assert_eq!(hint(vcx), None);

    vcx.simulate_keystrokes("g");
    vcx.run_until_parked();
    let shown = hint(vcx).expect("g starts sequences");
    assert_eq!(shown.typed, "g");
    let next = |keys: &str| {
        shown
            .next
            .iter()
            .find(|(k, _)| k == keys)
            .map(|(_, title)| title.clone())
    };
    assert_eq!(next("t").as_deref(), Some("Next Tab"));
    assert_eq!(next("d").as_deref(), Some("Go to Definition"));

    // The sequence's end clears it.
    vcx.simulate_keystrokes("g");
    vcx.run_until_parked();
    assert_eq!(hint(vcx), None);
}

#[test]
fn tabs_with_one_name_show_their_directories() {
    use detente_gui::workspace::tab_hints;
    let labels: Vec<String> = ["lib.rs", "lib.rs", "main.rs", "lib.rs"]
        .map(String::from)
        .into();
    let at = |root: &str, path: &str| Some((PathBuf::from(root), PathBuf::from(path)));
    let files = [
        at("/r/one", "a/src/lib.rs"),
        at("/r/one", "lib.rs"),
        at("/r/two", "src/main.rs"),
        None,
    ];
    assert_eq!(
        tab_hints(&labels, &files),
        [Some("a/src".into()), Some(".".into()), None, None]
    );
    // An edited one (`lib.rs *`) keeps them.
    let labels: Vec<String> = ["lib.rs *", "lib.rs"].map(String::from).into();
    assert_eq!(
        tab_hints(&labels, &files[..2]),
        [Some("a/src".into()), Some(".".into())]
    );
    // Of two repositories, they show which.
    let files = [at("/r/one", "lib.rs"), at("/r/two", "src/lib.rs")];
    assert_eq!(
        tab_hints(&labels, &files),
        [Some("one".into()), Some("two/src".into())]
    );
}

#[test]
fn tabs_of_pull_requests_of_several_repositories_name_them() {
    use detente_core::github::Repository;
    use detente_gui::workspace::pull_hints;
    let of = |owner: &str, name: &str| Some(Repository::new(owner, name));
    let some = |hint: &str| Some(hint.to_owned());
    let one = [of("acme", "shop"), None, of("acme", "shop")];
    assert_eq!(pull_hints(&one), [None, None, None]);
    let two = [of("acme", "shop"), None, of("acme", "tools")];
    assert_eq!(pull_hints(&two), [some("shop"), None, some("tools")]);
    let fork = [of("acme", "shop"), of("ann", "shop"), of("acme", "tools")];
    assert_eq!(
        pull_hints(&fork),
        [some("acme/shop"), some("ann/shop"), some("tools")]
    );
}

#[gpui::test]
fn shown_repositories_are_recent_folders_the_empty_pane_opens(cx: &mut TestAppContext) {
    use detente_gui::start::RecentFolders;
    cx.update(detente_gui::init);
    let dir = repo();
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("folders.json");
    cx.update(|cx| {
        cx.set_global(RecentFolders {
            file: Some(file.clone()),
            folders: (0..detente_core::recent::FOLDERS_KEPT)
                .map(|i| match i {
                    0 => PathBuf::from("/elsewhere"),
                    i => PathBuf::from(format!("/folder{i}")),
                })
                .collect(),
        })
    });
    cx.update(|cx| cx.dispatch_action(&detente_gui::NewWindow));
    cx.run_until_parked();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();

    // An empty window takes keys.
    vcx.simulate_keystrokes("secondary-shift-p");
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let palette = w.workspace.read(cx).palette.as_ref().expect("open");
        assert!(
            !palette.entries.iter().any(|e| e.title == "Problems"),
            "Problems only with a view"
        );
    });
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();

    // The empty pane's recent folder opens as `detente PATH` does.
    let path = std::fs::canonicalize(dir.path()).unwrap();
    vcx.dispatch_action(detente_gui::OpenPath { path });
    vcx.run_until_parked();
    let shown = vcx.update(|_, cx| w.workspace.read(cx).panes()[0].tabs.len());
    let notice = vcx.update(|_, cx| w.workspace.read(cx).notice.clone());
    assert!(shown > 0, "the repository opened: {notice:?}");

    // Listing its files puts it first, in the file too.
    let folders = vcx.update(|_, cx| cx.global::<RecentFolders>().folders.clone());
    let root = vcx.update(|_, cx| w.workspace.read(cx).tree_repository(cx).unwrap());
    assert_eq!(folders[0], root);
    assert_eq!(folders[1], PathBuf::from("/elsewhere"));
    assert_eq!(
        folders.len(),
        detente_core::recent::FOLDERS_KEPT,
        "the oldest dropped"
    );
    vcx.executor().run_until_parked();
    let written = detente_core::recent::load_folders(&file);
    assert_eq!(written.first(), folders.first());

    // With every tab closed, the page has what to do in the repository in place of opening it.
    vcx.simulate_keystrokes("secondary-w");
    vcx.run_until_parked();
    let elsewhere = vcx.debug_bounds("recent-0").expect("the others");
    let graph = vcx.debug_bounds("here-3").expect("its commit graph");
    assert!(graph.bottom() < elsewhere.top());
    vcx.simulate_click(graph.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let shown = w.workspace.read(cx).active_view();
        assert!(matches!(shown, Some(View::Graph(_))));
    });
}

/// Where the platform has no dialogs, the window draws them.
#[gpui::test]
fn a_question_in_the_window_is_answered_by_keys_and_clicks(cx: &mut TestAppContext) {
    cx.update(|cx| {
        detente_gui::init(cx);
        detente_gui::prompts::init(cx);
    });
    cx.update(|cx| cx.dispatch_action(&detente_gui::NewWindow));
    cx.run_until_parked();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ask = |vcx: &mut VisualTestContext, answers: &[&str]| {
        let level = gpui::PromptLevel::Warning;
        let answer = vcx.update(|window, cx| {
            window.prompt(level, "Discard them?", Some("They are lost."), answers, cx)
        });
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("question").is_some());
        answer
    };
    let three = ["Save", "Discard", "Cancel"];
    for (keys, answer) in [
        ("enter", 0),
        ("escape", 2),
        ("right enter", 1),
        ("tab tab enter", 2),
        ("left left enter", 1),
        ("shift-tab down enter", 0),
    ] {
        let mut answered = ask(vcx, &three);
        vcx.simulate_keystrokes(keys);
        assert_eq!(answered.try_recv(), Ok(Some(answer)), "{keys}");
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("question").is_none(), "{keys}");
    }
    // What is under it takes no clicks meanwhile, and one that only says something closes.
    let mut answered = ask(vcx, &three);
    let settings = vcx.debug_bounds("welcome-1").expect("the page under it");
    vcx.simulate_click(settings.center(), gpui::Modifiers::none());
    assert_eq!(answered.try_recv(), Ok(None));
    vcx.update(|_, cx| assert!(w.workspace.read(cx).active_view().is_none()));
    let discard = vcx.debug_bounds("answer-1").unwrap();
    vcx.simulate_click(discard.center(), gpui::Modifiers::none());
    assert_eq!(answered.try_recv(), Ok(Some(1)));
    let mut answered = ask(vcx, &["OK"]);
    vcx.simulate_keystrokes("escape");
    assert_eq!(answered.try_recv(), Ok(Some(0)));
}

#[gpui::test]
fn closed_tabs_open_again_where_they_were(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let two = Some(Lines { start: 2, end: 2 });
    run(cx, Target::Focused, open(d, "a.rs", None, two)).unwrap();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            let repo = detente_core::git::Repo::discover(d).unwrap();
            ws.open_diff(repo, None, "HEAD".into(), None, None, window, cx)
        })
    })
    .unwrap();
    vcx.run_until_parked();
    let labels = |vcx: &mut VisualTestContext| -> Vec<String> {
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let tabs = ws.panes().into_iter().flat_map(|p| p.tabs.iter());
            tabs.map(|t| t.view.label(cx)).collect()
        })
    };
    let before = labels(vcx);
    let close = |vcx: &mut VisualTestContext, index: usize| {
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                let view = ws.panes()[0].tabs[index].id;
                ws.close(view, window, cx).unwrap();
            })
        });
        vcx.run_until_parked();
    };

    // The file and then the diff, opened again in turn, each where it was.
    close(vcx, 0);
    close(vcx, 1);
    assert_eq!(labels(vcx), ["b.rs"]);
    vcx.dispatch_action(detente_gui::ReopenTab);
    vcx.dispatch_action(detente_gui::ReopenTab);
    vcx.run_until_parked();
    assert_eq!(labels(vcx), before);
    vcx.update(|_, cx| {
        let ws = ws.read(cx);
        let id = ws.panes()[0].tabs[0].id;
        assert_eq!(ws.shown(), Some(id), "the one asked for last is shown");
        let code = ws.view(id).unwrap().read(cx);
        assert_eq!(code.editor.read(cx).cursor_position().line, 1);
    });

    vcx.dispatch_action(detente_gui::ReopenTab);
    let notice = vcx.update(|_, cx| ws.read(cx).notice.clone());
    assert_eq!(notice.as_deref(), Some("no closed tab to reopen"));
}

#[gpui::test]
fn the_tab_strip_scrolls_to_the_shown_tab(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    for i in 0..40 {
        let name = format!("a_file_with_a_long_name_{i:02}.rs");
        std::fs::write(d.join(&name), "x\n").unwrap();
        run(cx, Target::Focused, open(d, name, None, None)).unwrap();
    }
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let visible = |vcx: &mut VisualTestContext, tab: &'static str| {
        let strip = vcx.debug_bounds("tabs-1").expect("the tab strip");
        let tab = vcx.debug_bounds(tab).expect("the tab");
        tab.left() >= strip.left() && tab.right() <= strip.right()
    };
    assert!(visible(vcx, "tab-40"), "the tab opened last is in view");
    assert!(!visible(vcx, "tab-1"));
    vcx.dispatch_action(detente_gui::ShowTab1);
    vcx.run_until_parked();
    assert!(visible(vcx, "tab-1"));
    assert!(!visible(vcx, "tab-40"));
}

#[gpui::test]
fn a_tab_dropped_on_an_edge_of_a_view_splits_its_pane(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let strip = vcx.debug_bounds("tabs-1").expect("the tab strip");
    let window = vcx.update(|window, _| window.viewport_size());
    // A place in the pane's view, as shares of its width and height.
    let at = |x: f32, y: f32| {
        let width = window.width - strip.left();
        let height = window.height - strip.bottom();
        gpui::point(strip.left() + width * x, strip.bottom() + height * y)
    };
    let drag = |vcx: &mut VisualTestContext, tab: &'static str, to| {
        let from = vcx.debug_bounds(tab).expect("the tab").center();
        let none = gpui::Modifiers::default();
        vcx.simulate_mouse_down(from, gpui::MouseButton::Left, none);
        // The first move starts the drag, and the next is the first of the drag.
        for _ in 0..2 {
            vcx.simulate_mouse_move(to, gpui::MouseButton::Left, none);
            vcx.run_until_parked();
        }
        vcx.simulate_mouse_up(to, gpui::MouseButton::Left, none);
        vcx.run_until_parked();
    };

    drag(vcx, "tab-2", at(0.5, 0.5));
    assert_eq!(
        layout(vcx).0,
        pane(Some(1), &[1, 2], Some(2)),
        "not the middle"
    );

    drag(vcx, "tab-2", at(0.9, 0.5));
    assert_eq!(
        layout(vcx),
        (
            row(vec![
                pane(Some(1), &[1], Some(1)),
                pane(Some(2), &[2], Some(2))
            ]),
            2
        )
    );

    // A pane's only tab does not split it.
    let own = vcx.debug_bounds("tabs-2").expect("the new pane's strip");
    drag(vcx, "tab-2", gpui::point(own.center().x, at(0.5, 0.95).y));
    assert_eq!(vcx.update(|_, cx| w.workspace.read(cx).panes().len()), 2);

    // Dropped low on the other pane, it goes below it, and the emptied pane closes.
    drag(vcx, "tab-2", gpui::point(at(0.2, 0.0).x, at(0.0, 0.9).y));
    assert_eq!(
        layout(vcx),
        (
            column(vec![
                pane(Some(1), &[1], Some(1)),
                pane(Some(3), &[2], Some(2))
            ]),
            3
        )
    );
}

#[gpui::test]
fn a_tab_s_menu_closes_others_and_those_to_its_right(cx: &mut TestAppContext) {
    use detente_gui::TabsToClose;
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("c.rs"), "c\n").unwrap();
    std::fs::write(d.join("e.rs"), "e\n").unwrap();
    for file in ["a.rs", "b.rs", "c.rs", "e.rs"] {
        run(cx, Target::Focused, open(d, file, None, None)).unwrap();
    }
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    let labels = |vcx: &mut VisualTestContext| -> Vec<String> {
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            ws.panes()[0]
                .tabs
                .iter()
                .map(|t| t.view.label(cx))
                .collect()
        })
    };
    let id = |vcx: &mut VisualTestContext, i: usize| {
        vcx.update(|_, cx| ws.read(cx).panes()[0].tabs[i].id)
    };
    let close = |vcx: &mut VisualTestContext, view: u64, which: TabsToClose| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.close_tabs(view, which, window, cx)))
    };

    let b = id(vcx, 1);
    assert!(close(vcx, b, TabsToClose::ToTheRight).is_empty());
    assert_eq!(labels(vcx), ["a.rs", "b.rs"]);
    assert!(close(vcx, b, TabsToClose::Others).is_empty());
    assert_eq!(labels(vcx), ["b.rs"]);
    assert!(close(vcx, b, TabsToClose::All).is_empty());
    assert!(labels(vcx).is_empty());
}

#[gpui::test]
fn a_tree_row_s_menu_opens_a_file_beside(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    let panes = |vcx: &mut VisualTestContext| -> Vec<Vec<String>> {
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            ws.panes()
                .iter()
                .map(|p| p.tabs.iter().map(|t| t.view.label(cx)).collect())
                .collect()
        })
    };
    let open_from_tree = |vcx: &mut VisualTestContext, path: &str, beside: bool| {
        vcx.dispatch_action(detente_gui::OpenFromTree {
            down: false,
            at: None,
            of: None,
            path: path.into(),
            beside,
        });
        vcx.run_until_parked();
    };
    open_from_tree(vcx, "b.rs", true);
    assert_eq!(panes(vcx), [vec!["a.rs"], vec!["b.rs"]]);
    open_from_tree(vcx, "a.rs", false);
    assert_eq!(panes(vcx), [vec!["a.rs"], vec!["b.rs"]], "its open tab");
    // Beside a pane of one tab (a.rs's, focused), the file opens in a new pane right of it;
    // its other tab stays.
    open_from_tree(vcx, "a.rs", true);
    assert_eq!(panes(vcx), [vec!["a.rs"], vec!["a.rs"], vec!["b.rs"]]);

    // A repository within, as a submodule is, in a window of its own.
    git(dir.path(), &["init", "-q", "sub"]);
    std::fs::write(dir.path().join("sub/s.rs"), "s\n").unwrap();
    assert_eq!(vcx.cx.windows().len(), 1);
    open_from_tree(vcx, "sub", false);
    assert_eq!(vcx.cx.windows().len(), 2);
}

#[gpui::test]
fn a_folder_of_the_tree_is_searched_from_its_menu(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::create_dir_all(d.join("sub")).unwrap();
    std::fs::write(d.join("sub/c.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let path = "sub".into();
    vcx.dispatch_action(detente_gui::FindInFolder { path });
    vcx.simulate_input("one");
    (vcx.executor()).advance_clock(std::time::Duration::from_secs(1));
    vcx.run_until_parked();
    let (within, found) = vcx.update(|_, cx| {
        let code = match w.workspace.read(cx).active_view() {
            Some(View::Code(code)) => code.read(cx),
            _ => panic!("not a file"),
        };
        let found: Vec<_> = (code.choices.iter()).map(|at| at.path.clone()).collect();
        (code.within_box.read(cx).value().to_string(), found)
    });
    assert_eq!(within, "/sub");
    assert_eq!(found, [std::path::PathBuf::from("sub/c.rs")]);
}

#[gpui::test]
fn a_tree_row_s_menu_lists_the_commits_of_a_file_and_a_folder(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::create_dir(d.join("a dir")).unwrap();
    std::fs::write(d.join("a dir/c.rs"), "c\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "add c"]);
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    let history = |vcx: &mut VisualTestContext, path: &str, dir: bool| {
        let path = path.into();
        vcx.dispatch_action(detente_gui::PathHistory { path, dir });
        vcx.run_until_parked();
        (vcx.executor()).advance_clock(std::time::Duration::from_secs(1));
        vcx.run_until_parked();
    };
    // Not the file shown: the one asked for.
    history(vcx, "b.rs", false);
    let listed = vcx.update(|_, cx| {
        let palette = ws.read(cx).palette.as_ref().expect("the palette");
        let entries = palette.entries.iter();
        entries.map(|e| e.title.clone()).collect::<Vec<_>>()
    });
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert!(!listed[0].ends_with("add c"), "{listed:?}");
    vcx.simulate_keystrokes("escape");

    history(vcx, "a dir", true);
    let (search, found) = vcx.update(|_, cx| {
        let graph = match ws.read(cx).active_view() {
            Some(View::Graph(graph)) => graph.read(cx),
            _ => panic!("not the graph"),
        };
        let found = graph.commits.iter().map(|c| c.subject.clone());
        (graph.search.read(cx).value(), found.collect::<Vec<_>>())
    });
    assert_eq!(search.as_ref(), "path:\"a dir/\"");
    assert_eq!(found, ["add c"]);
}

#[gpui::test]
fn enter_on_a_button_of_the_tree_opens_no_file(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    run(cx, Target::Focused, open(dir.path(), "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    vcx.dispatch_action(detente_gui::FocusFileTree);
    vcx.run_until_parked();
    let tabs = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).tabs().count());
    vcx.simulate_keystrokes("down");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    let left = vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            let focus = ws.tree_focus(cx);
            focus.contains_focused(window, cx) && !focus.is_focused(window)
        })
    });
    assert!(left, "a button of the tree has the keys");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(tabs(vcx), 1);
    // On the rows it opens the file.
    vcx.dispatch_action(detente_gui::FocusFileTree);
    vcx.run_until_parked();
    vcx.simulate_keystrokes("down enter");
    vcx.run_until_parked();
    assert_eq!(tabs(vcx), 2);
}

#[gpui::test]
fn hiding_the_tree_with_the_keys_gives_them_to_the_pane(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    run(cx, Target::Focused, open(dir.path(), "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    vcx.dispatch_action(detente_gui::FocusFileTree);
    vcx.run_until_parked();
    let tree_has_keys = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.tree_focus(cx).is_focused(window)))
    };
    assert!(tree_has_keys(vcx));
    vcx.dispatch_action(detente_gui::ToggleFileTree);
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    assert!(!tree_has_keys(vcx));
    // The window's keys work: the tree comes back.
    vcx.dispatch_action(detente_gui::ToggleFileTree);
    vcx.run_until_parked();
    assert!(!vcx.update(|_, cx| ws.read(cx).tree.hidden));
}

#[gpui::test]
fn an_action_that_does_nothing_says_why(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    run(cx, Target::Focused, open(dir.path(), "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    let notice = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).notice.clone());
    assert_eq!(notice(vcx), None);
    // The open is the only entry of the activity list: the first step shows it, the second
    // has nowhere to go.
    vcx.dispatch_action(detente_gui::NextActivity);
    vcx.run_until_parked();
    assert_eq!(notice(vcx), None);
    vcx.dispatch_action(detente_gui::NextActivity);
    vcx.run_until_parked();
    assert_eq!(notice(vcx).as_deref(), Some("no more activity"));
}

#[gpui::test]
fn closing_an_edited_tab_asks_first(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    run(cx, Target::Focused, open(dir.path(), "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    vcx.simulate_input("edit");
    let tabs = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).tabs().count());
    vcx.dispatch_action(detente_gui::CloseTab);
    vcx.run_until_parked();
    vcx.simulate_prompt_answer("Cancel");
    vcx.run_until_parked();
    assert_eq!(tabs(vcx), 1, "kept");
    vcx.dispatch_action(detente_gui::CloseTab);
    vcx.run_until_parked();
    vcx.simulate_prompt_answer("Discard");
    vcx.run_until_parked();
    assert_eq!(tabs(vcx), 0);
}

#[gpui::test]
fn a_tab_behind_another_is_checked_once_shown(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let text = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let view = ws.read(cx).view(1).unwrap().read(cx);
            view.editor.read(cx).text().to_string()
        })
    };

    // Behind b.rs, a.rs is not polled.
    std::fs::write(d.join("a.rs"), "changed\n").unwrap();
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    vcx.run_until_parked();
    assert_eq!(text(vcx), "one\ntwo\nthree\nfour\n");

    // Shown again, it is read at once.
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            let pane = ws.panes()[0].id;
            ws.activate(pane, 0, window, cx);
        })
    });
    assert_eq!(text(vcx), "changed\n");
}

#[test]
fn the_blame_column_says_each_run_s_commit_and_that_of_the_first_line_in_view() {
    use detente_gui::code::history::{Says, marks, says};
    let line = |hash: &str, time: i64| detente_core::history::Blamed {
        hash: hash.repeat(40),
        author: "me".into(),
        time,
        summary: "s".into(),
        path: "a".into(),
        previous: None,
        line: 0,
        or_earlier: false,
    };
    let (old, new, mid) = (line("a", 1), line("b", 9), line("c", 5));
    let lines = [&old, &old, &old, &new, &line("0", 99), &mid].map(Clone::clone);
    let marked = marks(&lines);
    let starts: Vec<usize> = marked.iter().map(|m| m.start).collect();
    assert_eq!(starts, [0, 0, 0, 3, 4, 5]);
    let recent: Vec<Option<f32>> = marked[2..].iter().map(|m| m.recent).collect();
    assert_eq!(recent, [Some(0.), Some(1.), None, Some(0.5)]);
    assert_eq!(marks(&lines[..2])[0].recent, Some(1.), "the only commit");

    let drawn = |top: usize, rows: std::ops::Range<usize>| {
        rows.map(|row| says(&marked, row, top)).collect::<Vec<_>>()
    };
    let (who, what) = (Some(Says::Who), Some(Says::What));
    assert_eq!(drawn(0, 0..4), [who, what, None, who]);
    // The run starting above the view is still named, also under a line the top cuts.
    assert_eq!(drawn(1, 1..4), [who, what, who]);
    assert_eq!(drawn(2, 1..4), [what, who, who]);
}

#[gpui::test]
fn search_and_symbols_work_with_only_the_tree_shown(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("README.md"), "# one\n").unwrap();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();

    for (keys, title) in [
        ("secondary-p", "Find everywhere"),
        ("secondary-t", "Go to symbol"),
    ] {
        // The file is closed, leaving the tree of its repository.
        vcx.dispatch_action(detente_gui::CloseTab);
        vcx.run_until_parked();
        vcx.dispatch_action(detente_gui::FocusFileTree);
        vcx.run_until_parked();
        assert!(vcx.update(|_, cx| ws.read(cx).panes()[0].tabs.is_empty()));
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
        let shown = vcx.update(|_, cx| {
            let Some(View::Code(code)) = ws.read(cx).active_view().cloned() else {
                panic!("no code view: {:?}", ws.read(cx).notice);
            };
            let code = code.read(cx);
            (code.location.path.clone(), code.choices_title.clone())
        });
        assert_eq!(shown, (PathBuf::from("README.md"), title.to_owned()));
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
    }
}

#[gpui::test]
fn blame_before_opens_the_file_before_the_line_s_commit(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(d, &["commit", "-qam", "add four"]);
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let before = |vcx: &mut VisualTestContext, view: u64, line: u32| {
        vcx.update(|window, cx| {
            let code = ws.read(cx).view(view).unwrap().clone();
            code.update(cx, |code, cx| {
                code.editor.update(cx, |e, cx| {
                    let at = gpui::component::input::Position::new(line, 0);
                    e.set_cursor_position(at, window, cx)
                });
            });
        });
        vcx.dispatch_action(detente_gui::BlameBefore);
        vcx.run_until_parked();
        vcx.update(|_, cx| ws.read(cx).notice.clone())
    };

    // The first commit's lines have nothing before them.
    let why = before(vcx, 1, 0).expect("why");
    assert!(why.ends_with("which added the file"), "{why}");

    // The fourth line's commit: the file before it, blamed, at that line.
    vcx.update(|_, cx| ws.update(cx, |ws, _| ws.notice = None));
    assert_eq!(before(vcx, 1, 3), None);
    let (rev, text, blaming) = vcx.update(|_, cx| {
        let Some(View::Code(code)) = ws.read(cx).active_view().cloned() else {
            panic!("not a code view");
        };
        let code = code.read(cx);
        let text = code.editor.read(cx).text().to_string();
        (code.rev.clone(), text, code.blaming)
    });
    let parent = Std::new("git")
        .args(["rev-parse", "HEAD~1"])
        .current_dir(d)
        .output()
        .unwrap();
    assert_eq!(
        rev.as_deref(),
        std::str::from_utf8(&parent.stdout).ok().map(str::trim)
    );
    assert_eq!(text, "one\ntwo\nthree\n");
    assert!(blaming);
}

#[gpui::test]
fn blame_before_goes_to_the_line_as_its_commit_has_it(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    for text in ["one\nTWO\nthree\n", "a\nb\none\nTWO\nthree\n"] {
        std::fs::write(d.join("a.rs"), text).unwrap();
        git(d, &["commit", "-qam", text]);
    }
    run(
        cx,
        Target::Focused,
        open(d, "a.rs", None, Some(Lines { start: 4, end: 4 })),
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    vcx.dispatch_action(detente_gui::BlameBefore);
    vcx.run_until_parked();
    let (text, line) = vcx.update(|_, cx| {
        let view = w.workspace.read(cx).active_view().unwrap();
        let editor = view.code().unwrap().read(cx).editor.read(cx);
        (editor.text().to_string(), editor.cursor_position().line)
    });
    assert_eq!((text.as_str(), line), ("one\ntwo\nthree\n", 1));
}

#[gpui::test]
fn blame_and_file_history_show_the_commits_of_a_file(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(d, &["commit", "-qam", "add four"]);
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let code = vcx.update(|_, cx| ws.read(cx).view(1).unwrap().clone());
    let summaries = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let blame = code.read(cx).blame.as_ref().map(|b| b.lines.clone());
            (blame.unwrap_or_default().iter())
                .map(|l| match l.committed() {
                    true => l.summary.clone(),
                    false => "-".into(),
                })
                .collect::<Vec<_>>()
        })
    };
    let shown_diff = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let Some(View::Diff(diff)) = ws.read(cx).active_view().cloned() else {
                panic!("not a diff");
            };
            let diff = diff.read(cx);
            let files: Vec<PathBuf> = diff.files.iter().map(|f| f.path.clone()).collect();
            (
                diff.base.clone(),
                diff.rev.clone(),
                diff.scope.clone(),
                files,
            )
        })
    };

    // Blame beside the text, each line's commit; the work tree's edits as they are typed.
    vcx.dispatch_action(detente_gui::ToggleBlame);
    vcx.run_until_parked();
    assert_eq!(summaries(vcx), ["one", "one", "one", "add four"]);
    assert!(vcx.debug_bounds("blame").is_some());
    vcx.update(|window, cx| {
        code.update(cx, |code, cx| {
            code.editor.update(cx, |e, cx| {
                e.set_value("one\nTWO\nthree\nfour\n", window, cx)
            });
        })
    });
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    vcx.run_until_parked();
    assert_eq!(summaries(vcx), ["one", "-", "one", "add four"]);

    // Clicking a line's commit shows what it changed in the file.
    let at = vcx.update(|_, cx| {
        let state = code.read(cx).editor.read(cx);
        state.row_bounds(3).map(|b| b.origin.y + gpui::px(2.))
    });
    let blame = vcx.debug_bounds("blame").unwrap();
    let click = gpui::point(blame.left() + gpui::px(10.), at.expect("row 3 shown"));
    vcx.simulate_click(click, gpui::Modifiers::none());
    vcx.run_until_parked();
    let (base, rev, scope, files) = shown_diff(vcx);
    let head = rev.clone().expect("a commit");
    assert_eq!(base, format!("{head}^"));
    assert_eq!(scope, Some(PathBuf::from("a.rs")));
    assert_eq!(files, [PathBuf::from("a.rs")]);

    // Toggled off, it is gone.
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            let pane = ws.panes()[0].id;
            ws.activate(pane, 0, window, cx);
        })
    });
    vcx.dispatch_action(detente_gui::ToggleBlame);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("blame").is_none());

    // File history lists the file's commits, newest first; choosing one shows it.
    vcx.dispatch_action(detente_gui::FileHistory);
    vcx.run_until_parked();
    let (titles, docs) = vcx.update(|_, cx| {
        let palette = ws.read(cx).palette.as_ref().expect("listed");
        let docs = (palette.entries.iter()).map(|e| e.doc.clone().unwrap_or_default());
        let titles = palette.entries.iter().map(|e| e.title.clone());
        (titles.collect::<Vec<_>>(), docs.collect::<Vec<_>>())
    });
    assert_eq!(titles.len(), 2);
    assert!(titles[0].ends_with(" add four") && titles[1].ends_with(" one"));
    assert!(docs[0].ends_with(", +1 -0"), "{docs:?}");
    vcx.simulate_input(" one");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    // The first commit, from nothing.
    let (base, _, _, files) = shown_diff(vcx);
    assert!(detente_core::history::is_empty_tree(&base));
    assert_eq!(files, [PathBuf::from("a.rs")]);

    // A diff has the history of the file it shows, as of its revision.
    vcx.dispatch_action(detente_gui::FileHistory);
    vcx.run_until_parked();
    let titles = vcx.update(|_, cx| {
        let palette = ws.read(cx).palette.as_ref().expect("listed");
        (palette.entries.iter())
            .map(|e| e.title.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(titles.len(), 1);
    assert!(titles[0].ends_with(" one"));
}

#[gpui::test]
fn history_lists_the_branch_s_commits_and_shows_one_whole(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    std::fs::write(d.join("b.rs"), "b\n").unwrap();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let titles = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let palette = ws.read(cx).palette.as_ref().expect("listed");
            (palette.entries.iter())
                .map(|e| e.title.clone())
                .collect::<Vec<_>>()
        })
    };

    vcx.dispatch_action(detente_gui::ShowHistory);
    vcx.run_until_parked();
    let told = vcx.update(|_, cx| ws.read(cx).notice.clone());
    assert_eq!(told.as_deref(), Some("no commits yet"));

    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "first"]);
    for _ in 0..200 {
        git(d, &["commit", "-q", "--allow-empty", "-m", "later"]);
    }
    vcx.dispatch_action(detente_gui::ShowHistory);
    vcx.run_until_parked();
    let listed = titles(vcx);
    assert_eq!(listed.len(), 201);
    assert!(listed[0].ends_with(" later") && listed[200] == "More...");

    // The older ones.
    vcx.simulate_input("More");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let listed = titles(vcx);
    assert_eq!(listed.len(), 1);
    assert!(listed[0].ends_with(" first"));

    // Choosing one shows everything it changed.
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let Some(View::Diff(diff)) = ws.read(cx).active_view().cloned() else {
            panic!("not a diff");
        };
        let diff = diff.read(cx);
        assert!(detente_core::history::is_empty_tree(&diff.base));
        assert_eq!(diff.scope, None);
        let files: Vec<PathBuf> = diff.files.iter().map(|f| f.path.clone()).collect();
        assert_eq!(files, [PathBuf::from("a.rs"), PathBuf::from("b.rs")]);
    });
}

#[gpui::test]
fn a_long_file_history_is_listed_in_parts(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    for n in 0..202 {
        std::fs::write(d.join("a.rs"), format!("{n}\n")).unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", &format!("write {n}")]);
    }
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let titles = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let palette = w.workspace.read(cx).palette.as_ref().expect("listed");
            (palette.entries.iter())
                .map(|e| e.title.clone())
                .collect::<Vec<_>>()
        })
    };
    vcx.dispatch_action(detente_gui::FileHistory);
    vcx.run_until_parked();
    let listed = titles(vcx);
    assert_eq!(listed.len(), 201);
    assert!(listed[0].ends_with(" write 201") && listed[200] == "More...");
    vcx.simulate_input("More");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let listed = titles(vcx);
    assert_eq!(listed.len(), 2);
    assert!(listed[0].ends_with(" write 1") && listed[1].ends_with(" write 0"));
}

#[gpui::test]
fn unchanged_diff_lines_are_highlighted(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("h.rs"), "one\ntwo\nthree\n").unwrap();
    git(d, &["add", "h.rs"]);
    git(d, &["commit", "-qm", "h"]);
    std::fs::write(d.join("h.rs"), "one\ntwo\nTHREE\n").unwrap();
    let diff = Command::OpenDiff {
        repo: d.to_path_buf(),
        path: Some("h.rs".into()),
        base: None,
        rev: None,
        pane: None,
        lines: None,
    };
    run(cx, Target::Focused, diff).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    // The cursor starts on the change; up goes to the unchanged line above it, whose old
    // and new numbers are the same.
    vcx.simulate_keystrokes("up");
    let ws = w.workspace.clone();
    let made = vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.toggle_highlight(cx)));
    assert!(matches!(made, Ok(Some(_))), "{made:?}");
    let link = vcx.update(|_, cx| ws.read(cx).github_link(cx).map(|_| ()));
    assert!(
        !matches!(link, Err(ref e) if e.contains("new version")),
        "{link:?}"
    );
}

#[gpui::test]
fn a_file_that_is_not_text_is_named_and_never_written(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let bytes = [0xffu8, 0xfe, 0];
    std::fs::write(d.join("bin.dat"), bytes).unwrap();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    vcx.dispatch_action(detente_gui::OpenFromTree {
        down: false,
        at: None,
        of: None,
        path: "bin.dat".into(),
        beside: false,
    });
    vcx.run_until_parked();

    let labels = vcx.update(|_, cx| {
        ws.read(cx)
            .tabs()
            .map(|t| t.view.label(cx))
            .collect::<Vec<_>>()
    });
    assert_eq!(labels, ["a.rs", "bin.dat"]);
    let view = vcx.update(|_, cx| ws.read(cx).view(2).unwrap().clone());
    let why = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let unreadable = view.read(cx).unreadable.as_ref();
            unreadable.map(|u| (u.message.clone(), u.size))
        })
    };
    assert_eq!(
        why(vcx),
        Some((
            "This file is binary or not UTF-8, so it is not shown.".into(),
            Some(3)
        ))
    );
    assert!(vcx.debug_bounds("unreadable").is_some());

    vcx.simulate_input("typed");
    vcx.dispatch_action(detente_gui::Save);
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let view = view.read(cx);
        assert!(!view.modified(cx));
        assert_eq!(view.status, "bin.dat is not shown as text");
    });
    assert_eq!(std::fs::read(d.join("bin.dat")).unwrap(), bytes);

    // Readable again, it is shown.
    std::fs::write(d.join("bin.dat"), "now text\n").unwrap();
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    vcx.run_until_parked();
    assert_eq!(why(vcx), None);
    let text = vcx.update(|_, cx| view.read(cx).editor.read(cx).text().to_string());
    assert_eq!(text, "now text\n");
}

#[gpui::test]
fn a_file_with_a_very_long_line_is_shown_once_asked_for(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let long = "x".repeat((1 << 18) + 1);
    std::fs::write(d.join("long.json"), &long).unwrap();
    std::fs::write(d.join("lines"), "x\n".repeat(1 << 18)).unwrap();
    run(cx, Target::Focused, open(d, "long.json", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let view = w.workspace.read(cx).active_view().unwrap().code().unwrap();
            let view = view.read(cx);
            let why = view.unreadable.as_ref().map(|u| u.message.clone());
            (why, view.editor.read(cx).text().len())
        })
    };
    let why = "A line of this file has 256.0 KB, so it is not shown. Each key takes seconds in such \
               a line.";
    assert_eq!(shown(vcx), (Some(why.into()), 0));
    let button = vcx.debug_bounds("unreadable-show").expect("a button");
    vcx.simulate_click(button.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    assert_eq!(shown(vcx), (None, long.len()));
    // As many bytes in lines of their own are shown.
    let many = open(d, "lines", None, None);
    run(vcx, Target::Focused, many).unwrap();
    vcx.run_until_parked();
    assert_eq!(shown(vcx).0, None);
}

/// A transparent PNG one pixel wide and high.
const PNG: [u8; 67] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

#[gpui::test]
fn images_are_drawn_in_place_of_the_editor(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("dot.png"), PNG).unwrap();
    std::fs::write(
        d.join("box.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"4\"></svg>\n",
    )
    .unwrap();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    let open_from_tree = |vcx: &mut VisualTestContext, path: &str| {
        vcx.dispatch_action(detente_gui::OpenFromTree {
            down: false,
            at: None,
            of: None,
            path: path.into(),
            beside: false,
        });
        vcx.run_until_parked();
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
    };

    open_from_tree(vcx, "dot.png");
    let png = vcx.update(|_, cx| ws.read(cx).view(2).unwrap().clone());
    let pixels = vcx.update(|_, cx| {
        let unreadable = png.read(cx).unreadable.as_ref().unwrap();
        let picture = unreadable.picture.as_ref().unwrap();
        (picture.bytes(), picture.pixels())
    });
    assert_eq!(pixels, (PNG.len() as u64, Some((1, 1))));
    assert!(vcx.debug_bounds("unreadable").is_some());

    // An SVG file is text, drawn when asked.
    open_from_tree(vcx, "box.svg");
    let svg = vcx.update(|_, cx| ws.read(cx).view(3).unwrap().clone());
    assert!(vcx.debug_bounds("drawn").is_none());
    vcx.update(|_, cx| svg.update(cx, |view, cx| view.toggle_image(cx)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("drawn").is_some());
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    let drawn = vcx.update(|_, cx| svg.read(cx).drawn.as_ref().unwrap().pixels());
    assert!(drawn.is_some_and(|(width, height)| width == 2 * height));
    vcx.update(|_, cx| svg.update(cx, |view, cx| view.toggle_image(cx)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("drawn").is_none());

    // An agent opens an image as it opens a file; one that is not there is still refused.
    std::fs::write(d.join("other.png"), PNG).unwrap();
    run(vcx, Target::Focused, open(d, "other.png", None, None)).unwrap();
    vcx.run_until_parked();
    let drawn = vcx.update(|_, cx| {
        let view = ws.read(cx).view(4).unwrap().read(cx);
        view.unreadable
            .as_ref()
            .is_some_and(|u| u.picture.is_some())
    });
    assert!(drawn);
    assert!(run(vcx, Target::Focused, open(d, "none.png", None, None)).is_err());
}

#[gpui::test]
fn closing_offers_to_save_the_shown_file_and_those_left_behind(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    let read = |name: &str| std::fs::read_to_string(d.join(name)).unwrap();
    // a.rs is left unsaved behind b.rs, in one view.
    vcx.simulate_input("x");
    let view = vcx.update(|_, cx| ws.read(cx).tabs().next().unwrap().view.code().cloned());
    let view = view.unwrap();
    vcx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let to = detente_core::navigate::Location {
                path: "b.rs".into(),
                line: 0,
                column: 0,
            };
            view.navigate(to, window, cx)
        })
    });
    vcx.run_until_parked();
    vcx.simulate_input("y");

    // A file changed on disk since it was edited keeps the window open, however often asked.
    std::fs::write(d.join("a.rs"), "theirs\n").unwrap();
    for _ in 0..2 {
        assert!(!vcx.simulate_close());
        vcx.simulate_prompt_answer("Save");
        vcx.run_until_parked();
        assert_eq!(vcx.read(|cx| cx.windows().len()), 1);
        assert_eq!(read("a.rs"), "theirs\n", "not written over");
    }
    assert_eq!(read("b.rs"), "yb\n", "the other file is saved");
    let notice = vcx.update(|_, cx| ws.read(cx).notice.clone());
    assert_eq!(
        notice.as_deref(),
        Some("could not save a.rs: changed on disk")
    );

    std::fs::write(d.join("a.rs"), "one\ntwo\nthree\nfour\n").unwrap();
    vcx.simulate_input("z");
    assert!(!vcx.simulate_close());
    vcx.simulate_prompt_answer("Save");
    vcx.run_until_parked();
    assert_eq!(read("a.rs"), "xone\ntwo\nthree\nfour\n");
    assert_eq!(read("b.rs"), "yzb\n");
    assert_eq!(vcx.read(|cx| cx.windows().len()), 0);
}

#[gpui::test]
fn closing_an_edited_tab_offers_to_save_it(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    run(cx, Target::Focused, open(dir.path(), "b.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    vcx.simulate_input("x");
    vcx.dispatch_action(detente_gui::CloseTab);
    vcx.run_until_parked();
    vcx.simulate_prompt_answer("Save");
    vcx.run_until_parked();
    assert_eq!(vcx.update(|_, cx| ws.read(cx).tabs().count()), 0);
    let saved = std::fs::read_to_string(dir.path().join("b.rs")).unwrap();
    assert_eq!(saved, "xb\n");
}

#[gpui::test]
fn closing_counts_what_was_written_for_the_agent(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let patch = "\
diff --git a/b.rs b/b.rs
--- a/b.rs
+++ b/b.rs
@@ -1 +1 @@
-b
+B
";
    run(
        cx,
        Target::Focused,
        Command::ProposePatch {
            repo: dir.path().to_path_buf(),
            patch: patch.into(),
            title: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.run_until_parked();
    let lost = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).has_unsaved(cx));
    let click = |vcx: &mut VisualTestContext, selector: &'static str| {
        let at = vcx.debug_bounds(selector).unwrap().center();
        vcx.simulate_click(at, gpui::Modifiers::default());
        vcx.run_until_parked();
    };
    let editing =
        |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).proposals[0].editor.is_some());

    // An edited patch: Cancel asks first.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.edit_proposal(1, true, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    assert!(!lost(vcx), "the patch as proposed");
    vcx.simulate_input("!");
    assert!(lost(vcx));
    click(vcx, "cancel-patch-edit");
    assert!(editing(vcx), "asked first");
    click(vcx, "confirm-cancel-patch-edit");
    assert!(!editing(vcx));
    assert!(!lost(vcx));

    // A message being written.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.compose_message(window, cx)));
    vcx.run_until_parked();
    assert!(!lost(vcx), "an empty note");
    vcx.simulate_input("look here");
    assert!(lost(vcx));
    // Sent, it counts only while a session is there to read it.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.send_message(window, cx)))
        .unwrap();
    assert!(!lost(vcx), "nobody to read it");
    let claim = Request {
        id: 1,
        target: Target::Window(1),
        session: Some("a".into()),
        named: false,
        command: Command::GetVisible,
    };
    // Run from outside the window, which the claim updates.
    cx.update(|cx| instance::execute_on(1, claim, cx)).unwrap();
    assert!(lost(vcx), "a session has not read it");
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.take_messages(cx)));
    assert!(!lost(vcx));

    // A typed answer.
    let question = detente_core::command::Question {
        text: "why?".into(),
        options: Vec::new(),
        multiple: false,
        free_text: true,
    };
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.ask(question, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    assert!(!lost(vcx), "nothing typed");
    vcx.simulate_input("because");
    assert!(lost(vcx));
}

#[gpui::test]
fn the_file_tree_lists_files_made_and_removed_since(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    // A repository inside the work tree is listed as one row.
    std::fs::create_dir(d.join("nested")).unwrap();
    git(&d.join("nested"), &["init", "-q"]);
    std::fs::write(d.join("nested/n.rs"), "n\n").unwrap();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    // The marks are read again once old, as the window draws.
    let rows = |vcx: &mut VisualTestContext| -> Vec<String> {
        vcx.executor()
            .advance_clock(detente_gui::tree::MARKS_EVERY + std::time::Duration::from_millis(1));
        for _ in 0..2 {
            vcx.update(|_, cx| ws.update(cx, |_, cx| cx.notify()));
            vcx.run_until_parked();
        }
        vcx.update(|_, cx| {
            let rows = ws.read(cx).tree.rows();
            rows.iter().map(|r| r.name.clone()).collect()
        })
    };
    assert_eq!(rows(vcx), ["a.rs", "b.rs", "nested"]);
    std::fs::remove_dir_all(d.join("nested")).unwrap();
    assert_eq!(rows(vcx), ["a.rs", "b.rs"]);

    std::fs::write(d.join("made.rs"), "m\n").unwrap();
    assert_eq!(rows(vcx), ["a.rs", "b.rs", "made.rs"]);
    std::fs::remove_file(d.join("made.rs")).unwrap();
    assert_eq!(rows(vcx), ["a.rs", "b.rs"]);

    // A tracked file deleted stays, marked, until the deletion is committed.
    std::fs::remove_file(d.join("b.rs")).unwrap();
    assert_eq!(rows(vcx), ["a.rs", "b.rs"]);
    git(d, &["commit", "-qam", "drop b"]);
    assert_eq!(rows(vcx), ["a.rs"]);

    // Another branch has other files, with nothing marked on either.
    git(d, &["switch", "-qc", "before", "HEAD~1"]);
    assert_eq!(rows(vcx), ["a.rs", "b.rs"]);
    git(d, &["switch", "-q", "-"]);
    assert_eq!(rows(vcx), ["a.rs"]);
}

#[gpui::test]
fn the_panel_goes_on_to_the_findings_once_the_last_patch_is_decided(cx: &mut TestAppContext) {
    use detente_core::command::{Finding, Place, ProposalStatus, Severity, Triage};
    use detente_gui::workspace::SideTab;
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let finding = Finding {
        severity: Severity::High,
        title: "wrong".into(),
        body: String::new(),
        place: Place {
            repo: d.to_path_buf(),
            path: "b.rs".into(),
            rev: None,
            lines: None,
            diff: false,
            base: None,
            pull: None,
        },
    };
    let add = Command::AddFindings {
        findings: vec![finding],
    };
    run(cx, Target::Focused, add).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let propose = |vcx: &mut VisualTestContext, new: &str| {
        let patch =
            format!("--- a/a.rs\n+++ b/a.rs\n@@ -1,4 +1,4 @@\n-one\n+{new}\n two\n three\n four\n");
        let propose = Command::ProposePatch {
            repo: d.to_path_buf(),
            patch,
            title: None,
        };
        run(vcx, Target::Focused, propose).unwrap();
        vcx.run_until_parked();
    };
    let decide = |vcx: &mut VisualTestContext, id, status| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.decide(id, status, window, cx)))
            .unwrap();
        vcx.run_until_parked();
    };
    let front = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).side_front());
    propose(vcx, "ONE");
    propose(vcx, "Uno");
    assert_eq!(front(vcx), Some(SideTab::Patch));
    decide(vcx, 1, ProposalStatus::Rejected);
    assert_eq!(front(vcx), Some(SideTab::Patch), "another patch waits");
    decide(vcx, 2, ProposalStatus::Accepted);
    assert_eq!(front(vcx), Some(SideTab::Findings));

    // With the findings triaged it stays where the patch can be taken back.
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.triage(1, Triage::Dismissed, cx)))
        .unwrap();
    let again = std::fs::read_to_string(d.join("a.rs")).unwrap();
    assert!(again.starts_with("Uno\n"), "{again}");
    let back = "--- a/a.rs\n+++ b/a.rs\n@@ -1,4 +1,4 @@\n-Uno\n+one\n two\n three\n four\n";
    let propose = Command::ProposePatch {
        repo: d.to_path_buf(),
        patch: back.into(),
        title: None,
    };
    run(vcx, Target::Focused, propose).unwrap();
    vcx.run_until_parked();
    decide(vcx, 3, ProposalStatus::Accepted);
    assert_eq!(front(vcx), Some(SideTab::Patch));
}

#[gpui::test]
fn an_accepted_patch_can_be_taken_back(cx: &mut TestAppContext) {
    use detente_core::command::ProposalStatus;
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let patch = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,4 +1,4 @@
 one
-two
+TWO
 three
 four
";
    let propose = Command::ProposePatch {
        repo: d.to_path_buf(),
        patch: patch.into(),
        title: Some("Shout".into()),
    };
    run(cx, Target::Focused, propose).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.decide(1, ProposalStatus::Accepted, window, cx)
        })
    })
    .unwrap();
    vcx.run_until_parked();
    let a = || std::fs::read_to_string(d.join("a.rs")).unwrap();
    let click = |vcx: &mut VisualTestContext, id| {
        let button = vcx.debug_bounds(id).unwrap().center();
        vcx.simulate_click(button, gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let messages: Vec<String> = ws.messages.iter().map(|m| m.note.clone()).collect();
            (ws.taken.is_some(), ws.notice.clone(), messages)
        })
    };

    // Edited since it was applied: nothing changes, and the window says why.
    std::fs::write(d.join("a.rs"), "changed\n").unwrap();
    click(vcx, "undo-patch");
    let (taken, notice, messages) = state(vcx);
    assert_eq!(
        (a().as_str(), taken, messages.len()),
        ("changed\n", true, 0)
    );
    let notice = notice.unwrap();
    assert!(
        notice.starts_with("could not take the patch back: "),
        "{notice}"
    );

    std::fs::write(d.join("a.rs"), "one\nTWO\nthree\nfour\n").unwrap();
    click(vcx, "undo-patch");
    assert_eq!(a(), "one\ntwo\nthree\nfour\n");
    let (taken, _, messages) = state(vcx);
    assert!(!taken);
    assert_eq!(
        messages,
        ["The user took back patch 1 (Shout); its changes were removed from the work tree."]
    );
    assert!(vcx.debug_bounds("undo-patch").is_none());
}

#[gpui::test]
fn waiting_messages_are_changed_or_taken_back(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let write = |vcx: &mut VisualTestContext, note: &str| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.compose_message(window, cx)));
        vcx.simulate_input(note);
    };
    for note in ["first", "second", "third"] {
        write(vcx, note);
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.send_message(window, cx)))
            .unwrap();
    }
    vcx.run_until_parked();
    let click = |vcx: &mut VisualTestContext, id| {
        let button = vcx.debug_bounds(id).unwrap().center();
        vcx.simulate_click(button, gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let notes = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let messages = &ws.read(cx).messages;
            messages.iter().map(|m| m.note.clone()).collect::<Vec<_>>()
        })
    };

    // Removing asks first.
    click(vcx, "remove-message-0");
    assert_eq!(notes(vcx), ["first", "second", "third"]);
    click(vcx, "confirm-remove-message-0");
    assert_eq!(notes(vcx), ["second", "third"]);

    // Editing moves it back to the box, once the one being written is queued.
    write(vcx, "half written");
    vcx.run_until_parked();
    click(vcx, "edit-message-0");
    assert_eq!(notes(vcx), ["third", "half written"]);
    let writing = vcx.update(|_, cx| {
        let composing = ws.read(cx).composing.as_ref().unwrap();
        let about = composing.selection.as_ref().map(|s| s.view.path.clone());
        (composing.note.read(cx).value().to_string(), about)
    });
    assert_eq!(writing, ("second".into(), Some(PathBuf::from("a.rs"))));

    let stale = vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.remove_message(0, "second", cx)));
    assert_eq!(stale, Err("the agent has read that message".into()));
    assert_eq!(notes(vcx), ["third", "half written"]);
}

#[gpui::test]
fn the_panel_and_the_diff_show_the_same_patch(cx: &mut TestAppContext) {
    use detente_core::command::ProposalStatus;
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let propose = |line: &str| Command::ProposePatch {
        repo: d.to_path_buf(),
        patch: format!(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n\
             @@ -1,4 +1,4 @@\n one\n-two\n+{line}\n three\n four\n"
        ),
        title: Some(line.into()),
    };
    run(cx, Target::Focused, open(d, "b.rs", None, None)).unwrap();
    run(cx, Target::Window(1), propose("TWO")).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.deactivate_window();
    run(vcx, Target::Window(1), propose("2")).unwrap();
    // The patch in the panel, and the title of the view in front.
    let shown = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let front = ws.active_view().map(|view| view.title(cx));
            (ws.shown_proposal().map(|p| p.id), front.unwrap_or_default())
        })
    };
    let click = |vcx: &mut VisualTestContext, id: &'static str| {
        vcx.run_until_parked();
        let button = vcx.debug_bounds(id).expect(id).center();
        vcx.simulate_click(button, gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let two = shown(vcx);
    assert_eq!(two.0, Some(2), "the one that came in front");
    assert!(two.1.contains("proposed: 2"), "{}", two.1);

    // Stepping shows its diff.
    click(vcx, "next-patch");
    let one = shown(vcx);
    assert_eq!(one.0, Some(1), "around the end");
    assert!(one.1.contains("proposed: TWO"), "{}", one.1);
    click(vcx, "previous-patch");
    assert_eq!(shown(vcx), two);

    // Going to its tab shows it in the panel.
    let focus = |vcx: &mut VisualTestContext, view: u64| {
        let focus = Command::Focus {
            view: Some(view),
            pane: None,
        };
        run(vcx, Target::Window(1), focus).unwrap();
    };
    let first = vcx.update(|_, cx| ws.read(cx).proposals[0].view);
    focus(vcx, first);
    assert_eq!(shown(vcx), one);

    // Behind a file it stays in the panel, and is not applied unseen.
    focus(vcx, 1);
    let (id, title) = shown(vcx);
    assert_eq!(id, Some(1));
    assert!(title.contains("b.rs"), "{title}");
    let a = || std::fs::read_to_string(d.join("a.rs")).unwrap();
    click(vcx, "accept-patch");
    assert_eq!(a(), "one\ntwo\nthree\nfour\n");
    click(vcx, "show-patch");
    assert_eq!(shown(vcx), one);

    // A click on a notification goes to the patch it was about.
    vcx.cx
        .simulate_system_notification_response(gpui::SystemNotificationResponse {
            tag: "window-1/patch-2".into(),
            action_id: None,
        });
    assert_eq!(shown(vcx), two);

    // The one waiting takes the place of the one decided.
    click(vcx, "accept-patch");
    assert_eq!(a(), "one\n2\nthree\nfour\n");
    assert_eq!(shown(vcx), one);

    // One that comes while the user writes why they reject this one stays behind.
    click(vcx, "reject-patch");
    vcx.simulate_input("no ");
    let later = Command::ProposePatch {
        repo: d.to_path_buf(),
        patch: "--- a/a.rs\n+++ b/a.rs\n@@ -1,4 +1,4 @@\n one\n-2\n+3\n three\n four\n".into(),
        title: Some("3".into()),
    };
    run(vcx, Target::Window(1), later).unwrap();
    assert_eq!(shown(vcx), one);
    vcx.simulate_input("thanks");
    vcx.simulate_keystrokes("enter");
    let (id, title) = shown(vcx);
    assert_eq!(id, Some(3));
    assert!(title.contains("proposed: 3"), "{title}");
    let rejected = vcx.update(|_, cx| {
        let p = &ws.read(cx).proposals[0];
        (p.status, p.note.clone())
    });
    assert_eq!(
        rejected,
        (ProposalStatus::Rejected, Some("no thanks".into()))
    );
}

#[gpui::test]
fn a_changed_line_leads_to_its_file_s_diff(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("b.rs"), "changed too\n").unwrap();
    assert_eq!(
        run(cx, Target::Focused, open(d, "a.rs", None, None)),
        opened(1, 1)
    );
    let handle = cx.update(|cx| cx.global::<Instance>().windows[0].handle);
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.dispatch_action(detente_gui::ShowFileChanges {
        root: detente_core::git::Repo::discover(d).unwrap().root().into(),
        path: "a.rs".into(),
    });
    vcx.run_until_parked();
    let files = vcx.update(|_, cx| {
        let ws = cx.global::<Instance>().windows[0].workspace.read(cx);
        let pane = ws.panes()[0];
        let diff = pane.tabs[pane.active].view.diff().expect("a diff tab");
        (diff.read(cx).files.iter())
            .map(|file| file.path.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(files, [PathBuf::from("a.rs")], "that file only");
}

#[gpui::test]
fn vim_edits_and_splits_files(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::create_dir(d.join("sub")).unwrap();
    std::fs::write(d.join("sub/c.rs"), "c\n").unwrap();
    std::fs::write(d.join("sub/d.rs"), "d\n").unwrap();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse("vim = true").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    vcx.run_until_parked();

    let ex = |command: &str, vcx: &mut VisualTestContext| {
        vcx.simulate_keystrokes(":");
        vcx.simulate_input(command);
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
    };
    // The focused pane's shown file: its view, path, and revision.
    let shown = |vcx: &mut VisualTestContext| {
        let Ok(Outcome::Layout { views, .. }) = run(vcx, Target::Focused, Command::GetLayout)
        else {
            panic!("no layout")
        };
        let active = vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let pane = ws.panes().into_iter().find(|p| p.id == ws.focused);
            pane.map(|p| p.tabs[p.active].id)
        });
        let view = views.into_iter().find(|v| Some(v.view) == active).unwrap();
        (view.view, view.path.display().to_string(), view.rev)
    };
    let code = |id: u64, vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| ws.read(cx).view(id).unwrap().clone())
    };
    let status = |vcx: &mut VisualTestContext| {
        let id = shown(vcx).0;
        code(id, vcx).read_with(vcx, |v, _| v.status.clone())
    };
    let text = |vcx: &mut VisualTestContext| {
        let id = shown(vcx).0;
        code(id, vcx).read_with(vcx, |v, cx| v.editor.read(cx).value().to_string())
    };

    ex("e sub/c.rs", vcx);
    assert_eq!(shown(vcx).1, "sub/c.rs");
    // Not at the root, so from the shown file's directory.
    ex("e d.rs", vcx);
    assert_eq!(shown(vcx).1, "sub/d.rs");
    ex("e ../b.rs", vcx);
    assert_eq!(shown(vcx).1, "b.rs");
    for missing in ["nope.rs", "../../b.rs", "sub"] {
        ex(&format!("e {missing}"), vcx);
        assert_eq!(status(vcx), format!("no file {missing}"));
    }

    // `:e` reads the file again; with unsaved edits only `:e!` does.
    ex("e a.rs", vcx);
    std::fs::write(d.join("a.rs"), "changed\non\ndisk\n").unwrap();
    ex("e", vcx);
    assert_eq!(text(vcx), "changed\non\ndisk\n");
    vcx.simulate_keystrokes("i");
    vcx.simulate_input("X");
    vcx.simulate_keystrokes("escape");
    ex("e", vcx);
    assert_eq!(status(vcx), "unsaved edits; :e! drops them");
    assert_eq!(text(vcx), "Xchanged\non\ndisk\n");
    ex("e!", vcx);
    assert_eq!(text(vcx), "changed\non\ndisk\n");

    // `:vs` shows the file again to the right, on the same line.
    vcx.simulate_keystrokes("j j");
    let (first, ..) = shown(vcx);
    ex("vs", vcx);
    let (second, path, _) = shown(vcx);
    assert_eq!(path, "a.rs");
    assert_ne!(first, second);
    let at = code(second, vcx).read_with(vcx, |v, cx| v.editor.read(cx).cursor_position().line);
    assert_eq!(at, 2);
    let Layout::Split(split) = layout(vcx).0 else {
        panic!("not split")
    };
    assert_eq!(split.split, Direction::Row);
    // `:sp` with a path opens below.
    ex("sp b.rs", vcx);
    assert_eq!(shown(vcx).1, "b.rs");
    let Layout::Split(split) = layout(vcx).0 else {
        panic!("not split")
    };
    let Layout::Split(right) = &split.children[1] else {
        panic!("{split:?}")
    };
    assert_eq!(right.split, Direction::Column);

    // A revision's view opens files of that revision.
    run(vcx, Target::Focused, open(d, "a.rs", Some("HEAD"), None)).unwrap();
    ex("e sub/c.rs", vcx);
    assert_eq!(status(vcx), "no file sub/c.rs");
    ex("e b.rs", vcx);
    let (_, path, rev) = shown(vcx);
    assert_eq!((path.as_str(), rev.as_deref()), ("b.rs", Some("HEAD")));
}

/// Whether the view of id `view` has the keys.
fn has_keys(ws: &Entity<Workspace>, vcx: &mut VisualTestContext, view: u64) -> bool {
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        let tab = ws.read(cx).tabs().find(|tab| tab.id == view).unwrap();
        tab.view.focus_handle(cx).contains_focused(window, cx)
    })
}

/// What is over the window, or a box in it, keeps the keys as tabs come and go under it.
#[gpui::test]
fn the_keys_stay_where_they_are_as_tabs_come_and_go(cx: &mut TestAppContext) {
    cx.update(|cx| {
        detente_gui::init(cx);
        detente_gui::prompts::init(cx);
    });
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("c.rs"), "c\n").unwrap();
    for file in ["a.rs", "b.rs"] {
        run(cx, Target::Focused, open(d, file, None, None)).unwrap();
    }
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let ws = w.workspace.clone();
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let focused = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|window, cx| window.focused(cx))
    };

    // A box of the view in front, when another tab closes.
    vcx.simulate_keystrokes(&format!("{}-f", detente_gui::SECONDARY));
    let find = focused(vcx);
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.close(1, window, cx)))
        .unwrap();
    assert!(find.is_some() && focused(vcx) == find);

    // The palette, which gives them to what is shown then.
    vcx.dispatch_action(detente_gui::CommandPalette);
    vcx.simulate_input("zo");
    run(vcx, Target::Focused, open(d, "c.rs", None, None)).unwrap();
    vcx.simulate_input("om");
    let typed = vcx.update(|_, cx| ws.read(cx).palette.as_ref().map(|p| p.text(cx)));
    assert_eq!(typed.as_deref(), Some("zoom"));
    vcx.simulate_keystrokes("escape");
    assert!(has_keys(&ws, vcx, 3));

    // A question, answered by the key pressed for it.
    let mut answer = vcx.update(|window, cx| {
        let level = gpui::PromptLevel::Info;
        window.prompt(level, "Now?", None, &["Yes", "Cancel"], cx)
    });
    vcx.run_until_parked();
    run(vcx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    vcx.simulate_keystrokes("enter");
    assert_eq!(answer.try_recv(), Ok(Some(0)));
    assert!(has_keys(&ws, vcx, 4));
}

/// Enter, the key for a question's first answer, does not lose what was written.
#[gpui::test]
fn enter_keeps_text_that_was_not_sent(cx: &mut TestAppContext) {
    cx.update(|cx| {
        detente_gui::init(cx);
        detente_gui::prompts::init(cx);
    });
    let dir = repo();
    run(cx, Target::Focused, open(dir.path(), "b.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.update(|window, cx| (w.workspace).update(cx, |ws, cx| ws.compose_message(window, cx)));
    vcx.simulate_input("look");
    for (keys, left) in [("enter", 1), ("right enter", 0)] {
        assert!(!vcx.simulate_close());
        vcx.run_until_parked();
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
        assert_eq!(vcx.read(|cx| cx.windows().len()), left, "{keys}");
    }
}

/// A choice of a list of commits is of the repository listed, whichever one is shown by then.
#[gpui::test]
fn a_commit_chosen_is_of_the_repository_listed(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let (one, two) = (repo(), repo());
    let own = detente_core::git::Repo::discover(one.path()).unwrap();
    run(cx, Target::Focused, open(one.path(), "b.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let ws = w.workspace.clone();
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let list: [(Box<dyn gpui::Action>, &str); 3] = [
        (Box::new(detente_gui::ShowHistory), "one"),
        (Box::new(detente_gui::FileHistory), "one"),
        (Box::new(detente_gui::CompareWith), "commit"),
    ];
    for (n, (ask, typed)) in list.into_iter().enumerate() {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.focus_view(Some(1), None, window, cx)))
            .unwrap();
        vcx.run_until_parked();
        vcx.update(|window, cx| window.dispatch_action(ask, cx));
        vcx.run_until_parked();
        run(vcx, Target::Focused, open(two.path(), "b.rs", None, None)).unwrap();
        vcx.simulate_input(typed);
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        let root = vcx.update(|_, cx| {
            let diff = ws.read(cx).active_view().and_then(View::diff);
            diff.map(|diff| diff.read(cx).repo().root().to_path_buf())
        });
        assert_eq!(root.as_deref(), Some(own.root()), "{n}");
    }
}

#[gpui::test]
fn lines_are_blamed_on_the_commit_made_of_them(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    run(cx, Target::Focused, open(d, "a.rs", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let code = vcx.update(|_, cx| w.workspace.read(cx).view(1).unwrap().clone());
    let last = |vcx: &mut VisualTestContext| {
        vcx.executor()
            .advance_clock(std::time::Duration::from_secs(3));
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let line = code.read(cx).blame_of(3).expect("blamed");
            line.committed().then(|| line.summary.clone())
        })
    };
    vcx.dispatch_action(detente_gui::ToggleBlame);
    assert_eq!(last(vcx), None);
    // The text stays as it is.
    git(d, &["commit", "-qam", "add four"]);
    assert_eq!(last(vcx).as_deref(), Some("add four"));
}

#[gpui::test]
fn a_picture_follows_its_file(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("dot.png"), PNG).unwrap();
    run(cx, Target::Focused, open(d, "dot.png", None, None)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let code = vcx.update(|_, cx| w.workspace.read(cx).view(1).unwrap().clone());
    let bytes = |vcx: &mut VisualTestContext| {
        vcx.executor()
            .advance_clock(std::time::Duration::from_secs(3));
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let unreadable = code.read(cx).unreadable.as_ref().unwrap();
            unreadable.picture.as_ref().map(|picture| picture.bytes())
        })
    };
    assert_eq!(bytes(vcx), Some(PNG.len() as u64));
    // What is after a picture's end is not of it.
    let longer = [&PNG[..], &[0; 5]].concat();
    std::fs::write(d.join("dot.png"), &longer).unwrap();
    assert_eq!(bytes(vcx), Some(longer.len() as u64));
}
