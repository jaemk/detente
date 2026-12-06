//! Diff views in workspace windows (WORKSP-8), in gpui's headless test platform.

// Drawn byte ranges are compared as lists of ranges.
#![allow(clippy::single_range_in_vec_init)]

use std::path::Path;
use std::process::Command as Std;

use detente_core::command::{Command, Lines, Outcome, Request, Style, Target};
use detente_core::diff::Row;
use detente_gui::instance::{Instance, WorkspaceWindow, execute};
use gpui::{TestAppContext, VisualTestContext};

fn git(dir: &Path, args: &[&str]) {
    let ok = Std::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

/// A repository of two commits changing `a.rs`, and `a.rs` changed again in the work tree.
fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    std::fs::write(d.join("a.rs"), "one\ntwo\nthree\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    std::fs::write(d.join("a.rs"), "one\nTWO\nthree\n").unwrap();
    git(d, &["commit", "-qam", "two"]);
    std::fs::write(d.join("a.rs"), "one\nTWO\nthree\nfour\n").unwrap();
    dir
}

fn run(cx: &mut TestAppContext, command: Command) -> Result<Outcome, String> {
    let request = Request {
        id: 1,
        target: Target::Focused,
        command,
    };
    let result = cx.update(|cx| execute(request, cx));
    cx.run_until_parked();
    result
}

fn diff(repo: &Path, path: &str, base: Option<&str>, rev: Option<&str>) -> Command {
    Command::OpenDiff {
        repo: repo.to_path_buf(),
        path: path.into(),
        base: base.map(Into::into),
        rev: rev.map(Into::into),
        pane: None,
    }
}

fn opened(view: u64) -> Result<Outcome, String> {
    Ok(Outcome::Opened {
        window: 1,
        view,
        highlight: None,
    })
}

fn window(cx: &mut TestAppContext) -> WorkspaceWindow {
    cx.update(|cx| cx.global::<Instance>().windows[0].clone())
}

/// View `view`'s diff text, rows, and filled byte ranges.
fn shown(cx: &mut TestAppContext, view: u64) -> (String, Vec<Row>, Vec<std::ops::Range<usize>>) {
    let w = window(cx);
    cx.update(|cx| {
        let diff = w.workspace.read(cx).diff(view).unwrap().read(cx);
        (
            diff.editor.read(cx).value().to_string(),
            diff.diff.rows.clone(),
            diff.decorated(cx),
        )
    })
}

#[gpui::test]
fn diffs_show_changes_against_the_work_tree_and_revisions(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();

    assert_eq!(run(cx, diff(d, "a.rs", None, None)), opened(1));
    let (text, rows, filled) = shown(cx, 1);
    assert_eq!(text, "one\nTWO\nthree\nfour");
    assert_eq!(rows[3], Row::Added { new: 4 });
    assert_eq!(filled, [14..18], "the added line is filled");

    assert_eq!(
        run(cx, diff(d, "a.rs", None, Some("HEAD"))),
        opened(2),
        "a revision is compared with its parent"
    );
    let (text, _, filled) = shown(cx, 2);
    assert_eq!(text, "one\ntwo\nTWO\nthree");
    assert_eq!(filled, [4..7, 8..11]);

    assert_eq!(run(cx, diff(d, "a.rs", Some("HEAD~1"), None)), opened(3));
    let Ok(Outcome::Layout { views, .. }) = run(cx, Command::GetLayout) else {
        panic!("no layout");
    };
    let revs: Vec<_> = views
        .iter()
        .map(|v| (v.base.as_deref(), v.rev.as_deref()))
        .collect();
    assert_eq!(
        revs,
        [
            (Some("HEAD"), None),
            (Some("HEAD^"), Some("HEAD")),
            (Some("HEAD~1"), None)
        ]
    );

    // The same diff again reloads its tab.
    std::fs::write(d.join("a.rs"), "one\nTWO\n").unwrap();
    assert_eq!(run(cx, diff(d, "a.rs", None, None)), opened(1));
    let (text, rows, _) = shown(cx, 1);
    assert_eq!(text, "one\nTWO\nthree");
    assert_eq!(rows[2], Row::Removed { old: 3 });

    // Drawn, the view names the cursor's lines in both versions.
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let row = vcx.update(|_, cx| {
        let diff = w.workspace.read(cx).diff(1).unwrap().read(cx);
        diff.cursor_row(cx)
    });
    assert_eq!(row, Some(Row::Removed { old: 3 }), "at the first change");
}

#[gpui::test]
fn diffs_of_new_files_and_refusals(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("new.rs"), "fn new() {}\n").unwrap();

    assert_eq!(run(cx, diff(d, "new.rs", None, None)), opened(1));
    assert_eq!(shown(cx, 1).1, [Row::Added { new: 1 }]);
    assert_eq!(
        run(cx, diff(d, "a.rs", Some("nope"), None)),
        Err("no revision nope".into())
    );
    let missing = run(cx, diff(d, "gone.rs", None, None)).unwrap_err();
    assert!(missing.starts_with("gone.rs: "), "{missing}");

    assert_eq!(
        run(
            cx,
            Command::Highlight {
                view: 1,
                lines: Lines { start: 1, end: 1 },
                style: Style::Focus,
            }
        ),
        Err("view 1 is a diff, not a file".into())
    );
    assert_eq!(
        run(cx, Command::GetSelection { view: None }),
        Err("view 1 is a diff, not a file".into())
    );
    assert_eq!(
        run(
            cx,
            Command::Clear {
                view: None,
                highlight: None
            }
        ),
        Ok(Outcome::Cleared { count: 0 }),
        "clearing the window skips diffs"
    );
    let Ok(Outcome::Layout { views, .. }) = run(cx, Command::Close { view: 1 }) else {
        panic!("not closed");
    };
    assert!(views.is_empty());
}
