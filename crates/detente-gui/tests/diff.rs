//! Diff views in workspace windows (WORKSP-8), in gpui's headless test platform.

// Drawn byte ranges are compared as lists of ranges.
#![allow(clippy::single_range_in_vec_init)]

use std::path::{Path, PathBuf};
use std::process::Command as Std;
use std::time::Duration;

use detente_core::command::{Command, Lines, Outcome, Request, Style, Target};
use detente_core::diff::{Change, Row, Status};
use detente_gui::diff::{ImageCompare, ImageMode, ImageSide, Item};
use detente_gui::instance::{Instance, WorkspaceWindow};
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
        session: None,
        named: false,
        command,
    };
    let running = cx
        .update(|cx| cx.spawn(async move |cx| detente_gui::instance::run(None, request, cx).await));
    let result = cx.foreground_executor().block_test(running);
    cx.run_until_parked();
    result
}

#[test]
fn a_work_tree_link_diffs_as_its_target() {
    let dir = repo();
    let d = dir.path();
    std::os::unix::fs::symlink("a.rs", d.join("link")).unwrap();
    git(d, &["add", "link"]);
    git(d, &["commit", "-qm", "link"]);
    std::fs::remove_file(d.join("link")).unwrap();
    std::os::unix::fs::symlink("gone.rs", d.join("link")).unwrap();
    let repo = detente_core::git::Repo::discover(d).unwrap();
    let how = detente_gui::diff::Compute::default();
    let diff = detente_gui::diff::compute(&repo, Path::new("link"), None, "HEAD", None, how)
        .unwrap()
        .unwrap();
    assert_eq!(diff.counts(), (1, 1), "one target for another");
}

#[gpui::test]
fn a_root_commit_is_compared_with_nothing(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    assert_eq!(run(cx, diff(d, "a.rs", None, Some("HEAD~1"))), opened(1));
    let (text, _, _) = shown(cx, 1);
    assert_eq!(text, "one\ntwo\nthree");
}

#[gpui::test]
fn a_repository_without_commits_is_compared_with_nothing(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    std::fs::write(d.join("staged.rs"), "one\n").unwrap();
    git(d, &["add", "staged.rs"]);
    std::fs::write(d.join("untracked.rs"), "two\n").unwrap();
    // Asked by name or not, the base is nothing.
    assert_eq!(run(cx, diff(d, "", Some("HEAD"), None)), opened(1));
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let view = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    vcx.update(|_, cx| {
        let d = view.read(cx);
        let files: Vec<_> = d.files.iter().map(|f| (f.path.clone(), f.status)).collect();
        assert_eq!(
            files,
            [
                ("staged.rs".into(), Status::Added),
                ("untracked.rs".into(), Status::Added)
            ]
        );
        assert!(d.title().contains("nothing..work tree"), "{}", d.title());
    });
}

fn diff(repo: &Path, path: &str, base: Option<&str>, rev: Option<&str>) -> Command {
    Command::OpenDiff {
        repo: repo.to_path_buf(),
        path: (!path.is_empty()).then(|| path.into()),
        base: base.map(Into::into),
        rev: rev.map(Into::into),
        pane: None,
        lines: None,
    }
}

fn opened(view: u64) -> Result<Outcome, String> {
    Ok(Outcome::Opened {
        window: 1,
        view,
        highlight: None,
        held: false,
        edits: Default::default(),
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
            diff.diff.text.clone(),
            diff.diff.rows.clone(),
            diff.filled(),
        )
    })
}

#[gpui::test]
fn an_agent_opens_a_diff_at_lines(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let text: String = (1..=200).map(|n| format!("line {n}\n")).collect();
    std::fs::write(d.join("long.rs"), &text).unwrap();
    std::fs::create_dir(d.join("src")).unwrap();
    std::fs::write(d.join("src/new.rs"), "new\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "long"]);
    std::fs::write(d.join("long.rs"), format!("first\n{text}")).unwrap();
    std::fs::write(d.join("src/new.rs"), "newer\n").unwrap();
    let at = |path: &str, start, end| {
        let mut command = diff(d, path, None, None);
        if let Command::OpenDiff { lines, .. } = &mut command {
            *lines = Some(Lines { start, end });
        }
        command
    };
    let Ok(Outcome::Opened {
        view, highlight, ..
    }) = run(cx, at("long.rs", 1, 2))
    else {
        panic!()
    };
    let marks = |cx: &mut TestAppContext| {
        let w = window(cx);
        cx.update(|cx| {
            let listed = w.workspace.read(cx).listed_highlights(cx);
            let listed = listed.into_iter();
            (listed.map(|h| (Some(h.id), h.path, h.lines))).collect::<Vec<_>>()
        })
    };
    assert_eq!(
        marks(cx),
        [(highlight, "long.rs".into(), Lines { start: 1, end: 2 })]
    );
    let current = |cx: &mut TestAppContext| {
        let w = window(cx);
        cx.update(|cx| {
            let ws = w.workspace.read(cx);
            ws.visible(cx)[0].lines.expect("lines in view")
        })
    };
    assert_eq!(current(cx).start, 1);
    // Others of the same diff take the place of those.
    let Ok(Outcome::Opened {
        view: again,
        highlight,
        ..
    }) = run(cx, at("long.rs", 3, 3))
    else {
        panic!()
    };
    assert_eq!(again, view);
    assert_eq!(
        marks(cx),
        [(highlight, "long.rs".into(), Lines { start: 3, end: 3 })]
    );

    let refused = "lines need the path of one changed file";
    assert_eq!(run(cx, at("", 1, 1)), Err(refused.into()));
    assert_eq!(run(cx, at("src", 1, 1)), Err(refused.into()));
    let past = run(cx, at("src/new.rs", 5, 5)).unwrap_err();
    assert!(past.contains("src/new.rs"), "{past}");
    assert_eq!(marks(cx).len(), 1, "nothing was opened");
}

#[gpui::test]
fn files_of_a_work_tree_diff_are_marked_viewed(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("b.rs"), "b\n").unwrap();
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let polled = |vcx: &mut VisualTestContext| {
        vcx.executor()
            .advance_clock(std::time::Duration::from_secs(3));
        vcx.run_until_parked();
    };
    // The marks of a.rs and b.rs, the files viewed, and the one shown.
    let marks = |vcx: &mut VisualTestContext, view: &gpui::Entity<detente_gui::diff::DiffView>| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let view = view.read(cx);
            let viewed = |path: &str| view.viewed(Path::new(path)).unwrap();
            (
                [viewed("a.rs"), viewed("b.rs")],
                view.progress().unwrap().viewed_files,
                view.path().to_owned(),
            )
        })
    };
    let at = |a, b, count, shown: &str| ([a, b], count, shown.into());
    use detente_core::github::Viewed::{Dismissed, Unviewed, Viewed};
    assert_eq!(marks(vcx, &view), at(Unviewed, Unviewed, 0, "a.rs"));
    vcx.dispatch_action(detente_gui::MarkViewedAndNext);
    assert_eq!(marks(vcx, &view), at(Viewed, Unviewed, 1, "b.rs"));

    // A file that is not shown, changed with the same counts, was changed since; put back, it
    // is as it was viewed.
    std::fs::write(d.join("a.rs"), "one\nTWO\nthree\nFOUR\n").unwrap();
    polled(vcx);
    assert_eq!(marks(vcx, &view), at(Dismissed, Unviewed, 0, "b.rs"));
    std::fs::write(d.join("a.rs"), "one\nTWO\nthree\nfour\n").unwrap();
    polled(vcx);
    assert_eq!(marks(vcx, &view), at(Viewed, Unviewed, 1, "b.rs"));

    // Closed and opened again, the marks are there.
    vcx.cx.update(|cx| {
        detente_gui::instance::execute(
            Request {
                id: 2,
                target: Target::Focused,
                session: None,
                named: false,
                command: Command::Close { view: 1 },
            },
            cx,
        )
        .unwrap()
    });
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    assert_eq!(run(&mut vcx.cx, diff(d, "", None, None)), opened(2));
    let view = vcx.update(|_, cx| w.workspace.read(cx).diff(2).unwrap().clone());
    polled(vcx);
    assert_eq!(marks(vcx, &view), at(Dismissed, Unviewed, 0, "a.rs"));
    vcx.dispatch_action(detente_gui::ToggleViewed);
    assert_eq!(marks(vcx, &view), at(Viewed, Unviewed, 1, "a.rs"));
    vcx.dispatch_action(detente_gui::ToggleViewed);
    assert_eq!(marks(vcx, &view), at(Unviewed, Unviewed, 0, "a.rs"));
}

#[gpui::test]
fn what_is_marked_of_a_work_tree_outlives_the_app(cx: &mut TestAppContext) {
    use detente_core::saved::{self, TreeMarks};
    cx.update(detente_gui::init);
    let dir = repo();
    let copies = tempfile::tempdir().unwrap();
    let kept = copies.path().join("pulls");
    cx.update(|cx| cx.set_global(detente_gui::diff::PullCopies(Some(kept.clone()))));
    std::fs::write(dir.path().join("b.rs"), "b\n").unwrap();
    let repo = detente_core::git::Repo::discover(dir.path()).unwrap();
    let root = repo.root();
    // What the last run left: of a.rs as it is, and of b.rs as it was then.
    let hash = |text: &str| {
        let mut hash = detente_core::diff::StableHash::default();
        hash.add(&[1]);
        hash.add(text.as_bytes());
        hash.0
    };
    let a = std::fs::read_to_string(root.join("a.rs")).unwrap();
    let left = TreeMarks {
        root: root.to_path_buf(),
        base: "HEAD".into(),
        viewed: vec![("a.rs".into(), hash(&a)), ("b.rs".into(), hash("old\n"))],
        read: Vec::new(),
    };
    saved::keep_tree_marks(&kept, &left).unwrap();

    assert_eq!(run(cx, diff(dir.path(), "", None, None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let wait = |vcx: &mut VisualTestContext| {
        vcx.executor().advance_clock(Duration::from_secs(3));
        vcx.run_until_parked();
    };
    let marks = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let diff = w.workspace.read(cx).diff(1).unwrap().read(cx);
            ["a.rs", "b.rs"].map(|path| diff.viewed(Path::new(path)).unwrap())
        })
    };
    use detente_core::github::Viewed::{Dismissed, Unviewed, Viewed};
    wait(vcx);
    assert_eq!(marks(vcx), [Viewed, Dismissed]);

    // What is marked now is what the next run has.
    vcx.dispatch_action(detente_gui::ToggleViewed);
    assert_eq!(marks(vcx), [Unviewed, Dismissed]);
    wait(vcx);
    let next = || {
        let mut marks = saved::tree_marks(&kept, root, "HEAD").unwrap();
        marks.viewed.sort();
        marks
    };
    assert_eq!(next().viewed, left.viewed[1..]);

    // Also when the tab is closed at once. Its only change read, a.rs is viewed.
    vcx.dispatch_action(detente_gui::MarkChangeRead);
    vcx.run_until_parked();
    vcx.dispatch_action(detente_gui::CloseTab);
    wait(vcx);
    assert_eq!(next().viewed, left.viewed);
    let read = next().read;
    let read: Vec<_> = read.iter().map(|hunk| hunk.path.as_path()).collect();
    assert_eq!(read, [Path::new("a.rs")]);
}

#[gpui::test]
fn a_listed_files_folder_is_shown_where_there_is_room(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(d, &["checkout", "-q", "--", "."]);
    std::fs::create_dir_all(d.join("some/folder")).unwrap();
    for length in 5..30 {
        let name = format!("{}.rs", "x".repeat(length));
        std::fs::write(d.join("some/folder").join(name), "one\n").unwrap();
    }
    git(d, &["add", "."]);
    let opens = diff(d, "", None, None);
    assert_eq!(run(cx, opens), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let mut bounds = |name: &str, i: usize| {
        let name: &'static str = Box::leak(format!("{name}-{i}").into_boxed_str());
        vcx.debug_bounds(name)
    };
    let (mut shown, mut left_out) = (0, 0);
    for i in 0..25 {
        let (Some(row), Some(dir)) = (bounds("file-row", i), bounds("file-dir", i)) else {
            break;
        };
        match dir.top() < row.bottom() {
            true => {
                assert_eq!(left_out, 0, "{i}: the names get longer");
                assert!(dir.right() <= row.right() && dir.size.width >= gpui::px(28.));
                shown += 1;
            }
            false => left_out += 1,
        }
    }
    assert!(shown > 2 && left_out > 2, "{shown} {left_out}");
}

#[gpui::test]
fn a_change_no_line_shows_is_named(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("a.rs"), "one\r\nTWO\r\nthree\r\n").unwrap();
    assert_eq!(run(cx, diff(d, "a.rs", None, None)), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    cx.run_until_parked();
    let folded = cx.update(|cx| view.read(cx).folded());
    assert_eq!(folded, Some("Only line endings changed"));
}

#[gpui::test]
fn an_empty_file_a_mode_and_a_submodule_are_shown(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(d, &["checkout", "-q", "a.rs"]);
    let sub = d.join("sub");
    std::fs::create_dir(&sub).unwrap();
    git(&sub, &["init", "-q"]);
    git(&sub, &["commit", "-qm", "one", "--allow-empty"]);
    git(d, &["-c", "advice.addEmbeddedRepo=false", "add", "sub"]);
    git(d, &["commit", "-qm", "sub"]);
    git(&sub, &["commit", "-qm", "two", "--allow-empty"]);
    std::fs::write(d.join("empty"), "").unwrap();
    let executable = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(d.join("a.rs"), executable).unwrap();

    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let modes = cx.update(|cx| {
        let view = w.workspace.read(cx).diff(1).unwrap().read(cx);
        let of = |f: &detente_core::diff::Changed| (f.path.clone(), f.mode);
        view.files.iter().map(of).collect::<Vec<_>>()
    });
    let expected = [
        ("a.rs".into(), Some("now executable")),
        ("empty".into(), None),
        ("sub".into(), None),
    ];
    assert_eq!(modes, expected);
    assert_eq!(run(cx, diff(d, "empty", None, None)), opened(2));
    let folded = cx.update(|cx| w.workspace.read(cx).diff(2).unwrap().read(cx).folded());
    assert_eq!(folded, Some("Empty file"));
    // The commit it was at, and the one it is at.
    assert_eq!(run(cx, diff(d, "sub", None, None)), opened(3));
    let (text, rows, _) = shown(cx, 3);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!((lines.len(), rows.len()), (2, 2), "{text}");
    assert_ne!(lines[0], lines[1]);
    assert!(lines.iter().all(|l| l.starts_with("Subproject commit ")));
}

#[gpui::test]
fn unchanged_rows_away_from_changes_are_folded(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let lines = |changed: &[usize]| -> String {
        (1..=30)
            .map(|n| match changed.contains(&n) {
                true => format!("line {n} changed\n"),
                false => format!("line {n}\n"),
            })
            .collect()
    };
    std::fs::write(d.join("a.rs"), lines(&[])).unwrap();
    git(d, &["commit", "-qam", "three"]);
    std::fs::write(d.join("a.rs"), lines(&[10, 16])).unwrap();
    assert_eq!(run(cx, diff(d, "a.rs", None, None)), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let folds = |vcx: &mut VisualTestContext| -> Vec<std::ops::Range<usize>> {
        vcx.update(|_, cx| {
            let items = view.read(cx).items.iter();
            items
                .filter_map(|item| match item {
                    Item::Fold(rows) => Some(rows.clone()),
                    _ => None,
                })
                .collect()
        })
    };
    // Rows 9-10 are line 10 and rows 16-17 line 16; three rows stay on each side, and the
    // two rows between the changes' context are too few to fold.
    assert_eq!(folds(vcx), [0..6, 21..32]);

    // A note keeps its row (line 28 is row 29) and the rows around it shown.
    let annotate = Command::Annotate {
        view: 1,
        lines: Lines { start: 28, end: 28 },
        note: "why".into(),
        style: None,
        path: None,
    };
    assert_eq!(
        run(vcx, annotate),
        Ok(Outcome::Highlighted {
            highlight: 1,
            path: Some("a.rs".into())
        })
    );
    assert_eq!(folds(vcx), [0..6, 21..26]);
    let noted = vcx.update(|_, cx| {
        let items = &view.read(cx).items;
        let at = items.iter().position(|i| *i == Item::Notes(vec![1]));
        at.map(|at| items[at - 1].clone())
    });
    assert_eq!(noted, Some(Item::Row(29)));
    let clear = Command::Clear {
        view: None,
        highlight: Some(1),
        owner: None,
    };
    assert_eq!(run(vcx, clear), Ok(Outcome::Cleared { count: 1 }));
    assert_eq!(folds(vcx), [0..6, 21..32]);
    // So does a highlight without one.
    let highlight = Command::Highlight {
        view: 1,
        lines: Lines { start: 28, end: 28 },
        columns: None,
        style: Default::default(),
        path: None,
    };
    assert_eq!(
        run(vcx, highlight),
        Ok(Outcome::Highlighted {
            highlight: 2,
            path: Some("a.rs".into())
        })
    );
    assert_eq!(folds(vcx), [0..6, 21..26]);
    let clear = Command::Clear {
        view: None,
        highlight: Some(2),
        owner: None,
    };
    assert_eq!(run(vcx, clear), Ok(Outcome::Cleared { count: 1 }));

    // Listed again, the file keeps its place: the cursor's line and the rows unfolded.
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.next_change(window, cx);
            v.unfold(21..32, cx);
        })
    });
    let cursor = |vcx: &mut VisualTestContext| vcx.update(|_, cx| view.read(cx).cursor_row());
    assert_eq!(cursor(vcx), Some(Row::Removed { old: 16 }));
    std::fs::write(d.join("a.rs"), lines(&[1, 10, 16])).unwrap();
    vcx.update(|window, cx| view.update(cx, |v, cx| v.reload(window, cx)))
        .unwrap();
    vcx.run_until_parked();
    assert_eq!(cursor(vcx), Some(Row::Removed { old: 16 }));
    assert!(folds(vcx).is_empty(), "rows 21-32 stay unfolded");
    std::fs::write(d.join("a.rs"), lines(&[10, 16])).unwrap();
    vcx.update(|window, cx| view.update(cx, |v, cx| v.reload(window, cx)))
        .unwrap();
    vcx.run_until_parked();
    vcx.update(|_, cx| view.update(cx, |v, cx| v.unfold(0..40, cx)));

    // Going to a folded line unfolds its rows; a click on a fold does too.
    let scroll = Command::Scroll {
        view: 1,
        lines: Some(Lines { start: 2, end: 2 }),
        path: None,
    };
    assert!(run(vcx, scroll).is_ok());
    assert!(folds(vcx).is_empty());
    vcx.update(|_, cx| view.update(cx, |view, cx| view.unfold(21..32, cx)));
    assert!(folds(vcx).is_empty());
    vcx.run_until_parked();
}

#[gpui::test]
fn folds_open_in_steps_and_name_their_declaration(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    // Two functions of 30 lines; line 45, in the second, changes.
    let text = |changed: bool| -> String {
        let mut lines = vec!["fn first() {".to_string()];
        lines.extend((2..30).map(|n| format!("    a{n}();")));
        lines.push("}".into());
        lines.push("fn second() {".into());
        lines.extend((32..60).map(|n| match (n, changed) {
            (45, true) => "    changed();".to_string(),
            _ => format!("    b{n}();"),
        }));
        lines.push("}".into());
        lines.join("\n") + "\n"
    };
    std::fs::write(d.join("a.rs"), text(false)).unwrap();
    std::fs::write(d.join("b.rs"), text(false)).unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "functions"]);
    std::fs::write(d.join("a.rs"), text(true)).unwrap();
    assert_eq!(run(cx, diff(d, "a.rs", None, None)), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let folds = |vcx: &mut VisualTestContext| -> Vec<(std::ops::Range<usize>, Option<String>)> {
        vcx.update(|_, cx| {
            let view = view.read(cx);
            (view.items.iter())
                .filter_map(|item| match item {
                    Item::Fold(rows) => Some((rows.clone(), view.fold_declaration(rows))),
                    _ => None,
                })
                .collect()
        })
    };
    let named = |name: &str| Some(name.to_string());
    let shown = |vcx: &mut VisualTestContext, name: String| {
        vcx.run_until_parked();
        vcx.debug_bounds(name.leak()).is_some()
    };
    // Rows 44 and 45 are line 45 removed and added; 61 rows in all.
    let rows = vcx.update(|_, cx| view.read(cx).diff.rows.clone());
    assert_eq!(rows.len(), 61, "{rows:?}");
    let changed: Vec<usize> = (0..rows.len())
        .filter(|&r| !matches!(rows[r], Row::Same { .. }))
        .collect();
    assert_eq!(changed, [44, 45]);
    assert_eq!(
        folds(vcx),
        [
            (0..41, named("fn second() {")),
            (49..61, named("fn second() {"))
        ]
    );
    // The first fold has only an up arrow, showing the 20 rows above the change; the last
    // is too short for arrows.
    assert!(shown(vcx, "fold-up-0".into()));
    assert!(!shown(vcx, "fold-down-0".into()));
    assert!(!shown(vcx, "fold-up-49".into()) && !shown(vcx, "fold-down-49".into()));
    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let bounds = vcx.debug_bounds(name).unwrap();
        vcx.simulate_click(bounds.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    click(vcx, "fold-49");
    assert_eq!(
        folds(vcx),
        [(0..41, named("fn second() {"))],
        "a click on the label shows them all"
    );
    click(vcx, "fold-up-0");
    assert_eq!(
        folds(vcx),
        [(0..21, named("fn first() {"))],
        "the fold above the shown rows ends in the first function"
    );
    click(vcx, "fold-up-0");
    assert!(folds(vcx).is_empty(), "one row left is too few to fold");

    // Between two changes, both arrows; down shows the rows below the change above.
    let changed = text(true).replacen("    a2();", "    one();", 1);
    std::fs::write(d.join("b.rs"), changed).unwrap();
    assert_eq!(run(vcx, diff(d, "b.rs", None, None)), opened(2));
    let view = vcx.update(|_, cx| w.workspace.read(cx).diff(2).unwrap().clone());
    let folds = |vcx: &mut VisualTestContext| -> Vec<std::ops::Range<usize>> {
        vcx.update(|_, cx| {
            (view.read(cx).items.iter())
                .filter_map(|item| match item {
                    Item::Fold(rows) => Some(rows.clone()),
                    _ => None,
                })
                .collect()
        })
    };
    // Line 2 is rows 1 and 2, line 45 rows 45 and 46.
    assert_eq!(folds(vcx)[0], 6..42);
    assert!(shown(vcx, "fold-up-6".into()) && shown(vcx, "fold-down-6".into()));
    click(vcx, "fold-down-6");
    assert_eq!(folds(vcx)[0], 26..42);
}

#[gpui::test]
fn changed_declarations_are_listed_and_stepped_through(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let before = "struct A;\nimpl A {\n    fn one() {\n        1;\n    }\n    fn two() {\n        2;\n    }\n}\n";
    std::fs::write(d.join("a.rs"), before).unwrap();
    std::fs::write(d.join("b.txt"), "b\n").unwrap();
    std::fs::write(d.join("c.py"), "def gone():\n    pass\n\n\nx = 1\n").unwrap();
    std::fs::write(d.join("d.md"), "# App\n\n## Use\nit\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "before"]);
    std::fs::write(d.join("d.md"), "# App\n\n## Use\nthat\n").unwrap();
    let after = before.replace("1;", "10;").replace("2;", "2;\n        3;");
    std::fs::write(d.join("a.rs"), after).unwrap();
    std::fs::write(d.join("b.txt"), "c\n").unwrap();
    std::fs::write(d.join("c.py"), "x = 1\n").unwrap();
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let at = |vcx: &mut VisualTestContext| -> (String, Row) {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let view = view.read(cx);
            let path = view.files[view.selected].path.display().to_string();
            (path, view.cursor_row().unwrap())
        })
    };
    vcx.update(|window, cx| {
        let focus = gpui::Focusable::focus_handle(view.read(cx), cx);
        window.focus(&focus, cx)
    });

    vcx.simulate_keystrokes("secondary-shift-o");
    vcx.run_until_parked();
    let listed = vcx.update(|_, cx| {
        let palette = w.workspace.read(cx).palette.as_ref().expect("a list");
        (palette.entries.iter())
            .map(|e| (e.title.clone(), e.doc.clone().unwrap_or_default()))
            .collect::<Vec<_>>()
    });
    let entry = |title: &str, doc: &str| (title.to_owned(), doc.to_owned());
    assert_eq!(
        listed,
        [
            entry("A > one", "fn in a.rs, +1 -1"),
            entry("A > two", "fn in a.rs, +1"),
            entry("gone", "def removed from c.py, -2"),
            entry("App > Use", "section in d.md, +1 -1"),
        ]
    );
    // In a file not shown, at a line only the old version has.
    vcx.simulate_input("gone");
    vcx.simulate_keystrokes("enter");
    assert_eq!(at(vcx), ("c.py".into(), Row::Removed { old: 1 }));
    // Back through a file with none, at its first change, to the last of the one before.
    vcx.simulate_keystrokes("alt-shift-up");
    assert_eq!(at(vcx), ("b.txt".into(), Row::Removed { old: 1 }));
    vcx.simulate_keystrokes("alt-shift-up");
    assert_eq!(at(vcx), ("a.rs".into(), Row::Added { new: 8 }));
    vcx.simulate_keystrokes("alt-shift-up");
    assert_eq!(at(vcx), ("a.rs".into(), Row::Removed { old: 4 }));
    vcx.simulate_keystrokes("alt-shift-down");
    assert_eq!(at(vcx), ("a.rs".into(), Row::Added { new: 8 }));
    vcx.simulate_keystrokes("alt-shift-down alt-shift-down");
    assert_eq!(at(vcx), ("c.py".into(), Row::Removed { old: 1 }));
}

#[gpui::test]
fn a_reload_keeps_the_shown_file_in_its_new_place(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("b.rs"), "b\n").unwrap();
    git(d, &["add", "b.rs"]);
    git(d, &["commit", "-qm", "b"]);
    std::fs::write(d.join("b.rs"), "B\n").unwrap();
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.update(|window, cx| view.update(cx, |v, cx| v.select(1, window, cx)));
    vcx.run_until_parked();
    let path = |vcx: &mut VisualTestContext| vcx.update(|_, cx| view.read(cx).path().to_owned());
    let reload = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| view.update(cx, |v, cx| v.reload(window, cx)))
            .unwrap();
    };
    assert_eq!(path(vcx), Path::new("b.rs"));

    // a.rs is no longer changed: b.rs moves up, and is still the file acted on while its
    // diff is read again.
    git(d, &["checkout", "-q", "--", "a.rs"]);
    reload(vcx);
    assert_eq!(path(vcx), Path::new("b.rs"), "before the diff is read");
    vcx.run_until_parked();
    assert_eq!(path(vcx), Path::new("b.rs"));

    // The shown file is no longer changed: no other file is taken for it meanwhile.
    std::fs::write(d.join("a.rs"), "changed\n").unwrap();
    git(d, &["checkout", "-q", "--", "b.rs"]);
    reload(vcx);
    assert_eq!(path(vcx), Path::new(""), "before the diff is read");
    vcx.run_until_parked();
    assert_eq!(path(vcx), Path::new("a.rs"));
}

#[gpui::test]
fn a_work_tree_diff_follows_the_work_tree(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let polled = |vcx: &mut VisualTestContext| {
        vcx.executor()
            .advance_clock(std::time::Duration::from_secs(3));
        vcx.run_until_parked();
    };
    let listed = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let files = &view.read(cx).files;
            files.iter().map(|f| f.path.clone()).collect::<Vec<_>>()
        })
    };
    let text = |vcx: &mut VisualTestContext| vcx.update(|_, cx| view.read(cx).diff.text.clone());

    // Nothing changed: nothing is read again.
    polled(vcx);
    assert_eq!(vcx.update(|_, cx| view.read(cx).status.clone()), None);

    // The shown file changes with the same counts: its stamp tells.
    std::fs::write(d.join("a.rs"), "one\nTWO\nthree\nfive\n").unwrap();
    polled(vcx);
    assert!(text(vcx).contains("five"), "{}", text(vcx));
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).status.clone()).as_deref(),
        Some("the work tree changed; reloaded")
    );

    // A new file is listed; the shown one stays.
    std::fs::write(d.join("b.rs"), "b\n").unwrap();
    polled(vcx);
    assert_eq!(listed(vcx), [Path::new("a.rs"), Path::new("b.rs")]);
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).path().to_owned()),
        Path::new("a.rs")
    );

    // Nothing changed any more, as when it is all stashed: it says so in place of the diff.
    let select = |vcx: &mut VisualTestContext, index| {
        vcx.update(|window, cx| view.update(cx, |view, cx| view.select(index, window, cx)));
    };
    select(vcx, 1);
    git(d, &["checkout", "-q", "--", "a.rs"]);
    std::fs::remove_file(d.join("b.rs")).unwrap();
    polled(vcx);
    assert_eq!(listed(vcx), Vec::<PathBuf>::new());
    assert_eq!(vcx.update(|_, cx| view.read(cx).notice.clone()), None);
    assert!(vcx.debug_bounds("nothing-changed").is_some());

    // Changed again: the file shown before is.
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    std::fs::write(d.join("b.rs"), "b\n").unwrap();
    polled(vcx);
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).path().to_owned()),
        Path::new("b.rs")
    );
    select(vcx, 0);
    assert_eq!(text(vcx), "one\nTWO\nthree");
}

#[gpui::test]
fn lines_are_highlighted_in_a_file_the_diff_does_not_show(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("b.rs"), "b1\nb2\n").unwrap();
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let highlight = |path: Option<&str>, start, end| Command::Highlight {
        view: 1,
        path: path.map(Into::into),
        lines: Lines { start, end },
        columns: None,
        style: Style::Info,
    };
    let marked = |id, path: &str| {
        Ok(Outcome::Highlighted {
            highlight: id,
            path: Some(path.into()),
        })
    };
    assert_eq!(run(cx, highlight(None, 1, 1)), marked(1, "a.rs"));
    assert_eq!(run(cx, highlight(Some("b.rs"), 2, 2)), marked(2, "b.rs"));
    let refused = run(cx, highlight(Some("b.rs"), 2, 3));
    let why = "lines 2-3 are not in the new version of b.rs, which has 2 lines";
    assert_eq!(refused, Err(why.into()));
    let refused = run(cx, highlight(Some("c.rs"), 1, 1));
    assert_eq!(refused, Err("c.rs did not change in view 1".into()));

    // They stay on their text when the files are read again.
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let first = std::fs::read_to_string(d.join("a.rs")).unwrap();
    std::fs::write(d.join("a.rs"), format!("new\n{first}")).unwrap();
    look_again(vcx);
    let at = vcx.update(|_, cx| {
        let listed = w.workspace.read(cx).listed_highlights(cx).into_iter();
        listed.map(|h| (h.path, h.lines.start)).collect::<Vec<_>>()
    });
    assert_eq!(at, [("a.rs".into(), 2), ("b.rs".into(), 2)]);
}

/// A repository whose `long.txt` of 300 lines is changed at lines 20, 150, and 280 in the work
/// tree, and `other.txt`.
fn long_repo() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    let lines: Vec<String> = (1..=300).map(|n| format!("line {n}\n")).collect();
    std::fs::write(d.join("long.txt"), lines.concat()).unwrap();
    std::fs::write(d.join("other.txt"), "other\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let changed: Vec<String> = (lines.iter().enumerate())
        .map(|(at, line)| match at + 1 {
            20 | 150 | 280 => line.to_uppercase(),
            _ => line.clone(),
        })
        .collect();
    let changed = changed.concat();
    std::fs::write(d.join("long.txt"), &changed).unwrap();
    (dir, changed)
}

/// Has the diff look at the work tree again.
fn look_again(vcx: &mut VisualTestContext) {
    vcx.executor().advance_clock(Duration::from_secs(3));
    vcx.run_until_parked();
}

type Shown = gpui::Entity<detente_gui::diff::DiffView>;

/// The row of the line `text`.
fn row_of(vcx: &mut VisualTestContext, view: &Shown, text: &str) -> usize {
    vcx.update(|_, cx| {
        let diff = &view.read(cx).diff;
        let is = |span: &std::ops::Range<usize>| diff.text[span.clone()] == *text;
        diff.spans.iter().position(is).unwrap()
    })
}

/// How far down in the window the line `text` is drawn, if it is in view.
fn drawn_at(vcx: &mut VisualTestContext, view: &Shown, text: &str) -> Option<gpui::Pixels> {
    let row = row_of(vcx, view, text);
    let bounds = vcx.debug_bounds(format!("row-{row}").leak())?;
    Some(bounds.top())
}

#[gpui::test]
fn a_file_read_again_leaves_the_reader_where_they_are(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let (dir, text) = long_repo();
    let d = dir.path();
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let cursor = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let view = view.read(cx);
            view.diff.text[view.diff.spans[view.selected_rows().start].clone()].to_owned()
        })
    };
    // Every line shows, the cursor is on one, and the view is scrolled away from it.
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.unfold(0..v.diff.rows.len(), cx);
            v.scroll_to_line(150, window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    let at = within(vcx, "rows-list");
    wheel(vcx, at, -1200.);
    let seen = "line 180";
    let before = drawn_at(vcx, &view, seen).expect("in view");
    assert_eq!(cursor(vcx), "LINE 150");
    assert_eq!(drawn_at(vcx, &view, "LINE 150"), None);

    // Lines added above it, by an agent for one, move neither.
    let mut now = format!("new 1\nnew 2\n{text}");
    std::fs::write(d.join("long.txt"), &now).unwrap();
    look_again(vcx);
    assert_eq!(row_of(vcx, &view, "new 1"), 0);
    assert_eq!(drawn_at(vcx, &view, seen), Some(before));
    assert_eq!(cursor(vcx), "LINE 150");
    // Nor does another file.
    std::fs::write(d.join("other.txt"), "changed\n").unwrap();
    look_again(vcx);
    assert_eq!(vcx.update(|_, cx| view.read(cx).files.len()), 2);
    assert_eq!(drawn_at(vcx, &view, seen), Some(before));

    // What is selected stays so, while its lines do.
    let selected = |vcx: &mut VisualTestContext| vcx.update(|_, cx| view.read(cx).selected_text());
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            let row = v.selected_rows().start;
            v.select_text((row, 1), (row + 2, 4), window, cx);
        })
    });
    let text = selected(vcx);
    assert_eq!(text, "INE 150\nline 151\nline");
    now.insert_str(0, "new 0\n");
    std::fs::write(d.join("long.txt"), &now).unwrap();
    look_again(vcx);
    assert_eq!(selected(vcx), text);
    now = now.replace("line 151\n", "else\n");
    std::fs::write(d.join("long.txt"), &now).unwrap();
    look_again(vcx);
    assert_eq!(selected(vcx), "line 152\n", "only the cursor's line");
}

#[gpui::test]
fn side_by_side_keeps_the_cursors_line_where_it_is(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let (dir, text) = long_repo();
    let d = dir.path();
    // Runs of changed lines, which take half the rows side by side.
    let lines = text.lines().enumerate().map(|(at, line)| match at + 1 {
        30..100 | 160..290 => format!("{}\n", line.to_uppercase()),
        _ => format!("{line}\n"),
    });
    std::fs::write(d.join("long.txt"), lines.collect::<String>()).unwrap();
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let frames = |vcx: &mut VisualTestContext| {
        for _ in 0..3 {
            vcx.update(|window, cx| window.simulate_next_frame(cx));
            vcx.run_until_parked();
        }
    };
    let at = within(vcx, "rows-list");
    let drawn = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let v = view.read(cx);
            v.selected_rows().start
        })
    };
    for (line, scrolled) in [(33, 0.), (33, -100.), (98, 90.), (163, 0.)] {
        vcx.update(|window, cx| {
            view.update(cx, |v, cx| v.scroll_to_line(line, window, cx).unwrap())
        });
        frames(vcx);
        wheel(vcx, at, scrolled);
        let row = drawn(vcx);
        let top = |vcx: &mut VisualTestContext| {
            ["row", "right"].into_iter().find_map(|name| {
                let bounds = vcx.debug_bounds(format!("{name}-{row}").leak())?;
                Some(bounds.top())
            })
        };
        let before = top(vcx).expect("in view");
        for _ in 0..2 {
            vcx.simulate_keystrokes("alt-s");
            assert_eq!(top(vcx), Some(before), "line {line} at once");
            frames(vcx);
            assert_eq!(top(vcx), Some(before), "line {line}");
        }
    }
}

#[gpui::test]
fn a_comment_being_written_stays_as_the_file_changes(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let (dir, text) = long_repo();
    let d = dir.path();
    std::fs::write(d.join("other.txt"), "changed\n").unwrap();
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let commented = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let view = view.read(cx);
            let rows = view.drafting.clone().expect("the box is open");
            view.diff.text[view.diff.spans[rows.start].start..view.diff.spans[rows.end - 1].end]
                .to_owned()
        })
    };
    let written = |vcx: &mut VisualTestContext| vcx.update(|_, cx| view.read(cx).draft_text(cx));
    let notice = |vcx: &mut VisualTestContext| vcx.update(|_, cx| view.read(cx).notice.clone());
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.scroll_to_line(150, window, cx).unwrap();
            v.open_draft(window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    vcx.simulate_input("why");
    assert_eq!(commented(vcx), "LINE 150");

    // It moves with its line, and what is typed goes on in it.
    let now = format!("new\n{text}");
    std::fs::write(d.join("long.txt"), &now).unwrap();
    look_again(vcx);
    vcx.simulate_input(" is");
    assert_eq!(
        (commented(vcx), written(vcx)),
        ("LINE 150".into(), "why is".into())
    );
    assert_eq!(notice(vcx), None);

    // Its line changed: said, as the comment may be about what is gone.
    std::fs::write(d.join("long.txt"), now.replace("LINE 150", "LINE 150!")).unwrap();
    look_again(vcx);
    vcx.simulate_input(" it");
    assert_eq!(written(vcx), "why is it");
    let changed = "the lines your comment is on changed";
    assert_eq!(notice(vcx).as_deref(), Some(changed));

    // The file is as it was: it shows until the box is closed.
    git(d, &["checkout", "-q", "--", "long.txt"]);
    look_again(vcx);
    vcx.simulate_input("?");
    assert_eq!(written(vcx), "why is it?");
    let path = |vcx: &mut VisualTestContext| vcx.update(|_, cx| view.read(cx).path().to_owned());
    assert_eq!(path(vcx), Path::new("long.txt"));
    vcx.update(|window, cx| view.update(cx, |v, cx| v.close_draft(window, cx)));
    look_again(vcx);
    assert_eq!(path(vcx), Path::new("other.txt"));
}

#[gpui::test]
fn a_comment_box_scrolled_out_of_view_keeps_the_keys(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let (dir, _) = long_repo();
    let d = dir.path();
    std::fs::write(d.join("other.txt"), "changed\n").unwrap();
    let (view, vcx) = all_files(d, cx);
    for all in [true, false] {
        if !all {
            vcx.update(|_, cx| view.update(cx, |v, cx| v.toggle_all_files(cx)));
        }
        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.unfold(0..v.diff.rows.len(), cx);
                v.scroll_to_line(20, window, cx).unwrap();
                v.open_draft(window, cx).unwrap();
            })
        });
        vcx.run_until_parked();
        vcx.simulate_input("why");
        let at = within(vcx, "rows-list");
        for _ in 0..4 {
            wheel(vcx, at, -1000.);
        }
        assert_eq!(drawn_at(vcx, &view, "LINE 20"), None, "{all}");
        vcx.simulate_input(" so");
        let written = vcx.update(|_, cx| view.read(cx).draft_text(cx));
        assert_eq!(written, "why so", "{all}");
        // Closed, the keys are the diff's again.
        vcx.update(|window, cx| view.update(cx, |v, cx| v.close_draft(window, cx)));
        vcx.run_until_parked();
    }
}

#[gpui::test]
fn side_by_side_pairs_removed_rows_with_added_ones(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("a.rs"), "ONE\nTwo\nthree\nfour\n").unwrap();
    assert_eq!(run(cx, diff(d, "a.rs", None, None)), opened(1));
    assert_eq!(
        shown(cx, 1).1,
        [
            Row::Removed { old: 1 },
            Row::Removed { old: 2 },
            Row::Added { new: 1 },
            Row::Added { new: 2 },
            Row::Same { old: 3, new: 3 },
            Row::Added { new: 4 },
        ]
    );
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.update(|window, cx| {
        w.workspace.update(cx, |ws, cx| {
            ws.focus_view(Some(1), None, window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    let items = |vcx: &mut VisualTestContext| vcx.update(|_, cx| view.read(cx).items.clone());
    let unified: Vec<Item> = (0..6).map(Item::Row).collect();
    assert_eq!(items(vcx), unified);

    // alt-s shows the versions side by side: each removed row beside an added one.
    vcx.simulate_keystrokes("alt-s");
    assert_eq!(
        items(vcx),
        [
            Item::Pair(Some(0), Some(2)),
            Item::Pair(Some(1), Some(3)),
            Item::Row(4),
            Item::Pair(None, Some(5)),
        ]
    );

    // The cursor moves down and up its column, to the other where it has no row.
    let cursor = |vcx: &mut VisualTestContext| vcx.update(|_, cx| view.read(cx).cursor_row());
    let mut went = Vec::new();
    for keys in ["pageup", "down", "down", "down", "up", "up"] {
        vcx.simulate_keystrokes(keys);
        went.push(cursor(vcx).unwrap());
    }
    let (same, last) = (Row::Same { old: 3, new: 3 }, Row::Added { new: 4 });
    let (removed, added) = (|old| Row::Removed { old }, |new| Row::Added { new });
    assert_eq!(went, [removed(1), removed(2), same, last, same, removed(2)]);
    vcx.update(|window, cx| view.update(cx, |v, cx| v.scroll_to_line(1, window, cx)))
        .unwrap();
    let mut went = Vec::new();
    for keys in ["down", "down", "up", "up"] {
        vcx.simulate_keystrokes(keys);
        went.push(cursor(vcx).unwrap());
    }
    assert_eq!(went, [added(2), same, added(2), added(1)]);

    // A note goes under the pair its row is in.
    let annotate = Command::Annotate {
        view: 1,
        lines: Lines { start: 1, end: 1 },
        note: "why".into(),
        style: None,
        path: None,
    };
    assert_eq!(
        run(vcx, annotate),
        Ok(Outcome::Highlighted {
            highlight: 1,
            path: Some("a.rs".into())
        })
    );
    assert_eq!(
        items(vcx)[..2],
        [Item::Pair(Some(0), Some(2)), Item::Notes(vec![1])]
    );
    vcx.run_until_parked();

    vcx.simulate_keystrokes("alt-s");
    assert_eq!(
        items(vcx)[..4],
        [
            Item::Row(0),
            Item::Row(1),
            Item::Row(2),
            Item::Notes(vec![1])
        ]
    );

    // Views opened after take the last choice; the `diff.side_by_side` setting changed after
    // it wins.
    let split_of = |vcx: &mut VisualTestContext, id, base, rev| {
        let open = diff(d, "a.rs", Some(base), rev);
        assert_eq!(run(vcx, open), opened(id));
        vcx.update(|_, cx| w.workspace.read(cx).diff(id).unwrap().read(cx).split)
    };
    vcx.simulate_keystrokes("alt-s");
    assert!(split_of(vcx, 2, "HEAD~1", None));
    vcx.simulate_keystrokes("alt-s");
    assert!(!split_of(vcx, 3, "HEAD~1", Some("HEAD")));
    vcx.update(|_, cx| {
        let mut settings = detente_gui::settings::settings(cx);
        settings.diff.side_by_side = true;
        settings.diff.all_files = true;
        detente_gui::settings::set(settings, cx);
    });
    assert!(split_of(vcx, 4, "HEAD", Some("HEAD~1")));
    let all_of = |cx: &gpui::App, id| {
        let diff = w.workspace.read(cx).diff(id).unwrap();
        diff.read(cx).all_files()
    };
    vcx.update(|_, cx| assert_eq!([3, 4].map(|id| all_of(cx, id)), [false, true]));
}

#[gpui::test]
fn renamed_files_diff_against_their_old_path(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(d, &["checkout", "-q", "a.rs"]);
    git(d, &["mv", "a.rs", "b.rs"]);
    std::fs::write(d.join("b.rs"), "one\nTWO\nthree\nfour\n").unwrap();
    git(d, &["commit", "-qam", "three"]);
    assert_eq!(
        run(cx, diff(d, "", Some("HEAD~1"), Some("HEAD"))),
        opened(1)
    );
    assert_eq!(
        shown(cx, 1).1,
        [
            Row::Same { old: 1, new: 1 },
            Row::Same { old: 2, new: 2 },
            Row::Same { old: 3, new: 3 },
            Row::Added { new: 4 },
        ]
    );
    let w = window(cx);
    let (files, heading) = cx.update(|cx| {
        let diff = w.workspace.read(cx).diff(1).unwrap().read(cx);
        let files: Vec<_> = diff
            .files
            .iter()
            .map(|f| (f.path.clone(), f.from.clone(), f.status))
            .collect();
        (files, diff.heading())
    });
    assert_eq!(
        files,
        [("b.rs".into(), Some("a.rs".into()), Status::Renamed)]
    );
    assert_eq!(heading, "a.rs -> b.rs");
    VisualTestContext::from_window(w.handle, cx).run_until_parked();
}

#[gpui::test]
fn replaced_lines_mark_the_words_that_differ(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("a.rs"), "one\nlet two = 2;\nthree\n").unwrap();
    git(d, &["commit", "-qam", "three"]);
    std::fs::write(d.join("a.rs"), "one\nlet two = 22;\nthree\n").unwrap();
    assert_eq!(run(cx, diff(d, "a.rs", None, None)), opened(1));
    let w = window(cx);
    let words = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().read(cx).words.clone());
    assert_eq!(
        words,
        [vec![], vec![10..11], vec![10..12], vec![]],
        "the number, in the removed and the added line"
    );
    // The rows draw with the words filled.
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();

    // A diff read again off the UI thread finds them there too.
    std::fs::write(d.join("a.rs"), "one\nlet two = 3;\nthree\n").unwrap();
    let view = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    vcx.update(|window, cx| view.update(cx, |v, cx| v.reload(window, cx)))
        .unwrap();
    assert!(vcx.update(|_, cx| view.read(cx).loading.is_some()));
    vcx.run_until_parked();
    let words = vcx.update(|_, cx| view.read(cx).words.clone());
    assert_eq!(words, [vec![], vec![10..11], vec![10..11], vec![]]);

    // On a line with a tab, the fills and syntax move past its spaces.
    std::fs::write(d.join("a.rs"), "one\n\tlet two = 4;\nthree\n").unwrap();
    vcx.update(|window, cx| view.update(cx, |v, cx| v.reload(window, cx)))
        .unwrap();
    vcx.run_until_parked();
    let (words, filled) = vcx.update(|_, cx| {
        let view = view.read(cx);
        let row = view.words.iter().rposition(|w| !w.is_empty()).unwrap();
        let filled: Vec<_> = (view.row_styles(row, true, cx).into_iter())
            .filter(|(_, style)| style.background_color.is_some())
            .map(|(range, _)| range)
            .collect();
        (view.words[row].clone(), filled)
    });
    assert_eq!(words, [0..1, 11..12], "the tab and the number, in the text");
    assert_eq!(filled, [0..4, 14..15], "as shown, each tab 4 spaces");
    // A highlight of characters, on `two`: columns 6-8 of the line.
    let row = vcx.update(|_, cx| view.read(cx).words.iter().rposition(|w| !w.is_empty()));
    let highlight = Command::Highlight {
        view: 1,
        lines: Lines { start: 2, end: 2 },
        columns: Some(detente_core::command::Columns { start: 6, end: 9 }),
        style: Default::default(),
        path: None,
    };
    run(vcx, highlight).unwrap();
    let marked: Vec<usize> = vcx.update(|_, cx| {
        let styles = view.read(cx).row_styles(row.unwrap(), true, cx);
        (styles.into_iter())
            .filter(|(_, s)| s.background_color.is_some())
            .flat_map(|(r, _)| r)
            .filter(|at| (5..14).contains(at))
            .collect()
    });
    assert_eq!(marked, [8, 9, 10], "`two` as shown");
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
        diff.cursor_row()
    });
    assert_eq!(row, Some(Row::Removed { old: 3 }), "at the first change");
}

#[gpui::test]
fn diffs_list_changed_files_and_keys_step_through_changes(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("a.rs"), "ONE\ntwo\nthree\nfour\n").unwrap();
    std::fs::write(d.join("bin.dat"), [0xff, 0xfe, 0x00]).unwrap();
    std::fs::create_dir(d.join("src")).unwrap();
    std::fs::write(d.join("src/new.rs"), "fn new() {}\n").unwrap();

    assert_eq!(run(cx, diff(d, "", Some("HEAD~1"), None)), opened(1));
    let w = window(cx);
    let view = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let diff = w.workspace.read(cx).diff(1).unwrap().read(cx);
            let files: Vec<_> = diff
                .files
                .iter()
                .map(|f| (f.path.clone(), f.status))
                .collect();
            (files, diff.selected, diff.cursor_row(), diff.error.clone())
        })
    };
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let (files, selected, row, _) = view(vcx);
    assert_eq!(
        files,
        [
            ("a.rs".into(), Status::Modified),
            ("bin.dat".into(), Status::Added),
            ("src/new.rs".into(), Status::Added),
        ]
    );
    assert_eq!((selected, row), (0, Some(Row::Removed { old: 1 })));

    // The arrow keys move a line; the page keys stop at the ends.
    vcx.simulate_keystrokes("down");
    assert_eq!(view(vcx).2, Some(Row::Added { new: 1 }));
    vcx.simulate_keystrokes("up up");
    assert_eq!(view(vcx).2, Some(Row::Removed { old: 1 }));
    vcx.simulate_keystrokes("pagedown");
    assert_eq!(view(vcx).2, Some(Row::Added { new: 4 }));
    vcx.simulate_keystrokes("pageup");
    assert_eq!(view(vcx).2, Some(Row::Removed { old: 1 }));

    // In vim mode, vim's keys too; letters are text in the filter box.
    let vim = |cx: &mut VisualTestContext, on: bool| {
        let settings = detente_core::settings::Settings::parse(&format!("vim = {on}")).unwrap();
        cx.update(|_, cx| detente_gui::settings::set(settings, cx));
        cx.run_until_parked();
    };
    vim(vcx, true);
    vcx.simulate_keystrokes("j");
    assert_eq!(view(vcx).2, Some(Row::Added { new: 1 }));
    vcx.simulate_keystrokes("k");
    assert_eq!(view(vcx).2, Some(Row::Removed { old: 1 }));
    vcx.simulate_keystrokes("shift-g");
    assert_eq!(view(vcx).2, Some(Row::Added { new: 4 }));
    vcx.simulate_keystrokes("g g");
    assert_eq!(view(vcx).2, Some(Row::Removed { old: 1 }));
    vcx.simulate_keystrokes("] c");
    assert_eq!(view(vcx).2, Some(Row::Added { new: 4 }));
    vcx.simulate_keystrokes("[ c");
    assert_eq!(view(vcx).2, Some(Row::Removed { old: 1 }));
    // The heading says which change the cursor is in.
    let mut place = |keys: &str| {
        vcx.simulate_keystrokes(keys);
        vcx.update(|_, cx| {
            w.workspace
                .read(cx)
                .diff(1)
                .unwrap()
                .read(cx)
                .change_place()
        })
    };
    assert_eq!(place("j").as_deref(), Some("change 1 of 2"));
    assert_eq!(place("j").as_deref(), Some("2 changes"));
    assert_eq!(place("] c").as_deref(), Some("change 2 of 2"));
    assert_eq!(place("g g").as_deref(), Some("change 1 of 2"));
    let filter = vcx.update(|_, cx| {
        let diff = w.workspace.read(cx).diff(1).unwrap().read(cx);
        diff.filter.clone()
    });
    vcx.update(|window, cx| filter.update(cx, |input, cx| input.focus(window, cx)));
    vcx.simulate_input("jk");
    assert_eq!(view(vcx).2, Some(Row::Removed { old: 1 }));
    assert_eq!(
        vcx.update(|_, cx| filter.read(cx).value().to_string()),
        "jk"
    );
    vcx.update(|window, cx| filter.update(cx, |input, cx| input.set_value("", window, cx)));
    vim(vcx, false);
    vcx.update(|window, cx| {
        let diff = w.workspace.read(cx).diff(1).unwrap().clone();
        window.focus(&gpui::Focusable::focus_handle(&diff, cx), cx);
    });
    vcx.run_until_parked();

    // a.rs has two hunks: lines 1-2 replaced, line 4 added.
    vcx.simulate_keystrokes("f7");
    assert_eq!(view(vcx).2, Some(Row::Added { new: 4 }));
    vcx.simulate_keystrokes("alt-down");
    let (_, selected, _, error) = view(vcx);
    assert_eq!(selected, 1, "past the last hunk is the next file");
    assert_eq!(error, None);
    let folded = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().read(cx).folded());
    assert_eq!(folded, Some("Binary file, diff not shown"), "bin.dat");
    vcx.simulate_keystrokes("f8");
    assert_eq!(view(vcx).1, 2);
    vcx.simulate_keystrokes("f8");
    assert_eq!(view(vcx).1, 2, "the last file stays");
    // A click on a file in the list gives the diff the keys.
    vcx.update(|window, cx| filter.update(cx, |input, cx| input.focus(window, cx)));
    let row = vcx.debug_bounds("file-row-0").unwrap();
    vcx.simulate_click(row.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    assert_eq!(view(vcx).1, 0);
    vcx.simulate_keystrokes("f8 f8");
    assert_eq!(view(vcx).1, 2);

    // A file's diff is computed off the UI thread: the shown file stays until it is ready,
    // and a second step counts from the file being loaded.
    let stepping = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| (stepping.read(cx).selected, stepping.read(cx).loading))
    };
    vcx.update(|window, cx| {
        stepping.update(cx, |d, cx| {
            d.step_file(-1, window, cx);
            d.step_file(-1, window, cx);
        })
    });
    // bin.dat, folded, is shown at once; a.rs is loading.
    assert_eq!(state(vcx), (1, Some(0)));
    vcx.run_until_parked();
    assert_eq!(state(vcx), (0, None));
    vcx.simulate_keystrokes("f8 f8");
    assert_eq!(state(vcx), (2, None));

    vcx.simulate_keystrokes("shift-f8 alt-up");
    let (_, selected, row, _) = view(vcx);
    assert_eq!(
        (selected, row),
        (0, Some(Row::Added { new: 4 })),
        "before the first hunk is the previous file's last"
    );

    // The filter narrows the list, and the keys step through what it lists.
    let view1 = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let listed = |vcx: &mut VisualTestContext| vcx.update(|_, cx| view1.read(cx).listed(cx));
    vcx.update(|window, cx| view1.update(cx, |d, cx| d.set_filter(" .RS", window, cx)));
    assert_eq!(listed(vcx), [0, 2], "by path, ignoring case");
    vcx.simulate_keystrokes("f8");
    assert_eq!(view(vcx).1, 2, "bin.dat is skipped");
    vcx.simulate_keystrokes("shift-f8");
    assert_eq!(view(vcx).1, 0);
    vcx.update(|window, cx| view1.update(cx, |d, cx| d.set_filter("src/", window, cx)));
    assert_eq!(listed(vcx), [2]);
    vcx.simulate_keystrokes("f8");
    assert_eq!(view(vcx).1, 2, "from a file left out, the next listed one");
    vcx.simulate_keystrokes("alt-up alt-up");
    assert_eq!(view(vcx).1, 2, "nothing listed before it");
    vcx.update(|window, cx| view1.update(cx, |d, cx| d.set_filter("*.RS !src", window, cx)));
    assert_eq!(listed(vcx), [0], "by extension, without a path");
    vcx.update(|window, cx| view1.update(cx, |d, cx| d.set_filter("", window, cx)));
    assert_eq!(listed(vcx), [0, 1, 2]);

    // It is typed in and left with the keys: the arrows step from it, enter goes to a file
    // listed, and escape takes it off.
    let keys = |vcx: &mut VisualTestContext, keys: &str| {
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
    };
    assert_eq!(view(vcx).1, 2);
    keys(vcx, "t a . r s enter");
    assert_eq!(listed(vcx), [0]);
    assert_eq!(view(vcx).1, 0);
    // What was typed is typed over.
    keys(vcx, "t z z");
    assert_eq!(listed(vcx), [] as [usize; 0]);
    assert!(vcx.debug_bounds("no-files-listed").is_some());
    keys(vcx, "enter");
    assert_eq!(view(vcx).1, 0, "with none listed the shown one stays");
    keys(vcx, "t . r s down");
    assert_eq!(view(vcx).1, 2);
    keys(vcx, "up");
    assert_eq!(view(vcx).1, 0);
    keys(vcx, "escape");
    assert_eq!(listed(vcx), [0, 1, 2]);
    assert!(vcx.debug_bounds("no-files-listed").is_none());
    keys(vcx, "f8");
    assert_eq!(view(vcx).1, 1, "the diff has the keys again");
    keys(vcx, "f8");

    // `scroll` chooses the shown file by its path, absolute or in the repository.
    let scroll = |path: &Path, line: Option<usize>| Command::Scroll {
        view: 1,
        lines: line.map(|line| Lines {
            start: line,
            end: line,
        }),
        path: Some(path.to_path_buf()),
    };
    assert!(run(vcx, scroll(Path::new("src/new.rs"), None)).is_ok());
    assert_eq!(view(vcx).1, 2);
    assert!(run(vcx, scroll(&d.join("a.rs"), Some(3))).is_ok());
    let (_, selected, row, _) = view(vcx);
    assert_eq!((selected, row), (0, Some(Row::Same { old: 3, new: 3 })));
    assert_eq!(
        run(vcx, scroll(Path::new("b.rs"), None)),
        Err("b.rs did not change".into())
    );
    assert_eq!(
        run(
            vcx,
            Command::Scroll {
                view: 1,
                lines: None,
                path: None
            }
        ),
        Err("scroll takes lines or a path".into())
    );

    // A directory limits the diff; the layout names the file shown.
    assert_eq!(run(vcx, diff(d, "src", Some("HEAD~1"), None)), opened(2));
    let Ok(Outcome::Layout { views, .. }) = run(vcx, Command::GetLayout) else {
        panic!("no layout");
    };
    assert_eq!(views[1].path, Path::new("src/new.rs"));
}

#[gpui::test]
fn the_file_list_is_a_tree_of_directories(cx: &mut TestAppContext) {
    use detente_gui::diff::ListRow;
    use std::path::PathBuf;

    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::create_dir_all(d.join("src/deep")).unwrap();
    for f in ["src/new.rs", "src/deep/x.rs", "z.rs"] {
        std::fs::write(d.join(f), "x\n").unwrap();
    }
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let view1 = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let rows = |vcx: &mut VisualTestContext| vcx.update(|_, cx| view1.read(cx).list_rows(cx));
    let file = |index, depth| ListRow::File { index, depth };
    let dir_row = |path: &str, depth, collapsed| ListRow::Dir {
        path: PathBuf::from(path),
        depth,
        collapsed,
    };
    // a.rs, src/deep/x.rs, src/new.rs, z.rs
    assert_eq!(rows(vcx), [file(0, 0), file(1, 0), file(2, 0), file(3, 0)]);

    vcx.update(|_, cx| view1.update(cx, |v, cx| v.set_tree(true, cx)));
    let tree = [
        file(0, 0),
        dir_row("src", 0, false),
        dir_row("src/deep", 1, false),
        file(1, 2),
        file(2, 1),
        file(3, 0),
    ];
    assert_eq!(rows(vcx), tree);
    vcx.update(|_, cx| view1.update(cx, |v, cx| v.toggle_dir(Path::new("src"), cx)));
    assert_eq!(
        rows(vcx),
        [file(0, 0), dir_row("src", 0, true), file(3, 0)],
        "a collapsed directory hides its files"
    );
    vcx.simulate_keystrokes("f8");
    assert_eq!(rows(vcx), tree, "showing a file expands its directories");

    vcx.update(|window, cx| view1.update(cx, |v, cx| v.set_filter("new", window, cx)));
    assert_eq!(
        rows(vcx),
        [dir_row("src", 0, false), file(2, 1)],
        "filtered"
    );
}

#[gpui::test]
fn generated_files_are_collapsed_until_shown(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("Cargo.lock"), "lock\n").unwrap();
    std::fs::write(d.join("b.rs"), "b\n").unwrap();

    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let view1 = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let d = view1.read(cx);
            (d.path().display().to_string(), d.folded().is_some())
        })
    };
    let generated: Vec<bool> =
        vcx.update(|_, cx| view1.read(cx).files.iter().map(|f| f.generated).collect());
    assert_eq!(generated, [true, false, false], "Cargo.lock, a.rs, b.rs");
    assert_eq!(state(vcx), ("Cargo.lock".into(), true));

    // F7 passes over a collapsed file's changes.
    vcx.simulate_keystrokes("f7");
    assert_eq!(state(vcx), ("a.rs".into(), false));
    vcx.simulate_keystrokes("shift-f7");
    assert_eq!(state(vcx), ("Cargo.lock".into(), true));
    vcx.simulate_keystrokes("shift-f7 f7");
    assert_eq!(state(vcx), ("a.rs".into(), false), "past it again");

    vcx.simulate_keystrokes("f8 f8");
    assert_eq!(state(vcx).0, "b.rs");
    vcx.simulate_keystrokes("shift-f8 shift-f8");
    vcx.update(|window, cx| view1.update(cx, |d, cx| d.show_folded(window, cx)));
    vcx.run_until_parked();
    assert_eq!(state(vcx), ("Cargo.lock".into(), false), "shown on request");
    vcx.simulate_keystrokes("f8 shift-f8");
    assert_eq!(state(vcx), ("Cargo.lock".into(), false), "and stays shown");
}

#[gpui::test]
fn large_files_are_folded_and_not_diffed_until_shown(cx: &mut TestAppContext) {
    use detente_gui::diff::{LARGE_BYTES, LARGE_LINES};

    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    // Over the changed lines limit, and one line over the bytes limit.
    std::fs::write(d.join("many.txt"), "x\n".repeat(LARGE_LINES + 1)).unwrap();
    std::fs::write(d.join("wide.txt"), "y".repeat(LARGE_BYTES + 1) + "\n").unwrap();

    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let view = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let d = view.read(cx);
            (
                d.path().display().to_string(),
                d.folded(),
                d.diff.rows.len(),
            )
        })
    };
    let show = |vcx: &mut VisualTestContext, path: &str, line: Option<usize>| {
        vcx.update(|window, cx| {
            view.update(cx, |d, cx| d.show_file(Path::new(path), line, window, cx))
        })
        .unwrap();
        vcx.run_until_parked();
    };

    show(vcx, "many.txt", None);
    assert_eq!(
        state(vcx),
        ("many.txt".into(), Some("Large file, diff not shown"), 0)
    );
    vcx.update(|window, cx| view.update(cx, |d, cx| d.show_folded(window, cx)));
    vcx.run_until_parked();
    assert_eq!(state(vcx), ("many.txt".into(), None, LARGE_LINES + 1));

    show(vcx, "wide.txt", None);
    assert_eq!(
        state(vcx),
        ("wide.txt".into(), Some("Large file, diff not shown"), 0)
    );
    // An agent going to one of its lines shows it.
    show(vcx, "wide.txt", Some(0));
    assert_eq!(state(vcx), ("wide.txt".into(), None, 1));
}

#[gpui::test]
fn binary_and_non_utf8_files_are_not_diffed_as_text(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("image.bin"), b"\x89PNG\0\x01\x02").unwrap();
    std::fs::write(d.join("latin1.txt"), b"caf\xe9\n").unwrap();

    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let view = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let show = |vcx: &mut VisualTestContext, path: &str, line: Option<usize>| {
        vcx.update(|window, cx| {
            view.update(cx, |d, cx| d.show_file(Path::new(path), line, window, cx))
        })
        .unwrap();
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let d = view.read(cx);
            (d.folded(), d.error.clone(), d.diff.rows.len())
        })
    };

    // Binary stays folded, with nothing to show, even for an agent going to a line.
    let binary = (Some("Binary file, diff not shown"), None, 0);
    assert_eq!(show(vcx, "image.bin", None), binary);
    assert_eq!(show(vcx, "image.bin", Some(0)), binary);
    vcx.update(|window, cx| view.update(cx, |d, cx| d.show_folded(window, cx)));
    vcx.run_until_parked();
    assert_eq!(vcx.update(|_, cx| view.read(cx).folded()), binary.0);

    // Text git diffs but that is not UTF-8 is an error, not an empty side.
    assert_eq!(
        show(vcx, "latin1.txt", None),
        (None, Some("not UTF-8 text, diff not shown".into()), 0)
    );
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
fn an_image_is_diffed_as_its_two_versions(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    // Bytes after the end of a PNG do not stop it decoding. The removed and added files differ
    // enough not to be taken for a rename.
    let gone = [PNG.as_slice(), &[1; 200]].concat();
    let new = [PNG.as_slice(), &[2; 400]].concat();
    std::fs::write(d.join("changed.png"), PNG).unwrap();
    std::fs::write(d.join("gone.png"), &gone).unwrap();
    git(d, &["add", "changed.png", "gone.png"]);
    git(d, &["commit", "-qm", "images"]);
    let longer = [PNG.as_slice(), b"\0"].concat();
    std::fs::write(d.join("changed.png"), &longer).unwrap();
    std::fs::remove_file(d.join("gone.png")).unwrap();
    std::fs::write(d.join("new.png"), &new).unwrap();

    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let view = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    // Each side's size in bytes and pixels, `None` for a side the file is not on.
    let show = |vcx: &mut VisualTestContext, path: &str| {
        vcx.update(|window, cx| {
            view.update(cx, |d, cx| d.show_file(Path::new(path), None, window, cx))
        })
        .unwrap();
        vcx.run_until_parked();
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let side = |side: &Option<ImageSide>| {
                side.as_ref().map(|side| match side {
                    ImageSide::Drawn(picture) => (picture.bytes(), picture.pixels()),
                    ImageSide::Not(why) => panic!("{why}"),
                })
            };
            view.read(cx)
                .images()
                .map(|images| (side(&images.old), side(&images.new)))
        })
    };
    let drawn = |bytes: &[u8]| Some((bytes.len() as u64, Some((1, 1))));

    assert_eq!(
        show(vcx, "changed.png"),
        Some((drawn(&PNG), drawn(&longer)))
    );
    assert!(vcx.debug_bounds("image-old").is_some());
    assert!(vcx.debug_bounds("image-new").is_some());
    assert_eq!(show(vcx, "gone.png"), Some((drawn(&gone), None)));
    assert_eq!(show(vcx, "new.png"), Some((None, drawn(&new))));
    assert!(vcx.debug_bounds("image-old").is_none());
    // A text file has none.
    assert_eq!(show(vcx, "a.rs"), None);
    assert!(vcx.debug_bounds("image-new").is_none());
}

/// A BMP file, `width` by `height` pixels of `gray`.
fn bmp(width: u32, height: u32, gray: u8) -> Vec<u8> {
    let row = (width as usize * 3).next_multiple_of(4);
    let pixels = vec![gray; row * height as usize];
    let mut file = b"BM".to_vec();
    file.extend((54 + pixels.len() as u32).to_le_bytes());
    file.extend([0; 4]);
    for field in [54, 40, width, height] {
        file.extend(field.to_le_bytes());
    }
    // One plane, 24 bits a pixel, not compressed.
    file.extend([1, 0, 24, 0]);
    file.extend([0; 24]);
    file.extend(pixels);
    file
}

#[gpui::test]
fn images_are_swiped_and_blended(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("a.bmp"), bmp(200, 100, 10)).unwrap();
    git(d, &["add", "a.bmp"]);
    git(d, &["commit", "-qm", "image"]);
    std::fs::write(d.join("a.bmp"), bmp(100, 100, 200)).unwrap();
    std::fs::write(d.join("b.bmp"), bmp(10, 10, 1)).unwrap();
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let view = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let show = |vcx: &mut VisualTestContext, path: &str| {
        vcx.update(|window, cx| {
            view.update(cx, |d, cx| d.show_file(Path::new(path), None, window, cx))
        })
        .unwrap();
        vcx.run_until_parked();
    };
    show(vcx, "a.bmp");
    assert!(vcx.debug_bounds("image-old").is_some());
    let compare = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| ImageCompare::of(cx))
    };

    let swipe = vcx.debug_bounds("image-mode-1").unwrap().center();
    vcx.simulate_click(swipe, gpui::Modifiers::default());
    assert_eq!(compare(vcx).mode, ImageMode::Swipe);
    let space = vcx.debug_bounds("image-over").unwrap();
    assert!(vcx.debug_bounds("image-old").is_none());
    // The images are 200 wide together, in the middle: a quarter across them.
    let x = |x: f32| gpui::point(space.center().x + gpui::px(x), space.center().y);
    vcx.simulate_mouse_down(x(-50.), gpui::MouseButton::Left, gpui::Modifiers::default());
    assert_eq!(compare(vcx).at, 0.25);
    vcx.simulate_mouse_move(x(50.), gpui::MouseButton::Left, gpui::Modifiers::default());
    assert_eq!(compare(vcx).at, 0.75);
    vcx.simulate_mouse_move(x(500.), gpui::MouseButton::Left, gpui::Modifiers::default());
    assert_eq!(compare(vcx).at, 1., "past the end");
    vcx.simulate_mouse_up(x(500.), gpui::MouseButton::Left, gpui::Modifiers::default());
    vcx.simulate_mouse_move(x(0.), None, gpui::Modifiers::default());
    assert_eq!(compare(vcx).at, 1., "only while pressed");

    vcx.dispatch_action(detente_gui::NextImageMode);
    assert_eq!(compare(vcx).mode, ImageMode::Blend);
    assert!(vcx.debug_bounds("image-over").is_some());
    // An added image has nothing to compare with.
    show(vcx, "b.bmp");
    assert!(vcx.debug_bounds("image-over").is_none());
    assert!(vcx.debug_bounds("image-mode-0").is_none());
    assert!(vcx.debug_bounds("image-new").is_some());
    vcx.dispatch_action(detente_gui::NextImageMode);
    assert_eq!(compare(vcx).mode, ImageMode::Sides);
}

#[gpui::test]
fn images_are_drawn_among_all_the_files(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    for n in 0..20 {
        std::fs::write(d.join(format!("i{n:02}.bmp")), bmp(20, 20, n)).unwrap();
    }
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let view = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    vcx.update(|_, cx| view.update(cx, |v, cx| v.toggle_all_files(cx)));
    let settle = |vcx: &mut VisualTestContext| {
        for _ in 0..4 {
            vcx.run_until_parked();
            vcx.update(|window, _| window.refresh());
        }
        vcx.run_until_parked();
        vcx.update(|_, cx| view.read(cx).images_kept())
    };
    let first = settle(vcx);
    assert!((1..12).contains(&first), "those near the view: {first}");
    assert!(vcx.debug_bounds("image-new").is_some());
    for n in 0..20 {
        let path = format!("i{n:02}.bmp");
        vcx.update(|window, cx| {
            view.update(cx, |v, cx| v.show_file(Path::new(&path), None, window, cx))
        })
        .unwrap();
        settle(vcx);
        let shown = vcx.update(|_, cx| view.read(cx).images().is_some());
        assert!(shown, "{path}");
    }
    assert!(settle(vcx) <= 12);

    // One changed on disk is read again.
    std::fs::write(d.join("i19.bmp"), bmp(30, 30, 9)).unwrap();
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    settle(vcx);
    let size = vcx.update(|_, cx| match &view.read(cx).images().unwrap().new {
        Some(ImageSide::Drawn(picture)) => picture.pixels(),
        _ => None,
    });
    assert_eq!(size, Some((30, 30)));

    // With one file shown, only its images are kept.
    vcx.update(|_, cx| view.update(cx, |v, cx| v.toggle_all_files(cx)));
    assert_eq!(settle(vcx), 1);
}

#[gpui::test]
fn diff_rows_are_selected_read_and_copied(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    // From "one two three" to "one TWO three four": rows one, -two, +TWO, three, +four.
    assert_eq!(run(cx, diff(d, "a.rs", Some("HEAD~1"), None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let lines = |start, end| Lines { start, end };
    let selection = |cx: &mut VisualTestContext| match run(cx, Command::GetSelection { view: None })
    {
        Ok(Outcome::Selection { selection: s, .. }) => {
            assert_eq!(s.columns, None, "rows are selected, not text");
            (s.view.base, s.lines, s.base_lines, s.text)
        }
        other => panic!("{other:?}"),
    };

    // The status bar says where the cursor is as a code view does, and the file's kind.
    let status = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let view = w.workspace.read(cx).diff(1).unwrap().read(cx);
            (view.position_text(), view.kind)
        })
    };
    let rust = detente_gui::chrome::FileKind {
        language: "Rust",
        crlf: false,
    };
    assert_eq!(status(vcx), ("Ln 2, Col 1 (removed)".into(), rust));

    let marks = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().read(cx).marks());
    assert_eq!(
        marks,
        [
            (1..2, Change::Removed),
            (2..3, Change::Added),
            (4..5, Change::Added)
        ],
        "the scrollbar marks"
    );
    assert_eq!(
        selection(vcx),
        (
            Some("HEAD~1".into()),
            lines(2, 2),
            Some(lines(2, 2)),
            String::new()
        ),
        "the cursor's row, removed: its line in the base"
    );
    vcx.simulate_keystrokes("shift-down shift-down");
    assert_eq!(
        selection(vcx),
        (
            Some("HEAD~1".into()),
            lines(2, 3),
            Some(lines(2, 3)),
            "two\nTWO\nthree\n".into()
        )
    );
    vcx.simulate_keystrokes(&format!("{}-c", detente_gui::SECONDARY));
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied.as_deref(), Some("two\nTWO\nthree\n"));

    vcx.simulate_keystrokes("escape down down");
    assert_eq!(status(vcx).0, "Ln 4, Col 1 (added)");
    // The first arrow places the caret at the line's start; the next moves it.
    vcx.simulate_keystrokes("right right");
    assert_eq!(status(vcx).0, "Ln 4, Col 2 (added)", "the caret's column");
    let (_, at, base, _) = selection(vcx);
    assert_eq!(
        (at, base),
        (lines(4, 4), None),
        "an added row is in no base line"
    );
    vcx.simulate_keystrokes(&format!("{}-c", detente_gui::SECONDARY));
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(
        copied.as_deref(),
        Some("four\n"),
        "without a selection, the cursor's row"
    );
}

#[gpui::test]
fn text_within_diff_lines_is_selected_and_copied(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    // Rows: one, -two, +TWO, three, +four.
    assert_eq!(run(cx, diff(d, "a.rs", Some("HEAD~1"), None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let view = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let mut select = |from, to| {
        vcx.update(|window, cx| {
            w.workspace
                .update(cx, |ws, cx| ws.focus_view(Some(1), None, window, cx))
                .unwrap();
            view.update(cx, |view, cx| view.select_text(from, to, window, cx));
        });
        vcx.simulate_keystrokes(&format!("{}-c", detente_gui::SECONDARY));
        let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
        let selection = match run(vcx, Command::GetSelection { view: None }) {
            Ok(Outcome::Selection { selection: s, .. }) => {
                let columns = s.columns.unwrap();
                (s.lines, (columns.start, columns.end), s.text)
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(copied.as_deref(), Some(selection.2.as_str()));
        selection
    };
    let lines = |start, end| Lines { start, end };

    assert_eq!(select((3, 1), (3, 4)), (lines(3, 3), (2, 5), "hre".into()));
    assert_eq!(
        select((1, 1), (3, 2)),
        (lines(2, 3), (2, 3), "wo\nTWO\nth".into())
    );
    assert_eq!(
        select((3, 2), (1, 1)),
        (lines(2, 3), (2, 3), "wo\nTWO\nth".into()),
        "from its end to its start"
    );
    assert_eq!(
        select((2, 1), (2, 99)),
        (lines(2, 2), (2, 4), "WO".into()),
        "past a line's end is its end"
    );

    // Selecting rows, or moving, ends the text selection.
    vcx.simulate_keystrokes("shift-down");
    let text = vcx.update(|_, cx| view.read(cx).selected_text());
    assert_eq!(text, "TWO\nthree\n");
    vcx.update(|window, cx| {
        view.update(cx, |view, cx| view.select_text((0, 0), (0, 2), window, cx))
    });
    vcx.simulate_keystrokes("escape");
    let text = vcx.update(|_, cx| view.read(cx).selected_text());
    assert_eq!(text, "one\n", "the cursor's row");
}

#[gpui::test]
fn whitespace_changes_are_left_out_on_request(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("a.rs"), "fn a() {\nx();\n}\n").unwrap();
    git(d, &["commit", "-qam", "flat"]);
    std::fs::write(d.join("a.rs"), "fn a() {\n    x();\n    y();\n}\n").unwrap();
    assert_eq!(run(cx, diff(d, "a.rs", None, None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let changed = |vcx: &mut VisualTestContext| -> Vec<Row> {
        vcx.update(|_, cx| {
            let view = w.workspace.read(cx).diff(1).unwrap().read(cx);
            (view.diff.rows.iter().copied())
                .filter(|row| !matches!(row, Row::Same { .. }))
                .collect()
        })
    };
    let reindented = [
        Row::Removed { old: 2 },
        Row::Added { new: 2 },
        Row::Added { new: 3 },
    ];
    assert_eq!(changed(vcx), reindented);
    vcx.simulate_keystrokes("alt-w");
    vcx.run_until_parked();
    assert_eq!(changed(vcx), [Row::Added { new: 3 }], "only y() is new");
    vcx.simulate_keystrokes("alt-w");
    vcx.run_until_parked();
    assert_eq!(changed(vcx), reindented);

    // The Edit menu's Find in File opens the diff's find bar.
    vcx.dispatch_action(gpui::component::input::Search);
    let open = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().read(cx).find.open);
    assert!(open);
}

#[gpui::test]
fn text_is_found_in_the_shown_file(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    // Rows: one, -two, +TWO, three, +four; the cursor on -two.
    assert_eq!(run(cx, diff(d, "a.rs", Some("HEAD~1"), None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let view = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let at = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let view = view.read(cx);
            (view.cursor_row(), view.find.at, view.find.found.len())
        })
    };
    let (removed, added) = (
        |old| Some(Row::Removed { old }),
        |new| Some(Row::Added { new }),
    );
    let same = |old, new| Some(Row::Same { old, new });

    // Typing goes to the first match from the cursor; "o" ignores case: one, two, TWO, four.
    vcx.simulate_keystrokes(&format!("{}-f", detente_gui::SECONDARY));
    assert!(
        vcx.debug_bounds("diff-find").is_some(),
        "the find bar shows"
    );
    vcx.simulate_input("o");
    assert_eq!(at(vcx), (removed(2), Some(1), 4));
    vcx.simulate_keystrokes("enter");
    assert_eq!(at(vcx), (added(2), Some(2), 4));
    vcx.simulate_keystrokes("f3");
    assert_eq!(at(vcx), (added(4), Some(3), 4));
    vcx.simulate_keystrokes("f3");
    assert_eq!(
        at(vcx),
        (same(1, 1), Some(0), 4),
        "past the last, the first"
    );
    vcx.simulate_keystrokes("shift-f3");
    assert_eq!(at(vcx), (added(4), Some(3), 4));
    vcx.simulate_keystrokes("shift-enter");
    assert_eq!(at(vcx), (added(2), Some(2), 4));
    // An uppercase letter matches case.
    vcx.simulate_keystrokes("backspace");
    vcx.simulate_input("O");
    assert_eq!(at(vcx), (added(2), Some(0), 1), "only TWO");

    // Escape closes the bar and gives the rows the keys; F3 still steps.
    vcx.simulate_keystrokes("escape");
    assert!(vcx.debug_bounds("diff-find").is_none());
    vcx.simulate_keystrokes("up f3");
    assert_eq!(at(vcx).0, added(2));

    // In vim mode, `/` opens it, and `n` and `N` step.
    let settings = detente_core::settings::Settings::parse("vim = true").unwrap();
    vcx.update(|_, cx| detente_gui::settings::set(settings, cx));
    vcx.run_until_parked();
    // The text it had is selected, so typing replaces it.
    vcx.simulate_keystrokes("/");
    vcx.simulate_input("e");
    vcx.simulate_keystrokes("escape");
    // "e": one, three (twice).
    let found = vcx.update(|_, cx| view.read(cx).find.found.clone());
    assert_eq!(found, [(0, 2..3), (3, 3..4), (3, 4..5)]);
    assert_eq!(at(vcx), (same(3, 3), Some(1), 3), "from the cursor on +TWO");
    vcx.simulate_keystrokes("n");
    assert_eq!(at(vcx), (same(3, 3), Some(2), 3), "the next in the line");
    vcx.simulate_keystrokes("n");
    assert_eq!(at(vcx), (same(1, 1), Some(0), 3), "wrapping");
    vcx.simulate_keystrokes("shift-n");
    assert_eq!(at(vcx), (same(3, 3), Some(2), 3));
}

#[gpui::test]
fn text_is_found_in_all_the_files_of_a_diff(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    // a.rs gains "four"; a generated file is not searched.
    std::fs::write(d.join("b.rs"), "five\nfour\n").unwrap();
    std::fs::write(d.join("c.rs"), "none\n").unwrap();
    std::fs::write(d.join("d.min.js"), "four five\n").unwrap();
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let view = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let at = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        // A search that takes another's place waits for more to be typed.
        vcx.executor().advance_clock(Duration::from_millis(200));
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let view = view.read(cx);
            (view.path().to_owned(), view.find_place())
        })
    };
    let is = |path: &str, place: &str| (path.into(), place.to_owned());

    vcx.simulate_keystrokes(&format!("{}-f", detente_gui::SECONDARY));
    vcx.simulate_input("four");
    assert_eq!(at(vcx), is("a.rs", "1 of 1"));
    let all = vcx.debug_bounds("find-all-files").expect("the toggle");
    vcx.simulate_click(all.center(), gpui::Modifiers::none());
    assert_eq!(at(vcx), is("a.rs", "1 of 2 in 2 files"));

    // Past a file's last match, the next file with one; around the list, both ways.
    vcx.update(|window, cx| view.update(cx, |view, cx| view.find_step(1, window, cx)));
    assert_eq!(at(vcx), is("b.rs", "2 of 2 in 2 files"));
    vcx.update(|window, cx| view.update(cx, |view, cx| view.find_step(1, window, cx)));
    assert_eq!(at(vcx), is("a.rs", "1 of 2 in 2 files"));
    vcx.update(|window, cx| view.update(cx, |view, cx| view.find_step(-1, window, cx)));
    assert_eq!(at(vcx), is("b.rs", "2 of 2 in 2 files"));

    // Text the shown file lacks is gone to in another; text in none is said to be.
    vcx.update(|window, cx| view.update(cx, |view, cx| view.open_find(window, cx)));
    vcx.simulate_input("none");
    assert_eq!(at(vcx), is("b.rs", "1 match in 1 file"));
    vcx.simulate_keystrokes("enter");
    assert_eq!(at(vcx), is("c.rs", "1 of 1 in 1 file"));
    vcx.update(|window, cx| view.update(cx, |view, cx| view.open_find(window, cx)));
    vcx.simulate_input("absent");
    assert_eq!(at(vcx), is("c.rs", "no matches"));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let status = vcx.update(|_, cx| view.read(cx).status.clone());
    assert_eq!(status.as_deref(), Some("\"absent\" is not in any file"));
}

#[gpui::test]
fn what_counts_as_a_match_is_chosen_in_a_diff(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("a.rs"), "Run rerun run(1)\n").unwrap();
    std::fs::write(d.join("b.rs"), "rerun\nrun(2)\n").unwrap();
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let view = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let place = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| view.read(cx).find_place())
    };
    let press = |vcx: &mut VisualTestContext, id: &'static str| {
        let button = vcx.debug_bounds(id).expect(id);
        vcx.simulate_click(button.center(), gpui::Modifiers::none());
    };

    vcx.simulate_keystrokes("secondary-f");
    vcx.simulate_input("run");
    assert_eq!(place(vcx), "1 of 3");
    press(vcx, "match-word");
    assert_eq!(place(vcx), "1 of 2", "Run and run(1)");
    press(vcx, "match-case");
    assert_eq!(place(vcx), "1 of 1");
    // The other files are searched for the same.
    press(vcx, "find-all-files");
    assert_eq!(place(vcx), "1 of 2 in 2 files");
    press(vcx, "match-word");
    assert_eq!(place(vcx), "2 of 4 in 2 files", "still run(1)");

    // An expression, and one that is none.
    press(vcx, "match-expression");
    vcx.simulate_keystrokes("secondary-f");
    vcx.simulate_input("run\\(\\d");
    assert_eq!(place(vcx), "1 of 2 in 2 files");
    vcx.simulate_input("(");
    let error = "not a regular expression: unclosed group";
    assert_eq!(place(vcx), error);
    vcx.simulate_keystrokes("enter");
    let status = vcx.update(|_, cx| view.read(cx).status.clone());
    assert_eq!(status.as_deref(), Some(error));
}

#[gpui::test]
fn definitions_open_from_the_revision_of_the_row(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("b.rs"), "fn helper() {}\nfn main() { helper(); }\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "b"]);
    std::fs::write(
        d.join("b.rs"),
        "fn fresh() {}\nfn helper() {}\nfn main() { fresh(); }\n",
    )
    .unwrap();
    std::fs::write(d.join("c.rs"), "fn fresh() {}\n").unwrap();
    git(d, &["add", "c.rs"]);
    assert_eq!(run(cx, diff(d, "b.rs", None, None)), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let rows = cx.update(|cx| view.read(cx).diff.rows.clone());
    let removed = rows
        .iter()
        .position(|r| matches!(r, Row::Removed { .. }))
        .unwrap();
    let added = rows
        .iter()
        .position(|r| matches!(r, Row::Added { .. }))
        .unwrap();
    let base = cx.update(|cx| view.read(cx).base.clone());
    let definition = |cx: &mut TestAppContext, row, name: &str| {
        cx.update(|cx| view.update(cx, |v, cx| v.open_definition(row, name.into(), None, cx)));
        cx.run_until_parked();
        cx.update(|cx| {
            let ws = w.workspace.read(cx);
            let code = ws
                .tabs()
                .filter_map(|t| Some((t.id, t.view.code()?.read(cx))))
                .last()
                .map(|(id, c)| {
                    (
                        id,
                        c.rev.clone(),
                        c.location.path.clone(),
                        c.location.line,
                        c.choices.len(),
                    )
                });
            (code, view.read(cx).status.clone().unwrap_or_default())
        })
    };

    // The removed line is in the base revision.
    let (code, status) = definition(cx, removed, "main");
    assert_eq!(code, Some((2, Some(base.clone()), "b.rs".into(), 1, 0)));
    assert_eq!(
        status,
        format!("main: b.rs:2 in {} by name", &base[..base.len().min(7)])
    );

    // An added line is in the work tree; the shown file's definition comes first.
    let (code, status) = definition(cx, added, "fresh");
    assert_eq!(code, Some((3, None, "b.rs".into(), 0, 2)));
    assert_eq!(status, "fresh: 2 definitions in the work tree by name");

    let (_, status) = definition(cx, added, "nowhere");
    assert_eq!(status, "no definition of nowhere in the work tree");

    // A search a later one replaced opens nothing.
    let shown = |cx: &mut TestAppContext| cx.update(|cx| w.workspace.read(cx).shown());
    let before = shown(cx);
    cx.update(|cx| {
        view.update(cx, |v, cx| {
            v.open_definition(removed, "main".into(), None, cx);
            v.open_definition(added, "nowhere".into(), None, cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(shown(cx), before);
    let status = cx.update(|cx| view.read(cx).status.clone());
    assert_eq!(
        status.as_deref(),
        Some("no definition of nowhere in the work tree")
    );

    // F12 shows the cursor's line in a code view at the row's revision.
    let scroll = Command::Scroll {
        view: 1,
        lines: Some(Lines { start: 3, end: 3 }),
        path: None,
    };
    assert!(run(cx, scroll).is_ok());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.update(|window, cx| {
        w.workspace.update(cx, |ws, cx| {
            ws.focus_view(Some(1), None, window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    vcx.simulate_keystrokes("f12");
    let code = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let ws = w.workspace.read(cx);
            let code = ws.active_view().unwrap().code().unwrap().read(cx);
            (
                code.rev.clone(),
                code.location.path.clone(),
                code.location.line,
            )
        })
    };
    assert_eq!(code(vcx), (None, "b.rs".into(), 2));

    // With the caret on an identifier, F12 finds its definitions and shift-F12 its references,
    // in the row's revision. The added row is "fn fresh() {}".
    let at_caret = |vcx: &mut VisualTestContext, row, at, keys: &str| {
        vcx.update(|window, cx| {
            w.workspace.update(cx, |ws, cx| {
                ws.focus_view(Some(1), None, window, cx).unwrap();
            });
            view.update(cx, |v, cx| v.set_caret(row, at, window, cx));
        });
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
        vcx.update(|_, cx| view.read(cx).status.clone().unwrap_or_default())
    };
    assert_eq!(
        at_caret(vcx, added, 4, "f12"),
        "fresh: 2 definitions in the work tree by name (no language server)"
    );
    assert_eq!(
        at_caret(vcx, added, 0, "right right right f12"),
        "fresh: 2 definitions in the work tree by name (no language server)",
        "the caret moved by keys"
    );
    assert_eq!(
        at_caret(vcx, added, 9, "right right left shift-f12"),
        "no identifier at the caret"
    );
    assert_eq!(
        at_caret(vcx, added, 5, "shift-f12"),
        "fresh: 3 references in the work tree by name (no language server)"
    );
    let (choices, status) = vcx.update(|_, cx| {
        let ws = w.workspace.read(cx);
        let code = ws.active_view().unwrap().code().unwrap().read(cx);
        (code.choices.len(), code.status.clone())
    });
    let listed = "3 references to fresh by name (no language server)";
    assert_eq!((choices, status.as_str()), (3, listed));

    // Escape removes the caret, and F12 shows the line again.
    assert_eq!(
        at_caret(vcx, added, 4, "escape f12"),
        "fresh: 3 references in the work tree by name (no language server)",
        "no search ran"
    );
    assert_eq!(code(vcx), (None, "b.rs".into(), 0));

    vcx.update(|window, cx| {
        w.workspace.update(cx, |ws, cx| {
            ws.focus_view(Some(1), None, window, cx).unwrap();
        });
        view.update(cx, |v, cx| {
            v.show_file(Path::new("b.rs"), None, window, cx).unwrap();
            v.move_by(
                removed as isize - v.selected_rows().start as isize,
                window,
                cx,
            );
            v.open_in_code(cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(code(vcx), (Some(base), "b.rs".into(), 1));
    // Going to a line is no highlight, which is how an agent points at one.
    let marked = vcx.update(|_, cx| w.workspace.read(cx).listed_highlights(cx).len());
    assert_eq!(marked, 0);

    // The search everywhere key in a diff shows its line in a code view with the search open.
    vcx.update(|window, cx| {
        w.workspace.update(cx, |ws, cx| {
            ws.focus_view(Some(1), None, window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    vcx.simulate_keystrokes(&format!("{}-shift-f", detente_gui::SECONDARY));
    vcx.run_until_parked();
    let finding = vcx.update(|_, cx| {
        let ws = w.workspace.read(cx);
        ws.active_view().unwrap().code().unwrap().read(cx).finding
    });
    assert!(finding);

    // An answer that comes once the user went to another view opens nothing there.
    vcx.update(|window, cx| {
        w.workspace.update(cx, |ws, cx| {
            ws.focus_view(Some(1), None, window, cx).unwrap();
        });
        view.update(cx, |v, cx| {
            v.open_definition(added, "fresh".into(), None, cx)
        });
    });
    vcx.update(|window, cx| {
        w.workspace.update(cx, |ws, cx| {
            ws.focus_view(Some(2), None, window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    let (shown, status) = vcx.update(|_, cx| {
        let ws = w.workspace.read(cx);
        (ws.shown(), view.read(cx).status.clone().unwrap_or_default())
    });
    assert_eq!(shown, Some(2));
    assert_eq!(
        status,
        "fresh: 2 definitions in the work tree by name (not opened: the focus moved)"
    );
}

#[gpui::test]
fn the_next_result_is_shown_from_a_diff(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("b.rs"), "fn main() {}\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "b"]);
    std::fs::write(d.join("b.rs"), "fn fresh() {}\nfn main() { fresh(); }\n").unwrap();
    std::fs::write(d.join("c.rs"), "fn c() { fresh(); }\n").unwrap();
    assert_eq!(run(cx, diff(d, "b.rs", None, None)), opened(1));
    let settings = detente_core::settings::Settings::parse("vim = true").unwrap();
    cx.update(|cx| detente_gui::settings::set(settings, cx));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let to_diff = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            w.workspace.update(cx, |ws, cx| {
                ws.focus_view(Some(1), None, window, cx).unwrap();
            })
        });
        vcx.run_until_parked();
    };
    let shown = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let ws = w.workspace.read(cx);
            let code = ws.active_view()?.code()?.read(cx);
            let (at, said) = (&code.location, code.status.clone());
            Some((at.path.display().to_string(), at.line, said))
        })
    };
    let is = |path: &str, line, n| {
        let said = format!("{n} of 3 references to fresh by name (no language server)");
        Some((path.to_owned(), line, said))
    };

    to_diff(vcx);
    vcx.dispatch_action(detente_gui::NextResult);
    assert_eq!(shown(vcx), None, "nothing was listed");
    let said = vcx.update(|_, cx| w.workspace.read(cx).notice.clone());
    assert!(said.unwrap().starts_with("No results"));

    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.show_file(Path::new("b.rs"), None, window, cx).unwrap();
            let mut rows = v.diff.rows.iter();
            let fresh = rows.position(|r| matches!(r, Row::Added { new: 1 }));
            v.set_caret(fresh.unwrap(), 4, window, cx);
        });
    });
    vcx.simulate_keystrokes("shift-f12");
    vcx.run_until_parked();
    // The diff's file comes first, and is the one shown.
    to_diff(vcx);
    vcx.simulate_keystrokes("] q");
    assert_eq!(shown(vcx), is("b.rs", 1, 2));
    vcx.simulate_keystrokes("f4");
    assert_eq!(shown(vcx), is("c.rs", 0, 3));
    vcx.simulate_keystrokes("shift-f4");
    assert_eq!(shown(vcx), is("b.rs", 1, 2));
    vcx.simulate_keystrokes("[ q");
    assert_eq!(shown(vcx), is("b.rs", 0, 1));
}

#[gpui::test]
fn a_base_with_dots_is_where_the_branch_left_it(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(d, &["branch", "-M", "trunk"]);
    let head = std::fs::read_to_string(d.join(".git/refs/heads/trunk")).unwrap();
    git(d, &["checkout", "-q", "-f", "-b", "topic"]);
    git(d, &["checkout", "-q", "trunk"]);
    git(d, &["commit", "-q", "--allow-empty", "-m", "since"]);
    git(d, &["checkout", "-q", "topic"]);
    std::fs::write(d.join("a.rs"), "changed\n").unwrap();

    assert_eq!(run(cx, diff(d, "a.rs", Some("trunk..."), None)), opened(1));
    let w = window(cx);
    let base = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().read(cx).base.clone());
    assert_eq!(base, head.trim());
    assert_eq!(
        run(cx, diff(d, "a.rs", Some("nope..."), None)),
        Err("no revision nope".into())
    );
}

#[gpui::test]
fn diffs_from_the_last_review_snapshot(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(d, &["config", "user.name", "t"]);
    git(d, &["config", "user.email", "t@example.com"]);
    assert_eq!(
        run(cx, diff(d, "a.rs", Some("reviewed"), None)),
        Err("the work tree was not marked reviewed".into())
    );
    let mark = |cx: &mut TestAppContext| {
        run(
            cx,
            Command::MarkReviewed {
                repo: d.to_path_buf(),
            },
        )
    };
    let Ok(Outcome::Snapshot {
        commit: first,
        previous: None,
    }) = mark(cx)
    else {
        panic!("no snapshot");
    };

    // Only what changed since shows: the line added before the snapshot is context.
    std::fs::write(d.join("a.rs"), "one\nTWO\nthree\nfour\nfive\n").unwrap();
    assert_eq!(run(cx, diff(d, "a.rs", Some("reviewed"), None)), opened(1));
    let (_, rows, _) = shown(cx, 1);
    let changed: Vec<_> = rows
        .iter()
        .filter(|row| !matches!(row, Row::Same { .. }))
        .collect();
    assert_eq!(changed, [&Row::Added { new: 5 }]);
    let revs = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let ws = cx.global::<Instance>().windows[0].workspace.read(cx);
            let diff = ws.diff(1).unwrap().read(cx);
            (diff.revs(), diff.base.clone())
        })
    };
    let name = "last review..work tree".to_owned();
    assert_eq!(revs(cx), (name.clone(), first.clone()));

    let Ok(Outcome::Snapshot { commit, previous }) = mark(cx) else {
        panic!("no snapshot");
    };
    assert_ne!(commit, first);
    assert_eq!(previous, Some(first));
    let nothing = |within: &str| format!("nothing changed{within} since the last review");
    assert_eq!(
        run(cx, diff(d, "a.rs", Some("reviewed"), None)),
        Err(nothing(" in a.rs"))
    );

    // The diff open since before starts over from the new snapshot.
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.executor().advance_clock(Duration::from_secs(5));
    vcx.run_until_parked();
    assert_eq!(revs(vcx), (name, commit.clone()));
    assert!(vcx.debug_bounds("nothing-changed").is_some());

    // The window's action records a snapshot of the shown view's repository and lists it.
    // An untracked file is in it, so only its later changes show.
    std::fs::write(d.join("a.rs"), "one\nTWO\nthree\nfour\nfive\nsix\n").unwrap();
    std::fs::write(d.join("new.rs"), "fn new() {}\n").unwrap();
    vcx.executor().advance_clock(Duration::from_secs(5));
    vcx.run_until_parked();
    assert_eq!(shown(vcx, 1).1.last(), Some(&Row::Added { new: 6 }));
    vcx.dispatch_action(detente_gui::MarkReviewed);
    let said = vcx.update(|_, cx| w.workspace.read(cx).notice.clone().unwrap());
    assert!(said.starts_with("Marked the work tree reviewed."), "{said}");
    assert!(vcx.update(|_, cx| w.workspace.read(cx).notice_is_good()));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("nothing-changed").is_some(), "at once");
    let marked = detente_core::git::Repo::discover(d)
        .unwrap()
        .last_reviewed()
        .unwrap();
    assert_ne!(marked, commit);
    let listed = vcx.update(|_, cx| {
        let entry = w.workspace.read(cx).activity.last().unwrap();
        (entry.owner, entry.summary())
    });
    let own = detente_core::command::Owner::User;
    assert_eq!(listed, (own, format!("mark reviewed {}", &marked[..7])));
    assert_eq!(
        run(cx, diff(d, "new.rs", Some("reviewed"), None)),
        Err(nothing(" in new.rs"))
    );
    std::fs::write(d.join("new.rs"), "fn new() {}\nfn more() {}\n").unwrap();
    let Ok(Outcome::Opened { view, .. }) = run(cx, diff(d, "new.rs", Some("reviewed"), None))
    else {
        panic!("no diff");
    };
    assert_eq!(
        shown(cx, view).1,
        [Row::Same { old: 1, new: 1 }, Row::Added { new: 2 }]
    );

    // The window's actions diff the shown repository's work tree from the snapshot or `HEAD`.
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let listed = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let ws = w.workspace.read(cx);
            let diff = ws.diff(ws.shown().unwrap()).unwrap().read(cx);
            let files: Vec<_> = diff.files.iter().map(|f| f.path.clone()).collect();
            (ws.activity.last().unwrap().summary(), files)
        })
    };
    vcx.dispatch_action(detente_gui::ChangesSinceReviewed);
    vcx.run_until_parked();
    assert_eq!(
        listed(vcx),
        (
            format!("diff {}..work tree", &marked[..7]),
            vec![std::path::PathBuf::from("new.rs")]
        )
    );
    vcx.dispatch_action(detente_gui::ShowChanges);
    vcx.run_until_parked();
    assert_eq!(
        listed(vcx),
        (
            "diff HEAD..work tree".into(),
            vec!["a.rs".into(), "new.rs".into()]
        )
    );

    // Nothing changed since the snapshot: the bar says so.
    vcx.dispatch_action(detente_gui::MarkReviewed);
    vcx.run_until_parked();
    vcx.dispatch_action(detente_gui::ChangesSinceReviewed);
    vcx.run_until_parked();
    let notice = vcx.update(|_, cx| w.workspace.read(cx).notice.clone());
    assert_eq!(notice, Some(nothing("")));
    assert!(!vcx.update(|_, cx| w.workspace.read(cx).notice_is_good()));
}

#[gpui::test]
fn a_list_git_fills_opens_at_once_and_takes_what_is_typed(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(d, &["branch", "old", "HEAD~1"]);
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let open = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            w.workspace.update(cx, |ws, cx| {
                ws.compare_with(window, cx);
                // There is nothing to choose yet, so enter leaves it open.
                ws.palette_run(None, window, cx);
                let palette = ws.palette.as_ref().expect("open while it is read");
                assert!(palette.is_reading() && palette.entries.is_empty());
            });
            window.draw(cx).clear(cx);
        });
        assert!(vcx.debug_bounds("palette-reading").is_some());
    };
    open(vcx);
    vcx.simulate_input("old");
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let palette = w.workspace.read(cx).palette.as_ref().unwrap();
        assert!(!palette.is_reading());
        let shown = palette.shown.iter().map(|&at| &palette.entries[at].title);
        assert_eq!(shown.collect::<Vec<_>>(), ["old"]);
    });

    // Closed before it is read, it does not open again.
    open(vcx);
    vcx.update(|window, cx| {
        w.workspace
            .update(cx, |ws, cx| ws.palette_close(window, cx))
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| assert!(w.workspace.read(cx).palette.is_none()));
}

#[gpui::test]
fn a_narrow_diff_keeps_its_files_name_and_buttons_in_view(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    assert_eq!(run(cx, diff(dir.path(), "", None, None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let mut shown = |width: f32| {
        vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(700.)));
        vcx.run_until_parked();
        let name = vcx.debug_bounds("breadcrumb-file").unwrap();
        let viewed = vcx.debug_bounds("file-viewed").unwrap();
        assert!(name.size.width > gpui::px(20.), "{name:?} at {width}");
        assert!(viewed.right() <= gpui::px(width), "{viewed:?} at {width}");
        (viewed.size.width, vcx.debug_bounds("revs").is_some())
    };
    let (wide, narrow, least) = (shown(1400.), shown(900.), shown(660.));
    assert!(narrow.0 < wide.0, "an icon in place of the words");
    assert_eq!((wide.1, narrow.1, least.1), (true, true, false));
    assert_eq!(shown(1400.), wide);
}

#[gpui::test]
fn revisions_that_lead_nowhere_are_not_drawn_as_a_button(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    git(dir.path(), &["commit", "-qam", "three"]);
    // No commit of the older one is not in the newer one, to go through.
    let command = diff(dir.path(), "", Some("HEAD"), Some("HEAD~2"));
    assert_eq!(run(cx, command), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(700.)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("revs").is_some());
    assert!(vcx.debug_bounds("pressed-chip").is_none());
}

#[gpui::test]
fn a_narrow_diff_says_only_whole_words_in_its_status_bar(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    assert_eq!(run(cx, diff(dir.path(), "", None, None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.update(|_, cx| {
        let shown = w.workspace.read(cx).diff(1).unwrap().clone();
        shown.update(cx, |diff, cx| {
            diff.status = Some("the work tree changed; reloaded".into());
            cx.notify();
        });
    });
    // The room the message takes, all of it in its place.
    let mut said = |width: f32| {
        vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(700.)));
        vcx.run_until_parked();
        let said = vcx.debug_bounds("diff-status").unwrap();
        let position = vcx.debug_bounds("diff-position").unwrap();
        assert!(said.right() <= position.left(), "{said:?} at {width}");
        assert!(said.size.height < gpui::px(24.), "one line at {width}");
        assert!(
            position.right() <= gpui::px(width),
            "{position:?} at {width}"
        );
        assert!(position.size.height < gpui::px(30.), "one line at {width}");
        said.size.width
    };
    let whole = said(1400.);
    assert!(said(620.) < whole);
}

#[gpui::test]
fn compare_with_lists_branches_and_commits_and_diffs_from_the_merge_base(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(d, &["branch", "old", "HEAD~1"]);
    git(d, &["checkout", "-q", "-b", "aside"]);
    git(d, &["branch", "-f", "master", "HEAD~1"]);
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.dispatch_action(detente_gui::MarkReviewed);
    vcx.run_until_parked();
    // The revisions in the diff's header lead to it, drawn as what is pressed.
    let revs = vcx.debug_bounds("revs").unwrap().center();
    let pressed = vcx.debug_bounds("pressed-chip").unwrap();
    assert!(pressed.contains(&revs), "{pressed:?}");
    vcx.simulate_click(revs, gpui::Modifiers::none());
    vcx.run_until_parked();
    let titles = vcx.update(|_, cx| {
        let palette = w.workspace.read(cx).palette.as_ref().unwrap();
        let first = palette.entries.iter().take(3).map(|e| {
            let doc = e.doc.clone().unwrap();
            (e.title.clone(), doc, e.keys.is_some())
        });
        let first: Vec<_> = first.collect();
        assert_eq!(first[0].0, "Last commit");
        assert!(first[0].2, "the one shown");
        let review = ("Last review".to_owned(), "just now".to_owned(), false);
        assert_eq!(first[1], review);
        let titles: Vec<String> = palette.entries.iter().map(|e| e.title.clone()).collect();
        titles
    });
    let head = detente_core::git::Repo::discover(d)
        .unwrap()
        .commit("HEAD")
        .unwrap()
        .hash;
    assert!(titles.contains(&"old".to_owned()), "{titles:?}");
    // The default branch is before the one committed to last.
    let place = |name: &str| titles.iter().position(|title| title == name);
    assert!(place("master") < place("aside"), "{titles:?}");
    assert!(titles.contains(&format!("{head} two")), "{titles:?}");

    // Choosing the branch diffs the work tree from where it and HEAD meet: the commit before.
    let old = titles.iter().position(|t| t == "old").unwrap();
    vcx.update(|window, cx| {
        w.workspace.update(cx, |ws, cx| {
            let palette = ws.palette.as_mut().unwrap();
            palette.shown = vec![old];
            ws.palette_run(Some(0), window, cx);
        })
    });
    vcx.run_until_parked();
    let (summary, text) = vcx.update(|_, cx| {
        let ws = w.workspace.read(cx);
        let diff = ws.diff(ws.shown().unwrap()).unwrap().read(cx);
        (
            ws.activity.last().unwrap().summary(),
            diff.diff.text.clone(),
        )
    });
    assert_eq!(summary, "diff old...work tree");
    assert_eq!(text, "one\ntwo\nTWO\nthree\nfour");
}

#[gpui::test]
fn the_gutter_selects_rows_and_comments_on_them(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    // Rows: one, -two, +TWO, three, +four.
    let opens = diff(dir.path(), "a.rs", Some("HEAD~1"), None);
    assert_eq!(run(cx, opens), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let none = gpui::Modifiers::none();
    let left = gpui::MouseButton::Left;
    let at = |vcx: &mut VisualTestContext, name: &'static str, x: f32| {
        let bounds = vcx.debug_bounds(name).unwrap();
        gpui::point(bounds.left() + gpui::px(x), bounds.center().y)
    };
    let drag = |vcx: &mut VisualTestContext, from, to| {
        vcx.simulate_mouse_down(from, left, none);
        vcx.simulate_mouse_move(to, Some(left), none);
        vcx.simulate_mouse_up(to, left, none);
    };
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let v = view.read(cx);
            (
                v.selected_rows(),
                v.columns().is_some(),
                v.drafting.clone(),
                v.selected_text(),
            )
        })
    };

    // A click on a row's number selects the row, and a drag over numbers the rows between.
    let number = at(vcx, "row-2", 20.);
    vcx.simulate_click(number, none);
    assert_eq!(state(vcx), (2..3, false, None, "TWO\n".into()));
    let (from, to) = (at(vcx, "row-3", 20.), at(vcx, "row-1", 20.));
    drag(vcx, from, to);
    assert_eq!(state(vcx), (1..4, false, None, "two\nTWO\nthree\n".into()));

    // The button of a row in the selection comments on all of it, of another row on that one.
    let click = |vcx: &mut VisualTestContext, name| {
        let button = vcx.debug_bounds(name).unwrap().center();
        vcx.simulate_mouse_move(button, None, none);
        vcx.simulate_click(button, none);
        vcx.run_until_parked();
    };
    click(vcx, "comment-row-3");
    let (rows, _, drafting, _) = state(vcx);
    assert_eq!((rows, drafting), (1..4, Some(1..4)));
    vcx.update(|window, cx| view.update(cx, |v, cx| v.close_draft(window, cx)));
    vcx.run_until_parked();
    click(vcx, "comment-row-4");
    let (rows, _, drafting, _) = state(vcx);
    assert_eq!((rows, drafting), (4..5, Some(4..5)));
    vcx.update(|window, cx| view.update(cx, |v, cx| v.close_draft(window, cx)));
    vcx.run_until_parked();

    // Over the text, a drag selects text, and the button comments on the rows it touches.
    let (from, to) = (at(vcx, "row-2", 125.), at(vcx, "row-3", 130.));
    drag(vcx, from, to);
    let (rows, text, _, _) = state(vcx);
    assert_eq!((rows, text), (2..4, true));
    click(vcx, "comment-row-3");
    assert_eq!(state(vcx).2, Some(2..4));
    vcx.update(|window, cx| view.update(cx, |v, cx| v.close_draft(window, cx)));

    // Side by side, each side has its own numbers and buttons.
    vcx.update(|window, cx| view.update(cx, |v, cx| v.toggle_split(window, cx)));
    vcx.run_until_parked();
    let number = at(vcx, "left-1", 40.);
    vcx.simulate_click(number, none);
    assert_eq!(state(vcx), (1..2, false, None, "two\n".into()));
    click(vcx, "comment-left-1");
    assert_eq!(state(vcx).2, Some(1..2));
}

#[gpui::test]
fn a_wrapped_line_goes_on_set_in_from_its_indent(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let words = "word ".repeat(80);
    let line = format!("\t\t{}", words.trim_end());
    std::fs::write(dir.path().join("a.rs"), format!("{line}\nabcdefgh\n")).unwrap();
    assert_eq!(run(cx, diff(dir.path(), "a.rs", None, None)), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let row = |vcx: &mut VisualTestContext, start: &str| {
        view.read_with(vcx, |v, _| {
            let text = |r: &std::ops::Range<usize>| v.diff.text[r.clone()].to_owned();
            v.diff
                .spans
                .iter()
                .position(|r| text(r).starts_with(start))
                .unwrap()
        })
    };
    let (long, short) = (row(vcx, "\t\tword"), row(vcx, "abcd"));
    let bounds = |vcx: &mut VisualTestContext, name: &str, row: usize| {
        let name: &'static str = Box::leak(format!("{name}-{row}").into_boxed_str());
        vcx.debug_bounds(name).unwrap()
    };
    let caret = |vcx: &mut VisualTestContext, at| {
        vcx.simulate_click(at, gpui::Modifiers::none());
        view.read_with(vcx, |v, _| v.caret().map(|(_, at)| at))
    };
    for name in ["row", "right"] {
        let (of, one) = (bounds(vcx, name, long), bounds(vcx, name, short));
        let height = one.size.height;
        assert!(of.size.height > height * 1.5, "{name}: it wraps");
        // Where each character of the short line is.
        let (mut x, mut starts) = (one.left(), vec![]);
        while starts.len() < 8 {
            x += gpui::px(1.);
            assert!(x < one.right(), "{name}: {starts:?}");
            if caret(vcx, gpui::point(x, one.center().y)) == Some(starts.len()) {
                starts.push(x);
            }
        }
        let (left, wide) = (starts[1] - (starts[2] - starts[1]), starts[2] - starts[1]);
        let at = |column: f32, down: f32| {
            gpui::point(
                left + wide * (column + 0.5),
                of.top() + height * (down + 0.5),
            )
        };
        // Eight columns of indent, a tab each four.
        assert_eq!(caret(vcx, at(1., 0.)), Some(0), "{name}: the first tab");
        assert_eq!(caret(vcx, at(6., 0.)), Some(1), "{name}: the second");
        assert_eq!(caret(vcx, at(8., 0.)), Some(2), "{name}: the first word");
        // The second line starts under it, and nothing is before it there.
        let second = caret(vcx, at(8., 1.)).unwrap();
        assert!(
            second > 10 && line[second..].starts_with("word"),
            "{second}"
        );
        assert_eq!(caret(vcx, at(9., 1.)), Some(second + 1), "{name}");
        assert_eq!(caret(vcx, at(2., 1.)), Some(second), "{name}: beside it");
        vcx.update(|window, cx| view.update(cx, |v, cx| v.toggle_split(window, cx)));
        vcx.run_until_parked();
    }
}

// On macOS the menu is the system's, which needs a real window.
#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn a_right_click_is_for_the_selection_or_the_row_under_it(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    // Rows: one, -two, +TWO, three, +four.
    let opens = diff(dir.path(), "a.rs", Some("HEAD~1"), None);
    assert_eq!(run(cx, opens), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let none = gpui::Modifiers::none();
    // Right-clicks a row `x` from its left: the selected rows and the menu's labels after.
    let menu = |vcx: &mut VisualTestContext, name: &'static str, x: f32| {
        let bounds = vcx.debug_bounds(name).unwrap();
        let at = gpui::point(bounds.left() + gpui::px(x), bounds.center().y);
        vcx.simulate_mouse_down(at, gpui::MouseButton::Right, none);
        vcx.simulate_mouse_up(at, gpui::MouseButton::Right, none);
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let v = view.read(cx);
            let labels = v.menu_items().into_iter().flatten().map(|(label, _)| label);
            (v.selected_rows(), labels.collect::<Vec<_>>())
        })
    };
    let (line, name) = (
        ["Comment for the Agent", "Copy"],
        ["Go to Definition", "Peek Definition", "Find References"],
    );
    let open = [
        // The file is one of Rust.
        "Run Test Here",
        "Open in Code View",
        "Pull Request of Line",
        "Open in Your Editor",
        "Open in GitHub",
        "Copy GitHub Link",
    ];
    // On a changed row too.
    let read = &["Mark Change Read or Unread"][..];
    let without: Vec<_> = [&line, read, &open].concat();
    let with: Vec<_> = [&line, read, &name, &open].concat();
    // A removed line is in no test.
    let removed: Vec<_> = [&line, read, &name, &open[1..]].concat();
    let same: Vec<_> = [&line[..], &name, &open].concat();
    assert_eq!(menu(vcx, "row-3", 125.), (3..4, same), "on a name");
    assert_eq!(
        menu(vcx, "row-2", 20.),
        (2..3, without.clone()),
        "the gutter"
    );

    // In the selection it stays; outside it goes.
    vcx.update(|window, cx| view.update(cx, |v, cx| v.extend_by(2, window, cx)));
    vcx.run_until_parked();
    assert_eq!(
        menu(vcx, "row-3", 125.),
        (2..5, without),
        "not the cursor's"
    );
    assert_eq!(menu(vcx, "row-1", 125.), (1..2, removed));

    vcx.update(|window, cx| view.update(cx, |v, cx| v.toggle_split(window, cx)));
    vcx.run_until_parked();
    assert_eq!(menu(vcx, "right-2", 80.), (2..3, with));
    // Picked from the menu, the item opens the line in a code view.
    vcx.simulate_keystrokes("down down down down down down down down enter");
    vcx.run_until_parked();
    let shown = vcx.update(|_, cx| {
        let code = w.workspace.read(cx).active_view().unwrap().code().cloned();
        code.map(|code| code.read(cx).title())
    });
    assert!(shown.is_some_and(|title| title.contains("a.rs")));
}

#[gpui::test]
fn comments_on_a_local_diff_go_to_the_agent(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    assert_eq!(run(cx, diff(d, "a.rs", None, None)), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    // The cursor is on the first change: "four", added as line 4.
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.open_draft(window, cx).unwrap();
            assert!(v.drafting.is_some(), "the box opens on a local diff");
            v.set_draft_text("why four?", window, cx);
            v.post_draft(false, window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    let (drafting, notes, shown) = vcx.update(|_, cx| {
        let v = view.read(cx);
        let shown = v.items.iter().any(|i| matches!(i, Item::ForAgent(_)));
        (v.drafting.clone(), v.for_agent.clone(), shown)
    });
    assert_eq!(drafting, None, "the box closes");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].new, Some(Lines { start: 4, end: 4 }));
    assert!(shown, "it shows under its line");

    let request = Request {
        id: 2,
        target: Target::Window(1),
        session: None,
        named: false,
        command: Command::GetMessages,
    };
    let messages = match vcx.update(|_, cx| detente_gui::instance::execute(request, cx)) {
        Ok(Outcome::Messages { messages, .. }) => messages,
        other => panic!("{other:?}"),
    };
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].note, "why four?");
    let selection = messages[0].selection.as_ref().unwrap();
    assert_eq!(selection.view.path, Path::new("a.rs"));
    assert_eq!(selection.lines, Lines { start: 4, end: 4 });
    assert_eq!(selection.text, "four\n");
    let notes = vcx.update(|_, cx| view.read(cx).for_agent.len());
    assert_eq!(notes, 0, "read, it stops showing");

    // One taken back before it is read stops showing too.
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.open_draft(window, cx).unwrap();
            v.set_draft_text("never mind", window, cx);
            v.post_draft(false, window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    // It goes along with its line as the file changes.
    let at = |vcx: &mut VisualTestContext| vcx.update(|_, cx| view.read(cx).for_agent[0].new);
    let was = at(vcx).unwrap();
    let text = std::fs::read_to_string(d.join("a.rs")).unwrap();
    std::fs::write(d.join("a.rs"), format!("zero\n{text}")).unwrap();
    vcx.update(|window, cx| view.update(cx, |v, cx| v.check_work_tree(window, cx)));
    vcx.run_until_parked();
    let (start, end) = (was.start + 1, was.end + 1);
    assert_eq!(at(vcx), Some(Lines { start, end }));
    let ws = w.workspace.clone();
    let taken = vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.remove_message(0, "never mind", cx)));
    assert_eq!(taken.map(|m| m.note), Ok("never mind".into()));
    let notes = vcx.update(|_, cx| view.read(cx).for_agent.len());
    assert_eq!(notes, 0);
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
    assert_eq!(
        run(cx, diff(d, "gone.rs", None, None)),
        Err("nothing changed from HEAD to the work tree in gone.rs".into())
    );

    // Highlights are on lines of the new version of the shown file.
    let highlight = |start, end| Command::Highlight {
        view: 1,
        lines: Lines { start, end },
        columns: None,
        style: Style::Focus,
        path: None,
    };
    assert_eq!(
        run(cx, highlight(1, 2)),
        Err("lines 1-2 are not in the new version of new.rs, which has 1 line".into())
    );
    assert_eq!(
        run(cx, highlight(1, 1)),
        Ok(Outcome::Highlighted {
            highlight: 1,
            path: Some("new.rs".into())
        })
    );
    assert_eq!(
        run(
            cx,
            Command::Annotate {
                view: 1,
                lines: Lines { start: 1, end: 1 },
                note: "why".into(),
                style: None,
                path: None,
            }
        ),
        Ok(Outcome::Highlighted {
            highlight: 2,
            path: Some("new.rs".into())
        })
    );
    let ws = window(cx).workspace;
    let listed = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            ws.read(cx)
                .listed_highlights(cx)
                .into_iter()
                .map(|h| (h.view, h.id, h.path, h.style, h.note))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        listed(cx),
        [
            (1, 1, "new.rs".into(), Style::Focus, None),
            (1, 2, "new.rs".into(), Style::Info, Some("why".into())),
        ]
    );
    // The last on a line is the one labeled in the gutter.
    let badges = cx.update(|cx| ws.read(cx).diff(1).unwrap().read(cx).badges(cx));
    assert_eq!(badges, [(0, "2".into())]);
    let clear = |view, highlight| Command::Clear {
        view,
        highlight,
        owner: None,
    };
    assert_eq!(
        run(cx, clear(Some(1), Some(1))),
        Ok(Outcome::Cleared { count: 1 })
    );
    assert_eq!(listed(cx).len(), 1);
    let notes = cx.update(|cx| {
        let diff = ws.read(cx).diff(1).unwrap().read(cx);
        let notes = diff.notes();
        notes
            .iter()
            .map(|m| (m.id, m.lines.start, m.note.clone()))
            .collect::<Vec<_>>()
    });
    assert_eq!(
        notes,
        [(2, 1, Some("why".into()))],
        "the shown file's annotations are listed in the view"
    );
    let items = |cx: &mut TestAppContext| {
        cx.update(|cx| ws.read(cx).diff(1).unwrap().read(cx).items.clone())
    };
    assert_eq!(
        items(cx),
        [Item::Row(0), Item::Notes(vec![2])],
        "a note is drawn below the row of its last line"
    );
    assert_eq!(
        run(cx, clear(None, None)),
        Ok(Outcome::Cleared { count: 1 }),
        "clearing the window clears diffs too"
    );
    assert_eq!(listed(cx), []);
    assert_eq!(items(cx), [Item::Row(0)]);

    // With columns, a highlight marks characters of the line rather than the line.
    let columns = |start, end| Command::Highlight {
        view: 1,
        lines: Lines { start: 1, end: 1 },
        columns: Some(detente_core::command::Columns { start, end }),
        style: Style::Warning,
        path: None,
    };
    assert_eq!(
        run(cx, columns(4, 4)),
        Err("columns 4-4 are not a range of characters in lines 1-1".into())
    );
    assert_eq!(
        run(cx, columns(4, 7)),
        Ok(Outcome::Highlighted {
            highlight: 3,
            path: Some("new.rs".into())
        })
    );
    assert_eq!(
        run(cx, columns(10, 99)),
        Ok(Outcome::Highlighted {
            highlight: 4,
            path: Some("new.rs".into())
        }),
        "columns past the line's end stop there"
    );
    let marked = cx.update(|cx| {
        let ws = ws.read(cx);
        let columns: Vec<_> = ws.listed_highlights(cx).iter().map(|h| h.columns).collect();
        (ws.diff(1).unwrap().read(cx).marked_columns(0), columns)
    });
    let at = |start, end| Some(detente_core::command::Columns { start, end });
    assert_eq!(
        marked,
        (
            vec![(3..6, Style::Warning), (9..11, Style::Warning)],
            vec![at(4, 7), at(10, 99)]
        ),
        "the function's name and its braces"
    );
    run(cx, clear(None, None)).unwrap();
    let scroll = |line| Command::Scroll {
        view: 1,
        lines: Some(Lines {
            start: line,
            end: line,
        }),
        path: None,
    };
    assert!(run(cx, scroll(1)).is_ok());
    assert_eq!(
        run(cx, scroll(2)),
        Err("line 2 is not in the new version of new.rs".into())
    );
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    VisualTestContext::from_window(w.handle, cx).run_until_parked();
    let Ok(Outcome::Visible { panes, .. }) = run(cx, Command::GetVisible) else {
        panic!("visible");
    };
    assert_eq!(panes[0].lines, Some(Lines { start: 1, end: 1 }));
    let Ok(Outcome::Layout { views, .. }) = run(cx, Command::Close { view: 1 }) else {
        panic!("not closed");
    };
    assert!(views.is_empty());
}

#[test]
fn filter_words_match_paths_extensions_and_exclusions() {
    use detente_gui::diff::filter_matches;
    let m = |f: &str, p: &str| filter_matches(f, Path::new(p), &["@octo/Web".into()]);
    assert!(m("", "a.rs"));
    assert!(m("SRC/", "src/a.rs"));
    assert!(m("*.rs", "src/a.rs"));
    assert!(!m("*.rs", "a.rs.orig"), "extension at the end");
    assert!(!m("*.rs src", "a.rs"), "every word");
    assert!(!m("!test", "tests/a.rs"));
    assert!(m("!*.lock", "a.rs"));
    assert!(m("! *.rs", "a.rs"), "a bare ! is ignored");
    assert!(m("*", "a.rs"), "a bare * matches all");
    assert!(m("@web a.rs", "a.rs"), "one of its owners");
    assert!(m("@types", "node_modules/@types/a.ts"), "or the path");
    assert!(!m("@bob", "a.rs") && !m("!@octo/web", "a.rs"));
    assert!(!m("web", "a.rs"), "an owner is asked for with an @");
}

#[gpui::test]
fn files_are_listed_by_their_code_owners(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::create_dir(d.join("web")).unwrap();
    std::fs::write(d.join("web/a.ts"), "a\n").unwrap();
    std::fs::write(d.join("web/b.ts"), "b\n").unwrap();
    std::fs::write(d.join("CODEOWNERS"), "web/ @octo/web\nweb/b.ts @ann\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "owners"]);
    std::fs::write(d.join("web/a.ts"), "a\na\n").unwrap();
    std::fs::write(d.join("web/b.ts"), "b\nb\n").unwrap();
    // GitHub goes by the file at the base, not by a change of it.
    std::fs::write(d.join("CODEOWNERS"), "* @bob\n").unwrap();

    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let listed = |vcx: &mut VisualTestContext, filter: &str| {
        vcx.update(|window, cx| view.update(cx, |d, cx| d.set_filter(filter, window, cx)));
        vcx.update(|_, cx| {
            let view = view.read(cx);
            let path = |i: usize| view.files[i].path.display().to_string();
            view.listed(cx).into_iter().map(path).collect::<Vec<_>>()
        })
    };
    assert_eq!(listed(vcx, "@web"), ["web/a.ts"]);
    assert_eq!(listed(vcx, "@ANN"), ["web/b.ts"]);
    assert_eq!(listed(vcx, "!@"), ["CODEOWNERS"], "without an owner");
    assert_eq!(listed(vcx, "@bob"), [] as [&str; 0]);

    // A file that changes later has its owner too.
    std::fs::write(d.join("web/c.ts"), "c\n").unwrap();
    let check = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| view.update(cx, |d, cx| d.check_work_tree(window, cx)));
        vcx.run_until_parked();
    };
    check(vcx);
    assert_eq!(listed(vcx, "@web"), ["web/a.ts", "web/c.ts"]);

    // The owners are those at another commit once one is made, or another branch checked out,
    // which leaves the changes as they are.
    git(d, &["commit", "-qm", "bob", "CODEOWNERS"]);
    check(vcx);
    let all = ["web/a.ts", "web/b.ts", "web/c.ts"];
    assert_eq!(listed(vcx, "@bob"), all);
    git(d, &["checkout", "-q", "-b", "before", "HEAD~1"]);
    check(vcx);
    assert_eq!(listed(vcx, ""), all);
    assert_eq!(listed(vcx, "@bob"), [] as [&str; 0]);
    assert_eq!(listed(vcx, "@web"), ["web/a.ts", "web/c.ts"]);
}

/// The view of a diff of `d`'s work tree with every file in one scroll.
fn all_files<'a>(
    d: &Path,
    cx: &'a mut TestAppContext,
) -> (
    gpui::Entity<detente_gui::diff::DiffView>,
    &'a mut VisualTestContext,
) {
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    vcx.simulate_keystrokes("alt-a");
    vcx.run_until_parked();
    assert!(vcx.update(|_, cx| view.read(cx).all_files()));
    (view, vcx)
}

/// A third of the way along the item `name` drawn.
fn within(vcx: &mut VisualTestContext, name: &'static str) -> gpui::Point<gpui::Pixels> {
    let bounds = vcx.debug_bounds(name).expect(name);
    gpui::point(bounds.left() + bounds.size.width / 3., bounds.center().y)
}

fn wheel(vcx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>, by: f32) {
    vcx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(by))),
        ..Default::default()
    });
    vcx.run_until_parked();
}

#[gpui::test]
fn every_file_of_a_diff_shows_in_one_scroll(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("b.rs"), "five\nsix\n").unwrap();
    std::fs::write(d.join("c.rs"), "seven\n").unwrap();
    std::fs::write(d.join("d.min.js"), "gen\n").unwrap();
    std::fs::write(d.join("e.bin"), b"\0\x01").unwrap();
    let (view, vcx) = all_files(d, cx);
    let at = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let view = view.read(cx);
            (
                view.path().to_str().unwrap().to_owned(),
                view.selected_rows().start,
            )
        })
    };
    let is = |path: &str, row: usize| (path.to_owned(), row);
    let none = gpui::Modifiers::none();

    // Each file has a header and its rows (a.rs: one, TWO, three, +four), or a card.
    assert_eq!(at(vcx), is("a.rs", 3));
    for name in [
        "file-header-0",
        "file-0-item-4",
        "file-header-1",
        "file-1-item-2",
        "file-header-2",
        "file-2-item-1",
        "file-header-3",
        "file-3-item-1",
        "file-header-4",
        "file-4-item-1",
    ] {
        assert!(vcx.debug_bounds(name).is_some(), "{name}");
    }
    assert!(vcx.debug_bounds("file-1-item-3").is_none());
    assert!(vcx.debug_bounds("file-4-item-2").is_none());

    // A press in another file's row goes there, and a drag selects there.
    let row = within(vcx, "file-1-item-2");
    vcx.simulate_click(row, none);
    assert_eq!(at(vcx), is("b.rs", 1));
    let number = |vcx: &mut VisualTestContext, name| {
        let bounds = vcx.debug_bounds(name).expect(name);
        gpui::point(bounds.left() + gpui::px(20.), bounds.center().y)
    };
    let (from, to) = (number(vcx, "file-1-item-1"), number(vcx, "file-1-item-2"));
    let left = gpui::MouseButton::Left;
    vcx.simulate_mouse_down(from, left, none);
    vcx.simulate_mouse_move(to, Some(left), none);
    // Over another file's row the selection stays as it is.
    let other = number(vcx, "file-2-item-1");
    vcx.simulate_mouse_move(other, Some(left), none);
    vcx.simulate_mouse_up(other, left, none);
    let text = vcx.update(|_, cx| view.read(cx).selected_text());
    assert_eq!(text, "five\nsix\n");
    assert_eq!(at(vcx).0, "b.rs");

    // Down past the file's end goes on into the next, and up back into the last.
    vcx.simulate_click(row, none);
    vcx.simulate_keystrokes("down");
    assert_eq!(at(vcx), is("c.rs", 0));
    vcx.simulate_keystrokes("up");
    assert_eq!(at(vcx).0, "b.rs");
    vcx.simulate_keystrokes("f8");
    assert_eq!(at(vcx), is("c.rs", 0));

    // A generated file's diff shows once asked for, among the others.
    let show = vcx.debug_bounds("show-folded").expect("Show diff").center();
    vcx.simulate_click(show, none);
    assert_eq!(at(vcx).0, "d.min.js");
    assert!(vcx.debug_bounds("show-folded").is_none());
    assert!(vcx.debug_bounds("file-3-item-1").is_some());

    // A header goes to its file.
    vcx.update(|window, cx| view.update(cx, |v, cx| v.select_later(0, false, window, cx)));
    vcx.run_until_parked();
    let header = within(vcx, "file-header-1");
    vcx.simulate_click(header, none);
    assert_eq!(at(vcx), is("b.rs", 0));
    vcx.update(|window, cx| view.update(cx, |v, cx| v.select_later(0, false, window, cx)));
    assert_eq!(at(vcx), is("a.rs", 3));

    // A file edited on disk is read again, shown or not.
    std::fs::write(d.join("b.rs"), "five\nsix\nsix and a half\n").unwrap();
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("file-1-item-3").is_some());
    assert_eq!(at(vcx), is("a.rs", 3));

    // A binary file an agent asks for a line of stays a card.
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.show_file(Path::new("e.bin"), Some(0), window, cx)
        })
    })
    .unwrap();
    assert_eq!(at(vcx), is("e.bin", 0));
    vcx.update(|window, cx| view.update(cx, |v, cx| v.select_later(0, false, window, cx)));
    assert_eq!(at(vcx), is("a.rs", 3));

    // The filter leaves files out of the scroll too, but not the shown one.
    vcx.update(|window, cx| {
        let filter = view.read(cx).filter.clone();
        filter.update(cx, |input, cx| input.set_value("c.rs", window, cx));
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("file-header-1").is_none());
    assert!(vcx.debug_bounds("file-header-0").is_some());
    assert!(vcx.debug_bounds("file-2-item-1").is_some());

    // One file at a time again, the same one.
    vcx.update(|_, cx| view.update(cx, |v, cx| v.toggle_all_files(cx)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("file-header-0").is_none());
    assert!(vcx.debug_bounds("row-3").is_some());
    assert_eq!(at(vcx), is("a.rs", 3));
}

#[gpui::test]
fn text_is_found_across_the_files_in_one_scroll(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("b.rs"), "five\nfour\n").unwrap();
    let (view, vcx) = all_files(d, cx);
    vcx.update(|window, cx| view.update(cx, |view, cx| view.open_find(window, cx)));
    vcx.simulate_input("four");
    let at = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        // A search that takes another's place waits for more to be typed.
        vcx.executor().advance_clock(Duration::from_millis(200));
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let view = view.read(cx);
            (
                view.path().to_owned(),
                view.selected_rows().start,
                view.find_place(),
            )
        })
    };
    assert_eq!(at(vcx), ("a.rs".into(), 3, "1 of 2 in 2 files".into()));
    vcx.simulate_keystrokes("enter");
    assert_eq!(at(vcx), ("b.rs".into(), 1, "2 of 2 in 2 files".into()));
    vcx.simulate_keystrokes("enter");
    assert_eq!(at(vcx), ("a.rs".into(), 3, "1 of 2 in 2 files".into()));
}

#[gpui::test]
fn only_files_near_the_view_of_a_long_scroll_are_diffed(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let text: String = (0..40).map(|n| format!("line {n}\n")).collect();
    for n in 0..320 {
        std::fs::write(d.join(format!("f{n:03}.rs")), &text).unwrap();
    }
    let (view, vcx) = all_files(d, cx);
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let view = view.read(cx);
            let path = view.path().to_str().unwrap().to_owned();
            (path, view.files_kept(), view.files.len())
        })
    };
    let (path, kept, files) = state(vcx);
    assert_eq!((path.as_str(), files), ("a.rs", 321));
    assert!((1..10).contains(&kept), "{kept}");

    // The wheel takes the shown file along: the one at the top, whose header stays there.
    let over = within(vcx, "file-0-item-2");
    wheel(vcx, over, -400.);
    assert_eq!(state(vcx).0, "f000.rs");
    assert!(vcx.debug_bounds("top-header").is_some());
    for _ in 0..40 {
        wheel(vcx, over, -300.);
    }
    let path = state(vcx).0;
    assert!(path.as_str() > "f005.rs", "{path}");

    // Up from a file gone to far down are the ends of those before it.
    vcx.update(|window, cx| view.update(cx, |v, cx| v.select_later(200, false, window, cx)));
    vcx.run_until_parked();
    assert_eq!(state(vcx).0, "f199.rs");
    assert!(vcx.debug_bounds("file-200-item-1").is_some());
    wheel(vcx, over, 100.);
    assert_eq!(state(vcx).0, "f198.rs");
    assert!(vcx.debug_bounds("file-199-item-40").is_some());
    wheel(vcx, over, 100.);
    assert_eq!(state(vcx).0, "f198.rs");
}

#[gpui::test]
fn a_long_scroll_keeps_at_most_a_hundred_diffs(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    for n in 0..140 {
        std::fs::write(d.join(format!("f{n:03}.rs")), "one\n").unwrap();
    }
    let (view, vcx) = all_files(d, cx);
    for index in (0..141).step_by(10) {
        vcx.update(|window, cx| {
            view.update(cx, |v, cx| v.select_later(index, false, window, cx));
        });
        vcx.run_until_parked();
    }
    let (path, kept) = vcx.update(|_, cx| {
        let view = view.read(cx);
        (view.path().to_owned(), view.files_kept())
    });
    assert_eq!(path, Path::new("f139.rs"));
    assert!((90..=100).contains(&kept), "{kept}");
}

#[gpui::test]
fn the_next_file_is_computed_while_one_is_read(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    for name in ["m1.rs", "m2.rs", "m3.rs"] {
        std::fs::write(d.join(name), "one\n").unwrap();
    }
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "files"]);
    for name in ["m1.rs", "m2.rs", "m3.rs"] {
        std::fs::write(d.join(name), "two\n").unwrap();
    }
    run(cx, diff(d, "", None, None)).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let view = vcx.update(|_, cx| {
        let view = w.workspace.read(cx).active_view().unwrap();
        view.diff().unwrap().clone()
    });
    let ready = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| view.read(cx).ready_ahead().map(|p| p.display().to_string()))
    };
    assert_eq!(ready(vcx).as_deref(), Some("m2.rs"));

    // It shows at once: nothing is waited for.
    let step = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            view.update(cx, |d, cx| {
                d.step_file(1, window, cx);
                (
                    d.path().display().to_string(),
                    d.loading,
                    d.diff.text.clone(),
                )
            })
        })
    };
    let (path, loading, _) = step(vcx);
    assert_eq!((path.as_str(), loading), ("m2.rs", None));
    vcx.run_until_parked();
    assert_eq!(ready(vcx).as_deref(), Some("m3.rs"));

    // Not as it was before it changed.
    std::fs::write(d.join("m3.rs"), "three and more\n").unwrap();
    let (path, loading, _) = step(vcx);
    assert_eq!((path.as_str(), loading), ("m2.rs", Some(2)));
    vcx.run_until_parked();
    let text = vcx.update(|_, cx| view.read(cx).diff.text.clone());
    assert!(text.contains("three and more"), "{text}");
    assert_eq!(ready(vcx), None, "it is the last");
}

#[gpui::test]
fn moved_code_says_where_its_other_end_is_and_goes_there(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let function = "fn total(prices: &[u32]) -> u32 {\n    let mut total = 0;\n    \
        for price in prices {\n        total += price;\n    }\n    total\n}\n";
    let head = "use one;\n".repeat(20);
    std::fs::write(d.join("from.rs"), format!("{head}{function}")).unwrap();
    std::fs::write(d.join("to.rs"), "mod to;\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "three"]);
    std::fs::write(d.join("from.rs"), &head).unwrap();
    let edited = function.replace("+= price", "+= price * 2");
    std::fs::write(d.join("to.rs"), format!("mod to;\n{edited}")).unwrap();
    let opens = Command::OpenDiff {
        repo: d.to_path_buf(),
        path: None,
        base: Some("HEAD".into()),
        rev: None,
        pane: None,
        lines: None,
    };
    run(cx, opens).unwrap();
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    // The shown file, its cursor's row, the lines over blocks with the item after each, and the
    // changed rows that only moved.
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let v = view.read(cx);
            let labels = v.items.windows(2).filter_map(|items| match &items[0] {
                Item::Moved(index, was) => {
                    Some((v.moved_label(*index, *was).unwrap(), items[1].clone()))
                }
                _ => None,
            });
            let moved = (0..v.diff.rows.len())
                .filter(|&row| v.is_moved(row))
                .count();
            let path = v.path().display().to_string();
            (
                path,
                v.selected_rows().start,
                labels.collect::<Vec<_>>(),
                moved,
            )
        })
    };
    let to = "Moved to to.rs, lines 2-8, 1 line edited".to_owned();
    let from = "Moved from from.rs, lines 21-27, 1 line edited".to_owned();
    let was = ("from.rs".into(), 20, vec![(to.clone(), Item::Row(20))], 6);
    let is = ("to.rs".into(), 1, vec![(from, Item::Row(1))], 6);
    assert_eq!(shown(vcx), was);
    vcx.simulate_keystrokes("m");
    vcx.run_until_parked();
    assert_eq!(shown(vcx), is);
    // In the line edited, only the words that differ are filled.
    let filled = vcx.update(|_, cx| {
        let v = view.read(cx);
        let line = v.rows_text(4..5);
        let styles = v.row_styles(4, false, cx).into_iter();
        let filled = styles.filter(|(_, style)| style.background_color.is_some());
        filled
            .map(|(range, _)| line[range].to_owned())
            .collect::<String>()
    });
    assert!(
        filled.contains("* 2") && !filled.contains("price"),
        "{filled:?}"
    );
    let line = vcx.debug_bounds("moved-to-0").unwrap();
    vcx.simulate_click(line.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(shown(vcx), was);

    // Side by side, and with every file in one scroll, both say so.
    vcx.update(|window, cx| view.update(cx, |v, cx| v.toggle_split(window, cx)));
    assert_eq!(shown(vcx).2, [(to, Item::Pair(Some(20), None))]);
    vcx.update(|_, cx| view.update(cx, |v, cx| v.toggle_all_files(cx)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("moved-from-0").is_some());
    assert!(vcx.debug_bounds("moved-to-0").is_some());

    // Put back, nothing moved.
    std::fs::write(d.join("to.rs"), "mod to;\nmod other;\n").unwrap();
    vcx.update(|window, cx| view.update(cx, |v, cx| v.reload(window, cx).unwrap()));
    vcx.run_until_parked();
    assert_eq!((shown(vcx).2, shown(vcx).3), (vec![], 0));
}

#[gpui::test]
fn the_places_of_the_name_at_the_caret_are_filled(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("a.rs"), "one\nTWO\nthree\n\tlet three = one;\n").unwrap();
    assert_eq!(run(cx, diff(d, "a.rs", None, None)), opened(1));
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let at = |vcx: &mut VisualTestContext, row, at| {
        vcx.update(|window, cx| view.update(cx, |v, cx| v.set_caret(row, at, window, cx)));
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let view = view.read(cx);
            (0..4)
                .map(|row| view.occurrences_in_row(row))
                .collect::<Vec<_>>()
        })
    };
    // As shown, with the tab as 4 spaces.
    let none = Vec::new;
    assert_eq!(at(vcx, 0, 1), [vec![0..3], none(), none(), vec![16..19]]);
    assert_eq!(at(vcx, 3, 6), [none(), none(), vec![0..5], vec![8..13]]);
    let nowhere = [none(), none(), none(), none()];
    assert_eq!(at(vcx, 1, 1), nowhere, "the only one");
    assert_eq!(at(vcx, 3, 2), nowhere, "a keyword");
}

#[gpui::test]
fn a_commits_message_shows_above_its_diff(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(d, &["commit", "-qam", "three\n\n- why\n- how"]);
    assert_eq!(
        run(cx, diff(d, "a.rs", Some("HEAD~1"), Some("HEAD"))),
        opened(1)
    );
    let mut vcx = gpui::VisualTestContext::from_window(cx.windows()[0], cx);
    vcx.run_until_parked();
    let click = |vcx: &mut gpui::VisualTestContext, name: &'static str| {
        let bounds = vcx.debug_bounds(name).unwrap();
        vcx.simulate_click(bounds.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    assert!(vcx.debug_bounds("commit-message").is_none());
    click(&mut vcx, "commit-subject");
    assert!(vcx.debug_bounds("commit-message").is_some());
    let copied = |vcx: &mut gpui::VisualTestContext| {
        vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()))
            .unwrap()
    };
    click(&mut vcx, "copy-message");
    assert_eq!(copied(&mut vcx), "three\n\n- why\n- how");
    click(&mut vcx, "copy-hash");
    let hash = copied(&mut vcx);
    assert!(
        hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "{hash}"
    );
    click(&mut vcx, "commit-subject");
    assert!(vcx.debug_bounds("commit-message").is_none());
}

#[gpui::test]
fn a_commits_diff_goes_to_the_commits_beside_it(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(d, &["commit", "-qam", "three"]);
    git(d, &["mv", "a.rs", "b.rs"]);
    std::fs::write(d.join("c.rs"), "c\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "four"]);
    std::fs::write(d.join("c.rs"), "C\n").unwrap();
    git(d, &["commit", "-qam", "five"]);
    git(d, &["commit", "-q", "--allow-empty", "-m", "six"]);

    // The whole commit's: from one to the next on the branch.
    run(cx, diff(d, "", Some("HEAD~1^"), Some("HEAD~1"))).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let Some(detente_gui::workspace::View::Diff(view)) =
                w.workspace.read(cx).active_view().cloned()
            else {
                panic!("not a diff");
            };
            let view = view.read(cx);
            let files: Vec<String> = (view.files.iter())
                .map(|file| file.path.display().to_string())
                .collect();
            let commit = view.commit.as_ref().unwrap().subject().to_owned();
            (commit, files.join(" "), view.path().display().to_string())
        })
    };
    let is = |commit: &str, files: &str, path: &str| {
        (commit.to_owned(), files.to_owned(), path.to_owned())
    };
    let press = |vcx: &mut VisualTestContext, keys: &str| {
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
    };
    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let at = vcx.debug_bounds(name).unwrap().center();
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    assert_eq!(shown(vcx), is("five", "c.rs", "c.rs"));
    assert!(vcx.debug_bounds("whole-commit").is_none());
    press(vcx, "shift-f4");
    // The file shown is shown again where it changed too.
    assert_eq!(shown(vcx), is("four", "b.rs c.rs", "c.rs"));
    press(vcx, "f4");
    press(vcx, "f4");
    assert_eq!(shown(vcx), is("six", "", ""), "it changed nothing");
    assert!(vcx.debug_bounds("nothing-changed").is_some());
    let notice = |vcx: &mut VisualTestContext| {
        let view = vcx.update(|_, cx| w.workspace.read(cx).active_view().cloned());
        let view = view.as_ref().and_then(|view| view.diff()).unwrap().clone();
        vcx.update(|_, cx| view.read(cx).notice.clone())
    };
    press(vcx, "f4");
    assert_eq!(shown(vcx).0, "six");
    assert_eq!(
        notice(vcx).as_deref(),
        Some("no newer commit on this branch")
    );
    click(vcx, "previous-commit");
    assert_eq!(shown(vcx).0, "five");

    // A file's: those that changed it, by its name in each.
    run(cx, diff(d, "b.rs", Some("HEAD~2^"), Some("HEAD~2"))).unwrap();
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    assert_eq!(shown(vcx).0, "four");
    click(vcx, "previous-commit");
    assert_eq!(shown(vcx), is("three", "a.rs", "a.rs"));
    click(vcx, "previous-commit");
    click(vcx, "previous-commit");
    assert_eq!(shown(vcx), is("one", "a.rs", "a.rs"));
    press(vcx, "shift-f4");
    assert_eq!(notice(vcx).as_deref(), Some("no older commit changed a.rs"));
    for _ in 0..3 {
        click(vcx, "next-commit");
    }
    assert_eq!(shown(vcx), is("four", "b.rs", "b.rs"));
    click(vcx, "whole-commit");
    assert_eq!(shown(vcx), is("four", "b.rs c.rs", "b.rs"));
}

#[gpui::test]
fn a_diff_peeks_at_a_definition(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("lib.rs"), "// first\npub fn helper() {}\n").unwrap();
    std::fs::write(d.join("a.rs"), "fn main() {\n    helper();\n}\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "two"]);
    std::fs::write(d.join("lib.rs"), "pub fn helper(n: u8) {}\n").unwrap();
    std::fs::write(d.join("a.rs"), "fn main() {\n    helper(1);\n}\n").unwrap();
    git(d, &["commit", "-qam", "three"]);
    let shown = diff(d, "a.rs", Some("HEAD~1"), Some("HEAD"));
    assert_eq!(run(cx, shown), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let view = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    // Rows: fn main() {, -helper();, +helper(1);, }.
    let peek = |vcx: &mut VisualTestContext, row: usize| {
        vcx.update(|window, cx| view.update(cx, |v, cx| v.set_caret(row, 6, window, cx)));
        vcx.run_until_parked();
        vcx.simulate_keystrokes("alt-f12");
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let peek = view.read(cx).peek().expect("peeking");
            (peek.shown().unwrap().line, peek.lines())
        })
    };
    // Each line's own version of it, under the line, without a code view.
    let line = |number: usize, text: &str| (number, text.to_owned());
    let old = vec![line(1, "// first"), line(2, "pub fn helper() {}")];
    assert_eq!(peek(vcx, 1), (1, old));
    vcx.simulate_keystrokes("escape");
    let closed = vcx.update(|_, cx| view.read(cx).peek().is_none());
    assert!(closed);
    let new = vec![line(1, "pub fn helper(n: u8) {}")];
    assert_eq!(peek(vcx, 2), (0, new));
    let panel = vcx.debug_bounds("diff-peek").expect("the panel");
    let row = vcx.debug_bounds("row-2").unwrap();
    assert!(
        panel.top() >= row.bottom() - gpui::px(2.) && panel.top() < row.bottom() + gpui::px(4.)
    );
    let tabs = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| w.workspace.read(cx).panes()[0].tabs.len())
    };
    assert_eq!(tabs(vcx), 1);

    // Enter goes there.
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(tabs(vcx), 2);
    vcx.update(|_, cx| {
        let shown = w.workspace.read(cx).active_view().unwrap().clone();
        let code = shown.code().expect("a code view").read(cx);
        assert_eq!(code.location.path, Path::new("lib.rs"));
        assert_eq!((code.location.line, code.location.column), (0, 7));
        assert_eq!(code.rev.as_deref(), Some("HEAD"));
    });

    // Nothing to peek at is said.
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.clear_selection(cx);
            v.peek_definition(window, cx);
            assert_eq!(v.status.as_deref(), Some("no identifier at the caret"));
        })
    });
}

#[gpui::test]
fn addresses_and_references_open_their_pages(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(d, &["remote", "add", "origin", "git@github.com:o/n.git"]);
    let mut settings = detente_core::settings::Settings::default();
    let page = "https://example.com/t/<num>".to_owned();
    settings.tickets.insert("AB-".into(), page);
    cx.update(|cx| detente_gui::settings::set(settings, cx));
    std::fs::write(d.join("a.rs"), "\thttps://example.com/a AB-3\n").unwrap();
    let message = "#12 is done\n\nhttps://example.com/b\n\nAB-4";
    git(d, &["commit", "-qam", message]);
    let shown = diff(d, "a.rs", Some("HEAD~1"), Some("HEAD"));
    assert_eq!(run(cx, shown), opened(1));
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let view = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());

    // The caret in the address of an added line, and a click with secondary held.
    let row = vcx.update(|_, cx| {
        let rows = &view.read(cx).diff.rows;
        (rows.iter()).position(|r| matches!(r, Row::Added { .. }))
    });
    let row = row.expect("an added row");
    vcx.update(|window, cx| view.update(cx, |v, cx| v.set_caret(row, 5, window, cx)));
    vcx.dispatch_action(detente_gui::OpenInCode);
    vcx.run_until_parked();
    assert_eq!(vcx.opened_url().as_deref(), Some("https://example.com/a"));
    let tabs = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| w.workspace.read(cx).panes()[0].tabs.len())
    };
    assert_eq!(tabs(vcx), 1, "no code view");
    let labels = vcx.update(|_, cx| view.read(cx).menu_items());
    let labels: Vec<_> = labels.iter().flatten().map(|(label, _)| *label).collect();
    assert!(labels.contains(&"Open Link") && !labels.contains(&"Go to Definition"));
    // A ticket is as its page's address.
    vcx.update(|window, cx| view.update(cx, |v, cx| v.set_caret(row, 25, window, cx)));
    vcx.dispatch_action(detente_gui::OpenInCode);
    vcx.run_until_parked();
    assert_eq!(vcx.opened_url().as_deref(), Some("https://example.com/t/3"));
    let held = vcx.update(|_, cx| gpui::Modifiers::secondary_key(cx));
    vcx.update(|_, cx| cx.open_url("https://example.com/other"));
    let name: &'static str = format!("row-{row}").leak();
    let bounds = vcx.debug_bounds(name).unwrap();
    let at = gpui::point(bounds.left() + gpui::px(260.), bounds.center().y);
    vcx.simulate_click(at, held);
    vcx.run_until_parked();
    assert_eq!(vcx.opened_url().as_deref(), Some("https://example.com/a"));

    // In the commit's message, once it is known what `#N` is of.
    let click = |vcx: &mut VisualTestContext, name: &'static str, from_left: f32| {
        let bounds = vcx.debug_bounds(name).unwrap_or_else(|| panic!("{name}"));
        let at = gpui::point(bounds.left() + gpui::px(from_left), bounds.center().y);
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    click(vcx, "commit-subject", 10.);
    // The body is an address, an empty line, and a ticket.
    for (line, page) in [
        (0., "https://example.com/b"),
        (2., "https://example.com/t/4"),
    ] {
        let body = vcx.debug_bounds("message-body").unwrap();
        let y = body.top() + body.size.height * ((line + 0.5) / 3.);
        let at = gpui::point(body.left() + gpui::px(10.), y);
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(vcx.opened_url().as_deref(), Some(page));
    }
    let bounds = vcx.debug_bounds("message-subject").unwrap();
    let at = gpui::point(bounds.left() + gpui::px(5.), bounds.center().y);
    vcx.simulate_click(at, held);
    vcx.run_until_parked();
    let issue = "https://github.com/o/n/issues/12";
    assert_eq!(vcx.opened_url().as_deref(), Some(issue), "in the browser");
}

#[gpui::test]
fn a_file_changed_since_it_was_shown_is_not_viewed(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    assert_eq!(run(cx, diff(d, "", None, None)), opened(1));
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let viewed = |vcx: &mut VisualTestContext| {
        vcx.dispatch_action(detente_gui::ToggleViewed);
        vcx.run_until_parked();
        look_again(vcx);
        vcx.update(|_, cx| view.read(cx).viewed(Path::new("a.rs")).unwrap())
    };
    use detente_core::github::Viewed::{Dismissed, Viewed};
    std::fs::write(d.join("a.rs"), "one\nTWO\nthree\nfour\nfive\n").unwrap();
    assert_eq!(viewed(vcx), Dismissed);
    // Shown as it is by now.
    assert_eq!(viewed(vcx), Viewed);
}

#[gpui::test]
fn a_comment_for_the_agent_shows_on_the_commit_it_was_written_on(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(d, &["commit", "-qam", "three"]);
    run(cx, diff(d, "", Some("HEAD^"), Some("HEAD"))).unwrap();
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    // On a line that the commit before has at the same place.
    let row = row_of(vcx, &view, "TWO");
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.comment_on(row, window, cx);
            v.set_draft_text("why?", window, cx);
            v.post_draft(false, window, cx).unwrap();
        })
    });
    let shows = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let v = view.read(cx);
            let subject = v.commit.as_ref().unwrap().subject().to_owned();
            let on = v.items.iter().any(|i| matches!(i, Item::ForAgent(_)));
            (subject, on, v.for_agent.len())
        })
    };
    assert_eq!(shows(vcx), ("three".into(), true, 1));
    vcx.simulate_keystrokes("shift-f4");
    assert_eq!(shows(vcx), ("two".into(), false, 1));
    vcx.simulate_keystrokes("f4");
    assert_eq!(shows(vcx), ("three".into(), true, 1));
}

#[gpui::test]
fn a_revisions_files_are_read_once_for_all_that_is_sought(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("b.rs"), "five\nfour\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "three"]);
    run(cx, diff(d, "", Some("HEAD^"), Some("HEAD"))).unwrap();
    let w = window(cx);
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let place = |vcx: &mut VisualTestContext| {
        vcx.executor().advance_clock(Duration::from_millis(200));
        vcx.run_until_parked();
        vcx.update(|_, cx| view.read(cx).find_place())
    };
    vcx.simulate_keystrokes(&format!("{}-f", detente_gui::SECONDARY));
    vcx.simulate_input("f");
    let all = vcx.debug_bounds("find-all-files").expect("the toggle");
    vcx.simulate_click(all.center(), gpui::Modifiers::none());
    assert_eq!(place(vcx), "1 of 3 in 2 files");

    // Git has nothing to read any more.
    std::fs::rename(d.join(".git/objects"), d.join(".git/away")).unwrap();
    vcx.update(|window, cx| view.update(cx, |view, cx| view.open_find(window, cx)));
    vcx.simulate_input("four");
    assert_eq!(place(vcx), "1 of 2 in 2 files");
    std::fs::rename(d.join(".git/away"), d.join(".git/objects")).unwrap();
}
