//! Pull requests shown in workspace windows (REVIEW-1), in gpui's headless test platform.

use std::path::Path;
use std::process::Command as Std;
use std::sync::{Arc, Mutex};

use detente_core::command::{Command, Outcome, Request, Target};
use detente_core::diff::Row;
use detente_core::github::{
    AutoMerge, Check, Client, Event, Hiding, Label, MergeMessage, MergeMethod, MergeState,
    NewThread, Person, PullFile, PullRequest, PullState, PullStatus, Reaction, Repository,
    RestMethod, ReviewComment, ReviewEvent, ReviewThread, Reviewer, Side, TimelineItem,
    UpdateMethod, Viewed,
};
use detente_core::resolution::{Choice, State};
use detente_core::settings::Settings;
use detente_gui::diff::{GitHub, Item, PeopleChange, PullAction, ThreadsOf, new_thread};
use detente_gui::instance::{Instance, WorkspaceWindow};
use detente_gui::picker;
use gpui::{
    App, Focusable, Modifiers, SystemNotificationResponse, TestAppContext, VisualTestContext,
};
use serde_json::{Value, json};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Std::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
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

/// Keeps `body`, sent to GitHub, unless it reads what a pull request shown reads by itself: the
/// stack it is in, and its details.
fn keep(sent: &Mutex<Vec<Value>>, body: &Value) {
    let query = body["query"].as_str().unwrap_or_default();
    if !["defaultBranchRef", "issueOrPullRequest"]
        .iter()
        .any(|read| query.contains(read))
    {
        sent.lock().unwrap().push(body.clone());
    }
}

fn pull(base_oid: &str, head_oid: &str, title: &str) -> PullRequest {
    let file = |path: &str, viewed| PullFile {
        path: path.into(),
        additions: 1,
        deletions: 1,
        viewed,
    };
    PullRequest {
        id: "PR_12".into(),
        repository: Repository::new("o", "n"),
        number: 12,
        title: title.into(),
        body: "Fixes **it**.".into(),
        url: "https://github.com/o/n/pull/12".into(),
        state: PullState::Open,
        draft: false,
        author: Some("me".into()),
        base_ref: "main".into(),
        head_ref: "fix".into(),
        base_oid: base_oid.into(),
        head_oid: head_oid.into(),
        head_repository: Some("o/n".into()),
        additions: 2,
        deletions: 2,
        files: vec![
            file("a.rs", Viewed::Viewed),
            file("b.rs", Viewed::Dismissed),
        ],
        threads: Vec::new(),
        pending_review: None,
        reviewed_oid: None,
        viewer_is_author: false,
        labels: Vec::new(),
        reviewers: Vec::new(),
        checks_state: None,
        checks: Vec::new(),
        checks_unread: false,
        timeline: Vec::new(),
        updated_at: None,
        merge_state: None,
        merge_methods: Vec::new(),
        can_update_branch: false,
        merge_message: None,
        squash_message: None,
        head_ref_id: None,
        auto_merge: None,
        can_enable_auto_merge: false,
        can_disable_auto_merge: false,
        can_edit: false,
        assignees: Vec::new(),
        rules: Default::default(),
        permission: String::new(),
        viewer: None,
        commits: 0,
        can_push: None,
    }
}

/// A repository where branch `fix` changes `a.rs` and `b.rs` from the commit it forked from,
/// and `main` then adds `c.rs`: the fork point, `fix`, and `main`.
fn forked(d: &Path) -> (String, String, String) {
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    std::fs::write(d.join("b.rs"), "b\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let fork = git(d, &["rev-parse", "HEAD"]);
    git(d, &["checkout", "-q", "-b", "fix"]);
    std::fs::write(d.join("a.rs"), "two\n").unwrap();
    std::fs::write(d.join("b.rs"), "b2\n").unwrap();
    git(d, &["commit", "-qam", "fix"]);
    let head = git(d, &["rev-parse", "HEAD"]);
    // The base branch moves on; its change is not the pull request's.
    git(d, &["checkout", "-q", "main"]);
    std::fs::write(d.join("c.rs"), "c\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "main"]);
    let base_tip = git(d, &["rev-parse", "HEAD"]);
    (fork, head, base_tip)
}

#[gpui::test]
fn places_in_pull_requests_are_of_their_repository(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let other = tempfile::tempdir().unwrap();
    forked(other.path());
    let open = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull(&base_tip, &head, "Fix")),
        base: fork,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let place = |repo: &Path| detente_core::command::Place {
        repo: repo.to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        diff: false,
        base: None,
        pull: Some(12),
    };
    let shown = |repo: &Path, cx: &mut TestAppContext| {
        cx.update(|cx| w.workspace.read(cx).check_shown(&place(repo), cx))
    };
    assert_eq!(shown(d, cx), Ok(()));
    assert_eq!(
        shown(other.path(), cx),
        Err("pull request #12 is not shown in the window; open it with open_pr".into()),
        "#12 of another repository"
    );
}

#[gpui::test]
fn pull_requests_show_their_changes_from_the_merge_base(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);

    let open = |title: &str, base: &str| Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull(&base_tip, &head, title)),
        base: base.into(),
        pane: None,
    };
    assert_eq!(run(cx, open("Fix", "feed")), Err("no revision feed".into()));
    assert_eq!(
        run(cx, open("Fix", &fork)),
        Ok(Outcome::Opened {
            window: 1,
            view: 1,
            highlight: None,
            held: false,
            edits: Default::default(),
        })
    );
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let diff = ws.diff(1).unwrap().read(cx);
            let files: Vec<String> = diff
                .files
                .iter()
                .map(|f| f.path.display().to_string())
                .collect();
            let viewed: Vec<Option<Viewed>> =
                diff.files.iter().map(|f| diff.viewed(&f.path)).collect();
            (
                files,
                viewed,
                diff.pull.as_ref().unwrap().title.clone(),
                // The conversation, holding the description, opens with it.
                diff.pr.conversation,
                diff.title(),
            )
        })
    };
    let (files, viewed, title, description, window_title) = shown(vcx);
    assert_eq!(files, ["a.rs", "b.rs"], "c.rs is the base branch's change");
    assert_eq!(viewed, [Some(Viewed::Viewed), Some(Viewed::Dismissed)]);
    assert_eq!((title.as_str(), description), ("Fix", true));
    assert_eq!(window_title, "detente: #12 Fix");

    // Opening it again updates the same tab; a plain diff of the same revisions is its own tab.
    assert_eq!(
        run(vcx, open("Fix again", &fork)),
        Ok(Outcome::Opened {
            window: 1,
            view: 1,
            highlight: None,
            held: false,
            edits: Default::default(),
        })
    );
    assert_eq!(shown(vcx).2, "Fix again");
    let diff = run(
        vcx,
        Command::OpenDiff {
            repo: d.to_path_buf(),
            path: None,
            base: Some(fork.clone()),
            rev: Some(head.clone()),
            pane: None,
            lines: None,
        },
    );
    assert_eq!(
        diff,
        Ok(Outcome::Opened {
            window: 1,
            view: 2,
            highlight: None,
            held: false,
            edits: Default::default(),
        })
    );
    let labels = vcx.update(|_, cx| {
        ws.read(cx)
            .tabs()
            .map(|t| t.view.title(cx))
            .collect::<Vec<_>>()
    });
    assert_eq!(labels[0], "detente: #12 Fix again");
}

fn thread(path: &str, side: Side, line: Option<u64>, body: &str) -> ReviewThread {
    ReviewThread {
        id: format!("T_{body}"),
        path: path.into(),
        side,
        line,
        start_line: None,
        start_side: None,
        original_line: Some(1),
        resolved: false,
        outdated: line.is_none(),
        file: false,
        comments: vec![ReviewComment {
            id: format!("C_{body}"),
            author: Some("me".into()),
            body: body.into(),
            created_at: "2026-12-01T00:00:00Z".into(),
            url: "u".into(),
            pending: false,
            can_edit: true,
            can_delete: true,
            hiding: Default::default(),
            reactions: vec![],
        }],
    }
}

/// The answer to asking, with `body`, what comments of [`thread`]s say now: what they did.
fn still_said(body: &Value) -> Option<Value> {
    let query = body["query"].as_str()?;
    let asked = query.contains("... on PullRequestReviewComment { id body }");
    let ids = body["variables"]["ids"].as_array().filter(|_| asked)?;
    let said = |id: &Value| {
        let body = id.as_str().and_then(|id| id.strip_prefix("C_"));
        json!({"id": id, "body": body})
    };
    let nodes: Vec<Value> = ids.iter().map(said).collect();
    Some(json!({"data": {"nodes": nodes}}))
}

#[gpui::test]
fn a_thread_from_a_removed_line_to_an_added_one_spans_both(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    // a.rs goes from "one" to "two": row 0 is old line 1, row 1 new line 1.
    let mut spanning = thread("a.rs", Side::Right, Some(1), "both");
    spanning.start_line = Some(1);
    spanning.start_side = Some(Side::Left);
    pull.threads = vec![spanning];
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let threads = vcx.update(|_, cx| diff.read(cx).threads());
    assert_eq!(
        threads,
        [(0, Some(0..2))],
        "from the old line, not the new line 1"
    );
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_thread(0, window, cx)));
    let row = vcx.update(|_, cx| diff.read(cx).cursor_row());
    assert_eq!(row, Some(Row::Removed { old: 1 }));
}

#[gpui::test]
fn review_threads_show_beside_their_lines(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    // a.rs goes from "one" to "two": row 0 is old line 1, row 1 new line 1.
    pull.threads = vec![
        thread("a.rs", Side::Right, Some(1), "new"),
        thread("b.rs", Side::Right, Some(1), "other file"),
        thread("a.rs", Side::Left, None, "outdated"),
        thread("a.rs", Side::Left, Some(1), "old"),
    ];
    pull.threads[3].resolved = true;
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let threads = vcx.update(|_, cx| diff.read(cx).threads());
    assert_eq!(threads, [(3, Some(0..1)), (0, Some(1..2)), (2, None)]);
    let items = vcx.update(|_, cx| diff.read(cx).items.clone());
    assert_eq!(
        items,
        [
            Item::Row(0),
            Item::Threads(vec![3]),
            Item::Row(1),
            Item::Threads(vec![0]),
            Item::Outdated(vec![2])
        ],
        "each thread is under its last line, outdated ones at the end"
    );
    // The ruler marks those with a row, and the list counts the file's, outdated ones too.
    let marks = vcx.update(|_, cx| diff.read(cx).thread_marks());
    assert_eq!(marks, [(0, 3, true), (1, 0, false)]);
    let counts = vcx.update(|_, cx| {
        ["a.rs", "b.rs", "c.rs"].map(|path| diff.read(cx).file_threads(Path::new(path)))
    });
    assert_eq!(counts, [(2, 1), (1, 0), (0, 0)]);
    assert!(vcx.debug_bounds("file-comments-1").is_some());
    let mark = vcx.debug_bounds("thread-mark-0").unwrap().center();
    vcx.simulate_click(mark, gpui::Modifiers::none());
    vcx.run_until_parked();
    let at = vcx.update(|_, cx| diff.read(cx).cursor_row());
    assert_eq!(at, Some(Row::Added { new: 1 }), "clicking one goes to it");

    let row = |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).cursor_row());
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_thread(3, window, cx)));
    assert_eq!(row(vcx), Some(Row::Removed { old: 1 }));
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_thread(0, window, cx)));
    assert_eq!(row(vcx), Some(Row::Added { new: 1 }));
    // Outdated threads and other files' threads have no line to go to.
    for other in [1, 2] {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_thread(other, window, cx)));
        assert_eq!(row(vcx), Some(Row::Added { new: 1 }));
    }

    vcx.simulate_keystrokes("f8");
    vcx.run_until_parked();
    let threads = vcx.update(|_, cx| diff.read(cx).threads());
    assert_eq!(threads, [(1, Some(1..2))], "b.rs shows its own");

    // The conversation lists the threads; going to one shows its file and it in full.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_conversation(true, window, cx)));
    vcx.run_until_parked();
    assert!(vcx.update(|_, cx| diff.read(cx).collapsed(3)));
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.go_to_thread(3, window, cx)))
        .unwrap();
    let (path, collapsed) =
        vcx.update(|_, cx| (diff.read(cx).path().to_owned(), diff.read(cx).collapsed(3)));
    assert_eq!((path.to_str(), collapsed), (Some("a.rs"), false));
    assert_eq!(row(vcx), Some(Row::Removed { old: 1 }));
    // An outdated thread has no line, but is expanded and revealed all the same.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.go_to_thread(2, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    assert!(!vcx.update(|_, cx| diff.read(cx).collapsed(2)));
    let missing = vcx.update(|window, cx| diff.update(cx, |d, cx| d.go_to_thread(9, window, cx)));
    assert_eq!(missing, Err("no such thread".into()));
}

#[gpui::test]
fn unresolved_comments_are_stepped_through_across_files(cx: &mut TestAppContext) {
    step_through_unresolved_comments(false, cx);
}

#[gpui::test]
fn unresolved_comments_are_stepped_through_across_files_among_all_files(cx: &mut TestAppContext) {
    step_through_unresolved_comments(true, cx);
}

/// With every file in one scroll, or one at a time.
fn step_through_unresolved_comments(all: bool, cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.threads = vec![
        thread("b.rs", Side::Right, Some(1), "b"),
        thread("a.rs", Side::Right, None, "outdated"),
        thread("a.rs", Side::Left, Some(1), "resolved"),
        thread("a.rs", Side::Right, Some(1), "a"),
        thread("gone.rs", Side::Right, Some(1), "not in the diff"),
    ];
    pull.threads[2].resolved = true;
    let opens = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, opens).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    if all {
        vcx.update(|_, cx| diff.update(cx, |d, cx| d.toggle_all_files(cx)));
        vcx.run_until_parked();
    }
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.go_to_thread(2, window, cx)))
        .unwrap();
    let mut press = |keys: &str| {
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            (d.path().to_str().unwrap().to_owned(), d.cursor_row())
        })
    };
    let (a, b) = (
        ("a.rs".to_owned(), Some(Row::Added { new: 1 })),
        ("b.rs".to_owned(), Some(Row::Added { new: 1 })),
    );
    // From the resolved one on row 0: the one on row 1, the outdated one (which is below the last
    // row), b.rs's, past the one in no file of the diff and around to the first.
    assert_eq!(press("f6"), a);
    assert_eq!(press("f6"), a, "the outdated one has no row of its own");
    assert_eq!(press("f6"), b);
    assert_eq!(press("f6"), a);
    assert_eq!(press("shift-f6"), b);
    // Once the cursor moves, they are counted from it.
    assert_eq!(press("up"), ("b.rs".into(), Some(Row::Removed { old: 1 })));
    assert_eq!(press("f6"), b);
    assert_eq!(press("up").0, "b.rs");
    assert_eq!(press("shift-f6").0, "a.rs");

    // With all resolved there is none to go to, and it says so.
    let notice = vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            for thread in &mut d.pull.as_mut().unwrap().threads {
                thread.resolved = true;
            }
            d.step_comment(1, window, cx);
            d.notice.clone()
        })
    });
    assert_eq!(notice.as_deref(), Some("no unresolved comments"));
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(60));
    vcx.run_until_parked();
    let notice = vcx.update(|_, cx| diff.read(cx).notice.clone());
    assert_eq!(notice, None, "it leaves after a while");
}

#[gpui::test]
fn a_step_shows_the_whole_change_and_the_whole_thread(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    // Four of every ten lines change.
    let lines = |changed: bool| -> String {
        let line = |n: usize| match changed && (5..9).contains(&(n % 10)) {
            true => format!("LINE {n}\n"),
            false => format!("line {n}\n"),
        };
        (1..=200).map(line).collect()
    };
    let commit = |text: String| {
        std::fs::write(d.join("a.rs"), text).unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        git(d, &["rev-parse", "HEAD"])
    };
    let (base, head) = (commit(lines(false)), commit(lines(true)));
    let mut pull = pull(&base, &head, "Fix");
    pull.files.truncate(1);
    pull.threads = vec![
        thread("a.rs", Side::Right, Some(38), "low\n\nin\n\nthe\n\nview"),
        thread("a.rs", Side::Right, Some(138), "far"),
    ];
    let opens = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base,
        pane: None,
    };
    run(cx, opens).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    vcx.update(|window, cx| diff.read(cx).focus_handle(cx).focus(window, cx));
    let shows = |vcx: &mut VisualTestContext, name: String| {
        let list = vcx.debug_bounds("rows-list").unwrap();
        let bounds = vcx.debug_bounds(name.leak());
        bounds.is_some_and(|b| b.top() >= list.top() && b.bottom() <= list.bottom())
    };
    let press = |vcx: &mut VisualTestContext, keys: &str| {
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
        vcx.update(|_, cx| diff.read(cx).selected_rows().start)
    };
    for all in [false, true] {
        if all {
            press(vcx, "alt-a");
        }
        for keys in ["f7"; 19].into_iter().chain(["shift-f7"; 19]) {
            let row = press(vcx, keys);
            for row in row..row + 8 {
                assert!(shows(vcx, format!("row-{row}")), "{keys}, all {all}: {row}");
            }
        }
        for thread in [0, 1, 0, 1] {
            let row = press(vcx, "f6");
            assert!(shows(vcx, format!("row-{row}")), "all {all}: {thread}");
            let comment = format!("comment-{thread}-0");
            assert!(shows(vcx, comment), "all {all}: {thread}");
        }
    }

    // A click in a thread leaves what is in view where it is.
    let at = vcx.debug_bounds("comment-1-0").unwrap();
    let list = vcx.debug_bounds("rows-list").unwrap();
    vcx.simulate_event(gpui::ScrollEvent {
        position: list.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), list.top() - at.top())),
        ..Default::default()
    });
    vcx.run_until_parked();
    let at = vcx.debug_bounds("comment-1-0").unwrap();
    assert!(
        at.top() < list.top() + gpui::px(5.),
        "its line is above the view"
    );
    vcx.simulate_click(at.center(), Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(vcx.debug_bounds("comment-1-0"), Some(at));
}

#[gpui::test]
fn threads_are_replied_to_and_resolved_by_key(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(|_: &str| {
            Ok(Client::new(Box::new(|_| Ok(json!({"data": {}})))))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.threads = vec![thread("a.rs", Side::Right, Some(1), "a")];
    let opens = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, opens).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.go_to_thread(0, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    let press = |vcx: &mut VisualTestContext, keys: &str| {
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            let resolved = d.pull.as_ref().unwrap().threads[0].resolved;
            (resolved, d.pr.replying, d.reply_text(cx))
        })
    };

    assert_eq!(press(vcx, "shift-r"), (true, None, String::new()));
    assert_eq!(press(vcx, "shift-r"), (false, None, String::new()));
    press(vcx, "shift-r");
    // A resolved thread is shown in full to be replied to, and the box takes the letters.
    assert_eq!(press(vcx, "r"), (true, Some(0), String::new()));
    assert!(!vcx.update(|_, cx| diff.read(cx).collapsed(0)));
    assert_eq!(press(vcx, "r shift-r"), (true, Some(0), "rR".into()));

    // Off the thread's line there is none to act on, and it says so.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_reply(None, window, cx)))
        .unwrap();
    press(vcx, "up");
    assert_eq!(press(vcx, "r"), (true, None, String::new()));
    let error = vcx.update(|_, cx| diff.read(cx).pr.sync_error.clone());
    assert_eq!(error.as_deref(), Some("no thread at the cursor"));

    press(vcx, &format!("{}-shift-enter", detente_gui::SECONDARY));
    assert!(vcx.update(|_, cx| diff.read(cx).pr.finishing));
}

#[gpui::test]
fn of_several_threads_the_keys_act_on_the_one_gone_to(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(|_: &str| {
            Ok(Client::new(Box::new(|_| Ok(json!({"data": {}})))))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    // Two on one line, the first settled, and two that have no line any more.
    let on_line = ["settled", "open"].map(|body| thread("a.rs", Side::Right, Some(1), body));
    let without = ["was", "was too"].map(|body| thread("a.rs", Side::Right, None, body));
    pull.threads = on_line.into_iter().chain(without).collect();
    pull.threads[0].resolved = true;
    let opens = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, opens).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let go = |vcx: &mut VisualTestContext, index: usize| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.go_to_thread(index, window, cx)))
            .unwrap();
        vcx.run_until_parked();
    };
    let press = |vcx: &mut VisualTestContext, keys: &str| {
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let threads = &diff.read(cx).pull.as_ref().unwrap().threads;
            (threads.iter().map(|t| t.resolved)).collect::<Vec<_>>()
        })
    };

    go(vcx, 1);
    assert_eq!(press(vcx, "shift-r"), [true, true, false, false]);
    assert_eq!(press(vcx, "shift-r"), [true, false, false, false]);
    go(vcx, 0);
    assert_eq!(press(vcx, "shift-r"), [false, false, false, false]);
    assert_eq!(press(vcx, "shift-r"), [true, false, false, false]);
    // With the cursor just come to the line it is the one not settled.
    press(vcx, "up");
    let row = vcx.debug_bounds("row-1").unwrap();
    vcx.simulate_click(row.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(press(vcx, "shift-r"), [true, true, false, false]);
    assert_eq!(press(vcx, "shift-r"), [true, false, false, false]);

    // Those with no line, one after the other.
    go(vcx, 3);
    assert_eq!(press(vcx, "shift-r"), [true, false, false, true]);
    go(vcx, 2);
    assert_eq!(press(vcx, "shift-r"), [true, false, true, true]);
}

#[gpui::test]
fn a_double_click_asks_and_does_not_answer(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let sent = Arc::new(Mutex::new(Vec::<String>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                if query.starts_with("mutation") {
                    record.lock().unwrap().push(query.to_owned());
                }
                Ok(json!({"data": {}}))
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.threads = vec![thread("a.rs", Side::Right, Some(1), "a")];
    let opens = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, opens).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let press = |vcx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>, click_count| {
        let (button, modifiers) = (gpui::MouseButton::Left, gpui::Modifiers::none());
        vcx.simulate_event(gpui::MouseDownEvent {
            position: at,
            modifiers,
            button,
            click_count,
            first_mouse: false,
        });
        vcx.simulate_event(gpui::MouseUpEvent {
            position: at,
            modifiers,
            button,
            click_count,
        });
        vcx.run_until_parked();
    };

    let at = vcx.debug_bounds("delete-C_a").unwrap().center();
    press(vcx, at, 1);
    press(vcx, at, 2);
    let asked = vcx.update(|_, cx| diff.read(cx).pr.deleting.clone());
    assert_eq!(asked.as_deref(), Some("C_a"));
    assert_eq!(sent.lock().unwrap()[..], [""; 0]);
    press(vcx, at, 1);
    assert!(sent.lock().unwrap()[0].contains("deletePullRequestReviewComment("));

    vcx.update(|_, cx| diff.update(cx, |d, cx| d.show_actions(true, cx)));
    vcx.run_until_parked();
    let at = vcx.debug_bounds("merge-0").unwrap().center();
    press(vcx, at, 1);
    press(vcx, at, 2);
    assert!(vcx.update(|_, cx| diff.read(cx).pr.merging.is_some()));
    assert_eq!(sent.lock().unwrap().len(), 1);
}

#[gpui::test]
fn files_are_marked_viewed_here_and_on_github(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // GitHub refuses changes to b.rs.
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let refused = body["variables"]["path"] == "b.rs";
                keep(&record, &body);
                Ok(if refused {
                    json!({"errors": [{"message": "no"}]})
                } else {
                    json!({"data": {}})
                })
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull(&base_tip, &head, "Fix")),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let diff = diff.read(cx);
            let viewed = ["a.rs", "b.rs"].map(|p| diff.viewed(Path::new(p)).unwrap());
            (viewed, diff.pr.sync_error.clone())
        })
    };

    // One that changes no lines, a picture or a rename, is a part of it too.
    let share = |viewed_files, files, viewed_lines, lines| {
        let progress = detente_gui::diff::Progress {
            viewed_files,
            files,
            viewed_lines,
            lines,
        };
        progress.share()
    };
    assert_eq!(share(0, 4, 0, 0), 0.);
    assert_eq!(share(1, 4, 0, 0), 0.25);
    assert_eq!(share(1, 2, 8, 8), 0.9);
    assert_eq!([share(2, 2, 8, 8), share(0, 0, 0, 0)], [1., 1.]);
    let progress = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let p = diff.read(cx).progress().unwrap();
            (p.viewed_files, p.files, p.viewed_lines, p.lines)
        })
    };
    let counts = vcx.update(|_, cx| {
        diff.read(cx)
            .files
            .iter()
            .map(|f| (f.additions, f.deletions))
            .collect::<Vec<_>>()
    });
    assert_eq!(counts, [(1, 1), (1, 1)]);
    assert_eq!(progress(vcx), (1, 2, 2, 4));
    let unviewed = |vcx: &mut VisualTestContext, on| {
        vcx.update(|_, cx| {
            diff.update(cx, |d, cx| {
                d.pr.unviewed_only = on;
                d.listed(cx)
            })
        })
    };
    assert_eq!(unviewed(vcx, true), [1], "a.rs is viewed");
    assert_eq!(unviewed(vcx, false), [0, 1]);

    // a.rs is shown first and viewed: the key binding unmarks it.
    vcx.simulate_keystrokes("alt-v");
    vcx.run_until_parked();
    assert_eq!(state(vcx), ([Viewed::Unviewed, Viewed::Dismissed], None));
    assert_eq!(progress(vcx), (0, 2, 0, 4));
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.set_viewed(Path::new("b.rs"), true, cx)))
        .unwrap();
    vcx.run_until_parked();
    assert_eq!(
        state(vcx),
        (
            [Viewed::Unviewed, Viewed::Dismissed],
            Some("could not mark the file viewed: no".into())
        )
    );
    let refused =
        vcx.update(|_, cx| diff.update(cx, |d, cx| d.set_viewed(Path::new("c.rs"), true, cx)));
    assert_eq!(
        refused,
        Err("c.rs is not a file of the pull request".into())
    );

    let sent = sent.lock().unwrap();
    let calls: Vec<(bool, &Value)> = sent
        .iter()
        .map(|b| {
            let query = b["query"].as_str().unwrap();
            (query.contains("unmarkFileAsViewed"), &b["variables"])
        })
        .collect();
    assert_eq!(
        calls,
        [
            (true, &json!({"pull": "PR_12", "path": "a.rs"})),
            (false, &json!({"pull": "PR_12", "path": "b.rs"})),
        ]
    );
}

#[gpui::test]
fn marking_a_file_viewed_goes_to_the_next_one_not_viewed(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            Ok(Client::new(Box::new(|_| Ok(json!({"data": {}})))))
        })));
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    // a.rs is viewed, b.rs changed since it was.
    let opens = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull(&base_tip, &head, "Fix")),
        base: fork,
        pane: None,
    };
    run(cx, opens).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let state = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            let viewed = ["a.rs", "b.rs"].map(|p| d.viewed(Path::new(p)) == Some(Viewed::Viewed));
            (d.path().display().to_string(), viewed, d.notice.clone())
        })
    };
    let click = |vcx: &mut VisualTestContext| {
        let button = vcx.debug_bounds("file-viewed").unwrap().center();
        vcx.simulate_click(button, gpui::Modifiers::none());
    };
    // On a viewed file the button takes the mark back, and stays.
    click(vcx);
    assert_eq!(state(vcx), ("a.rs".into(), [false, false], None));
    click(vcx);
    assert_eq!(state(vcx), ("b.rs".into(), [true, false], None));
    // From the last file around to the first, also when the list leaves out those viewed.
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            d.pr.unviewed_only = true;
            d.set_viewed(Path::new("a.rs"), false, cx)
        })
    })
    .unwrap();
    vcx.simulate_keystrokes("alt-shift-v");
    assert_eq!(state(vcx), ("a.rs".into(), [false, true], None));
    vcx.simulate_keystrokes("alt-shift-v");
    let done = Some("no other file left to view".into());
    assert_eq!(state(vcx), ("a.rs".into(), [true, true], done));
}

#[gpui::test]
fn threads_are_replied_to_and_resolved_here_and_on_github(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // GitHub refuses changes to thread T_bad, and answers replies with the comment sent.
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                keep(&record, &body);
                let vars = &body["variables"];
                Ok(if vars["thread"] == "T_bad" {
                    json!({"errors": [{"message": "no"}]})
                } else if body["query"].as_str().unwrap().contains("Reply") {
                    json!({"data": {"addPullRequestReviewThreadReply": {"comment": {
                        "id": "C_r", "author": {"login": "me"}, "body": vars["body"],
                        "createdAt": "2026-12-06T00:00:00Z", "url": "u"}}}})
                } else {
                    json!({"data": {}})
                })
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.threads = vec![
        thread("a.rs", Side::Right, Some(1), "new"),
        thread("a.rs", Side::Left, Some(1), "bad"),
    ];
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            let threads = &d.pull.as_ref().unwrap().threads;
            let resolved: Vec<bool> = threads.iter().map(|t| t.resolved).collect();
            let comments: Vec<Vec<String>> = threads
                .iter()
                .map(|t| t.comments.iter().map(|c| c.body.clone()).collect())
                .collect();
            (resolved, comments, d.pr.replying, d.pr.sync_error.clone())
        })
    };

    // One at a time: sent together, the two go out in either order.
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.set_resolved(0, true, cx)))
        .unwrap();
    vcx.run_until_parked();
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.set_resolved(1, true, cx)))
        .unwrap();
    vcx.run_until_parked();
    let (resolved, _, _, error) = state(vcx);
    assert_eq!(resolved, [true, false], "the refused thread goes back");
    assert_eq!(error, Some("could not resolve the thread: no".into()));

    // Resolved threads show one line until expanded, and while replied to.
    let collapsed = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            (d.collapsed(0), d.collapsed(1))
        })
    };
    assert_eq!(collapsed(vcx), (true, false));
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.toggle_thread(0, cx)))
        .unwrap();
    assert_eq!(collapsed(vcx), (false, false));
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.toggle_thread(0, cx)))
        .unwrap();
    assert_eq!(collapsed(vcx), (true, false));
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.toggle_thread(9, cx)))
        .unwrap_err();

    let open = |vcx: &mut VisualTestContext, index| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_reply(index, window, cx)))
    };
    let write = |vcx: &mut VisualTestContext, text: &str| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_reply_text(text, window, cx)))
    };
    let send = |vcx: &mut VisualTestContext| {
        let result =
            vcx.update(|window, cx| diff.update(cx, |d, cx| d.send_reply(false, window, cx)));
        vcx.run_until_parked();
        result
    };
    assert_eq!(send(vcx), Err("no reply is open".into()));
    assert_eq!(open(vcx, Some(9)), Err("no review thread 9".into()));
    open(vcx, Some(0)).unwrap();
    assert_eq!(
        collapsed(vcx),
        (false, false),
        "a thread replied to shows in full"
    );
    write(vcx, "  ");
    assert_eq!(send(vcx), Err("the reply is empty".into()));
    write(vcx, "thanks");
    send(vcx).unwrap();
    let (_, comments, replying, error) = state(vcx);
    assert_eq!(comments[0], ["new", "thanks"]);
    assert_eq!((replying, error), (None, None), "the box closes once sent");

    open(vcx, Some(1)).unwrap();
    assert_eq!(
        vcx.update(|_, cx| diff.read(cx).reply_text(cx)),
        "",
        "a new box"
    );
    write(vcx, "maybe");
    send(vcx).unwrap();
    let (_, comments, replying, error) = state(vcx);
    assert_eq!(comments[1], ["bad"]);
    assert_eq!(replying, Some(1), "a refused reply stays open");
    assert_eq!(error, Some("could not reply: no".into()));
    assert_eq!(vcx.update(|_, cx| diff.read(cx).reply_text(cx)), "maybe");
    open(vcx, None).unwrap();
    assert_eq!(state(vcx).2, None);

    let sent = sent.lock().unwrap();
    let vars: Vec<&Value> = sent.iter().map(|b| &b["variables"]).collect();
    assert_eq!(
        vars,
        [
            &json!({"thread": "T_new"}),
            &json!({"thread": "T_bad"}),
            &json!({"thread": "T_new", "body": "thanks", "review": null}),
            &json!({"thread": "T_bad", "body": "maybe", "review": null}),
        ]
    );

    // What GitHub took is listed as the user's; what it refused is not.
    let mine: Vec<String> = vcx.update(|_, cx| {
        (w.workspace.read(cx).activity.iter())
            .filter(|a| a.owner == detente_core::command::Owner::User)
            .map(|a| a.summary())
            .collect()
    });
    assert_eq!(mine, ["resolve #12 a.rs:1", "reply #12 a.rs:1"]);
    drop(sent);

    // Text typed while the reply is sent stays, in the box still open.
    open(vcx, Some(0)).unwrap();
    write(vcx, "one");
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.send_reply(false, window, cx)))
        .unwrap();
    write(vcx, "one\ntwo");
    vcx.run_until_parked();
    let (_, comments, replying, _) = state(vcx);
    assert_eq!(comments[0], ["new", "thanks", "one"], "posted");
    assert_eq!(replying, Some(0));
    let left = vcx.update(|_, cx| diff.read(cx).reply_text(cx));
    assert_eq!(left, "two", "what was posted is not sent again with it");
}

#[gpui::test]
fn activity_in_a_pull_request_goes_to_its_thread_or_file(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            Ok(Client::new(Box::new(|_| Ok(json!({"data": {}})))))
        })));
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.threads = vec![
        thread("a.rs", Side::Right, Some(1), "new"),
        thread("a.rs", Side::Left, Some(1), "old"),
    ];
    let opens = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, opens).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());

    vcx.update(|_, cx| diff.update(cx, |d, cx| d.set_resolved(1, true, cx)))
        .unwrap();
    vcx.run_until_parked();
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.set_viewed(Path::new("b.rs"), true, cx)))
        .unwrap();
    vcx.run_until_parked();
    let listed: Vec<String> = vcx.update(|_, cx| {
        let activity = &w.workspace.read(cx).activity;
        activity.iter().map(|a| a.summary()).collect()
    });
    assert_eq!(
        listed,
        [
            "pull request #12 Fix",
            "resolve #12 a.rs:1",
            "viewed #12 b.rs"
        ]
    );

    let show = |vcx: &mut VisualTestContext, entry| {
        vcx.update(|window, cx| {
            (w.workspace).update(cx, |ws, cx| ws.show_activity(entry, window, cx))
        })
        .unwrap();
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            (d.path().display().to_string(), d.cursor_row())
        })
    };
    assert_eq!(show(vcx, 2).0, "b.rs");
    // On the removed line, not the line of that number in the new version.
    assert_eq!(show(vcx, 1), ("a.rs".into(), Some(Row::Removed { old: 1 })));
    assert!(!vcx.update(|_, cx| diff.read(cx).collapsed(1)), "in full");

    // A thread gone since: its file.
    show(vcx, 2);
    vcx.update(|_, cx| {
        diff.update(cx, |d, _| {
            d.pull.as_mut().unwrap().threads.remove(1);
        })
    });
    assert_eq!(show(vcx, 1).0, "a.rs");
    assert_eq!(vcx.update(|_, cx| diff.read(cx).notice.clone()), None);
}

#[gpui::test]
fn comments_are_edited_deleted_and_reacted_to(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // GitHub refuses changes to comment C_bad and takes the rest.
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                keep(&record, &body);
                let vars = &body["variables"];
                let query = body["query"].as_str().unwrap_or_default();
                Ok(if vars["id"] == "C_bad" || vars["subject"] == "C_bad" {
                    json!({"errors": [{"message": "no"}]})
                } else if query.contains("... on Reactable") {
                    json!({"data": {"viewer": {"login": "me"}, "node": {"reactionGroups": [
                        {"content": "HEART", "reactors": {"totalCount": 2,
                            "nodes": [{"login": "ann"}, {"login": "me"}]}},
                    ]}}})
                } else if query.contains("... on PullRequestReviewComment { body }") {
                    let text = if vars["id"] == "IC_1" { "top" } else { "new" };
                    json!({"data": {"node": {"body": text}}})
                } else {
                    json!({"data": {}})
                })
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    let mut first = thread("a.rs", Side::Right, Some(1), "new");
    first.comments.push(ReviewComment {
        id: "C_other".into(),
        author: Some("ann".into()),
        body: "theirs".into(),
        created_at: "2026-12-02T00:00:00Z".into(),
        url: "u".into(),
        pending: false,
        can_edit: false,
        can_delete: false,
        hiding: Default::default(),
        reactions: vec![Reaction {
            content: "heart".into(),
            count: 1,
            viewer: false,
        }],
    });
    pull.threads = vec![
        first,
        thread("a.rs", Side::Right, Some(1), "gone"),
        thread("a.rs", Side::Right, Some(1), "later"),
        thread("a.rs", Side::Right, Some(1), "bad"),
    ];
    pull.timeline = vec![TimelineItem {
        at: "2026-12-01T00:00:00Z".into(),
        actor: Some("me".into()),
        event: Event::Comment {
            id: "IC_1".into(),
            body: "top".into(),
            url: "u".into(),
            can_edit: true,
            can_delete: true,
            hiding: Default::default(),
            reactions: vec![],
        },
    }];
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    // The first thread's comments show in the conversation panel's list too.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.toggle_panel_thread(0, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    let bodies = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let pull = diff.read(cx).pull.clone().unwrap();
            let threads: Vec<Vec<String>> = (pull.threads.iter())
                .map(|t| t.comments.iter().map(|c| c.body.clone()).collect())
                .collect();
            let top: Vec<String> = pull
                .timeline
                .iter()
                .filter_map(|i| i.body())
                .map(String::from)
                .collect();
            (threads, top)
        })
    };
    let reactions = |vcx: &mut VisualTestContext, thread: usize, comment: usize| {
        vcx.update(|_, cx| {
            let pull = diff.read(cx).pull.clone().unwrap();
            (pull.threads[thread].comments[comment].reactions.iter())
                .map(|r| (r.content.clone(), r.count, r.viewer))
                .collect::<Vec<_>>()
        })
    };
    let error =
        |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).pr.sync_error.clone());
    let last = |sent: &Arc<Mutex<Vec<Value>>>| {
        let sent = sent.lock().unwrap();
        let body = sent.last().unwrap();
        (
            body["query"].as_str().unwrap().to_owned(),
            body["variables"].clone(),
        )
    };

    // Editing: only what GitHub allows, never to nothing.
    let edit = |vcx: &mut VisualTestContext, id: &str, panel: bool| {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| d.edit_comment(Some(id), panel, window, cx))
        })
    };
    let save = |vcx: &mut VisualTestContext, text: &str| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_edit_text(text, window, cx)));
        let result = vcx.update(|window, cx| diff.update(cx, |d, cx| d.save_edit(window, cx)));
        vcx.run_until_parked();
        result
    };
    assert_eq!(
        edit(vcx, "C_other", false),
        Err("GitHub does not let you edit that comment".into())
    );
    assert_eq!(save(vcx, "x"), Err("no comment is being edited".into()));
    edit(vcx, "C_new", false).unwrap();
    vcx.run_until_parked();
    assert_eq!(vcx.update(|_, cx| diff.read(cx).edit_text(cx)), "new");
    assert_eq!(
        save(vcx, "  "),
        Err("the comment is empty: delete it instead".into())
    );
    save(vcx, "newer").unwrap();
    assert_eq!(bodies(vcx).0[0], ["newer", "theirs"]);
    assert_eq!(vcx.update(|_, cx| diff.read(cx).pr.editing.clone()), None);
    let (query, vars) = last(&sent);
    assert!(query.contains("updatePullRequestReviewComment("), "{query}");
    assert_eq!(vars, json!({"id": "C_new", "body": "newer"}));
    edit(vcx, "IC_1", true).unwrap();
    vcx.run_until_parked();
    save(vcx, "edited").unwrap();
    assert_eq!(bodies(vcx).1, ["edited"]);
    assert!(last(&sent).0.contains("updateIssueComment("));
    edit(vcx, "C_bad", false).unwrap();
    save(vcx, "worse").unwrap();
    assert_eq!(bodies(vcx).0[3], ["bad"]);
    assert_eq!(error(vcx), Some("could not edit the comment: no".into()));
    assert_eq!(
        vcx.update(|_, cx| diff.read(cx).pr.editing.clone()),
        Some(("C_bad".into(), false)),
        "a refused edit stays open"
    );
    // Not lost to editing another comment, nor to editing it again, as from the panel.
    let other = "the edit of another comment is not saved: save or cancel that first";
    assert_eq!(edit(vcx, "C_new", false), Err(other.into()));
    edit(vcx, "C_bad", true).unwrap();
    let typed = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            (d.pr.editing.clone(), d.edit_text(cx))
        })
    };
    assert_eq!(
        typed(vcx),
        (Some(("C_bad".into(), true)), "worse".to_owned())
    );
    assert!(
        vcx.update(|_, cx| diff.read(cx).has_unsent(cx)),
        "and counts as unsent"
    );
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.edit_comment(None, false, window, cx)))
        .unwrap();

    // Reactions change here at once, and go back when GitHub refuses.
    let react = |vcx: &mut VisualTestContext, id: &str, content: &str| {
        let result =
            vcx.update(|_, cx| diff.update(cx, |d, cx| d.toggle_reaction(id, content, cx)));
        vcx.run_until_parked();
        result
    };
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.toggle_reactions("C_other", cx)));
    vcx.run_until_parked();
    assert_eq!(
        vcx.update(|_, cx| diff.read(cx).pr.reacting.clone()),
        Some("C_other".into())
    );
    react(vcx, "C_other", "heart").unwrap();
    assert_eq!(reactions(vcx, 0, 1), [("heart".into(), 2, true)]);
    assert_eq!(vcx.update(|_, cx| diff.read(cx).pr.reacting.clone()), None);
    // Escape closes them, with the keys in the diff or in the panel.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_conversation(true, window, cx)));
    for in_panel in [false, true] {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| d.toggle_reactions("IC_1", cx));
            match in_panel {
                true => diff.update(cx, |d, cx| d.quote("said", window, cx)),
                false => diff.read(cx).focus_handle(cx).focus(window, cx),
            }
        });
        vcx.run_until_parked();
        assert!(vcx.update(|_, cx| diff.read(cx).pr.reacting.is_some()));
        vcx.simulate_keystrokes("escape");
        let closed = vcx.update(|_, cx| diff.read(cx).pr.reacting.is_none());
        assert!(closed, "in the panel: {in_panel}");
    }
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.set_comment_text("", window, cx);
            d.show_conversation(false, window, cx);
        })
    });
    let (query, vars) = last(&sent);
    assert!(query.contains("addReaction("), "{query}");
    assert_eq!(vars, json!({"subject": "C_other", "content": "HEART"}));

    // Who left one is asked for once the mouse rests on it, and said beside it.
    let none = gpui::Modifiers::none();
    let rest = |vcx: &mut VisualTestContext| {
        (vcx.executor()).advance_clock(std::time::Duration::from_secs(1));
        vcx.run_until_parked();
    };
    let asked = |sent: &Arc<Mutex<Vec<Value>>>| {
        let sent = sent.lock().unwrap();
        let asks = |body: &&Value| body["query"].as_str().unwrap().contains("... on Reactable");
        sent.iter().filter(asks).count()
    };
    let heart = vcx.debug_bounds("reaction-heart-C_other").unwrap();
    vcx.simulate_mouse_move(heart.center(), None, none);
    assert_eq!(asked(&sent), 0, "not while it passes");
    rest(vcx);
    assert_eq!(asked(&sent), 1);
    assert_eq!(last(&sent).1, json!({"subject": "C_other"}));
    assert!(vcx.debug_bounds("heart: ann and you").is_some());
    let away = gpui::point(heart.right() + gpui::px(300.), heart.center().y);
    vcx.simulate_mouse_move(away, None, none);
    rest(vcx);
    assert!(vcx.debug_bounds("heart: ann and you").is_none());
    assert_eq!(asked(&sent), 1);
    react(vcx, "C_other", "thumbs_up").unwrap();
    assert_eq!(
        reactions(vcx, 0, 1),
        [("thumbs_up".into(), 1, true), ("heart".into(), 2, true)]
    );
    react(vcx, "C_other", "thumbs_up").unwrap();
    assert!(last(&sent).0.contains("removeReaction("));
    assert_eq!(reactions(vcx, 0, 1), [("heart".into(), 2, true)]);
    react(vcx, "C_bad", "eyes").unwrap();
    assert_eq!(reactions(vcx, 3, 0), []);
    assert_eq!(error(vcx), Some("could not react: no".into()));
    assert_eq!(
        react(vcx, "C_new", "shrug"),
        Err("no reaction shrug".into())
    );

    // Deleting asks first; a thread left empty goes, and the reply box stays on its thread.
    let delete = |vcx: &mut VisualTestContext, id: &str| {
        let result = vcx.update(|_, cx| diff.update(cx, |d, cx| d.delete_comment(id, cx)));
        vcx.run_until_parked();
        result
    };
    assert_eq!(
        delete(vcx, "C_other"),
        Err("GitHub does not let you delete that comment".into())
    );
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.ask_delete(Some("C_new"), cx)));
    vcx.run_until_parked();
    delete(vcx, "C_new").unwrap();
    assert_eq!(vcx.update(|_, cx| diff.read(cx).pr.deleting.clone()), None);
    assert_eq!(bodies(vcx).0[0], ["theirs"], "the thread keeps the rest");
    assert!(last(&sent).0.contains("deletePullRequestReviewComment("));
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_reply(Some(2), window, cx)))
        .unwrap();
    delete(vcx, "C_gone").unwrap();
    let (threads, _) = bodies(vcx);
    assert_eq!(threads, [vec!["theirs"], vec!["later"], vec!["bad"]]);
    assert_eq!(vcx.update(|_, cx| diff.read(cx).pr.replying), Some(1));
    delete(vcx, "C_bad").unwrap();
    assert_eq!(bodies(vcx).0.len(), 3, "refused");
    assert_eq!(error(vcx), Some("could not delete the comment: no".into()));
    delete(vcx, "IC_1").unwrap();
    assert!(bodies(vcx).1.is_empty());
    let (query, vars) = last(&sent);
    assert!(query.contains("deleteIssueComment("), "{query}");
    assert_eq!(vars, json!({"id": "IC_1"}));
}

/// A transparent PNG one pixel wide and high.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

#[gpui::test]
fn accounts_on_github_com_show_their_pictures(cx: &mut TestAppContext) {
    use detente_core::avatars::Avatars;

    cx.update(detente_gui::init);
    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    let record = asked.clone();
    cx.update(|cx| {
        let source = Avatars::with(None, move |login| {
            record.lock().unwrap().push(login.to_owned());
            Ok((login != "cy").then(|| PNG.to_vec()))
        });
        detente_gui::avatars::init(source, cx);
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let reviewer = |name: &str, state: Option<&str>, id: Option<&str>| Reviewer {
        name: name.into(),
        state: state.map(str::to_owned),
        user_id: id.map(str::to_owned),
        still_against: false,
    };
    let mut show = |host: &str, number: u64, pictures: bool| {
        let mut pull = pull(&base_tip, &head, "Fix");
        pull.repository.host = host.into();
        pull.number = number;
        pull.reviewers = vec![
            reviewer("Bob (Bob B)", Some("approved"), Some("U_bob")),
            reviewer("cy", None, Some("U_cy")),
            // A team.
            reviewer("core", None, None),
        ];
        cx.update(|cx| {
            let mut settings = detente_gui::settings::settings(cx);
            settings.github.avatars = pictures;
            detente_gui::settings::set(settings, cx);
        });
        run(
            cx,
            Command::OpenPr {
                repo: d.to_path_buf(),
                pull: Box::new(pull),
                base: fork.clone(),
                pane: None,
            },
        )
        .unwrap();
        let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
        let mut vcx = VisualTestContext::from_window(w.handle, cx);
        vcx.run_until_parked();
        let shown = ["picture-bob", "picture-cy", "picture-core"]
            .map(|picture| vcx.debug_bounds(picture).is_some());
        let mut asked = std::mem::take(&mut *asked.lock().unwrap());
        asked.sort();
        (shown, asked)
    };

    let (none, no_one) = ([false; 3], Vec::<String>::new());
    assert_eq!(show("ghe.example.com", 1, true), (none, no_one.clone()));
    assert_eq!(show("github.com", 2, false), (none, no_one.clone()));
    let (shown, asked) = show("github.com", 3, true);
    assert_eq!(shown, [true, false, false]);
    assert!(asked.contains(&"bob".into()) && asked.contains(&"cy".into()));
    assert!(!asked.contains(&"core".into()), "{asked:?}");
    // Each is asked for once.
    assert_eq!(show("github.com", 4, true), (shown, no_one));
}

#[gpui::test]
fn a_description_shows_the_pictures_on_github(cx: &mut TestAppContext) {
    use detente_core::pictures::Picture;

    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let show = |cx: &mut TestAppContext, number: u64| {
        let mut pull = pull(&base_tip, &head, "Fix");
        pull.number = number;
        pull.body = "![before](https://github.com/user-attachments/assets/a-1)\n\n\
                     <img width=\"8\" src=\"https://github.com/user-attachments/assets/a-2\">\n\n\
                     ![again](https://github.com/user-attachments/assets/a-1)\n\n\
                     ![gone](https://github.com/user-attachments/assets/a-3)\n\n\
                     <picture><source media=\"(prefers-color-scheme: dark)\" \
                     srcset=\"https://github.com/user-attachments/assets/dark\">\
                     <img src=\"https://github.com/user-attachments/assets/light\"></picture>\n\n\
                     ![elsewhere](https://evil.example/a.png)"
            .into();
        let repo = d.to_path_buf();
        let command = Command::OpenPr {
            repo,
            pull: Box::new(pull),
            base: fork.clone(),
            pane: None,
        };
        run(cx, command).unwrap();
        let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
        VisualTestContext::from_window(w.handle, cx).run_until_parked();
    };
    // Nothing reads them.
    show(cx, 1);
    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    let record = asked.clone();
    cx.update(|cx| {
        let read = move |url: &str| {
            let name = url.rsplit('/').next().unwrap().to_owned();
            record.lock().unwrap().push(name.clone());
            (name != "a-3")
                .then(|| Picture::new(PNG.to_vec()).unwrap())
                .ok_or_else(|| "GitHub answered 404".into())
        };
        detente_gui::web_pictures::init(read, cx);
    });
    // Each once, also when it could not be read.
    for number in [2, 3] {
        show(cx, number);
        let mut asked = asked.lock().unwrap().clone();
        asked.sort();
        assert_eq!(asked, ["a-1", "a-2", "a-3", "light"]);
    }
    let dark = gpui::component::ThemeMode::Dark;
    cx.update(|cx| gpui::component::Theme::change(dark, None, cx));
    show(cx, 4);
    let last = asked.lock().unwrap().last().cloned();
    assert_eq!(last.as_deref(), Some("dark"));
}

#[gpui::test]
fn details_in_a_description_are_folded_until_clicked(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.body = "<details>\n<summary>More</summary>\n\n\
                 <details open><summary>#7</summary>\n\ntext\n</details>\n\n</details>"
        .into();
    let command = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, command).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = &mut VisualTestContext::from_window(w.handle, cx);
    vcx.run_until_parked();
    let summary = vcx.debug_bounds("details-More").expect("its summary");
    assert!(vcx.debug_bounds("details-#7").is_none());
    vcx.simulate_click(summary.center(), Modifiers::none());
    vcx.run_until_parked();
    let inner = vcx.debug_bounds("details-#7").expect("what it holds");
    vcx.simulate_click(summary.center(), Modifiers::none());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("details-#7").is_none());

    // A link clicked with secondary held opens in the browser.
    vcx.simulate_click(summary.center(), Modifiers::none());
    vcx.run_until_parked();
    let link = inner.origin + gpui::point(gpui::px(24.), inner.size.height / 2.);
    let secondary = vcx.update(|_, cx| Modifiers::secondary_key(cx));
    vcx.simulate_click(link, secondary);
    vcx.run_until_parked();
    let page = vcx.opened_url().expect("the page");
    assert!(page.ends_with("/issues/7"), "{page}");
}

#[gpui::test]
fn a_task_in_a_description_is_ticked_with_a_click(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    let text = "- [x] done #7\n- [ ] left";
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                if query.contains("updatePullRequest(") {
                    record.lock().unwrap().push(body["variables"].clone());
                } else if query.contains("... on Issue { body }") {
                    // Written on since it was read.
                    let body = format!("New.\n\n{text}");
                    return Ok(json!({"data": {"node": {"body": body}}}));
                }
                Ok(json!({"data": {}}))
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.body = text.into();
    pull.can_edit = true;
    let command = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, command).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = &mut VisualTestContext::from_window(w.handle, cx);
    vcx.run_until_parked();
    // The boxes are at the start of the card's last lines.
    let card = vcx.debug_bounds("pull-body").expect("the description");
    let mut up = 8.;
    while sent.lock().unwrap().is_empty() && up < 40. {
        let at = card.bottom_left() + gpui::point(gpui::px(16.), gpui::px(-up));
        vcx.simulate_click(at, Modifiers::none());
        vcx.run_until_parked();
        up += 6.;
    }
    let body = "New.\n\n- [x] done #7\n- [x] left";
    assert_eq!(
        *sent.lock().unwrap(),
        [json!({"pull": "PR_12", "body": body})]
    );
    let shown = vcx.update(|_, cx| {
        let view = w.workspace.read(cx).active_view().unwrap().diff().unwrap();
        view.read(cx).pull.as_ref().unwrap().body.clone()
    });
    assert_eq!(shown, "- [x] done #7\n- [x] left");
}

#[gpui::test]
fn pull_requests_are_merged_closed_rerequested_and_checked_out(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // GitHub refuses a rebase merge (the branch moved) and takes the other changes; reading the
    // pull request again fails, as nothing here answers it.
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let read = Arc::new(Mutex::new(0));
    let (record, count) = (sent.clone(), read.clone());
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let (record, count) = (record.clone(), count.clone());
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                match query.starts_with("mutation") {
                    true => record.lock().unwrap().push(body.clone()),
                    false => *count.lock().unwrap() += 1,
                }
                Ok(if body["variables"]["method"] == "REBASE" {
                    json!({"errors": [{"message": "Head branch was modified"}]})
                } else {
                    json!({"data": {}})
                })
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.reviewers = vec![
        Reviewer {
            name: "bob".into(),
            state: Some("changes_requested".into()),
            user_id: Some("U_bob".into()),
            still_against: false,
        },
        Reviewer {
            name: "core".into(),
            state: None,
            user_id: None,
            still_against: false,
        },
    ];
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let act = |vcx: &mut VisualTestContext, action: PullAction| {
        let result =
            vcx.update(|window, cx| diff.update(cx, |d, cx| d.pull_action(action, window, cx)));
        vcx.run_until_parked();
        result
    };
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            (d.pr.actions_open, d.notice.clone(), d.pr.sync_error.clone())
        })
    };
    let last = |sent: &Arc<Mutex<Vec<Value>>>| {
        let sent = sent.lock().unwrap();
        let body = sent.last().unwrap().clone();
        (
            body["query"].as_str().unwrap().to_owned(),
            body["variables"].clone(),
        )
    };

    // The header says who asked for changes, beside the state; no one approved.
    assert!(vcx.debug_bounds("reviews-changes_requested").is_some());
    assert!(vcx.debug_bounds("reviews-approved").is_none());

    // Only what the state allows.
    assert_eq!(
        act(vcx, PullAction::Ready),
        Err("the pull request is open".into())
    );
    assert_eq!(
        act(vcx, PullAction::Reopen),
        Err("the pull request is open".into())
    );

    // The actions and the box submitting the review take each other's place.
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.show_actions(true, cx)));
    let panels = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| (diff.read(cx).pr.actions_open, diff.read(cx).pr.finishing))
    };
    assert_eq!(panels(vcx), (true, false));
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_finish(true, window, cx)));
    assert_eq!(panels(vcx), (false, true));

    // A merge asks to confirm, and expects the head shown.
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.show_actions(true, cx)));
    assert_eq!(panels(vcx), (true, false));
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.ask_merge(Some(MergeMethod::Rebase), window, cx)
        })
    });
    vcx.run_until_parked();
    let before = *read.lock().unwrap();
    act(vcx, PullAction::Merge(MergeMethod::Rebase)).unwrap();
    assert_eq!(
        shown(vcx),
        (
            true,
            None,
            Some("could not merge: Head branch was modified".into())
        ),
        "the panel stays open"
    );
    assert_eq!(vcx.update(|_, cx| diff.read(cx).pr.merging), None);
    // It may have been pushed to: it is read again, which leaves what went wrong.
    assert!(*read.lock().unwrap() > before);
    act(vcx, PullAction::Merge(MergeMethod::Squash)).unwrap();
    let (open, notice, error) = shown(vcx);
    assert_eq!(
        (open, notice.as_deref()),
        (false, Some("the pull request was squashed and merged"))
    );
    assert!(
        error.unwrap().starts_with("could not refresh"),
        "it is read again"
    );
    let (query, vars) = last(&sent);
    assert!(query.contains("mergePullRequest("), "{query}");
    assert_eq!(
        vars,
        json!({"pull": "PR_12", "method": "SQUASH", "head": head})
    );
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| diff.read(cx).pull.as_ref().unwrap().state)
    };
    assert_eq!(state(vcx), PullState::Merged, "shown before it is read");
    vcx.update(|_, cx| {
        diff.update(cx, |d, _| {
            d.pull.as_mut().unwrap().state = PullState::Open;
        })
    });
    act(vcx, PullAction::Close).unwrap();
    assert_eq!(shown(vcx).1.as_deref(), Some("the pull request was closed"));
    assert_eq!(state(vcx), PullState::Closed);
    assert!(last(&sent).0.contains("closePullRequest("));

    // A reviewer who reviewed is asked again; a team cannot be.
    let request = |vcx: &mut VisualTestContext, user: &str| {
        let result = vcx.update(|_, cx| diff.update(cx, |d, cx| d.request_review(user, cx)));
        vcx.run_until_parked();
        result
    };
    assert_eq!(request(vcx, "U_x"), Err("no reviewer U_x".into()));
    request(vcx, "U_bob").unwrap();
    let states: Vec<(Option<String>, bool)> = vcx.update(|_, cx| {
        let pull = diff.read(cx).pull.clone().unwrap();
        let of = |r: Reviewer| (r.state, r.still_against);
        pull.reviewers.into_iter().map(of).collect()
    });
    assert_eq!(states, [(None, true), (None, false)], "bob is requested");
    // What he asked for stands until he reviews again.
    assert!(vcx.debug_bounds("reviews-changes_requested").is_some());
    assert!(vcx.debug_bounds("asked-again").is_some());
    assert_eq!(last(&sent).1, json!({"pull": "PR_12", "user": "U_bob"}));

    // Only what the viewer may do is offered.
    let rows = |vcx: &mut VisualTestContext, permission: &str| {
        vcx.update(|_, cx| {
            diff.update(cx, |d, cx| {
                let pull = d.pull.as_mut().unwrap();
                pull.state = detente_core::github::PullState::Open;
                pull.permission = permission.into();
                d.show_actions(true, cx);
            })
        });
        vcx.run_until_parked();
        [
            "actions-Merge",
            "convert-to-draft",
            "close-pull",
            "not-yours",
        ]
        .map(|part| vcx.debug_bounds(part).is_some())
    };
    assert_eq!(rows(vcx, "write"), [true, true, true, false]);
    assert_eq!(rows(vcx, "triage"), [false, false, true, true]);
    assert_eq!(rows(vcx, "read"), [false, false, false, true]);

    // Checking out switches the work tree to the head branch.
    assert_eq!(git(d, &["branch", "--show-current"]), "main");
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.check_out_pull(window, cx)))
        .unwrap();
    vcx.run_until_parked();
    assert_eq!(shown(vcx).1.as_deref(), Some("switched to branch fix"));
    assert_eq!(git(d, &["branch", "--show-current"]), "fix");

    // It is not checked out twice.
    let beside = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| diff.update(cx, |d, cx| d.show_actions(true, cx)));
        vcx.run_until_parked();
        let button = vcx.debug_bounds("check-out-beside").unwrap();
        vcx.simulate_click(button.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
        shown(vcx)
    };
    let windows = |vcx: &mut VisualTestContext| {
        let folder = |window: &WorkspaceWindow, cx: &gpui::App| {
            let root = window.workspace.read(cx).tree_repository(cx);
            root.and_then(|root| Some(root.file_name()?.to_string_lossy().into_owned()))
        };
        vcx.update(|_, cx| {
            let windows = &cx.global::<Instance>().windows;
            (windows.iter().map(|window| folder(window, cx))).collect::<Vec<_>>()
        })
    };
    let (_, _, refused) = beside(vcx);
    assert!(refused.unwrap().ends_with("it is checked out here"));
    assert_eq!(windows(vcx).len(), 1);
    // In a folder of its own it has a window, the same one the next time.
    git(d, &["switch", "-q", "main"]);
    let name = format!("{}-fix", d.file_name().unwrap().to_string_lossy());
    let folder = d.with_file_name(&name);
    for said in ["checked out fix in ", "fix is checked out in "] {
        let (open, notice, error) = beside(vcx);
        assert_eq!((open, error), (false, None));
        assert!(notice.unwrap().starts_with(said));
        assert_eq!(windows(vcx)[1..], [Some(name.clone())]);
    }
    assert_eq!(git(&folder, &["branch", "--show-current"]), "fix");
    assert_eq!(git(d, &["branch", "--show-current"]), "main");
    std::fs::remove_dir_all(folder).unwrap();
}

#[gpui::test]
fn a_branch_checked_out_moves_to_the_newest_commit(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    git(d, &["branch", "-f", "fix", &fork]);
    for (name, value) in [("user.name", "t"), ("user.email", "t@example.com")] {
        git(d, &["config", name, value]);
    }
    let open = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull(&base_tip, &head, "Fix")),
        base: fork.clone(),
        pane: None,
    };
    run(cx, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let at = |rev: &str| git(d, &["rev-parse", rev]);

    // A commit made with no branch checked out is not left on none unasked.
    git(d, &["switch", "-q", "--detach"]);
    git(d, &["commit", "-q", "--allow-empty", "-m", "loose"]);
    let loose = at("HEAD");
    for (answer, moved) in [("Cancel", &fork), ("Leave", &head)] {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.check_out_pull(window, cx)))
            .unwrap();
        vcx.run_until_parked();
        let (title, detail) = vcx.pending_prompt().expect("a question");
        assert_eq!(title, "Leave 1 commit on no branch?");
        let keep = format!(
            "Cancel and make a branch at {} first to keep it.",
            &loose[..7]
        );
        assert!(detail.ends_with(&keep), "{detail}");
        assert_eq!(at("HEAD"), loose);
        vcx.simulate_prompt_answer(answer);
        vcx.run_until_parked();
        assert_eq!(&at("fix"), moved);
    }
    assert_eq!(git(d, &["branch", "--show-current"]), "fix");
    git(d, &["switch", "-q", "main"]);
    git(d, &["branch", "-f", "fix", &fork]);

    // Changes that would be lost are stashed first, when asked to.
    std::fs::write(d.join("a.rs"), "mine\n").unwrap();
    for (answer, moved) in [("Cancel", &fork), ("Stash and Switch", &head)] {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.check_out_pull(window, cx)))
            .unwrap();
        vcx.run_until_parked();
        let (title, _) = vcx.pending_prompt().expect("a question");
        assert_eq!(title, "Stash your changes and switch to fix?");
        vcx.simulate_prompt_answer(answer);
        vcx.run_until_parked();
        assert_eq!(&at("fix"), moved);
    }
    let said = vcx.update(|_, cx| diff.read(cx).notice.clone()).unwrap();
    let forward = format!(
        "switched to branch fix and moved it forward 1 commit to {}: it was at {}",
        &head[..7],
        &fork[..7]
    );
    assert_eq!(said, forward);
    assert_eq!(git(d, &["branch", "--show-current"]), "fix");
    let kept = git(d, &["stash", "list", "--format=%gs"]);
    assert_eq!(kept, "On main: before switching to fix");
}

#[gpui::test]
fn the_header_says_what_stands_in_the_way_of_merging(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // GitHub has worked out that it conflicts the third time it is asked again.
    let answers = Arc::new(Mutex::new(vec!["DIRTY", "UNKNOWN", "UNKNOWN"]));
    let said = answers.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let said = said.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                // Not what else is read, as the stack.
                let query = body["query"].as_str().unwrap();
                let state = match query.contains("PullRequest { updatedAt") {
                    true => said.lock().unwrap().pop().unwrap_or("UNKNOWN"),
                    false => "UNKNOWN",
                };
                let mergeable = match state {
                    "DIRTY" => "CONFLICTING",
                    _ => "UNKNOWN",
                };
                Ok(json!({"data": {"node": {"updatedAt": "T1", "state": "OPEN",
                    "mergeable": mergeable, "mergeStateStatus": state}}}))
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.updated_at = Some("T1".into());
    pull.merge_state = Some(MergeState::Unknown);
    pull.merge_methods = vec![MergeMethod::Rebase];
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| diff.read(cx).pull.as_ref().unwrap().merge_state)
    };
    assert!(vcx.debug_bounds("merge-conflicts").is_none());
    let wait = |vcx: &mut VisualTestContext, times: usize| {
        for _ in 0..times {
            vcx.executor()
                .advance_clock(std::time::Duration::from_secs(4));
            vcx.run_until_parked();
        }
    };
    wait(vcx, 1);
    assert_eq!(state(vcx), Some(MergeState::Unknown));
    wait(vcx, 4);
    assert_eq!(state(vcx), Some(MergeState::Conflicts));
    // What was known stays while it is worked out again.
    wait(vcx, 20);
    assert_eq!(state(vcx), Some(MergeState::Conflicts));
    let chip = vcx.debug_bounds("merge-conflicts").unwrap();

    // It opens the actions, which say why, in rows.
    vcx.simulate_click(chip.center(), gpui::Modifiers::none());
    assert!(vcx.update(|_, cx| diff.read(cx).pr.actions_open));
    let height = |vcx: &mut VisualTestContext, part: &'static str| {
        vcx.debug_bounds(part).map(|bounds| bounds.size.height)
    };
    assert!(height(vcx, "standing").unwrap() > gpui::px(0.));
    assert!(height(vcx, "merge-note").is_none(), "said by the line");
    let tops = ["actions-Merge", "actions-Pull request", "actions-Local"]
        .map(|row| vcx.debug_bounds(row).unwrap().origin.y);
    assert!(tops.is_sorted(), "{tops:?}");
}

#[gpui::test]
fn a_merge_commit_is_worded_before_confirming_and_the_branch_deleted(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // GitHub refuses to delete the branch.
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                if query.starts_with("mutation") {
                    record.lock().unwrap().push(body.clone());
                }
                Ok(if query.contains("deleteRef") {
                    json!({"errors": [{"message": "Reference is protected"}]})
                } else {
                    json!({"data": {}})
                })
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    let message = |headline: &str| {
        Some(MergeMessage {
            headline: headline.into(),
            body: "because".into(),
        })
    };
    pull.merge_message = message("Merge pull request #12");
    pull.squash_message = message("Fix (#12)");
    pull.head_ref_id = Some("REF_1".into());
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let ask = |vcx: &mut VisualTestContext, method| {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.show_actions(true, cx);
                d.ask_merge(Some(method), window, cx);
            })
        });
        vcx.run_until_parked();
    };
    let title = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| diff.read(cx).pr.merge_title.read(cx).value().to_string())
    };
    let write = |vcx: &mut VisualTestContext, text: &'static str| {
        vcx.update(|window, cx| {
            let input = diff.read(cx).pr.merge_title.clone();
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        });
        vcx.run_until_parked();
    };
    let unsent = |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).has_unsent(cx));
    let merge = |vcx: &mut VisualTestContext, method| {
        let result = vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.pull_action(PullAction::Merge(method), window, cx)
            })
        });
        vcx.run_until_parked();
        result
    };

    // A rebase makes no commit to word.
    ask(vcx, MergeMethod::Rebase);
    assert!(vcx.debug_bounds("merge-message").is_none());
    assert!(vcx.debug_bounds("delete-branch").is_some());

    ask(vcx, MergeMethod::Merge);
    assert!(vcx.debug_bounds("merge-message").is_some());
    assert_eq!(title(vcx), "Merge pull request #12");
    assert!(!unsent(vcx));
    ask(vcx, MergeMethod::Squash);
    assert_eq!(title(vcx), "Fix (#12)");

    write(vcx, " ");
    assert!(unsent(vcx));
    assert_eq!(
        merge(vcx, MergeMethod::Squash),
        Err("the commit title is empty".into())
    );
    write(vcx, "Fix it (#12)");
    let checkbox = vcx.debug_bounds("delete-branch").unwrap();
    vcx.simulate_click(checkbox.center(), gpui::Modifiers::none());
    assert!(vcx.update(|_, cx| diff.read(cx).pr.delete_branch));
    // Another action, and closing the actions, leave what is written for the merge.
    for action in [PullAction::Draft, PullAction::Ready] {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.pull_action(action, window, cx).unwrap();
            })
        });
        vcx.run_until_parked();
    }
    assert!(!vcx.update(|_, cx| diff.read(cx).pr.actions_open));
    sent.lock().unwrap().clear();
    ask(vcx, MergeMethod::Squash);
    assert_eq!(title(vcx), "Fix it (#12)");
    assert!(vcx.update(|_, cx| diff.read(cx).pr.delete_branch));
    merge(vcx, MergeMethod::Squash).unwrap();
    let mutations: Vec<Value> = (sent.lock().unwrap().iter())
        .map(|body| body["variables"].clone())
        .collect();
    assert_eq!(
        mutations,
        [
            json!({"pull": "PR_12", "method": "SQUASH", "head": head,
                "headline": "Fix it (#12)", "body": "because"}),
            json!({"branch": "REF_1"}),
        ]
    );
    assert_eq!(
        vcx.update(|_, cx| diff.read(cx).notice.clone()).as_deref(),
        Some("merged; could not delete the branch: Reference is protected")
    );
    assert!(!unsent(vcx));
    assert!(!vcx.update(|_, cx| diff.read(cx).pr.delete_branch));
}

#[gpui::test]
fn the_buttons_stay_in_place_as_github_answers(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.merge_state = Some(MergeState::Unknown);
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.show_actions(true, cx)));
    vcx.run_until_parked();
    let places = |vcx: &mut VisualTestContext| {
        ["merge-0", "convert-to-draft", "close-pull"]
            .map(|name| vcx.debug_bounds(name).unwrap().origin)
    };
    let before = places(vcx);
    assert!(vcx.debug_bounds("merge-note").is_none());
    // The checks begin, and the base moves on.
    for state in [MergeState::Unstable, MergeState::Behind] {
        vcx.update(|_, cx| {
            diff.update(cx, |d, cx| {
                let pull = d.pull.as_mut().unwrap();
                pull.merge_state = Some(state);
                pull.can_update_branch = true;
                cx.notify();
            })
        });
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("merge-note").is_some(), "{state:?}");
        assert!(vcx.debug_bounds("update-branch").is_some());
        assert_eq!(places(vcx), before, "{state:?}");
    }
}

#[gpui::test]
fn auto_merge_is_turned_on_and_off_and_a_pull_request_made_a_draft(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                if query.starts_with("mutation") {
                    record.lock().unwrap().push(body.clone());
                }
                Ok(json!({"data": {}}))
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.merge_state = Some(MergeState::Blocked);
    pull.can_enable_auto_merge = true;
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let button = vcx.debug_bounds(name).unwrap();
        vcx.simulate_click(button.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let last = |sent: &Arc<Mutex<Vec<Value>>>| {
        let sent = sent.lock().unwrap();
        let body = sent.last().unwrap().clone();
        (
            body["query"].as_str().unwrap().to_owned(),
            body["variables"].clone(),
        )
    };
    let notice = |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).notice.clone());
    let refused = |vcx: &mut VisualTestContext, action| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.pull_action(action, window, cx)))
    };

    assert!(vcx.debug_bounds("auto-merge").is_none());
    assert_eq!(
        refused(vcx, PullAction::DisableAutoMerge),
        Err("auto-merge cannot be turned off".into())
    );
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.show_actions(true, cx);
            d.ask_merge(Some(MergeMethod::Squash), window, cx);
        })
    });
    vcx.run_until_parked();
    click(vcx, "merge-when-ready");
    let (query, vars) = last(&sent);
    assert!(query.contains("enablePullRequestAutoMerge"), "{query}");
    assert_eq!(
        vars,
        json!({"pull": "PR_12", "method": "SQUASH", "head": head})
    );
    assert_eq!(
        notice(vcx).as_deref(),
        Some("the pull request was set to merge when it is ready")
    );

    // As it is read once GitHub has it on.
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            let pull = d.pull.as_mut().unwrap();
            pull.auto_merge = Some(AutoMerge {
                method: MergeMethod::Squash,
                by: Some("me".into()),
            });
            pull.can_enable_auto_merge = false;
            pull.can_disable_auto_merge = true;
            d.show_actions(true, cx);
        })
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("auto-merge").is_some());
    assert!(vcx.debug_bounds("auto-merge-note").is_some());
    assert_eq!(
        refused(vcx, PullAction::AutoMerge(MergeMethod::Squash)),
        Err("auto-merge cannot be turned on".into())
    );
    click(vcx, "disable-auto-merge");
    let (query, vars) = last(&sent);
    assert!(query.contains("disablePullRequestAutoMerge"), "{query}");
    assert_eq!(vars, json!({"pull": "PR_12"}));

    vcx.update(|_, cx| diff.update(cx, |d, cx| d.show_actions(true, cx)));
    vcx.run_until_parked();
    click(vcx, "convert-to-draft");
    let (query, vars) = last(&sent);
    assert!(query.contains("convertPullRequestToDraft"), "{query}");
    assert_eq!(vars, json!({"pull": "PR_12"}));
    assert_eq!(
        notice(vcx).as_deref(),
        Some("the pull request was converted to a draft")
    );
}

#[gpui::test]
fn a_pull_requests_title_description_and_base_are_changed(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // GitHub refuses the title "no".
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                if query.starts_with("mutation") {
                    record.lock().unwrap().push(body.clone());
                }
                if body["variables"]["base"] == "fix" {
                    return Err("GitHub did not answer: timeout: global".into());
                }
                Ok(if body["variables"]["title"] == "no" {
                    json!({"errors": [{"message": "Title is taken"}]})
                } else if query.contains("... on PullRequest { title body }") {
                    json!({"data": {"node": {"title": "Fix", "body": "Fixes **it**."}}})
                } else {
                    json!({"data": {}})
                })
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    git(
        d,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );
    for branch in ["main", "next", "fix"] {
        let name = format!("refs/remotes/origin/{branch}");
        git(d, &["update-ref", &name, &base_tip]);
    }
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.can_edit = true;
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let button = vcx.debug_bounds(name).unwrap();
        vcx.simulate_click(button.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let write = |vcx: &mut VisualTestContext, title: &'static str| {
        vcx.update(|window, cx| {
            let input = diff.read(cx).pr.pull_title.clone();
            input.update(cx, |input, cx| input.set_value(title, window, cx));
        });
        vcx.run_until_parked();
    };
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            let title = d.pull.as_ref().unwrap().title.clone();
            (title, d.pr.editing_pull, d.has_unsent(cx))
        })
    };
    let variables = |sent: &Arc<Mutex<Vec<Value>>>| sent.lock().unwrap().last().cloned();

    click(vcx, "edit-pull");
    assert!(vcx.debug_bounds("save-pull-description").is_some());
    assert_eq!(state(vcx), ("Fix".into(), true, false));
    write(vcx, "no");
    assert_eq!(state(vcx), ("Fix".into(), true, true));
    click(vcx, "save-pull-title");
    let error = vcx.update(|_, cx| diff.read(cx).pr.sync_error.clone());
    assert_eq!(
        error.as_deref(),
        Some("could not edit the pull request: Title is taken")
    );
    assert_eq!(state(vcx), ("Fix".into(), true, true), "the text is kept");

    write(vcx, "Fix it");
    click(vcx, "save-pull-title");
    // Only what changed is sent.
    assert_eq!(
        variables(&sent).unwrap()["variables"],
        json!({"pull": "PR_12", "title": "Fix it"})
    );
    assert_eq!(state(vcx), ("Fix it".into(), false, false));
    assert!(vcx.debug_bounds("save-pull-title").is_none());

    // The base is chosen from the remote's branches, less the head, and confirmed.
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.show_actions(true, cx)));
    vcx.run_until_parked();
    click(vcx, "change-base");
    vcx.simulate_input("fix");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(vcx.update(|_, cx| diff.read(cx).pr.rebasing.clone()), None);
    click(vcx, "change-base");
    vcx.simulate_input("next");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    click(vcx, "confirm-base");
    let body = variables(&sent).unwrap();
    assert!(
        body["query"]
            .as_str()
            .unwrap()
            .contains("updatePullRequest(")
    );
    assert_eq!(body["variables"], json!({"pull": "PR_12", "base": "next"}));
    assert_eq!(
        vcx.update(|_, cx| diff.read(cx).notice.clone()).as_deref(),
        Some("the pull request's base is now next")
    );

    // One whose answer was lost may have been changed.
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.ask_base(Some("fix".into()), cx)));
    vcx.run_until_parked();
    click(vcx, "confirm-base");
    let error = vcx.update(|_, cx| diff.read(cx).pr.sync_error.clone());
    let lost = "the base may have been changed to fix, look before you send it again: \
                GitHub did not answer: timeout: global";
    assert_eq!(error.as_deref(), Some(lost));
}

#[gpui::test]
fn a_pull_requests_labels_assignees_and_reviewers_are_changed(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            let deleted = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                if query.starts_with("mutation") {
                    record.lock().unwrap().push(body.clone());
                }
                Ok(if query.contains("assignableUsers(") {
                    let all = [("U_me", "me"), ("U_bob", "bob"), ("U_cy", "cy")];
                    let typed = body["variables"]["query"].as_str().unwrap_or_default();
                    let nodes: Vec<Value> = (all.iter())
                        .filter(|(_, login)| login.contains(typed))
                        .map(|(id, login)| json!({"id": id, "login": login}))
                        .collect();
                    json!({"data": {"repository": {"assignableUsers": {"nodes": nodes}}}})
                } else if query.contains("pullRequest(number: 12) { suggestedReviewerActors(") {
                    json!({"data": {"repository": {"pullRequest": {
                        "suggestedReviewerActors": {"nodes": [
                            {"reviewer": {"__typename": "User", "login": "cy", "id": "U_cy"}},
                            {"reviewer": {"__typename": "Bot", "login": "scout"}}]}}}}})
                } else if query.contains("labels(first: 100, after:") {
                    json!({"data": {"repository": {"labels": {
                        "pageInfo": {"hasNextPage": false, "endCursor": null},
                        "nodes": [{"id": "L1", "name": "bug"}, {"id": "L2", "name": "docs"}]}}}})
                } else {
                    json!({"data": {}})
                })
            }))
            .with_rest(Box::new(move |method, path: &str| {
                if let RestMethod::DeleteOf(body) = method {
                    let asked = json!({"query": format!("DELETE {path}"), "variables": body});
                    deleted.lock().unwrap().push(asked);
                }
                Ok(b"{}".to_vec())
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.can_edit = true;
    pull.labels = vec![Label {
        id: "L1".into(),
        name: "bug".into(),
        color: "d73a4a".into(),
    }];
    pull.assignees = vec![Person {
        id: "U_cy".into(),
        login: "cy".into(),
    }];
    pull.reviewers = vec![Reviewer {
        name: "ann (Ann Lee)".into(),
        state: None,
        user_id: Some("U_ann".into()),
        still_against: false,
    }];
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_conversation(true, window, cx)));
    vcx.run_until_parked();
    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let button = vcx.debug_bounds(name).unwrap();
        vcx.simulate_click(button.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let last = |sent: &Arc<Mutex<Vec<Value>>>| {
        let body = sent.lock().unwrap().last().unwrap().clone();
        (
            body["query"].as_str().unwrap().to_owned(),
            body["variables"].clone(),
        )
    };

    // GitHub takes the login alone of one who gave a name.
    click(vcx, "unrequest-U_ann");
    assert_eq!(last(&sent).1, json!({"reviewers": ["ann"]}));

    // The author is not offered as a reviewer, and those GitHub suggests are first; typing asks
    // GitHub for those who match.
    click(vcx, "add-reviewer");
    assert!(vcx.debug_bounds("pick-U_me").is_none());
    let at = |vcx: &mut VisualTestContext, name: &'static str| {
        let origin = vcx.debug_bounds(name).unwrap().origin;
        (origin.y, origin.x)
    };
    let (cy, scout) = (at(vcx, "pick-U_cy"), at(vcx, "pick-scout[bot]"));
    assert!(cy < scout && scout < at(vcx, "pick-U_bob"));
    vcx.simulate_input("bo");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("pick-U_cy").is_none());
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let (query, vars) = last(&sent);
    assert!(query.contains("requestReviews("), "{query}");
    assert_eq!(vars, json!({"pull": "PR_12", "user": "U_bob"}));
    // The request shows at once, and can be taken back from where it was asked for: the one
    // asked stays in the list, in its place, marked.
    assert!(vcx.debug_bounds("pick-U_bob").is_none());
    let place = at(vcx, "picked-U_bob");
    assert!(vcx.debug_bounds("unrequest-U_bob").is_some());
    click(vcx, "picked-U_bob");
    let (query, vars) = last(&sent);
    assert_eq!(query, "DELETE /repos/o/n/pulls/12/requested_reviewers");
    assert_eq!(vars, json!({"reviewers": ["bob"]}));
    assert!(vcx.debug_bounds("unrequest-U_bob").is_none());
    assert_eq!(at(vcx, "pick-U_bob"), place, "in its place again");

    // A bot and a team are asked by name, and not offered while they are. A team is offered as it
    // is typed.
    for (typed, pick, back, body) in [
        (
            "scout",
            "pick-scout[bot]",
            "unrequest-scout[bot]",
            json!({"reviewers": ["scout[bot]"]}),
        ),
        (
            "acme/core",
            "pick-acme/core",
            "unrequest-acme/core",
            json!({"reviewers": [], "team_reviewers": ["core"]}),
        ),
    ] {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.pick(None, window, cx).unwrap();
                d.pick(Some(picker::Pick::Reviewer), window, cx).unwrap();
            })
        });
        vcx.run_until_parked();
        assert!(vcx.debug_bounds(back).is_none());
        vcx.simulate_input(typed);
        vcx.run_until_parked();
        assert!(vcx.debug_bounds(pick).is_some());
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        let (query, vars) = last(&sent);
        assert!(query.contains("requestReviewsByLogin("), "{query}");
        let named = pick.trim_start_matches("pick-");
        assert_eq!(vars, json!({"pull": "PR_12", "user": named}));
        assert!(vcx.debug_bounds(pick).is_none(), "asked");
        click(vcx, back);
        assert_eq!(last(&sent).1, body);
        assert!(vcx.debug_bounds(back).is_none());
    }

    // One already assigned is not offered again, and a click on them unassigns.
    click(vcx, "add-assignee");
    assert!(vcx.debug_bounds("pick-U_cy").is_none());
    let place = at(vcx, "picked-U_cy");
    click(vcx, "picked-U_cy");
    let (query, vars) = last(&sent);
    assert!(query.contains("removeAssigneesFromAssignable"), "{query}");
    assert_eq!(vars, json!({"to": "PR_12", "users": ["U_cy"]}));
    assert_eq!(at(vcx, "pick-U_cy"), place, "in its place again");
    click(vcx, "pick-U_cy");
    let (query, vars) = last(&sent);
    assert!(query.contains("addAssigneesToAssignable"), "{query}");
    assert_eq!(vars, json!({"to": "PR_12", "users": ["U_cy"]}));
    click(vcx, "pick-U_bob");
    let (query, vars) = last(&sent);
    assert!(query.contains("addAssigneesToAssignable"), "{query}");
    assert_eq!(vars, json!({"to": "PR_12", "users": ["U_bob"]}));
    click(vcx, "unassign-U_cy");
    let (query, vars) = last(&sent);
    assert!(query.contains("removeAssigneesFromAssignable"), "{query}");
    assert_eq!(vars, json!({"to": "PR_12", "users": ["U_cy"]}));
    // While nobody is assigned, the viewer is with one click.
    assert!(vcx.debug_bounds("assign-yourself").is_none());
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            let pull = d.pull.as_mut().unwrap();
            pull.assignees.clear();
            pull.viewer = Some(Person {
                id: "U_me".into(),
                login: "me".into(),
            });
            cx.notify();
        })
    });
    vcx.run_until_parked();
    click(vcx, "assign-yourself");
    let (query, vars) = last(&sent);
    assert!(query.contains("addAssigneesToAssignable"), "{query}");
    assert_eq!(vars, json!({"to": "PR_12", "users": ["U_me"]}));

    // Labels are read once and narrowed here.
    click(vcx, "add-label");
    assert!(vcx.debug_bounds("pick-L1").is_none(), "it has bug");
    let place = at(vcx, "picked-L1");
    click(vcx, "picked-L1");
    let (query, vars) = last(&sent);
    assert!(query.contains("removeLabelsFromLabelable"), "{query}");
    assert_eq!(vars, json!({"to": "PR_12", "labels": ["L1"]}));
    assert_eq!(at(vcx, "pick-L1"), place, "in its place again");
    click(vcx, "pick-L1");
    let (query, vars) = last(&sent);
    assert!(query.contains("addLabelsToLabelable"), "{query}");
    assert_eq!(vars, json!({"to": "PR_12", "labels": ["L1"]}));
    click(vcx, "pick-L2");
    let (query, vars) = last(&sent);
    assert!(query.contains("addLabelsToLabelable"), "{query}");
    assert_eq!(vars, json!({"to": "PR_12", "labels": ["L2"]}));
    click(vcx, "remove-label-L1");
    let (query, vars) = last(&sent);
    assert!(query.contains("removeLabelsFromLabelable"), "{query}");
    assert_eq!(vars, json!({"to": "PR_12", "labels": ["L1"]}));

    // The list stays open, and what is picked before GitHub has the last is sent after it.
    let pick = vcx.debug_bounds("pick-L1").expect("offered again").center();
    sent.lock().unwrap().clear();
    vcx.simulate_click(pick, gpui::Modifiers::none());
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            let label = picker::Choice::from(d.pull.as_ref().unwrap().labels[0].clone());
            let change = PeopleChange::Label { label, add: false };
            d.change_people(change, window, cx).unwrap();
            let doing = d.pr.acting.as_ref().map(ToString::to_string);
            assert_eq!(doing.as_deref(), Some("Changing the labels..."));
        })
    });
    vcx.run_until_parked();
    let sent_labels: Vec<Value> = (sent.lock().unwrap().iter())
        .map(|body| body["variables"]["labels"].clone())
        .collect();
    assert_eq!(sent_labels, [json!(["L1"]), json!(["L2"])]);
    let (labels, acting) = vcx.update(|_, cx| {
        let diff = diff.read(cx);
        let labels = diff.pull.as_ref().unwrap().labels.iter();
        let labels: Vec<String> = labels.map(|label| label.name.clone()).collect();
        (labels, diff.pr.acting.is_some())
    });
    assert_eq!((labels, acting), (vec!["bug".to_owned()], false));

    // Without the right to edit, nothing is offered or sent.
    vcx.update(|_, cx| diff.update(cx, |d, _| d.pull.as_mut().unwrap().can_edit = false));
    let refused = vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            let change = PeopleChange::Reviewer {
                user: picker::Choice::from(Person {
                    id: "U_cy".into(),
                    login: "cy".into(),
                }),
            };
            d.change_people(change, window, cx)
        })
    });
    assert_eq!(
        refused,
        Err("GitHub does not let you edit this pull request".into())
    );
    vcx.update(|_, cx| diff.update(cx, |_, cx| cx.notify()));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("add-reviewer").is_none());
}

#[gpui::test]
fn a_branch_behind_its_base_is_updated_on_github(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                if query.starts_with("mutation") {
                    record.lock().unwrap().push(body.clone());
                }
                Ok(json!({"data": {}}))
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.merge_state = Some(MergeState::Behind);
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.show_actions(true, cx)));
    vcx.run_until_parked();

    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let button = vcx.debug_bounds(name).expect(name);
        vcx.simulate_click(button.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    // What was sent, by which method, and the notice after.
    let updated = |vcx: &mut VisualTestContext| {
        let body = sent.lock().unwrap().pop().expect("a mutation");
        let query = body["query"].as_str().unwrap();
        assert!(query.contains("updatePullRequestBranch"), "{query}");
        assert!(sent.lock().unwrap().is_empty(), "sent once");
        let notice = vcx.update(|_, cx| diff.read(cx).notice.clone());
        (body["variables"].clone(), notice.unwrap_or_default())
    };
    click(vcx, "update-branch");
    let by = |method: &str| json!({"pull": "PR_12", "head": head, "method": method});
    let done = "the pull request was brought up to date with its base";
    assert_eq!(updated(vcx), (by("MERGE"), done.to_owned()));

    // A rebase replaces the branch's commits: it asks first.
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.show_actions(true, cx)));
    vcx.run_until_parked();
    click(vcx, "rebase-branch");
    assert!(vcx.debug_bounds("update-branch").is_none());
    click(vcx, "keep-branch");
    assert!(sent.lock().unwrap().is_empty());
    click(vcx, "rebase-branch");
    click(vcx, "confirm-rebase");
    let done = "the pull request was rebased onto its base";
    assert_eq!(updated(vcx), (by("REBASE"), done.to_owned()));

    // Not offered, and refused, when the branch has what its base has.
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            d.pull.as_mut().unwrap().merge_state = Some(MergeState::Clean);
            d.show_actions(true, cx);
        })
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("update-branch").is_none());
    let refused = vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.pull_action(PullAction::UpdateBranch(UpdateMethod::Rebase), window, cx)
        })
    });
    assert_eq!(refused, Err("the branch cannot be updated".into()));
}

#[gpui::test]
fn conflicts_with_the_base_are_resolved_here_and_pushed(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    cx.update(|cx| cx.set_global(GitHub(Arc::new(|_: &str| Err("offline".into())))));
    let dir = tempfile::tempdir().unwrap();
    let (bare, work) = (dir.path().join("o/n.git"), dir.path().join("work"));
    std::fs::create_dir_all(&work).unwrap();
    let d = work.as_path();
    let (fork, head, _) = forked(d);
    std::fs::write(d.join("a.rs"), "three\n").unwrap();
    git(d, &["commit", "-qam", "main changes a.rs too"]);
    let base_tip = git(d, &["rev-parse", "HEAD"]);
    // `origin` is on GitHub, reached by ssh: a script stands in for it, running git on the
    // bare repository here.
    let ssh = dir.path().join("ssh.sh");
    let script = format!(
        "cd '{}' && eval \"git ${{2#git-}}\"\n",
        dir.path().display()
    );
    std::fs::write(&ssh, script).unwrap();
    git(
        dir.path(),
        &["init", "-q", "--bare", bare.to_str().unwrap()],
    );
    for (key, value) in [
        ("user.name", "t"),
        ("user.email", "t@example.com"),
        ("core.sshCommand", &format!("sh '{}'", ssh.display())),
        ("ssh.variant", "simple"),
    ] {
        git(d, &["config", key, value]);
    }
    git(d, &["remote", "add", "origin", "git@github.com:o/n.git"]);
    git(d, &["push", "-q", "origin", "main", "fix"]);

    let mut pull = pull(&base_tip, &head, "Fix");
    pull.merge_state = Some(MergeState::Conflicts);
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let diff = vcx.update(|_, cx| ws.read(cx).diff(1).unwrap().clone());
    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let button = vcx.debug_bounds(name).expect(name);
        vcx.simulate_click(button.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let error =
        |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).pr.sync_error.clone());
    let actions = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| diff.update(cx, |d, cx| d.show_actions(true, cx)));
        vcx.run_until_parked();
    };

    // Changes not committed are not put at risk, and the error says so.
    actions(vcx);
    assert!(vcx.debug_bounds("push-pull").is_none());
    std::fs::write(d.join("c.rs"), "mine\n").unwrap();
    click(vcx, "resolve-conflicts");
    assert_eq!(
        error(vcx).as_deref(),
        Some("the work tree has changes: commit or stash them first")
    );
    git(d, &["checkout", "-q", "c.rs"]);

    // The base is merged into the branch, and the conflicts show in a tab.
    click(vcx, "resolve-conflicts");
    assert_eq!(error(vcx), None);
    assert_eq!(git(d, &["branch", "--show-current"]), "fix");
    let conflicts = vcx.update(|_, cx| {
        let view = ws.read(cx).active_view().unwrap().clone();
        view.conflicts().expect("the conflicts").clone()
    });
    vcx.update(|_, cx| {
        conflicts.update(cx, |view, cx| {
            assert_eq!(view.session.open_count(), 1);
            view.set(State::Chosen(Choice::Ours));
            view.step(detente_gui::conflicts::Step::Continue, cx);
        })
    });
    vcx.run_until_parked();
    assert_eq!(
        git(d, &["log", "-1", "--format=%s"]),
        "Merge branch 'main' into fix"
    );
    assert_eq!(
        git(&bare, &["rev-parse", "fix"]),
        head,
        "nothing pushed unasked"
    );

    // Back on the pull request, the actions offer to push it.
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            let pull = diff.read(cx).pull.clone().unwrap();
            let repo = diff.read(cx).repo().clone();
            ws.start_pull(repo, pull, None, window, cx)
        })
    })
    .unwrap();
    actions(vcx);
    assert_eq!(vcx.update(|_, cx| diff.read(cx).pr.unpushed), Some(3));
    click(vcx, "push-pull");
    assert_eq!(
        git(&bare, &["rev-parse", "fix"]),
        git(d, &["rev-parse", "fix"])
    );
    let notice = vcx.update(|_, cx| diff.read(cx).notice.clone());
    assert_eq!(notice.as_deref(), Some("pushed fix"));
}

#[gpui::test]
fn agents_read_reply_to_and_resolve_threads(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // GitHub refuses changes to thread T_bad, starts review PRR_1, and answers replies with
    // the comment sent, pending.
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                keep(&record, &body);
                let (query, vars) = (body["query"].as_str().unwrap(), &body["variables"]);
                Ok(if vars["thread"] == "T_bad" {
                    json!({"errors": [{"message": "no"}]})
                } else if query.contains("Reply") {
                    json!({"data": {"addPullRequestReviewThreadReply": {"comment": {
                        "id": "C_r", "author": {"login": "me"}, "body": vars["body"],
                        "createdAt": "2026-12-06T00:00:00Z", "url": "u", "state": "PENDING"}}}})
                } else if query.contains("addPullRequestReview") {
                    json!({"data": {"addPullRequestReview": {"pullRequestReview": {"id": "PRR_1"}}}})
                } else {
                    json!({"data": {}})
                })
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.threads = vec![
        thread("a.rs", Side::Right, Some(1), "new"),
        thread("a.rs", Side::Left, Some(1), "bad"),
    ];
    let threads = pull.threads.clone();
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let get = |pull| Command::GetThreads { pull };
    let reply = |thread: &str, body: &str| Command::ReplyToThread {
        pull: None,
        thread: thread.into(),
        body: body.into(),
    };
    let resolve = |thread: &str| Command::ResolveThread {
        pull: Some(12),
        thread: thread.into(),
        resolved: true,
    };
    assert_eq!(
        run(vcx, get(Some(13))),
        Err("pull request #13 is not shown in the window; open it with open_pr".into())
    );
    assert_eq!(
        run(vcx, get(None)),
        Ok(Outcome::Threads {
            window: 1,
            pull: 12,
            sending: false,
            threads,
            error: None,
        })
    );
    for (command, refusal) in [
        (
            reply("T_x", "b"),
            "pull request #12 has no review thread T_x",
        ),
        (reply("T_new", " "), "the reply is empty"),
        (resolve("T_x"), "pull request #12 has no review thread T_x"),
    ] {
        assert_eq!(run(vcx, command), Err(refusal.into()));
    }
    assert!(sent.lock().unwrap().is_empty(), "nothing was sent");

    // A reply goes into the pending review, which it starts.
    assert!(matches!(
        run(vcx, reply("T_new", "done")),
        Ok(Outcome::Review { sending: true, .. })
    ));
    vcx.run_until_parked();
    let Ok(Outcome::Threads {
        sending, threads, ..
    }) = run(vcx, get(None))
    else {
        panic!("no threads");
    };
    assert!(!sending);
    let last = threads[0].comments.last().unwrap();
    assert_eq!((last.body.as_str(), last.pending), ("done", true));

    // Resolved here at once, and back when GitHub refuses.
    let Ok(Outcome::Threads { threads, .. }) = run(vcx, resolve("T_new")) else {
        panic!("no threads");
    };
    assert!(threads[0].resolved, "resolved as it is sent");
    vcx.run_until_parked();
    run(vcx, resolve("T_bad")).unwrap();
    vcx.run_until_parked();
    let Ok(Outcome::Threads { threads, error, .. }) = run(vcx, get(None)) else {
        panic!("no threads");
    };
    let resolved: Vec<bool> = threads.iter().map(|t| t.resolved).collect();
    assert_eq!(resolved, [true, false]);
    assert_eq!(error, Some("could not resolve the thread: no".into()));

    let vars: Vec<Value> = (sent.lock().unwrap().iter())
        .map(|b| b["variables"].clone())
        .collect();
    assert_eq!(
        vars,
        [
            json!({"pull": "PR_12", "commit": head}),
            json!({"thread": "T_new", "body": "done", "review": "PRR_1"}),
            json!({"thread": "T_new"}),
            json!({"thread": "T_bad"}),
        ]
    );
    // What GitHub took is listed as the agent's.
    let agent: Vec<String> = vcx.update(|_, cx| {
        (w.workspace.read(cx).activity.iter())
            .filter(|a| a.owner == detente_core::command::Owner::Agent)
            .map(|a| a.summary())
            .collect()
    });
    assert_eq!(
        agent,
        [
            "pull request #12 Fix",
            "reply #12 a.rs:1",
            "resolve #12 a.rs:1"
        ]
    );
}

#[gpui::test]
fn checks_that_finish_in_the_background_are_notified(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // How many times the pull request's status was asked. Anything else is offline, so a read
    // of the whole pull request shows as a failed refresh.
    let asked = Arc::new(Mutex::new(0));
    let counted = asked.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let counted = counted.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                if !query.contains("updatedAt state mergeable") {
                    return Err("offline".into());
                }
                *counted.lock().unwrap() += 1;
                Ok(
                    json!({"data": {"node": {"updatedAt": "T1", "commits": {"nodes": [
                        {"commit": {"statusCheckRollup": {"state": "SUCCESS"}}}
                    ]}}}}),
                )
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.checks_state = Some("pending".into());
    pull.updated_at = Some("T1".into());
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let id = vcx.update(|_, cx| w.workspace.read(cx).id);
    vcx.deactivate_window();
    // Each tick of the loop that checks for changes.
    let ticks = |vcx: &mut VisualTestContext, ticks: u32| {
        for _ in 0..ticks {
            (vcx.executor()).advance_clock(std::time::Duration::from_secs(60));
            vcx.run_until_parked();
        }
    };

    ticks(vcx, 4);
    assert_eq!(*asked.lock().unwrap(), 0, "not asked at the rate in front");
    ticks(vcx, 1);
    assert_eq!(*asked.lock().unwrap(), 1);
    let shown = vcx.cx.shown_system_notifications();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].tag, format!("window-{id}/pull-1"));
    assert_eq!(shown[0].title, "detente: checks passed");
    assert_eq!(shown[0].body, "#12 Fix");
    vcx.update(|_, cx| {
        let d = diff.read(cx);
        assert_eq!(d.pr.sync_error, None, "not read in the background");
        assert_eq!(d.pr.updated_seen.as_deref(), Some("T1"));
    });
    // Once said, it is not asked about again in the background.
    ticks(vcx, 10);
    assert_eq!(*asked.lock().unwrap(), 1);
    assert_eq!(vcx.cx.shown_system_notifications().len(), 1);

    // Clicking it activates the window and reads the pull request.
    vcx.cx
        .simulate_system_notification_response(SystemNotificationResponse {
            tag: shown[0].tag.clone(),
            action_id: None,
        });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        assert!(window.is_window_active());
        let error = diff.read(cx).pr.sync_error.clone().unwrap_or_default();
        assert!(error.starts_with("could not refresh"), "{error}");
    });

    // Turned off, the background asks nothing.
    vcx.update(|_, cx| {
        let settings = Settings::parse("[notify]\nchecks = false").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    let before = *asked.lock().unwrap();
    vcx.deactivate_window();
    ticks(vcx, 10);
    assert_eq!(*asked.lock().unwrap(), before);
}

#[gpui::test]
fn a_pull_request_changed_on_github_is_read_again(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // GitHub takes what is written and answers nothing else: a read again shows as a failed
    // refresh.
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            Ok(Client::new(Box::new(|body: Value| {
                match body["query"].as_str().unwrap().contains("mutation") {
                    true => Ok(json!({"data": {}})),
                    false => Err("offline".into()),
                }
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let pull = pull(&base_tip, &head, "Fix");
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let status = |at: &str| PullStatus {
        updated_at: at.into(),
        checks_state: None,
        merge_state: None,
    };
    let polled = |vcx: &mut VisualTestContext, at: &str| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.polled(status(at), window, cx)));
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            (d.pr.sync_error.clone(), d.notice.clone())
        })
    };

    // The first answer is the baseline, and an unchanged one does nothing.
    assert_eq!(polled(vcx, "T1"), (None, None));
    assert_eq!(polled(vcx, "T1"), (None, None));
    // Whether it can be merged shows without reading it again; its checks' state reads it.
    let mut blocked = status("T1");
    blocked.merge_state = Some(MergeState::Blocked);
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.polled(blocked.clone(), window, cx)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("merge-blocked").is_some());
    assert_eq!(
        vcx.update(|_, cx| diff.read(cx).pr.sync_error.clone()),
        None
    );
    blocked.checks_state = Some("success".into());
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.polled(blocked, window, cx)));
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        diff.update(cx, |d, _| {
            let error = d.pr.sync_error.take().unwrap();
            assert!(error.starts_with("could not refresh"), "{error}");
        })
    });
    // A change reads the pull request again.
    let (error, notice) = polled(vcx, "T2");
    assert!(error.unwrap().starts_with("could not refresh"));
    assert_eq!(notice, None);
    // It failed, so the baseline stays: the same answer reads it again.
    vcx.update(|_, cx| diff.update(cx, |d, _| d.pr.sync_error = None));
    let (error, _) = polled(vcx, "T2");
    assert!(
        error.unwrap().starts_with("could not refresh"),
        "tried again"
    );
    assert_eq!(polled(vcx, "T3").1, None);

    // With a reply box open, it only says so.
    vcx.update(|_, cx| diff.update(cx, |d, _| d.pr.replying = Some(0)));
    let (_, notice) = polled(vcx, "T4");
    assert_eq!(
        notice.as_deref(),
        Some("the pull request changed on GitHub; Refresh reads it")
    );
    assert!(!vcx.update(|_, cx| diff.read(cx).pr.refreshing), "not read");

    // So does a new comment box: reading the pull request again would close it.
    vcx.update(|_, cx| {
        diff.update(cx, |d, _| {
            d.pr.replying = None;
            d.drafting = Some(0..1);
            d.notice = None;
        })
    });
    let (_, notice) = polled(vcx, "T5");
    assert_eq!(
        notice.as_deref(),
        Some("the pull request changed on GitHub; Refresh reads it")
    );
    vcx.update(|_, cx| {
        let d = diff.read(cx);
        assert!(!d.pr.refreshing, "not read");
        assert_eq!(d.drafting, Some(0..1), "still open");
    });

    // An answer that lands while a comment is sent is not taken: the next one is still a change.
    vcx.update(|_, cx| {
        diff.update(cx, |d, _| {
            d.drafting = None;
            d.sending = true;
            d.pr.sync_error = None;
            d.notice = None;
        })
    });
    assert_eq!(polled(vcx, "T6"), (None, None));
    vcx.update(|_, cx| diff.update(cx, |d, _| d.sending = false));
    let (error, _) = polled(vcx, "T6");
    assert!(
        error.unwrap().starts_with("could not refresh"),
        "read again"
    );

    // A held change is read once the box that held it closes.
    assert_eq!(polled(vcx, "T7").1, None, "the baseline again");
    vcx.update(|_, cx| {
        diff.update(cx, |d, _| {
            d.pr.replying = Some(0);
            d.pr.sync_error = None;
        })
    });
    assert!(polled(vcx, "T8").1.is_some());
    assert!(vcx.update(|_, cx| diff.read(cx).pr.held));
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            d.pr.replying = None;
            cx.notify();
        })
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let d = diff.read(cx);
        assert!(!d.pr.held);
        assert!(
            d.pr.sync_error
                .as_deref()
                .unwrap()
                .starts_with("could not refresh"),
            "read again"
        );
    });

    // A change answered while a write to GitHub runs waits for it, as a read meanwhile could
    // miss the write and undo what the view shows of it; once the write is done, it is read.
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.pr.sync_error = None;
            let pull = d.pull.as_ref().unwrap();
            let file = pull.files.iter().find(|f| f.path == "a.rs").unwrap();
            let viewed = file.viewed == detente_core::github::Viewed::Viewed;
            d.set_viewed(Path::new("a.rs"), !viewed, cx).unwrap();
            d.polled(status("T9"), window, cx);
            assert!(d.pr.held && !d.pr.refreshing, "held while the write runs");
        })
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let d = diff.read(cx);
        assert!(!d.pr.held);
        let error = d.pr.sync_error.as_deref().unwrap_or_default();
        assert!(
            error.starts_with("could not refresh"),
            "read after: {error}"
        );
    });

    // A pull request read with when it changed compares the first answer against that: a
    // change between the read and the first check is seen.
    let mut read = vcx.update(|_, cx| diff.read(cx).pull.clone().unwrap());
    read.updated_at = Some("T9".into());
    let reopen = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(read),
        base: vcx.update(|_, cx| diff.read(cx).base.clone()),
        pane: None,
    };
    run(vcx, reopen).unwrap();
    vcx.update(|_, cx| diff.update(cx, |d, _| d.pr.sync_error = None));
    let (error, _) = polled(vcx, "T10");
    assert!(
        error.unwrap().starts_with("could not refresh"),
        "read again"
    );

    // One opened again while a write runs is not shown over the tab's, which shows the write:
    // the tab reads it again.
    vcx.run_until_parked();
    let mut stale = vcx.update(|_, cx| {
        diff.update(cx, |d, _| {
            d.pr.sync_error = None;
            d.notice = None;
        });
        diff.read(cx).pull.clone().unwrap()
    });
    stale.title = "Stale".into();
    let base = vcx.update(|_, cx| diff.read(cx).base.clone());
    let repo = detente_core::git::Repo::discover(d).unwrap();
    let reopen = |vcx: &mut VisualTestContext, writing: bool| {
        let read = detente_gui::diff::Read::new(&repo, &base, Some(&stale.head_oid), None).unwrap();
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.pr.sync_error = None;
                if writing {
                    let pull = d.pull.as_ref().unwrap();
                    let file = pull.files.iter().find(|f| f.path == "a.rs").unwrap();
                    let viewed = file.viewed == detente_core::github::Viewed::Viewed;
                    d.set_viewed(Path::new("a.rs"), !viewed, cx).unwrap();
                }
                d.reopen(stale.clone(), base.clone(), read, window, cx)
            })
        })
        .unwrap();
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            (
                d.pull.as_ref().unwrap().title.clone(),
                d.pr.sync_error.clone(),
            )
        })
    };
    assert_eq!(reopen(vcx, true).0, "Fix");
    assert_eq!(reopen(vcx, false), ("Stale".into(), None), "no write runs");
}

#[gpui::test]
fn text_not_sent_keeps_a_pull_request_from_closing(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull(&base_tip, &head, "Fix")),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let diff = vcx.update(|_, cx| ws.read(cx).diff(1).unwrap().clone());
    let close = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.close(1, window, cx)))
    };

    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_comment_text("lgtm", window, cx)));
    vcx.update(|_, cx| assert!(ws.read(cx).has_unsaved(cx), "the window asks first"));
    assert_eq!(
        close(vcx),
        Err("view 1 has text not sent; send or clear it first".into())
    );

    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_comment_text("  ", window, cx)));
    vcx.update(|_, cx| assert!(!ws.read(cx).has_unsaved(cx)));
    assert_eq!(close(vcx), Ok(()));
}

#[gpui::test]
fn text_is_kept_by_its_box_and_discard_and_close_ask(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let sent = Arc::new(Mutex::new(Vec::<String>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                if query.starts_with("mutation") {
                    record.lock().unwrap().push(query.to_owned());
                }
                Ok(json!({"data": {}}))
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.pending_review = Some("PRR_1".into());
    pull.threads = vec![
        thread("a.rs", Side::Right, Some(1), "new"),
        thread("a.rs", Side::Left, Some(1), "old"),
    ];
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let open = |vcx: &mut VisualTestContext, index| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_reply(index, window, cx)))
            .unwrap();
        vcx.update(|_, cx| diff.read(cx).reply_text(cx))
    };
    let write = |vcx: &mut VisualTestContext, text: &str| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_reply_text(text, window, cx)))
    };
    let unsent = |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).has_unsent(cx));

    // Each thread keeps its reply while another is replied to; Cancel drops it.
    open(vcx, Some(0));
    write(vcx, "for the first");
    assert_eq!(open(vcx, Some(1)), "");
    write(vcx, "for the second");
    assert_eq!(open(vcx, Some(0)), "for the first");
    open(vcx, None);
    assert!(unsent(vcx), "the second is still kept");
    assert_eq!(open(vcx, Some(0)), "");
    assert_eq!(open(vcx, Some(1)), "for the second");
    open(vcx, None);
    assert!(!unsent(vcx));

    // Collapsing its thread in the panel is not Cancel.
    let panel = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_panel_reply(Some(0), window, cx)))
            .unwrap();
        vcx.update(|_, cx| diff.read(cx).reply_text(cx))
    };
    panel(vcx);
    write(vcx, "kept");
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.toggle_panel_thread(0, window, cx)))
        .unwrap();
    assert_eq!(vcx.update(|_, cx| diff.read(cx).pr.replying), None);
    assert!(unsent(vcx));
    assert_eq!(panel(vcx), "kept");
    open(vcx, None);

    // The summary stays while its box is closed.
    let finish = |vcx: &mut VisualTestContext, open: bool| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_finish(open, window, cx)));
        vcx.run_until_parked();
    };
    finish(vcx, true);
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_summary_text("so far", window, cx)));
    finish(vcx, false);
    assert!(unsent(vcx));
    finish(vcx, true);
    assert_eq!(vcx.update(|_, cx| diff.read(cx).summary_text(cx)), "so far");

    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let button = vcx.debug_bounds(name).expect(name);
        vcx.simulate_click(button.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let sent_last = |name: &str| {
        sent.lock()
            .unwrap()
            .last()
            .is_some_and(|q| q.contains(name))
    };
    click(vcx, "discard-review");
    assert!(sent.lock().unwrap().is_empty(), "it asks first");
    click(vcx, "confirm-discard-review");
    assert!(sent_last("deletePullRequestReview("));
    assert_eq!(vcx.update(|_, cx| diff.read(cx).summary_text(cx)), "so far");

    vcx.update(|_, cx| diff.update(cx, |d, cx| d.show_actions(true, cx)));
    vcx.run_until_parked();
    click(vcx, "close-pull");
    assert!(sent_last("deletePullRequestReview("), "it asks first");
    click(vcx, "confirm-close-pull");
    assert!(sent_last("closePullRequest("));
}

#[gpui::test]
fn reviewers_assignees_and_labels_are_a_row_each(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.can_edit = true;
    let reviewer = |name: &str, state: Option<&str>, still_against| Reviewer {
        name: name.into(),
        state: state.map(Into::into),
        user_id: None,
        still_against,
    };
    pull.reviewers = vec![
        reviewer("bob (Bob B)", Some("approved"), false),
        reviewer("cy", Some("changes_requested"), true),
        reviewer("The Core Team", None, false),
    ];
    let opens = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, opens).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let mut at = |name: &'static str| vcx.debug_bounds(name).expect(name);
    let (people, bob) = (at("people"), at("reviewer-bob-approved"));
    let team = at("reviewer-The Core Team-requested");
    at("reviewer-cy-changes_requested");
    at("asked-again");
    assert!(people.contains(&bob.center()) && people.contains(&team.center()));
    // Those with nothing in them say so in a line, in line with the rest, with a button to add.
    let (assignees, labels) = (at("add-assignee"), at("add-label"));
    assert!(bob.bottom() < labels.bottom() && assignees.bottom() < labels.top());
    assert!(labels.bottom() - people.top() < gpui::px(120.));
    assert_eq!(assignees.left(), labels.left());

    // One who may not add to them is shown only what there is.
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            d.pull.as_mut().unwrap().can_edit = false;
            cx.notify();
        })
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("reviewer-bob-approved").is_some());
    assert!(vcx.debug_bounds("add-label").is_none());
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            d.pull.as_mut().unwrap().reviewers.clear();
            cx.notify();
        })
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("people").is_none());
}

#[gpui::test]
fn sections_of_the_conversation_fold_to_their_headings(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("layout.json");
    cx.update(|cx| {
        detente_gui::init(cx);
        detente_gui::layout::init_at(file.clone(), cx);
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.can_edit = true;
    pull.checks = vec![Check {
        name: "test".into(),
        label: None,
        state: "success".into(),
        url: None,
        job: None,
        run: None,
    }];
    let opens = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, opens).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let button = vcx.debug_bounds(name).expect(name);
        vcx.simulate_click(button.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let top = |vcx: &mut VisualTestContext, name| vcx.debug_bounds(name).map(|b| b.top());

    let checks = top(vcx, "fold-Checks").expect("the checks");
    click(vcx, "fold-Description");
    assert!(top(vcx, "fold-Checks").unwrap() < checks, "they move up");
    assert!(top(vcx, "check-0").is_some());
    click(vcx, "fold-Checks");
    assert!(top(vcx, "check-0").is_none(), "only the heading is left");

    click(vcx, "fold-Details");

    // It is kept for the next pull request and run.
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    vcx.run_until_parked();
    let folded = detente_core::recent::load_layout(&file).unwrap().folded;
    let wanted = detente_core::recent::Folded {
        description: true,
        checks: true,
        details: true,
        ..Default::default()
    };
    assert_eq!(folded, wanted);
    click(vcx, "fold-Checks");
    assert!(top(vcx, "check-0").is_some(), "shown again");
}

#[gpui::test]
fn the_threads_panel_replaces_the_conversation(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    // Without a description the conversation starts closed.
    pull.body = String::new();
    pull.threads = vec![
        thread("b.rs", Side::Right, Some(1), "old"),
        thread("a.rs", Side::Right, Some(9), "late"),
        thread("a.rs", Side::Right, Some(2), "early"),
    ];
    pull.threads[0].resolved = true;
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    // The panel lists them by file, then by line.
    let order = vcx.update(|_, cx| diff.read(cx).threads_order());
    assert_eq!(order, [2, 1, 0]);
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            (d.pr.conversation, d.pr.threads_open)
        })
    };
    assert_eq!(shown(vcx), (false, false));

    vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_threads(true, window, cx)));
    assert_eq!(shown(vcx), (false, true));
    // Opening a thread there is the conversation's list: it opens in place.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.toggle_panel_thread(0, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    let open = vcx.update(|_, cx| diff.read(cx).pr.panel_threads.len());
    assert_eq!(open, 1);

    // The conversation and the threads take turns in the same place: the workspace's side
    // panel, which an open one keeps shown.
    vcx.update(|_, cx| w.workspace.update(cx, |ws, _| ws.side_hidden = true));
    let inside = |vcx: &mut VisualTestContext, name: &'static str| {
        vcx.run_until_parked();
        let side = vcx.debug_bounds("side").expect("the side panel");
        let panel = vcx.debug_bounds(name)?;
        Some(side.contains(&panel.origin) && side.right() >= panel.right())
    };
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_conversation(true, window, cx)));
    assert_eq!(shown(vcx), (true, false));
    assert_eq!(inside(vcx, "conversation"), Some(true));
    assert_eq!(inside(vcx, "threads"), None);
    assert!(
        vcx.debug_bounds("side-strip").is_none(),
        "with no button to hide it, there is no strip"
    );
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_threads(true, window, cx)));
    assert_eq!(shown(vcx), (false, true));
    assert_eq!(inside(vcx, "threads"), Some(true));
    assert_eq!(inside(vcx, "conversation"), None);
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_threads(false, window, cx)));
    assert_eq!(shown(vcx), (false, false));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("threads").is_none());
}

#[gpui::test]
fn threads_are_read_and_replied_to_in_the_conversation(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // GitHub answers replies with the comment sent; reading the pull request again fails.
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap();
                if !query.contains("Reply") {
                    return Err("offline".into());
                }
                Ok(
                    json!({"data": {"addPullRequestReviewThreadReply": {"comment": {
                    "id": "C_r", "author": {"login": "me"}, "body": body["variables"]["body"],
                    "createdAt": "2026-12-06T00:00:00Z", "url": "u"}}}}),
                )
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.threads = vec![
        thread("a.rs", Side::Right, Some(1), "new"),
        thread("b.rs", Side::Right, Some(1), "old"),
    ];
    pull.threads[1].resolved = true;
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull.clone()),
            base: fork.clone(),
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_conversation(true, window, cx)));
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            let mut open: Vec<String> = d.pr.panel_threads.iter().cloned().collect();
            open.sort();
            (
                open,
                d.pr.replying,
                d.pr.reply_in_panel,
                d.path().to_owned(),
            )
        })
    };

    // Opening a thread in the list shows it there and leaves the diff where it is.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.toggle_panel_thread(1, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    assert_eq!(
        state(vcx),
        (vec!["T_old".into()], None, false, "a.rs".into())
    );

    // Replying from the list opens the box there, on a resolved thread of another file too.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_panel_reply(Some(0), window, cx)))
        .unwrap();
    vcx.run_until_parked();
    assert_eq!(
        state(vcx),
        (
            vec!["T_new".into(), "T_old".into()],
            Some(0),
            true,
            "a.rs".into()
        )
    );
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_reply_text("thanks", window, cx)));
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.send_reply(false, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    let comments = vcx.update(|_, cx| {
        diff.read(cx).pull.as_ref().unwrap().threads[0]
            .comments
            .iter()
            .map(|c| c.body.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(comments, ["new", "thanks"]);
    assert_eq!(state(vcx).1, None, "the box closes once sent");

    // Closing a thread being replied to in the list closes the box.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_panel_reply(Some(1), window, cx)))
        .unwrap();
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.toggle_panel_thread(1, window, cx)))
        .unwrap();
    assert_eq!(
        state(vcx),
        (vec!["T_new".into()], None, false, "a.rs".into())
    );

    // Opening the pull request again with its threads in another order keeps the reply box
    // on its thread.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_panel_reply(Some(1), window, cx)))
        .unwrap();
    let mut reordered = vcx.update(|_, cx| diff.read(cx).pull.clone().unwrap());
    reordered.threads.reverse();
    let reopen = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(reordered),
        base: fork.clone(),
        pane: None,
    };
    run(vcx, reopen).unwrap();
    vcx.run_until_parked();
    let replying = vcx.update(|_, cx| {
        let d = diff.read(cx);
        d.pr.replying
            .map(|i| d.pull.as_ref().unwrap().threads[i].id.clone())
    });
    assert_eq!(replying.as_deref(), Some("T_old"));
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.toggle_panel_thread(0, window, cx)))
        .unwrap();
    assert_eq!(state(vcx).1, None);
    let mut original = vcx.update(|_, cx| diff.read(cx).pull.clone().unwrap());
    original.threads.reverse();
    let reopen = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(original),
        base: fork.clone(),
        pane: None,
    };
    run(vcx, reopen).unwrap();
    vcx.run_until_parked();

    // Refreshing reads the pull request again (F5): when that fails, the view stays.
    vcx.update(|window, cx| {
        let focus = diff.focus_handle(cx);
        window.focus(&focus, cx);
    });
    vcx.simulate_keystrokes("f5");
    vcx.run_until_parked();
    let (refreshing, error) = vcx.update(|_, cx| {
        (
            diff.read(cx).pr.refreshing,
            diff.read(cx).pr.sync_error.clone(),
        )
    });
    assert!(!refreshing);
    assert!(
        error
            .as_deref()
            .is_some_and(|e| e.starts_with("could not refresh: ")),
        "{error:?}"
    );

    // What it read replaces the pull request, keeping the reply box and the threads open
    // in the list, now at their new places.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_panel_reply(Some(0), window, cx)))
        .unwrap();
    vcx.update(|_, cx| diff.update(cx, |d, _| d.pr.conversation = false));
    let mut read = pull.clone();
    read.title = "Fix, again".into();
    read.threads
        .insert(0, thread("b.rs", Side::Right, Some(1), "newer"));
    read.threads.remove(2);
    let repo = detente_core::git::Repo::discover(d).unwrap();
    let files = detente_gui::diff::Read::listed(&repo, &fork, Some(&read.head_oid), None).unwrap();
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.update_pull(read, fork, files, window, cx)));
    vcx.run_until_parked();
    assert_eq!(
        state(vcx),
        (vec!["T_new".into()], Some(1), true, "a.rs".into())
    );
    let (title, description) = vcx.update(|_, cx| {
        let d = diff.read(cx);
        (d.pull.as_ref().unwrap().title.clone(), d.pr.conversation)
    });
    assert_eq!((title.as_str(), description), ("Fix, again", false));
}

#[gpui::test]
fn suggestions_are_committed_to_the_head_branch(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    // The commit GitHub makes of the first suggestion, already here to be read.
    git(d, &["checkout", "-q", "fix"]);
    std::fs::write(d.join("a.rs"), "TWO\n").unwrap();
    git(d, &["commit", "-qam", "Apply suggestion from code review"]);
    let committed = git(d, &["rev-parse", "HEAD"]);
    git(d, &["checkout", "-q", "main"]);
    // As read after that commit, with another suggestion.
    let again = "Again:\n```suggestion\nTHREE\n```\n";
    let files = json!({"pageInfo": {"hasNextPage": false}, "nodes": [
        {"path": "a.rs", "additions": 1, "deletions": 1, "viewerViewedState": "UNVIEWED"}]});
    let comment = json!({"id": format!("C_{again}"), "author": {"login": "me"}, "body": again,
        "createdAt": "2026-12-06T00:00:00Z", "url": "u"});
    let threads = json!({"pageInfo": {"hasNextPage": false}, "nodes": [{
        "id": "T_again", "path": "a.rs", "diffSide": "RIGHT", "line": 1, "startLine": null,
        "originalLine": 1, "isResolved": false, "isOutdated": false,
        "comments": {"nodes": [comment]}}]});
    let reread = json!({"data": {"repository": {"pullRequest": {
        "id": "PR_12", "number": 12, "title": "Fix", "body": "", "url": "https://github.com/o/n/pull/12",
        "state": "OPEN", "isDraft": false, "author": null,
        "baseRefName": "main", "headRefName": "fix",
        "baseRefOid": base_tip, "headRefOid": committed,
        "headRepository": {"nameWithOwner": "ann/n"},
        "additions": 1, "deletions": 1,
        "files": files, "reviewThreads": threads,
    }}}});
    // GitHub refuses the first commit and makes the next ones.
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    let first = committed.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let (record, reread, first) = (record.clone(), reread.clone(), first.clone());
            Ok(Client::new(Box::new(move |body: Value| {
                if let Some(said) = still_said(&body) {
                    return Ok(said);
                }
                let mut sent = record.lock().unwrap();
                if !body["query"]
                    .as_str()
                    .unwrap()
                    .contains("createCommitOnBranch")
                {
                    let read = sent.len() > 1;
                    return read.then(|| reread.clone()).ok_or("offline".into());
                }
                sent.push(body);
                Ok(match sent.len() {
                    1 => json!({"errors": [{"message": "moved"}]}),
                    _ => json!({"data": {"createCommitOnBranch": {"commit": {"oid": first}}}}),
                })
            })))
        })))
    });
    let mut pull = pull(&base_tip, &head, "Fix");
    let suggest = "Better:\n```suggestion\nTWO\n```\n";
    // From a removed line to an added one: what to replace is not lines of the new file.
    let mut across = thread("a.rs", Side::Right, Some(1), suggest);
    (across.start_line, across.start_side) = (Some(1), Some(Side::Left));
    pull.threads = vec![
        thread("a.rs", Side::Right, Some(1), suggest),
        thread("a.rs", Side::Left, Some(1), suggest),
        thread("a.rs", Side::Right, Some(1), "no suggestion"),
        across,
    ];
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let suggestions =
        vcx.update(|_, cx| [0, 1, 2, 3].map(|i| diff.read(cx).suggestion(i, 0).is_some()));
    assert_eq!(
        suggestions,
        [true, false, false, false],
        "only new lines take one"
    );
    let commit = |vcx: &mut VisualTestContext, i| {
        let result =
            vcx.update(|window, cx| diff.update(cx, |d, cx| d.commit_suggestion(i, 0, window, cx)));
        vcx.run_until_parked();
        result
    };
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            let committed =
                d.pr.committed
                    .get("C_Better:\n```suggestion\nTWO\n```\n")
                    .cloned();
            (committed, d.notice.clone(), d.pr.sync_error.clone())
        })
    };
    // Not once the pull request is merged or closed: its branch's commits would not reach
    // its base.
    for (state, error) in [
        (PullState::Merged, "the pull request is merged"),
        (PullState::Closed, "the pull request is closed"),
    ] {
        vcx.update(|_, cx| diff.update(cx, |d, _| d.pull.as_mut().unwrap().state = state));
        assert_eq!(vcx.update(|_, cx| diff.read(cx).suggestion(0, 0)), None);
        assert_eq!(commit(vcx, 0), Err(error.into()));
    }
    vcx.update(|_, cx| diff.update(cx, |d, _| d.pull.as_mut().unwrap().state = PullState::Open));
    let none = Err("the comment has no suggestion that can be committed".to_owned());
    assert_eq!(commit(vcx, 1), none);
    assert_eq!(commit(vcx, 2), none);
    assert_eq!(commit(vcx, 9), Err("no review thread 9".into()));

    vcx.update(|_, cx| diff.update(cx, |d, _| d.pull.as_mut().unwrap().head_repository = None));
    assert_eq!(
        commit(vcx, 0),
        Err("the pull request's head repository is gone".into())
    );
    vcx.update(|_, cx| {
        diff.update(cx, |d, _| {
            d.pull.as_mut().unwrap().head_repository = Some("ann/n".into())
        })
    });

    commit(vcx, 0).unwrap();
    assert_eq!(
        state(vcx),
        (
            None,
            None,
            Some("could not commit the suggestion: moved".into())
        )
    );
    commit(vcx, 0).unwrap();
    // The pull request is read again, at the new head.
    let short = format!("committed the suggestion as {}", &committed[..7]);
    assert_eq!(state(vcx), (None, Some(short), None));
    let read = vcx.update(|_, cx| diff.read(cx).pull.clone().unwrap());
    assert_eq!(read.head_oid, committed);
    // Another suggestion goes on top of the commit just made.
    commit(vcx, 0).unwrap();

    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 3);
    assert_eq!(
        sent[1]["variables"]["input"],
        json!({
            "branch": {"repositoryNameWithOwner": "ann/n", "branchName": "fix"},
            "expectedHeadOid": head,
            "message": {"headline": "Apply suggestion from code review"},
            "fileChanges": {"additions": [{"path": "a.rs", "contents": "VFdPCg=="}]},
        })
    );
    assert_eq!(
        sent[2]["variables"]["input"]["expectedHeadOid"],
        json!(committed)
    );
}

#[gpui::test]
fn suggestions_are_committed_together(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, _, base_tip) = forked(d);
    git(d, &["checkout", "-q", "fix"]);
    std::fs::write(d.join("a.rs"), "one\ntwo\nthree\n").unwrap();
    git(d, &["commit", "-qam", "more"]);
    let head = git(d, &["rev-parse", "HEAD"]);
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    // Whether the first suggestion was edited on GitHub since.
    let edited = Arc::new(Mutex::new(false));
    // Whether the answer to a commit is lost.
    let lost = Arc::new(Mutex::new(false));
    let (record, edits, loses) = (sent.clone(), edited.clone(), lost.clone());
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let (record, edits, loses) = (record.clone(), edits.clone(), loses.clone());
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap();
                if query.contains("user(login: $login)") {
                    let login = &body["variables"]["login"];
                    return Ok(json!({"data": {"user": {
                        "databaseId": 7, "login": login, "name": null}}}));
                }
                if let Some(mut said) = still_said(&body) {
                    if *edits.lock().unwrap() {
                        said["data"]["nodes"][0]["body"] = "```suggestion\nother\n```\n".into();
                    }
                    return Ok(said);
                }
                if !query.contains("createCommitOnBranch") {
                    return Err("offline".into());
                }
                if *loses.lock().unwrap() {
                    return Err("GitHub did not answer: timeout: global".into());
                }
                record.lock().unwrap().push(body);
                Ok(json!({"data": {"createCommitOnBranch": {"commit": {"oid": "feedbee"}}}}))
            })))
        })))
    });
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.viewer = Some(detente_core::github::Person {
        id: "U_me".into(),
        login: "me".into(),
    });
    let suggest = |path: &str, line: u64, with: &str, author: &str| {
        let body = format!("```suggestion\n{with}\n```\n");
        let mut thread = thread(path, Side::Right, Some(line), &body);
        thread.comments[0].author = Some(author.into());
        thread
    };
    pull.threads = vec![
        suggest("a.rs", 1, "ONE\nand more", "ann (Ann Lee)"),
        suggest("a.rs", 3, "THREE", "me"),
        suggest("b.rs", 1, "B", "ann (Ann Lee)"),
        suggest("a.rs", 3, "3", "bo"),
    ];
    let open = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let choose = |vcx: &mut VisualTestContext, thread: usize| {
        vcx.update(|_, cx| diff.update(cx, |d, cx| d.choose_suggestion(thread, 0, cx)))
            .unwrap();
        vcx.run_until_parked();
    };
    let chosen = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| diff.read(cx).chosen_suggestions())
            .into_iter()
            .map(|(thread, _)| thread)
            .collect::<Vec<_>>()
    };
    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let bounds = vcx.debug_bounds(name).expect(name);
        vcx.simulate_click(bounds.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let committed = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.commit_chosen(window, cx)))
    };
    assert_eq!(committed(vcx), Err("no suggestion is chosen".into()));

    // Added under the lines it is on, taken out again, and all of them dropped in the header.
    assert_eq!(vcx.debug_bounds("commit-chosen"), None);
    click(vcx, "choose-suggestion-0-0");
    assert_eq!(chosen(vcx), [0]);
    click(vcx, "choose-suggestion-0-0");
    assert_eq!(chosen(vcx), [0; 0]);
    choose(vcx, 1);
    choose(vcx, 3);
    click(vcx, "drop-chosen");
    assert_eq!(chosen(vcx), [0; 0]);

    // Two for the same line are not committed, nor is any of them.
    for thread in [0, 1, 2, 3] {
        choose(vcx, thread);
    }
    click(vcx, "commit-chosen");
    let error = vcx.update(|_, cx| diff.read(cx).pr.sync_error.clone());
    let why = "could not commit 4 suggestions: two suggestions change line 3 of a.rs";
    assert_eq!(error.as_deref(), Some(why));
    assert_eq!(chosen(vcx), [0, 1, 2, 3], "still chosen");

    choose(vcx, 3);
    // Nor one that no longer says what is shown.
    *edited.lock().unwrap() = true;
    click(vcx, "commit-chosen");
    let error = vcx.update(|_, cx| diff.read(cx).pr.sync_error.clone());
    let why = "could not commit 3 suggestions: a comment was edited or deleted meanwhile";
    assert_eq!(error.as_deref(), Some(why));
    assert!(sent.lock().unwrap().is_empty());
    *edited.lock().unwrap() = false;
    *lost.lock().unwrap() = true;
    click(vcx, "commit-chosen");
    let error = vcx.update(|_, cx| diff.read(cx).pr.sync_error.clone());
    let why = "3 suggestions may have been committed, look before you send it again: \
               GitHub did not answer: timeout: global";
    assert_eq!(error.as_deref(), Some(why));
    *lost.lock().unwrap() = false;
    click(vcx, "commit-chosen");
    let (notice, left) = vcx.update(|_, cx| {
        let d = diff.read(cx);
        (d.notice.clone(), d.pr.chosen.clone())
    });
    assert_eq!(
        notice.as_deref(),
        Some("committed 3 suggestions as feedbee")
    );
    assert_eq!(left, Vec::<String>::new());
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    // Ann is credited once, and the user not at all.
    assert_eq!(
        sent[0]["variables"]["input"],
        json!({
            "branch": {"repositoryNameWithOwner": "o/n", "branchName": "fix"},
            "expectedHeadOid": head,
            "message": {
                "headline": "Apply suggestions from code review",
                "body": "Co-authored-by: ann <7+ann@users.noreply.github.com>",
            },
            "fileChanges": {"additions": [
                // ONE, and more, two, THREE
                {"path": "a.rs", "contents": "T05FCmFuZCBtb3JlCnR3bwpUSFJFRQo="},
                {"path": "b.rs", "contents": "Qgo="},
            ]},
        })
    );
}

#[test]
fn new_comments_are_on_the_side_of_their_last_line() {
    let rows = [
        Row::Same { old: 1, new: 1 },
        Row::Removed { old: 2 },
        Row::Added { new: 2 },
        Row::Added { new: 3 },
    ];
    let new = |rows: &[Row]| new_thread("a.rs", rows, "b").unwrap();
    let thread = |side, line: u64, start_line| NewThread {
        path: "a.rs".into(),
        side,
        line: Some(line),
        start_line,
        start_side: None,
        body: "b".into(),
    };
    assert_eq!(new(&rows), thread(Side::Right, 3, Some(1)));
    assert_eq!(new(&rows[..2]), thread(Side::Left, 2, Some(1)));
    assert_eq!(new(&rows[3..]), thread(Side::Right, 3, None));
    // From a removed line to added ones, GitHub takes the start on the old side.
    let from_old = |line: u64| NewThread {
        start_line: Some(2),
        start_side: Some(Side::Left),
        ..thread(Side::Right, line, None)
    };
    assert_eq!(new(&rows[1..3]), from_old(2));
    assert_eq!(new(&rows[1..]), from_old(3));
    // GitHub takes a suggestion on new lines only: the removed one is left out.
    let suggestion = "```suggestion\nx\n```";
    let suggested = new_thread("a.rs", &rows[1..], suggestion).unwrap();
    assert_eq!(
        (suggested.start_line, suggested.start_side, suggested.line),
        (Some(2), None, Some(3))
    );
    let suggested = new_thread("a.rs", &rows[1..3], suggestion).unwrap();
    assert_eq!(
        (suggested.start_line, suggested.start_side, suggested.line),
        (None, None, Some(2))
    );
    assert_eq!(
        new_thread("a.rs", &[], "b"),
        Err("no lines are selected".into())
    );
}

#[gpui::test]
fn a_review_is_dismissed_with_a_reason_by_those_who_can_write(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    // GitHub refuses the first time, and its third answer is lost.
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                if !(body["query"].as_str().unwrap()).contains("dismissPullRequestReview") {
                    return Err("not read".into());
                }
                let mut record = record.lock().unwrap();
                record.push(body["variables"].clone());
                match record.len() {
                    1 => Err("not allowed".into()),
                    3 => Err("GitHub did not answer: timeout: global".into()),
                    _ => Ok(json!({"data": {}})),
                }
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    let review = |id: &str, state: &str| TimelineItem {
        at: "2026-12-01T00:00:00Z".into(),
        actor: Some("bo".into()),
        event: Event::Review {
            id: id.into(),
            state: state.into(),
            body: String::new(),
            url: String::new(),
            can_edit: false,
            hiding: Hiding::default(),
            reactions: Vec::new(),
        },
    };
    pull.timeline = vec![
        review("R_0", "commented"),
        review("R_1", "changes_requested"),
        review("R_2", "approved"),
    ];
    pull.checks = ["test", "docs"]
        .map(|name| Check {
            name: name.into(),
            label: None,
            state: "success".into(),
            url: None,
            job: None,
            run: None,
        })
        .into();
    pull.checks_state = Some("success".into());
    pull.rules.checks = vec!["test".into()];
    let (read, tip) = (pull.clone(), fork.clone());
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            d.pr.conversation = true;
            cx.notify();
        })
    });
    vcx.run_until_parked();

    // The checks that must pass are marked: the failed come first, else they are as read.
    assert!(vcx.debug_bounds("check-required-0").is_some());
    assert!(vcx.debug_bounds("check-required-1").is_none());

    // Only those who can write may.
    assert!(vcx.debug_bounds("dismiss-1").is_none());
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            d.pull.as_mut().unwrap().permission = "write".into();
            cx.notify();
        })
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("dismiss-0").is_none(), "only a comment");
    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let at = vcx.debug_bounds(name).unwrap().center();
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let error =
        |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).pr.sync_error.clone());
    click(vcx, "dismiss-1");
    click(vcx, "cancel-dismiss");
    assert!(vcx.debug_bounds("dismiss-review").is_none());
    click(vcx, "dismiss-1");
    let dismissed = vcx.update(|window, cx| diff.update(cx, |d, cx| d.dismiss_review(window, cx)));
    assert_eq!(dismissed, Err("say why the review is dismissed".into()));

    vcx.simulate_input("Fixed since");
    click(vcx, "dismiss-review");
    let refused = "could not dismiss the review: not allowed";
    assert_eq!(error(vcx).as_deref(), Some(refused));
    assert!(
        vcx.debug_bounds("dismiss-review").is_some(),
        "the box stays"
    );
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("dismiss-review").is_none());
    let one = json!({"review": "R_1", "why": "Fixed since"});
    assert_eq!(*sent.lock().unwrap(), [one.clone(), one]);
    let again = vcx.debug_bounds("dismiss-1");
    assert!(again.is_none(), "it is dismissed, also before it is read");

    // One whose answer was lost may be dismissed: the box closes once it is read as that.
    click(vcx, "dismiss-2");
    vcx.simulate_input("Not mine");
    click(vcx, "dismiss-review");
    let lost = "the review may have been dismissed, look before you send it again: \
                GitHub did not answer: timeout: global";
    assert_eq!(error(vcx).as_deref(), Some(lost));
    assert!(vcx.debug_bounds("dismiss-review").is_some());
    let read_as = |vcx: &mut VisualTestContext, state: &str| {
        let mut pull = read.clone();
        pull.permission = "write".into();
        pull.timeline = vec![review("R_0", "commented"), review("R_2", state)];
        let open = Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: tip.clone(),
            pane: None,
        };
        run(&mut vcx.cx, open).unwrap();
        vcx.run_until_parked();
    };
    read_as(vcx, "approved");
    assert!(vcx.debug_bounds("dismiss-review").is_some());
    read_as(vcx, "dismissed");
    assert!(vcx.debug_bounds("dismiss-review").is_none());
    assert_eq!(error(vcx), None);
}

#[gpui::test]
fn suggested_changes_quote_the_new_lines(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull(&base_tip, &head, "Fix")),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let suggest = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.suggest(window, cx)))
    };
    let draft = |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).draft_text(cx));

    assert_eq!(suggest(vcx), Err("no comment box is open".into()));
    // a.rs goes from "one" to "two": row 0 removed, row 1 added.
    vcx.simulate_keystrokes("shift-down alt-c");
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_draft_text("Rather:", window, cx)));
    suggest(vcx).unwrap();
    assert_eq!(
        draft(vcx),
        "Rather:\n```suggestion\ntwo\n```\n",
        "the new line only"
    );

    vcx.update(|window, cx| diff.update(cx, |d, cx| d.close_draft(window, cx)));
    vcx.simulate_keystrokes("escape up alt-c");
    assert_eq!(
        suggest(vcx),
        Err("a suggestion replaces new lines, and the last line is removed".into())
    );
}

#[gpui::test]
fn a_comment_box_takes_the_characters_typed_with_alt(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull(&base_tip, &head, "Fix")),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());

    vcx.simulate_keystrokes("shift-down alt-c");
    // As Option types them on macOS, with a Polish and a German layout.
    vcx.simulate_keystrokes("alt-a->ą alt-c->ć alt-s->ś alt-x->ź alt-5->[ alt-6->]");
    vcx.run_until_parked();
    diff.read_with(vcx, |d, cx| {
        assert_eq!(d.draft_text(cx), "ąćśź[]");
        assert_eq!(d.drafting, Some(0..2));
        assert!(!d.split && !d.all_files());
    });
}

#[gpui::test]
fn a_review_github_would_refuse_is_not_sent_and_secondary_enter_comments(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                keep(&record, &body);
                Ok(match body["query"].as_str().unwrap() {
                    q if q.contains("addPullRequestReview(") => json!({"data":
                        {"addPullRequestReview": {"pullRequestReview": {"id": "PRR_1"}}}}),
                    _ => json!({"data": {}}),
                })
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.viewer_is_author = true;
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_finish(true, window, cx)));
    vcx.run_until_parked();
    sent.lock().unwrap().clear();

    let submit = |vcx: &mut VisualTestContext, event: ReviewEvent| {
        let result = vcx.update(|window, cx| {
            diff.update(cx, |d, cx| d.submit_review(event, window, cx).map(|_| ()))
        });
        vcx.run_until_parked();
        result
    };
    assert_eq!(
        submit(vcx, ReviewEvent::Comment),
        Err("a comment review needs a summary or pending comments".into())
    );
    let own = Err("GitHub does not take this on your own pull request".into());
    assert_eq!(submit(vcx, ReviewEvent::Approve), own);
    assert_eq!(submit(vcx, ReviewEvent::RequestChanges), own);
    // An empty box's secondary-enter is refused the same way.
    vcx.simulate_keystrokes("secondary-enter");
    vcx.run_until_parked();
    assert_eq!(sent.lock().unwrap().len(), 0, "nothing was sent");

    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_summary_text("fine", window, cx)));
    vcx.simulate_keystrokes("secondary-enter");
    vcx.run_until_parked();
    let sent = sent.lock().unwrap();
    let submitted = sent.iter().find(|body| {
        let query = body["query"].as_str().unwrap();
        query.contains("submitPullRequestReview")
    });
    let submitted = &submitted.expect("submitted")["variables"];
    assert_eq!(
        (&submitted["event"], &submitted["body"]),
        (&json!("COMMENT"), &json!("fine"))
    );
}

#[gpui::test]
fn new_comments_post_at_once_or_go_into_a_review_that_is_submitted_or_discarded(
    cx: &mut TestAppContext,
) {
    cx.update(detente_gui::init);
    // GitHub starts review PRR_1, answers comments with what was sent (pending), and refuses
    // reviews submitted with the summary "refuse".
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                keep(&record, &body);
                let (query, vars) = (body["query"].as_str().unwrap(), &body["variables"]);
                let comment = json!({"id": "C_p", "author": {"login": "me"}, "body": vars["body"],
                    "createdAt": "2026-12-06T00:00:00Z", "url": "u", "state": "PENDING"});
                Ok(if query.contains("submitPullRequestReview") && vars["body"] == "refuse" {
                    json!({"errors": [{"message": "no"}]})
                } else if query.contains("addPullRequestReviewThreadReply") {
                    json!({"data": {"addPullRequestReviewThreadReply": {"comment": comment}}})
                } else if query.contains("addPullRequestReviewThread") {
                    json!({"data": {"addPullRequestReviewThread": {"thread": {
                        "id": "T_added", "path": vars["path"], "diffSide": vars["side"],
                        "line": vars["line"], "startLine": vars["startLine"],
                        "originalLine": vars["line"], "isResolved": false, "isOutdated": false,
                        "comments": {"nodes": [comment]}}}}})
                } else if query.contains("addPullRequestReview") {
                    json!({"data": {"addPullRequestReview": {"pullRequestReview": {"id": "PRR_1"}}}})
                } else {
                    json!({"data": {}})
                })
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.threads = vec![thread("a.rs", Side::Right, Some(1), "new")];
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            let pull = d.pull.as_ref().unwrap();
            let threads: Vec<String> = pull.threads.iter().map(|t| t.id.clone()).collect();
            (
                threads,
                pull.pending_review.clone(),
                d.pending_count(),
                d.pr.sync_error.clone(),
                d.notice.clone(),
            )
        })
    };
    let selected = |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).selected_rows());

    // a.rs goes from "one" to "two": the cursor starts on row 0.
    assert_eq!(selected(vcx), 0..1);
    vcx.simulate_keystrokes("shift-down");
    assert_eq!(selected(vcx), 0..2);
    vcx.simulate_keystrokes("escape");
    assert_eq!(selected(vcx), 1..2, "the cursor stays");
    vcx.simulate_keystrokes("shift-up alt-c");
    vcx.run_until_parked();
    let (drafting, items) = vcx.update(|_, cx| {
        let d = diff.read(cx);
        (d.drafting.clone(), d.items.clone())
    });
    assert_eq!(drafting, Some(0..2));
    assert_eq!(
        items,
        [
            Item::Row(0),
            Item::Row(1),
            Item::Threads(vec![0]),
            Item::Draft
        ],
        "the box is under the lines' threads"
    );

    let post = |vcx: &mut VisualTestContext, text: &str, in_review: bool| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_draft_text(text, window, cx)));
        let result =
            vcx.update(|window, cx| diff.update(cx, |d, cx| d.post_draft(in_review, window, cx)));
        vcx.run_until_parked();
        result
    };
    let focused = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| diff.read(cx).focus_handle(cx).is_focused(window))
    };
    assert_eq!(post(vcx, " ", false), Err("the comment is empty".into()));
    assert!(!focused(vcx), "the box has the focus");
    // Posted at once: a review of just it, submitted.
    post(vcx, "now", false).unwrap();
    assert_eq!(
        state(vcx),
        (vec!["T_new".into(), "T_added".into()], None, 0, None, None)
    );
    assert_eq!(vcx.update(|_, cx| diff.read(cx).drafting.clone()), None);
    assert!(focused(vcx), "the diff has the focus again");

    // alt-c works again, the box opening on the same rows, empty.
    vcx.simulate_keystrokes("alt-c");
    assert_eq!(vcx.update(|_, cx| diff.read(cx).draft_text(cx)), "");
    post(vcx, "why?", true).unwrap();
    assert_eq!(
        state(vcx),
        (
            vec!["T_new".into(), "T_added".into(), "T_added".into()],
            Some("PRR_1".into()),
            1,
            None,
            None
        )
    );
    assert!(focused(vcx));
    vcx.simulate_keystrokes("alt-c");
    assert_eq!(
        post(vcx, "later", false),
        Err("a review is pending: add the comment to it, or submit it first".into())
    );
    // The box keeps its text when opened again on other rows; Cancel drops it.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_draft_text("keep", window, cx)));
    vcx.update(|window, cx| {
        let focus = diff.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    vcx.simulate_keystrokes("shift-down alt-c");
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let d = diff.read(cx);
        assert_eq!(d.drafting, Some(1..2), "other rows");
        assert_eq!(d.draft_text(cx), "keep");
        assert!(d.has_unsent(cx));
    });
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.close_draft(window, cx)));
    assert_eq!(vcx.update(|_, cx| diff.read(cx).draft_text(cx)), "");

    vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_reply(Some(0), window, cx)))
        .unwrap();
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_reply_text("agreed", window, cx)));
    assert!(!focused(vcx));
    // secondary-enter in the box sends it, into the pending review.
    vcx.simulate_keystrokes("secondary-enter");
    vcx.run_until_parked();
    assert_eq!(state(vcx).2, 2, "the reply is pending too");
    assert!(focused(vcx));

    let submit = |vcx: &mut VisualTestContext, summary: &str| {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.open_finish(true, window, cx);
                d.set_summary_text(summary, window, cx);
            })
        });
        let result = vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.submit_review(ReviewEvent::Approve, window, cx)
                    .map(gpui::Task::detach)
            })
        });
        vcx.run_until_parked();
        result
    };
    submit(vcx, "refuse").unwrap();
    let (_, review, pending, error, _) = state(vcx);
    assert_eq!((review, pending), (Some("PRR_1".into()), 2));
    assert_eq!(error, Some("could not submit the review: no".into()));
    assert!(
        vcx.update(|_, cx| diff.read(cx).pr.finishing),
        "the box stays open"
    );
    assert!(!focused(vcx), "the summary keeps the focus");
    assert_eq!(vcx.update(|_, cx| diff.read(cx).summary_text(cx)), "refuse");
    submit(vcx, "lgtm").unwrap();
    assert_eq!(vcx.update(|_, cx| diff.read(cx).summary_text(cx)), "");
    let submitted: Vec<String> = vec!["T_new".into(), "T_added".into(), "T_added".into()];
    assert_eq!(
        state(vcx),
        (
            submitted.clone(),
            None,
            0,
            Some("could not refresh: no pull request o/n#12".into()),
            Some("submitted the approval".into())
        ),
        "it is read again"
    );
    assert!(!vcx.update(|_, cx| diff.read(cx).pr.finishing));
    assert!(focused(vcx));

    // A new review, discarded: its thread goes, the submitted ones stay.
    let discard = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.discard_review(window, cx)))
    };
    assert_eq!(discard(vcx), Err("no review is pending".into()));
    vcx.simulate_keystrokes("alt-c");
    post(vcx, "hmm", true).unwrap();
    assert_eq!(state(vcx).0.len(), 4);
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_finish(true, window, cx)));
    discard(vcx).unwrap();
    vcx.run_until_parked();
    assert_eq!(
        state(vcx),
        (
            submitted,
            None,
            0,
            None,
            Some("discarded the pending review".into())
        )
    );
    assert!(focused(vcx));

    let sent = sent.lock().unwrap();
    // The pull request is read again after a review is submitted.
    let calls: Vec<(&str, &Value)> = sent
        .iter()
        .map(|b| (b["query"].as_str().unwrap(), &b["variables"]))
        .filter(|(query, _)| query.starts_with("mutation"))
        .map(|(query, variables)| {
            let name = query.split(['(', '{']).nth(2).unwrap_or("").trim();
            (name, variables)
        })
        .collect();
    // The removed line and the added one, selected together, start on the old side.
    let thread = |body: &str| {
        let old = body != "hmm";
        json!({"review": "PRR_1", "path": "a.rs", "body": body, "line": 1, "side": "RIGHT",
            "startLine": old.then_some(1), "startSide": old.then_some("LEFT")})
    };
    assert_eq!(
        calls,
        [
            (
                "addPullRequestReview",
                &json!({"pull": "PR_12", "commit": head})
            ),
            ("addPullRequestReviewThread", &thread("now")),
            (
                "submitPullRequestReview",
                &json!({"review": "PRR_1", "event": "COMMENT", "body": ""})
            ),
            (
                "addPullRequestReview",
                &json!({"pull": "PR_12", "commit": head})
            ),
            ("addPullRequestReviewThread", &thread("why?")),
            (
                "addPullRequestReviewThreadReply",
                &json!({"thread": "T_new", "body": "agreed", "review": "PRR_1"})
            ),
            (
                "submitPullRequestReview",
                &json!({"review": "PRR_1", "event": "APPROVE", "body": "refuse"})
            ),
            (
                "submitPullRequestReview",
                &json!({"review": "PRR_1", "event": "APPROVE", "body": "lgtm"})
            ),
            (
                "addPullRequestReview",
                &json!({"pull": "PR_12", "commit": head})
            ),
            ("addPullRequestReviewThread", &thread("hmm")),
            ("deletePullRequestReview", &json!({"review": "PRR_1"})),
        ]
    );
    drop(sent);

    // Text typed while the comment is sent stays, in the box still open.
    vcx.simulate_keystrokes("alt-c");
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_draft_text("one", window, cx)));
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.post_draft(false, window, cx)))
        .unwrap();
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_draft_text("one\ntwo", window, cx)));
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let d = diff.read(cx);
        assert_eq!(d.pull.as_ref().unwrap().threads.len(), 4, "posted");
        assert!(d.drafting.is_some());
        assert_eq!(d.draft_text(cx), "two");
    });

    // Text posted while another file is shown is not kept to post again.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.post_draft(false, window, cx)))
        .unwrap();
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| d.show_file(Path::new("b.rs"), None, window, cx))
    })
    .unwrap();
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let d = diff.read(cx);
        assert_eq!(d.pull.as_ref().unwrap().threads.len(), 5, "posted");
        assert!(d.drafting.is_none());
        assert_eq!(d.draft_text(cx), "");
        assert_eq!(d.notice, None);
    });

    // Nor is it from a box moved to other rows, which keeps the focus.
    let show = |vcx: &mut VisualTestContext, name: &str| {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| d.show_file(Path::new(name), None, window, cx))
        })
        .unwrap();
        vcx.run_until_parked();
    };
    show(vcx, "a.rs");
    vcx.simulate_keystrokes("alt-c");
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.set_draft_text("three", window, cx);
            d.post_draft(false, window, cx).unwrap();
            window.focus(&d.focus_handle(cx), cx);
        })
    });
    vcx.simulate_keystrokes("shift-down alt-c");
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let d = diff.read(cx);
        assert_eq!(d.pull.as_ref().unwrap().threads.len(), 6, "posted");
        assert!(d.drafting.is_some());
        assert_eq!(d.draft_text(cx), "");
    });
    assert!(!focused(vcx), "the box has the focus");
}

#[gpui::test]
fn accepted_findings_become_comments_in_the_pending_review(cx: &mut TestAppContext) {
    use detente_core::command::{Finding, Lines, Place, Severity, Triage};
    cx.update(detente_gui::init);
    // GitHub starts review PRR_1 and takes comments, but none on line 9.
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                keep(&record, &body);
                let (query, vars) = (body["query"].as_str().unwrap(), &body["variables"]);
                Ok(if query.contains("addPullRequestReviewThread") && vars["line"] == 9 {
                    json!({"errors": [{"message": "no"}]})
                } else if query.contains("addPullRequestReviewThread") {
                    json!({"data": {"addPullRequestReviewThread": {"thread": {
                        "id": "T_added", "path": vars["path"],
                        // GitHub names a side for every thread, a file's among them.
                        "diffSide": vars["side"].as_str().unwrap_or("RIGHT"),
                        "line": vars["line"], "startLine": vars["startLine"],
                        "originalLine": vars["line"], "isResolved": false, "isOutdated": false,
                        "subjectType": if vars["line"].is_null() { "FILE" } else { "LINE" },
                        "comments": {"nodes": [{"id": "C_p", "author": {"login": "me"},
                            "body": vars["body"], "createdAt": "2026-12-06T00:00:00Z",
                            "url": "u", "state": "PENDING"}]}}}}})
                } else {
                    json!({"data": {"addPullRequestReview": {"pullRequestReview": {"id": "PRR_1"}}}})
                })
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let open = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull(&base_tip, &head, "Fix")),
        base: fork,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let diff = vcx.update(|_, cx| ws.read(cx).diff(1).unwrap().clone());
    let review = |vcx: &mut VisualTestContext| match run(vcx, Command::ReviewFindings) {
        Ok(Outcome::ReviewingFindings {
            findings, refused, ..
        }) => Ok((findings, refused)),
        Ok(other) => panic!("{other:?}"),
        Err(error) => Err(error),
    };
    assert_eq!(
        review(vcx),
        Err("no accepted findings are on the pull request's files".into())
    );

    // c.rs is on main only: the pull request does not change it.
    let finding = |path: &str, first: usize, last: usize| Finding {
        severity: Severity::Medium,
        title: format!("about {path}"),
        body: "**why**".into(),
        place: Place {
            repo: d.to_path_buf(),
            path: path.into(),
            rev: None,
            lines: Some(Lines {
                start: first,
                end: last,
            }),
            diff: false,
            base: None,
            pull: (path != "c.rs").then_some(12),
        },
    };
    let findings = vec![
        finding("a.rs", 1, 1),
        finding("b.rs", 1, 2),
        finding("c.rs", 1, 1),
        finding("b.rs", 1, 1),
        finding("a.rs", 9, 9),
    ];
    run(vcx, Command::AddFindings { findings }).unwrap();
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            for id in [1, 2, 3, 5] {
                ws.triage(id, Triage::Accepted, cx).unwrap();
            }
            // Its comment is still in the comment box, and its file now shows.
            ws.select_finding(1, window, cx).unwrap();
        })
    });
    let comment = vcx.update(|_, cx| ws.read(cx).finding_comment.clone().unwrap());
    vcx.update(|window, cx| comment.update(cx, |c, cx| c.set_value("agreed", window, cx)));

    // Nor are the lines of another pull request, or of another revision.
    let mut thirteen = pull(&base_tip, &head, "Other");
    (thirteen.number, thirteen.id) = (13, "PR_13".into());
    let open = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(thirteen),
        base: base_tip.clone(),
        pane: None,
    };
    run(vcx, open).unwrap();
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| ws.focus_view(Some(1), None, window, cx))
            .unwrap()
    });
    let mut other_pull = finding("a.rs", 1, 1);
    other_pull.place.pull = Some(13);
    let mut other_rev = finding("a.rs", 1, 1);
    (other_rev.place.rev, other_rev.place.pull) = (Some(base_tip.clone()), None);
    let findings = vec![other_pull, other_rev];
    run(vcx, Command::AddFindings { findings }).unwrap();
    vcx.update(|_, cx| {
        ws.update(cx, |ws, cx| {
            for id in [6, 7] {
                ws.triage(id, Triage::Accepted, cx).unwrap();
            }
        })
    });

    assert_eq!(review(vcx), Ok((vec![1, 2, 5], Vec::new())));
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let in_review: Vec<u64> = ws
                .read(cx)
                .finding_states(cx)
                .iter()
                .filter(|s| s.in_review)
                .map(|s| s.id)
                .collect();
            let d = diff.read(cx);
            let pull = d.pull.as_ref().unwrap();
            (
                in_review,
                pull.pending_review.clone(),
                d.pending_count(),
                d.notice.clone(),
                d.pr.sync_error.clone(),
            )
        })
    };
    assert_eq!(
        state(vcx),
        (
            vec![1, 2],
            Some("PRR_1".into()),
            2,
            Some("added 2 to the review".into()),
            Some("could not add the comment on a.rs:9: no".into())
        )
    );

    // The one refused is sent again, in the same review; with none left there is nothing to add.
    assert_eq!(review(vcx), Ok((vec![5], Vec::new())));
    assert_eq!(state(vcx).0, [1, 2]);
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.triage(5, Triage::Dismissed, cx)))
        .unwrap();
    assert_eq!(
        review(vcx),
        Err("no accepted findings are on the pull request's files".into())
    );
    // One without lines is a comment on its whole file.
    let mut on_file = finding("b.rs", 1, 1);
    on_file.place.lines = None;
    let findings = vec![on_file];
    run(vcx, Command::AddFindings { findings }).unwrap();
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.triage(8, Triage::Accepted, cx)))
        .unwrap();
    assert_eq!(review(vcx), Ok((vec![8], Vec::new())));
    assert_eq!(state(vcx).0, [1, 2, 8]);

    // Lines of the work tree are the pull request's only where it is as at the head: `main` is
    // checked out.
    let mut here = finding("a.rs", 1, 1);
    here.place.pull = None;
    let mut file_here = here.clone();
    file_here.place.lines = None;
    let findings = vec![here, file_here];
    run(vcx, Command::AddFindings { findings }).unwrap();
    let accept = |vcx: &mut VisualTestContext, id| {
        vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.triage(id, Triage::Accepted, cx)))
            .unwrap()
    };
    accept(vcx, 9);
    let why = "finding 9 (about a.rs) is on lines of a.rs in the work tree, which is not as at \
               the head of #12: one with \"pull\": 12 is on the pull request's lines";
    assert_eq!(review(vcx), Err(why.into()));
    // The panel's button says so too.
    vcx.run_until_parked();
    let button = vcx.debug_bounds("review-findings").expect("the button");
    vcx.simulate_click(button.center(), Modifiers::none());
    vcx.run_until_parked();
    let notice = vcx.update(|_, cx| ws.read(cx).notice.clone());
    assert_eq!(notice.as_deref(), Some(why));
    accept(vcx, 10);
    assert_eq!(review(vcx), Ok((vec![10], vec![why.into()])));
    git(d, &["checkout", "-q", "fix"]);
    assert_eq!(review(vcx), Ok((vec![9], Vec::new())));
    assert_eq!(state(vcx).0, [1, 2, 8, 9, 10]);

    // They go to the pull request they were sent for, though another has the focus by the time
    // the work tree is read.
    let other = vcx.update(|_, cx| {
        let mut tabs = ws.read(cx).tabs();
        let other = tabs.find(|tab| {
            let pull = tab.view.diff().and_then(|d| d.read(cx).pull.as_ref());
            pull.is_some_and(|pull| pull.number == 13)
        });
        other.unwrap().id
    });
    let mut either = finding("b.rs", 1, 1);
    either.place.pull = None;
    let findings = vec![either.clone(), either];
    run(vcx, Command::AddFindings { findings }).unwrap();
    accept(vcx, 11);
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.focus_view(Some(1), None, window, cx).unwrap();
            ws.send_findings(window, cx);
            ws.focus_view(Some(other), None, window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    assert_eq!(state(vcx).0, [1, 2, 8, 9, 10, 11]);
    assert_eq!(state(vcx).2, 6);
    let theirs = vcx.update(|_, cx| ws.read(cx).diff(other).unwrap().read(cx).pending_count());
    assert_eq!(theirs, 0);
    // Nor do they go to another when its tab was closed by then.
    accept(vcx, 12);
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.send_findings(window, cx);
            ws.close(other, window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    assert_eq!(state(vcx).0, [1, 2, 8, 9, 10, 11]);
    let notice = vcx.update(|_, cx| ws.read(cx).notice.clone());
    let closed = "the tab of pull request #13 was closed";
    assert_eq!(notice.as_deref(), Some(closed));

    let sent = sent.lock().unwrap();
    let query = sent[5]["query"].as_str().unwrap();
    assert!(query.contains("subjectType: FILE"), "{query}");
    let calls: Vec<Value> = sent
        .iter()
        .map(|body| {
            let vars = &body["variables"];
            json!([
                vars["path"],
                vars["startLine"],
                vars["line"],
                vars["side"],
                vars["body"]
            ])
        })
        .collect();
    assert_eq!(
        calls,
        [
            json!([null, null, null, null, null]),
            json!([
                "a.rs",
                null,
                1,
                "RIGHT",
                "**about a.rs**\n\n**why**\n\nagreed"
            ]),
            json!(["b.rs", 1, 2, "RIGHT", "**about b.rs**\n\n**why**"]),
            json!(["a.rs", null, 9, "RIGHT", "**about a.rs**\n\n**why**"]),
            json!(["a.rs", null, 9, "RIGHT", "**about a.rs**\n\n**why**"]),
            json!(["b.rs", null, null, null, "**about b.rs**\n\n**why**"]),
            json!(["a.rs", null, null, null, "**about a.rs**\n\n**why**"]),
            json!(["a.rs", null, 1, "RIGHT", "**about a.rs**\n\n**why**"]),
            json!(["b.rs", null, 1, "RIGHT", "**about b.rs**\n\n**why**"]),
        ]
    );
    assert_eq!(
        sent[0]["variables"],
        json!({"pull": "PR_12", "commit": head})
    );
    assert_eq!(sent[4]["variables"]["review"], "PRR_1");
}

#[gpui::test]
fn a_mention_in_the_timeline_opens_what_mentions_it(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.timeline = vec![TimelineItem {
        at: "2026-12-01T00:00:00Z".into(),
        actor: Some("ann".into()),
        event: Event::Mentioned {
            repository: Some("o/other".into()),
            number: 8,
            title: "Next".into(),
            url: "https://github.com/o/other/pull/8".into(),
        },
    }];
    let open = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let row = vcx.debug_bounds("mentioned-0").expect("the mention");
    vcx.simulate_click(row.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    // It is followed here, not in the browser: its repository is in no folder.
    let notice = vcx.update(|_, cx| w.workspace.read(cx).notice.clone());
    let notice = notice.unwrap_or_default();
    assert_eq!(notice, "o/other is in no folder opened here");
    assert_eq!(vcx.opened_url(), None);
}

#[gpui::test]
fn the_conversation_shows_the_timeline_and_takes_comments(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // GitHub answers comments with what was sent, and refuses "refuse".
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                keep(&record, &body);
                let vars = &body["variables"];
                Ok(if vars["body"] == "refuse" {
                    json!({"errors": [{"message": "no"}]})
                } else {
                    json!({"data": {"addComment": {"commentEdge": {"node": {
                        "__typename": "IssueComment", "id": "IC_9",
                        "createdAt": "2026-12-07T00:00:00Z", "author": {"login": "me"},
                        "body": vars["body"], "url": "u"}}}}})
                })
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    let long = format!("fix {}", "every part of it ".repeat(20));
    pull.timeline = [long.as_str(), "fix"]
        .map(|headline| TimelineItem {
            at: "2026-12-01T00:00:00Z".into(),
            actor: Some("ann".into()),
            event: Event::Commit {
                oid: head.clone(),
                headline: headline.into(),
            },
        })
        .into();
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    // It opens with the pull request, which has a description.
    assert!(vcx.update(|_, cx| diff.read(cx).pr.conversation));
    // A commit takes a line, however long its subject.
    let [long, short] = ["commit-0", "commit-1"].map(|row| vcx.debug_bounds(row).unwrap());
    assert_eq!(long.size.height, short.size.height);
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_conversation(false, window, cx)));
    assert!(!vcx.update(|_, cx| diff.read(cx).pr.conversation));
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_conversation(true, window, cx)));
    vcx.run_until_parked();
    assert!(vcx.update(|_, cx| diff.read(cx).pr.conversation));

    // Quoting adds a comment's lines after "> ", apart from what is written.
    let quote = |vcx: &mut VisualTestContext, body: &str| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.quote(body, window, cx)));
        vcx.update(|_, cx| diff.read(cx).comment_text(cx))
    };
    assert_eq!(quote(vcx, "a\n\nb\n"), "> a\n>\n> b\n\n");
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_comment_text("Yes", window, cx)));
    assert_eq!(quote(vcx, "c"), "Yes\n\n> c\n\n");
    // What is typed then goes after the quote.
    vcx.run_until_parked();
    vcx.simulate_input("ok");
    assert_eq!(
        vcx.update(|_, cx| diff.read(cx).comment_text(cx)),
        "Yes\n\n> c\n\nok"
    );

    let post = |vcx: &mut VisualTestContext, text: &str| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_comment_text(text, window, cx)));
        let result = vcx.update(|window, cx| diff.update(cx, |d, cx| d.post_comment(window, cx)));
        vcx.run_until_parked();
        result
    };
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            let summaries: Vec<String> = d
                .pull
                .as_ref()
                .unwrap()
                .timeline
                .iter()
                .map(|i| i.summary())
                .collect();
            (summaries, d.comment_text(cx), d.pr.sync_error.clone())
        })
    };
    assert_eq!(post(vcx, "  "), Err("the comment is empty".into()));
    post(vcx, "refuse").unwrap();
    let (summaries, text, error) = state(vcx);
    assert_eq!(summaries.len(), 2);
    assert_eq!(text, "refuse", "a refused comment stays in the box");
    assert_eq!(error, Some("could not comment: no".into()));
    post(vcx, "Looks good.").unwrap();
    let (summaries, text, error) = state(vcx);
    assert_eq!(summaries[2], "me commented");
    assert_eq!((text.as_str(), error), ("", None));
    let last = sent.lock().unwrap().last().unwrap()["variables"].clone();
    assert_eq!(last, json!({"pull": "PR_12", "body": "Looks good."}));

    // Preview draws the box's text in its place, until Write, or until the box is sent. An
    // empty box has nothing to preview.
    let click = |vcx: &mut VisualTestContext, selector: &'static str| {
        vcx.run_until_parked();
        let bounds = vcx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector}"));
        vcx.simulate_click(bounds.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let previewing = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.debug_bounds("previewed-comment").is_some()
    };
    click(vcx, "preview-comment");
    assert!(!previewing(vcx));
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_comment_text("**bold**", window, cx)));
    click(vcx, "preview-comment");
    assert!(previewing(vcx));
    click(vcx, "write-comment");
    assert!(!previewing(vcx));
    click(vcx, "preview-comment");
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.post_comment(window, cx)))
        .unwrap();
    assert!(!previewing(vcx), "sent, the box is written in again");

    // Nor does a box closed and opened again keep previewing.
    let finish = |vcx: &mut VisualTestContext, open: bool| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_finish(open, window, cx)));
        vcx.run_until_parked();
    };
    finish(vcx, true);
    vcx.simulate_input("Done.");
    click(vcx, "preview-summary");
    assert!(vcx.debug_bounds("previewed-summary").is_some());
    finish(vcx, false);
    finish(vcx, true);
    assert_eq!(vcx.debug_bounds("previewed-summary"), None);
    finish(vcx, false);

    // Text typed while a comment is sent stays in the box, without what was sent.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_comment_text("First.", window, cx)));
    let pending = |vcx: &mut VisualTestContext| {
        let of = |id: &'static str, cx: &App| diff.read(cx).pending(id);
        vcx.update(|_, cx| (of("post-comment", cx), of("submit-approve", cx)))
    };
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            let result = d.post_comment(window, cx);
            d.pressed("post-comment", result, cx);
        })
    });
    assert_eq!(pending(vcx), (true, false), "the button pressed says so");
    let typed = "First.\n\nSecond.";
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_comment_text(typed, window, cx)));
    vcx.run_until_parked();
    assert_eq!(pending(vcx), (false, false));
    assert_eq!(state(vcx).1, "Second.");
    // One sent by an agent is not of the button pressed last.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.post_comment(window, cx)))
        .unwrap();
    assert_eq!(pending(vcx), (false, false));
    vcx.run_until_parked();
    let (summaries, text, _) = state(vcx);
    assert_eq!(summaries.len(), 6, "posted");
    assert_eq!(text, "");
}

#[gpui::test]
fn a_pull_request_is_closed_and_reopened_with_what_is_written(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // GitHub refuses the comment "refuse", and is not read again from here.
    let sent = Arc::new(Mutex::new(Vec::<String>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let (query, text) = (body["query"].as_str().unwrap(), &body["variables"]["body"]);
                let names = ["addComment", "closePullRequest", "reopenPullRequest"];
                let Some(name) = names.iter().find(|n| query.contains(&format!("{n}("))) else {
                    return Err("not faked".into());
                };
                record.lock().unwrap().push((*name).into());
                Ok(match text == "refuse" {
                    true => json!({"errors": [{"message": "no"}]}),
                    false => json!({"data": {"addComment": {"commentEdge": {"node": {
                        "__typename": "IssueComment", "id": "IC_9",
                        "createdAt": "2026-12-07T00:00:00Z", "author": {"login": "me"},
                        "body": text, "url": "u"}}}}}),
                })
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.permission = "triage".into();
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    const END: &str = "end-with-comment";
    const NOT_YET: &str = "not-end-with-comment";
    let write = |vcx: &mut VisualTestContext, text: &str| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_comment_text(text, window, cx)));
        vcx.run_until_parked();
    };
    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let button = vcx.debug_bounds(name).expect(name);
        vcx.simulate_click(button.center(), Modifiers::none());
        vcx.run_until_parked();
    };
    // Its state, the box's text, and what the header says was done and why not.
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            let state = d.pull.as_ref().unwrap().state;
            let said = (d.notice.clone(), d.pr.sync_error.clone());
            (state, d.comment_text(cx), said)
        })
    };
    let sent = || std::mem::take(&mut *sent.lock().unwrap());

    // With nothing written there is nothing to close it with. It asks first, until the box is
    // empty again.
    assert_eq!(vcx.debug_bounds(END), None);
    write(vcx, "Not needed.");
    click(vcx, END);
    assert!(vcx.debug_bounds(NOT_YET).is_some());
    click(vcx, NOT_YET);
    assert_eq!(vcx.debug_bounds(NOT_YET), None);
    click(vcx, END);
    write(vcx, "");
    write(vcx, "refuse");
    assert_eq!(vcx.debug_bounds(NOT_YET), None);
    assert_eq!(sent(), [""; 0]);

    // It stays open when GitHub does not take the comment.
    click(vcx, END);
    click(vcx, END);
    assert_eq!(sent(), ["addComment"]);
    let why = Some("could not comment: no".into());
    assert_eq!(shown(vcx), (PullState::Open, "refuse".into(), (None, why)));

    write(vcx, "Not needed.");
    click(vcx, END);
    click(vcx, END);
    assert_eq!(sent(), ["addComment", "closePullRequest"]);
    let (state, text, (done, _)) = shown(vcx);
    assert_eq!((state, &*text), (PullState::Closed, ""));
    assert_eq!(done.as_deref(), Some("the pull request was closed"));

    // Reopening does not ask.
    write(vcx, "It is.");
    click(vcx, END);
    assert_eq!(sent(), ["addComment", "reopenPullRequest"]);
    assert_eq!(shown(vcx).0, PullState::Open);

    // Only for those who may, while it is not merged.
    write(vcx, "Hm.");
    let offered = |vcx: &mut VisualTestContext, permission: &str, state: PullState| {
        vcx.update(|_, cx| {
            diff.update(cx, |d, cx| {
                let pull = d.pull.as_mut().unwrap();
                (pull.permission, pull.state) = (permission.into(), state);
                cx.notify();
            })
        });
        vcx.run_until_parked();
        vcx.debug_bounds(END).is_some()
    };
    assert!(offered(vcx, "write", PullState::Open));
    assert!(!offered(vcx, "write", PullState::Merged));
    assert!(!offered(vcx, "read", PullState::Open));
}

#[gpui::test]
fn comment_boxes_complete_names_and_numbers(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                keep(&record, &body);
                Ok(
                    json!({"data": {"repository": {"assignableUsers": {"nodes": [
                    {"id": "U_1", "login": "anders"},
                    {"id": "U_2", "login": "ann"}]}}}}),
                )
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.timeline = vec![TimelineItem {
        at: "2026-12-01T00:00:00Z".into(),
        actor: Some("ann-lee".into()),
        event: Event::Comment {
            id: "IC_1".into(),
            body: "Why?".into(),
            url: "u".into(),
            can_edit: false,
            can_delete: false,
            hiding: Default::default(),
            reactions: Vec::new(),
        },
    }];
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());

    let click = |vcx: &mut VisualTestContext, selector: &'static str| {
        vcx.run_until_parked();
        let bounds = vcx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector}"));
        vcx.simulate_click(bounds.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let type_in = |vcx: &mut VisualTestContext, text: &str| {
        vcx.simulate_input(text);
        vcx.run_until_parked();
    };
    let press = |vcx: &mut VisualTestContext, keys: &str| {
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
    };
    let text = |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).comment_text(cx));
    let listed = |vcx: &mut VisualTestContext| {
        let rows = [
            "complete-comment-0",
            "complete-comment-1",
            "complete-comment-2",
        ];
        rows.into_iter()
            .filter(|row| vcx.debug_bounds(row).is_some())
            .count()
    };

    click(vcx, "write-comment");
    type_in(vcx, "Hi @an");
    // The one who commented, then the two GitHub offers.
    assert_eq!(listed(vcx), 3);
    press(vcx, "down enter");
    assert_eq!(text(vcx), "Hi @anders ");
    assert_eq!(listed(vcx), 0);

    type_in(vcx, "#1");
    assert_eq!(listed(vcx), 1, "the pull request itself");
    press(vcx, "tab");
    assert_eq!(text(vcx), "Hi @anders #12 ");

    // Escape closes the list, and the keys are the box's again.
    type_in(vcx, "@an");
    press(vcx, "escape");
    assert_eq!(listed(vcx), 0);
    press(vcx, "enter");
    assert_eq!(text(vcx), "Hi @anders #12 @an\n");

    type_in(vcx, "@an");
    press(vcx, "up enter");
    assert_eq!(text(vcx), "Hi @anders #12 @an\n@ann ");
    type_in(vcx, "@an");
    click(vcx, "complete-comment-0");
    assert_eq!(text(vcx), "Hi @anders #12 @an\n@ann @ann-lee ");
    type_in(vcx, "x");
    assert_eq!(text(vcx), "Hi @anders #12 @an\n@ann @ann-lee x");

    let asked = sent.lock().unwrap();
    let users = |body: &&Value| body["query"].as_str().unwrap().contains("assignableUsers");
    assert_eq!(asked.iter().filter(users).count(), 1, "read once");
}

#[gpui::test]
fn diffs_are_limited_to_commits_or_the_changes_since_a_review(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, c1, base_tip) = forked(d);
    // fix goes on: c2 changes a.rs again, c3 adds d.rs.
    git(d, &["checkout", "-q", "fix"]);
    std::fs::write(d.join("a.rs"), "three\n").unwrap();
    git(d, &["commit", "-qam", "again\n\nIt was two."]);
    let c2 = git(d, &["rev-parse", "HEAD"]);
    std::fs::write(d.join("d.rs"), "d\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "add d"]);
    let c3 = git(d, &["rev-parse", "HEAD"]);

    let mut pull = pull(&base_tip, &c3, "Fix");
    pull.reviewed_oid = Some(c1.clone());
    pull.threads = vec![
        thread("a.rs", Side::Right, Some(1), "new"),
        thread("b.rs", Side::Left, Some(1), "old"),
    ];
    pull.timeline = [(&c1, "c1"), (&c2, "c2"), (&c3, "c3")]
        .into_iter()
        .map(|(oid, headline)| TimelineItem {
            at: "2026-12-01T00:00:00Z".into(),
            actor: Some("me".into()),
            event: Event::Commit {
                oid: oid.clone(),
                headline: headline.into(),
            },
        })
        .collect();
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork.clone(),
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let state = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            let files: Vec<String> = d
                .files
                .iter()
                .map(|f| f.path.display().to_string())
                .collect();
            (files, d.base.clone(), d.rev.clone(), d.threads().len())
        })
    };
    let to = |vcx: &mut VisualTestContext, oid: &str, extend: bool| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.limit_to_commit(oid, extend, window, cx)))
    };
    let all = (
        vec!["a.rs".to_string(), "b.rs".into(), "d.rs".into()],
        fork.clone(),
        Some(c3.clone()),
        1,
    );
    assert_eq!(state(vcx), all);

    to(vcx, &c2, false).unwrap();
    assert_eq!(
        state(vcx),
        (vec!["a.rs".into()], format!("{c2}^"), Some(c2.clone()), 0),
        "one commit, without threads"
    );
    let draft = vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_draft(window, cx)));
    assert_eq!(
        draft,
        Err("comments are on all the changes: show them first".into())
    );
    to(vcx, &c3, true).unwrap();
    assert_eq!(
        state(vcx),
        (
            vec!["a.rs".into(), "d.rs".into()],
            format!("{c2}^"),
            Some(c3.clone()),
            1
        ),
        "shift extends to a range, to the head with its thread"
    );
    to(vcx, &c1, true).unwrap();
    assert_eq!(state(vcx).1, format!("{c1}^"), "in either order");
    assert_eq!(state(vcx).2, Some(c2.clone()));
    let said = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| diff.read(cx).limited_to())
    };
    assert_eq!(said(vcx), "commits 1-2 of 3");
    let limited = vcx.update(|_, cx| diff.read(cx).limited_commits());
    assert_eq!(limited, [c1.clone(), c2.clone()], "the timeline marks both");
    assert_eq!(
        to(vcx, "feed", false),
        Err("feed is not a commit of the pull request".into())
    );

    vcx.update(|window, cx| diff.update(cx, |d, cx| d.since_review(window, cx)))
        .unwrap();
    assert_eq!(
        state(vcx),
        (
            vec!["a.rs".into(), "d.rs".into()],
            c1.clone(),
            Some(c3.clone()),
            1
        ),
        "from the reviewed commit to the head"
    );
    // Its new lines are the head's: they take comments, and going to a thread on them stays.
    let on_row = |vcx: &mut VisualTestContext, row: usize| {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.comment_on(row, window, cx);
                (d.drafting.clone(), d.pr.sync_error.take())
            })
        })
    };
    let rows = vcx.update(|_, cx| diff.read(cx).diff.rows.clone());
    assert_eq!(rows, [Row::Removed { old: 1 }, Row::Added { new: 1 }]);
    let (drafting, said_why) = on_row(vcx, 0);
    assert_eq!(drafting, None);
    let why = "comments on removed lines are on all the changes: show them first";
    assert_eq!(said_why.as_deref(), Some(why));
    assert_eq!(on_row(vcx, 1), (Some(1..2), None));
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.close_draft(window, cx);
            d.open_file_draft(window, cx).unwrap();
            d.close_draft(window, cx);
            assert_eq!(d.replaced_lines(0).as_deref(), Some("three\n"));
            assert_eq!(d.file_threads(Path::new("a.rs")), (1, 0));
            assert_eq!(d.file_threads(Path::new("b.rs")), (0, 0), "no old lines");
            d.go_to_thread(0, window, cx).unwrap();
        });
    });
    assert_eq!(state(vcx).1, c1);
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.go_to_thread(1, window, cx)))
        .unwrap();
    assert_eq!(
        state(vcx).1,
        fork,
        "one it leaves out shows all the changes"
    );
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.limit(None, window, cx)))
        .unwrap();
    assert_eq!(state(vcx), all);
    assert_eq!(
        vcx.update(|_, cx| diff.read(cx).pr.full_range.clone()),
        None
    );

    // One commit after the other, from the revisions in the header, the keys, and the arrows.
    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        vcx.run_until_parked();
        let bounds = vcx.debug_bounds(name).unwrap();
        vcx.simulate_click(bounds.center(), gpui::Modifiers::none());
    };
    let nth = |n: usize, oid: &str| format!("commit {n} of 3: {} c{n}", &oid[..7]);
    click(vcx, "revs");
    assert_eq!(said(vcx), nth(1, &c1));
    // The rest of a commit's message is over its diff, until it is hidden.
    let message = |vcx: &mut VisualTestContext| vcx.debug_bounds("commit-message").is_some();
    assert!(!message(vcx), "only a subject");
    vcx.dispatch_action(detente_gui::NextCommit);
    assert_eq!(said(vcx), nth(2, &c2));
    assert!(message(vcx));
    click(vcx, "next-commit");
    assert_eq!(said(vcx), nth(3, &c3));
    click(vcx, "next-commit");
    assert_eq!(said(vcx), nth(3, &c3));
    let notice = vcx.update(|_, cx| diff.read(cx).notice.clone());
    assert_eq!(notice.as_deref(), Some("that was the last commit"));
    assert!(!message(vcx));
    click(vcx, "previous-commit");
    assert_eq!(said(vcx), nth(2, &c2));
    click(vcx, "revs");
    assert_eq!(said(vcx), nth(2, &c2));
    assert!(!message(vcx));
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.limit(None, window, cx)))
        .unwrap();
    vcx.dispatch_action(detente_gui::PreviousCommit);
    assert_eq!(said(vcx), nth(3, &c3), "from all changes, the last one");

    // The number of them in the header lists them, to go to one or back to all the changes.
    let listed = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let palette = w.workspace.read(cx).palette.as_ref().unwrap();
            let rows = palette.shown.iter().map(|at| {
                let entry = &palette.entries[*at];
                (entry.title.clone(), entry.keys.is_some())
            });
            rows.collect::<Vec<_>>()
        })
    };
    click(vcx, "pull-commits");
    let subjects = ["All changes", "c1", "c2", "c3"].map(str::to_owned);
    let shown = [false, false, false, true];
    let rows: Vec<_> = subjects.clone().into_iter().zip(shown).collect();
    assert_eq!(listed(vcx), rows);
    vcx.simulate_input("c1");
    vcx.simulate_keystrokes("enter");
    assert_eq!(said(vcx), nth(1, &c1));
    vcx.dispatch_action(detente_gui::PullCommits);
    vcx.run_until_parked();
    vcx.simulate_input("all");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(state(vcx), all);
}

#[gpui::test]
fn what_only_the_base_branch_changed_since_a_review_is_left_out(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (_, reviewed, _) = forked(d);
    // main has c.rs meanwhile. The branch is rebased onto it, then has a commit more.
    git(d, &["checkout", "-q", "fix"]);
    git(d, &["rebase", "-q", "main"]);
    std::fs::write(d.join("d.rs"), "d\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "add d"]);
    let head = git(d, &["rev-parse", "HEAD"]);
    let main = git(d, &["rev-parse", "main"]);

    let mut pull = pull(&main, &head, "Fix");
    pull.reviewed_oid = Some(reviewed.clone());
    let added = PullFile {
        path: "d.rs".into(),
        ..pull.files[0].clone()
    };
    pull.files.push(added);
    pull.timeline = vec![TimelineItem {
        at: "2026-12-01T00:00:00Z".into(),
        actor: Some("me".into()),
        event: Event::ForcePushed {
            before: Some(reviewed.clone()),
            after: Some(head.clone()),
        },
    }];
    let open = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: main,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let files = |vcx: &mut VisualTestContext, diff: &gpui::Entity<detente_gui::diff::DiffView>| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let files = diff.read(cx).files.iter();
            files
                .map(|f| f.path.display().to_string())
                .collect::<Vec<_>>()
        })
    };

    let count = vcx.update(|_, cx| diff.read(cx).pr.since_review);
    assert_eq!(count, Some(1), "said on the button");
    let button = vcx.debug_bounds("since-review").unwrap();
    vcx.simulate_click(button.center(), gpui::Modifiers::none());
    assert_eq!(files(vcx, &diff), ["d.rs"]);
    let said = vcx.update(|_, cx| diff.read(cx).limited_to());
    let ends = format!("{}..{}", &reviewed[..7], &head[..7]);
    let expected = format!("since your review: {ends}, without 1 file only main changed");
    assert_eq!(said, expected);
    // Its lines are the head's: they take comments.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_draft(window, cx)))
        .unwrap();
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.close_draft(window, cx);
            d.limit(None, window, cx).unwrap();
        })
    });
    assert_eq!(files(vcx, &diff), ["a.rs", "b.rs", "d.rs"]);
    let since = vcx.update(|_, cx| diff.read(cx).pr.since.clone());
    assert_eq!(since, None);

    // As what the force-push itself changed does.
    let pushed = vcx.debug_bounds("pushed-0").expect("the force-push");
    vcx.simulate_click(pushed.center(), gpui::Modifiers::none());
    assert_eq!(files(vcx, &diff), ["d.rs"]);
    let said = vcx.update(|_, cx| diff.read(cx).limited_to());
    let expected = format!("in the force-push: {ends}, without 1 file only main changed");
    assert_eq!(said, expected);
}

#[gpui::test]
fn a_branch_only_brought_up_to_date_has_no_changes_since_a_review(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (_, reviewed, main) = forked(d);
    git(d, &["checkout", "-q", "fix"]);
    git(d, &["merge", "-q", "--no-edit", "main"]);
    let head = git(d, &["rev-parse", "HEAD"]);
    let mut pull = pull(&main, &head, "Fix");
    pull.reviewed_oid = Some(reviewed);
    let open = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: main,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let count = vcx.update(|_, cx| diff.read(cx).pr.since_review);
    assert_eq!(count, Some(0));
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.since_review(window, cx)))
        .unwrap();
    vcx.run_until_parked();
    let (error, limited) = vcx.update(|_, cx| {
        let d = diff.read(cx);
        (d.pr.sync_error.clone(), d.pr.full_range.is_some())
    });
    let why = "only the base branch changed since your review";
    assert_eq!(error.as_deref(), Some(why));
    assert!(!limited, "all the changes still show");
}

#[gpui::test]
fn commits_are_stepped_through_quickly_past_an_empty_one(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, c1, base_tip) = forked(d);
    git(d, &["checkout", "-q", "fix"]);
    git(d, &["commit", "-q", "--allow-empty", "-m", "start again"]);
    let c2 = git(d, &["rev-parse", "HEAD"]);
    std::fs::write(d.join("a.rs"), "three\n").unwrap();
    git(d, &["commit", "-qam", "again"]);
    let c3 = git(d, &["rev-parse", "HEAD"]);
    let mut pull = pull(&base_tip, &c3, "Fix");
    let commits = [(&c1, "c1"), (&c2, "c2"), (&c3, "c3")];
    let commits = commits.map(|(oid, headline)| TimelineItem {
        at: "2026-12-01T00:00:00Z".into(),
        actor: Some("me".into()),
        event: Event::Commit {
            oid: oid.clone(),
            headline: headline.into(),
        },
    });
    pull.timeline = commits.to_vec();
    let open = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let step = |vcx: &mut VisualTestContext, by: &[isize]| {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                for by in by {
                    d.step_commit(*by, window, cx).unwrap();
                }
            })
        });
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            (d.rev.clone().unwrap(), d.files.len())
        })
    };

    // What was written is kept, and said to be.
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.open_file_draft(window, cx).unwrap();
            d.set_draft_text("why", window, cx);
        })
    });
    assert_eq!(step(vcx, &[1]), (c1.clone(), 2));
    let (kept, notice) = vcx.update(|_, cx| {
        let d = diff.read(cx);
        (d.draft_text(cx), d.notice.clone())
    });
    assert_eq!(kept, "why");
    assert!(notice.unwrap().contains("kept"));

    // One that changes nothing shows as that, and is not in the way.
    assert_eq!(step(vcx, &[1]), (c2.clone(), 0));
    let shown = vcx.update(|_, cx| diff.read(cx).limited_to());
    assert_eq!(shown, format!("commit 2 of 3: {} c2", &c2[..7]));
    assert_eq!(step(vcx, &[1]), (c3.clone(), 1));
    // Each press counts, also before what the last one led to shows.
    assert_eq!(step(vcx, &[-1, -1]), (c1, 2));
    assert_eq!(step(vcx, &[1, 1]), (c3, 1));
}

#[gpui::test]
fn tour_steps_show_files_of_the_pull_request(cx: &mut TestAppContext) {
    use detente_core::command::{Lines, Mark, Place, Step};

    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let step = |path: &str, pull: u64, rev: Option<&str>| Step {
        note: "n".into(),
        place: Place {
            repo: d.to_path_buf(),
            path: path.into(),
            rev: rev.map(Into::into),
            lines: Some(Lines { start: 1, end: 1 }),
            diff: false,
            base: None,
            pull: Some(pull),
        },
        highlights: vec![Mark {
            lines: Lines { start: 1, end: 1 },
            style: None,
            note: None,
        }],
    };
    let tour = |steps: Vec<Step>| Command::Tour { steps };
    assert_eq!(
        run(cx, tour(vec![step("a.rs", 12, Some("HEAD"))])),
        Err("step 1 (n): a place in a pull request takes no rev or base\nnothing was added".into())
    );
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull(&base_tip, &head, "Fix")),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    assert_eq!(
        run(cx, tour(vec![step("a.rs", 13, None)])),
        Err(
            "step 1 (n): pull request #13 is not shown in the window; open it with open_pr\n\
             nothing was added"
                .into()
        )
    );
    assert_eq!(
        run(
            cx,
            tour(vec![step("a.rs", 12, None), step("c.rs", 12, None)])
        ),
        Err("step 2 (n): c.rs is not a file of pull request #12\nnothing was added".into())
    );

    // Another tab is in front when the tour starts.
    run(
        cx,
        Command::Open {
            repo: d.to_path_buf(),
            path: "c.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    )
    .unwrap();
    assert!(matches!(
        run(
            cx,
            tour(vec![step("b.rs", 12, None), step("a.rs", 12, None)])
        ),
        Ok(Outcome::TourStarted { .. })
    ));
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let view = ws.read(cx).active_view().unwrap().diff().unwrap().read(cx);
            let marks: Vec<_> = view.marks.iter().map(|m| m.path.clone()).collect();
            (
                view.pull.as_ref().map(|p| p.number),
                view.path().to_path_buf(),
                view.cursor_row(),
                marks,
            )
        })
    };
    assert_eq!(
        shown(vcx),
        (
            Some(12),
            "b.rs".into(),
            Some(Row::Added { new: 1 }),
            vec!["b.rs".into(), "b.rs".into()]
        ),
        "the step shows in the pull request's view, at its line, with that and its highlights"
    );
    vcx.simulate_keystrokes("f9");
    assert_eq!(
        shown(vcx),
        (
            Some(12),
            "a.rs".into(),
            Some(Row::Added { new: 1 }),
            vec!["a.rs".into(), "a.rs".into()]
        )
    );
    assert_eq!(
        vcx.update(|_, cx| ws.read(cx).tabs().count()),
        2,
        "no other diff view is opened"
    );
}

#[gpui::test]
fn a_comment_on_a_whole_file_shows_above_it(cx: &mut TestAppContext) {
    comment_on_whole_files(false, cx);
}

#[gpui::test]
fn a_comment_on_a_whole_file_shows_above_it_among_all_files(cx: &mut TestAppContext) {
    comment_on_whole_files(true, cx);
}

/// With every file in one scroll, or one at a time.
fn comment_on_whole_files(all: bool, cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                keep(&record, &body);
                let (query, vars) = (body["query"].as_str().unwrap(), &body["variables"]);
                Ok(if query.contains("addPullRequestReviewThread") {
                    json!({"data": {"addPullRequestReviewThread": {"thread": {
                        "id": "T_added", "path": vars["path"], "diffSide": "RIGHT",
                        "line": null, "startLine": null, "originalLine": null,
                        "isResolved": false, "isOutdated": false, "subjectType": "FILE",
                        "comments": {"nodes": [{"id": "C_p", "author": {"login": "me"},
                            "body": vars["body"], "createdAt": "2026-12-06T00:00:00Z",
                            "url": "u", "state": "PENDING"}]}}}}})
                } else if query.contains("submitPullRequestReview") {
                    json!({"data": {"submitPullRequestReview": {"pullRequestReview": {"id": "PRR_1"}}}})
                } else {
                    json!({"data": {"addPullRequestReview": {"pullRequestReview": {"id": "PRR_1"}}}})
                })
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, _, base_tip) = forked(d);
    // The branch also adds a binary file, which has no lines.
    git(d, &["checkout", "-q", "fix"]);
    std::fs::write(d.join("data.bin"), b"\0\x01\x02").unwrap();
    git(d, &["add", "data.bin"]);
    git(d, &["commit", "-qm", "data"]);
    let head = git(d, &["rev-parse", "HEAD"]);
    git(d, &["checkout", "-q", "main"]);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.files.push(PullFile {
        path: "data.bin".into(),
        additions: 0,
        deletions: 0,
        viewed: Viewed::Unviewed,
    });
    let mut on_file = thread("a.rs", Side::Right, None, "all of it");
    (on_file.file, on_file.outdated, on_file.original_line) = (true, false, None);
    pull.threads = vec![thread("a.rs", Side::Left, None, "outdated"), on_file];
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    if all {
        vcx.update(|_, cx| diff.update(cx, |d, cx| d.toggle_all_files(cx)));
        vcx.run_until_parked();
    }
    let items = |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).items.clone());
    let shown = items(vcx);
    assert_eq!(
        shown.first(),
        Some(&Item::Threads(vec![1])),
        "above the file"
    );
    assert_eq!(shown.last(), Some(&Item::Outdated(vec![0])));
    // The list of threads has it before the file's lines.
    assert_eq!(vcx.update(|_, cx| diff.read(cx).threads_order()), [1, 0]);

    // A binary file takes a comment too, with no lines and nothing to suggest. Among all files,
    // its header's button goes to it.
    if !all {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.show_file(Path::new("data.bin"), None, window, cx)
            })
        })
        .unwrap();
        vcx.run_until_parked();
        assert_eq!(items(vcx), []);
    }
    let name = match all {
        true => "comment-file-2",
        false => "comment-file",
    };
    let button = vcx.debug_bounds(name).unwrap().center();
    vcx.simulate_click(button, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(items(vcx), [Item::Draft]);
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            assert_eq!(d.drafting, Some(0..0));
            assert_eq!(d.suggest(window, cx), Err("no lines are selected".into()));
            d.set_draft_text("too big", window, cx);
            d.post_draft(false, window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    let sent = sent.lock().unwrap();
    let posted = sent
        .iter()
        .find(|b| (b["query"].as_str().unwrap()).contains("addPullRequestReviewThread"))
        .unwrap();
    assert!((posted["query"].as_str().unwrap()).contains("subjectType: FILE"));
    assert_eq!(
        posted["variables"],
        json!({"review": "PRR_1", "path": "data.bin", "body": "too big"})
    );
    assert_eq!(items(vcx), [Item::Threads(vec![2])]);
    assert_eq!(vcx.update(|_, cx| diff.read(cx).drafting.clone()), None);
}

#[gpui::test]
fn comments_are_added_to_the_pending_review(cx: &mut TestAppContext) {
    use detente_core::command::{Lines, ReviewComment};

    cx.update(detente_gui::init);
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let sent_copy = sent.clone();
    let record = sent.clone();
    let id_of = |body: &Value| format!("C_{}", body.as_str().unwrap());
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                keep(&record, &body);
                let (query, vars) = (body["query"].as_str().unwrap(), &body["variables"]);
                Ok(if query.contains("addPullRequestReviewThread") {
                    json!({"data": {"addPullRequestReviewThread": {"thread": {
                        "id": "T_added", "path": vars["path"], "diffSide": vars["side"],
                        "line": vars["line"], "startLine": vars["startLine"],
                        "originalLine": vars["line"], "isResolved": false, "isOutdated": false,
                        "comments": {"nodes": [{"id": id_of(&vars["body"]),
                            "author": {"login": "me"}, "viewerCanDelete": true,
                            "body": vars["body"], "createdAt": "2026-12-06T00:00:00Z",
                            "url": "u", "state": "PENDING"}]}}}}})
                } else if query.contains("deletePullRequestReviewComment") {
                    json!({"data": {"deletePullRequestReviewComment": {"clientMutationId": null}}})
                } else if query.contains("submitPullRequestReview") {
                    json!({"data": {"submitPullRequestReview": {"pullRequestReview": {"id": "PRR_1"}}}})
                } else {
                    json!({"data": {"addPullRequestReview": {"pullRequestReview": {"id": "PRR_1"}}}})
                })
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let comment = |path: &Path, start, end, body: &str| ReviewComment {
        id: None,
        path: path.to_path_buf(),
        side: Side::Right,
        lines: Some(Lines { start, end }),
        body: body.into(),
    };
    let add = |pull, comments| Command::AddReviewComments { pull, comments };
    run(
        cx,
        Command::Open {
            repo: d.to_path_buf(),
            path: "c.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    )
    .unwrap();
    assert_eq!(
        run(cx, add(None, vec![comment(Path::new("a.rs"), 1, 1, "x")])),
        Err("no pull request is shown".into())
    );
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull(&base_tip, &head, "Fix")),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    for (pull, comments, refusal) in [
        (None, vec![], "no comments to add"),
        (
            Some(13),
            vec![comment(Path::new("a.rs"), 1, 1, "x")],
            "pull request #13 is not shown in the window; open it with open_pr",
        ),
        (
            None,
            vec![
                comment(Path::new("a.rs"), 1, 1, "x"),
                comment(Path::new("c.rs"), 1, 1, "x"),
            ],
            "comment 2 (x): c.rs is not a file of pull request #12\nnothing was added",
        ),
        (
            None,
            vec![comment(Path::new("a.rs"), 2, 1, "x")],
            "comment 1 (x): lines 2-1 are not a range of 1-based lines\nnothing was added",
        ),
        (
            None,
            vec![comment(Path::new("a.rs"), 1, 1, " ")],
            "comment 1: the body is empty\nnothing was added",
        ),
    ] {
        assert_eq!(run(vcx, add(pull, comments)), Err(refusal.into()));
    }
    assert!(sent.lock().unwrap().is_empty(), "nothing was sent");

    // Paths are in the repository, absolute or not.
    let comments = vec![
        comment(&d.join("a.rs"), 1, 1, "first"),
        comment(Path::new("b.rs"), 1, 2, "second"),
    ];
    assert_eq!(
        run(vcx, add(Some(12), comments)),
        Ok(Outcome::Reviewing {
            window: 1,
            pull: 12,
            sending: 2,
            pending: 0
        })
    );
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let state = vcx.update(|_, cx| {
        let view = ws.read(cx).diff(2).unwrap().read(cx);
        (
            view.pull.as_ref().unwrap().pending_review.clone(),
            view.pending_count(),
            view.notice.clone(),
        )
    });
    assert_eq!(
        state,
        (
            Some("PRR_1".into()),
            2,
            Some("added 2 to the review".into())
        )
    );
    assert_eq!(
        run(vcx, Command::GetReview { pull: Some(13) }),
        Err("pull request #13 is not shown in the window; open it with open_pr".into())
    );
    let listed = |mut comment: ReviewComment| {
        comment.id = Some(id_of(&json!(comment.body)));
        comment
    };
    let first = listed(comment(Path::new("a.rs"), 1, 1, "first"));
    let second = listed(comment(Path::new("b.rs"), 1, 2, "second"));
    assert_eq!(
        run(vcx, Command::GetReview { pull: None }),
        Ok(Outcome::Review {
            window: 1,
            pull: 12,
            sending: false,
            comments: vec![first.clone(), second.clone()],
            error: None,
        }),
        "the review lists what GitHub took"
    );
    // On a line the pull request removed.
    let mut removed = comment(Path::new("a.rs"), 1, 1, "x");
    removed.side = Side::Left;
    let again = run(vcx, add(None, vec![removed.clone()]));
    assert!(matches!(
        again,
        Ok(Outcome::Reviewing {
            sending: 1,
            pending: 2,
            ..
        })
    ));
    vcx.run_until_parked();
    let comments = |vcx: &mut VisualTestContext| match run(vcx, Command::GetReview { pull: None }) {
        Ok(Outcome::Review {
            sending: false,
            comments,
            error: None,
            ..
        }) => comments,
        other => panic!("{other:?}"),
    };
    let removed = listed(removed);
    assert_eq!(comments(vcx), [first, second.clone(), removed.clone()]);

    // One is taken out again, only of those in the review.
    let remove = |comment: &str| Command::RemoveReviewComment {
        pull: None,
        comment: comment.into(),
    };
    assert_eq!(
        run(vcx, remove("C_none")),
        Err("the pending review of pull request #12 has no comment C_none".into())
    );
    assert!(matches!(
        run(vcx, remove("C_first")),
        Ok(Outcome::Review { sending: true, .. })
    ));
    vcx.run_until_parked();
    assert_eq!(comments(vcx), [second, removed]);
    let activity: Vec<_> = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        ws.activity.iter().map(|a| (a.view, a.summary())).collect()
    });
    assert_eq!(
        activity,
        [
            (1, "open c.rs".into()),
            (2, "pull request #12 Fix".into()),
            (2, "review #12: 2 comments".into()),
            (2, "review #12: 1 comment".into()),
            (2, "remove from review #12 a.rs:1".into()),
        ],
        "each command that changed the review is in the activity list"
    );
    let sent = sent.lock().unwrap();
    let calls: Vec<Value> = sent
        .iter()
        .map(|body| {
            let vars = &body["variables"];
            json!([
                vars["review"],
                vars["path"],
                vars["startLine"],
                vars["line"],
                vars["side"],
                vars["body"]
            ])
        })
        .collect();
    assert_eq!(
        calls,
        [
            json!([null, null, null, null, null, null]),
            json!(["PRR_1", "a.rs", null, 1, "RIGHT", "first"]),
            json!(["PRR_1", "b.rs", 1, 2, "RIGHT", "second"]),
            json!(["PRR_1", "a.rs", null, 1, "LEFT", "x"]),
            json!([null, null, null, null, null, null]),
        ]
    );
    assert_eq!(sent.last().unwrap()["variables"], json!({"id": "C_first"}));
    drop(sent);

    // The agent submits it.
    let submit = |pull| Command::SubmitReview {
        pull,
        event: ReviewEvent::RequestChanges,
        body: Some("see the comments".into()),
    };
    assert_eq!(
        run(vcx, submit(Some(13))),
        Err("pull request #13 is not shown in the window; open it with open_pr".into())
    );
    // While the user is in the file tree, which keeps the focus once GitHub has it.
    vcx.dispatch_action(detente_gui::FocusFileTree);
    vcx.run_until_parked();
    assert!(matches!(
        run(vcx, submit(None)),
        Ok(Outcome::Review { sending: true, .. })
    ));
    vcx.run_until_parked();
    let tree =
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.tree_focus(cx).is_focused(window)));
    assert!(tree, "the focus stays in the tree");
    assert!(
        vcx.update(|_, cx| ws.read(cx).tree.all_files),
        "which is shown, not the diff's changed files"
    );
    assert_eq!(
        run(vcx, Command::GetReview { pull: None }),
        Ok(Outcome::Review {
            window: 1,
            pull: 12,
            sending: false,
            comments: vec![],
            error: Some("could not refresh: no pull request o/n#12".into()),
        }),
        "nothing is pending once GitHub has it, and it is read again"
    );
    let submitted = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        let notice = ws.diff(2).unwrap().read(cx).notice.clone();
        (notice, ws.activity.last().map(|a| a.summary()))
    });
    assert_eq!(
        submitted,
        (
            Some("submitted the request for changes".into()),
            Some("submit review #12: request changes".into())
        )
    );
    let submitting = |b: &&Value| {
        b["query"]
            .as_str()
            .unwrap()
            .contains("submitPullRequestReview(")
    };
    let sent = sent_copy.lock().unwrap();
    assert_eq!(
        sent.iter().rfind(submitting).unwrap()["variables"],
        json!({"review": "PRR_1", "event": "REQUEST_CHANGES", "body": "see the comments"})
    );
    drop(sent);

    // A review GitHub refuses is not listed as submitted.
    vcx.update(|_, cx| {
        cx.set_global(GitHub(Arc::new(|_: &str| {
            Ok(Client::new(Box::new(|_: Value| Err("offline".into()))))
        })))
    });
    let before = vcx.update(|_, cx| ws.read(cx).activity.len());
    assert!(run(vcx, submit(None)).is_ok());
    vcx.run_until_parked();
    let refused = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        let error = ws.diff(2).unwrap().read(cx).pr.sync_error.clone();
        (error, ws.activity.len())
    });
    assert!(
        refused
            .0
            .unwrap()
            .starts_with("could not submit the review")
    );
    assert_eq!(refused.1, before, "no activity entry");
}

#[gpui::test]
fn suggestions_are_drawn_as_changes_and_written_from_the_thread_boxes(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    // a.rs goes from "one" to "two".
    let body = "Better:\n```suggestion\nTWO\n```\n";
    pull.threads = vec![
        thread("a.rs", Side::Right, Some(1), body),
        thread("a.rs", Side::Right, None, "old"),
        thread("b.rs", Side::Right, Some(1), "elsewhere"),
    ];
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let replaced = vcx.update(|_, cx| [0, 1, 2].map(|i| diff.read(cx).replaced_lines(i)));
    assert_eq!(replaced, [Some("two\n".into()), None, None]);
    assert!(vcx.debug_bounds("suggestion-removed").is_some());
    assert!(vcx.debug_bounds("suggestion-added").is_some());

    let suggest = |vcx: &mut VisualTestContext| {
        let result =
            vcx.update(|window, cx| diff.update(cx, |d, cx| d.suggest_in_reply(window, cx)));
        vcx.run_until_parked();
        result
    };
    let open = |vcx: &mut VisualTestContext, i| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_reply(Some(i), window, cx)))
            .unwrap();
        vcx.run_until_parked();
    };
    let reply = |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).reply_text(cx));
    assert_eq!(suggest(vcx), Err("no reply is open".into()));
    open(vcx, 0);
    vcx.simulate_input("Or:");
    suggest(vcx).unwrap();
    assert_eq!(
        reply(vcx),
        "Or:\n```suggestion\ntwo\n```\n",
        "at the cursor"
    );
    open(vcx, 1);
    assert_eq!(
        suggest(vcx),
        Err("the thread is not on current new lines".into())
    );
    open(vcx, 2);
    assert_eq!(
        suggest(vcx),
        Err("show the changes to b.rs to suggest on them".into())
    );

    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            let id = format!("C_{body}");
            d.edit_comment(Some(&id), false, window, cx)?;
            d.suggest_in_edit(window, cx)
        })
    })
    .unwrap();
    let edited = vcx.update(|_, cx| diff.read(cx).edit_text(cx));
    assert_eq!(edited, format!("```suggestion\ntwo\n```\n{body}"));
}

#[gpui::test]
fn a_failed_actions_check_shows_its_log_at_the_first_error(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = asked.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let seen = seen.clone();
            let client = Client::new(Box::new(|_| Ok(json!({"data": {}}))));
            Ok(client.with_rest(Box::new(move |_, path| {
                // Which runs wait is read when it opens.
                if path.contains("head_sha=") {
                    return Ok(b"{}".to_vec());
                }
                seen.lock().unwrap().push(path.to_owned());
                let stamp = "2024-05-01T10:00:00.0000000Z";
                let log = format!(
                    "{stamp} ##[group]Run cargo test\n{stamp} ##[endgroup]\n\
                     {stamp} warning: old\n{stamp} ##[error]it failed\n"
                );
                Ok(log.into_bytes())
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    git(
        d,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.checks_state = Some("failure".into());
    // Another service's check has no log here, and a passed one needs none.
    let check = |name: &str, state: &str, job| Check {
        name: name.into(),
        label: None,
        state: state.into(),
        url: None,
        job,
        run: None,
    };
    pull.checks = vec![
        check("test / linux", "failure", Some(5)),
        check("other", "failure", None),
        check("lint", "success", Some(6)),
    ];
    pull.checks[0].label = Some("CI / test / linux (push)".into());
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("check-log-1").is_none());
    assert!(vcx.debug_bounds("check-log-2").is_none());

    let button = vcx.debug_bounds("check-log-0").expect("offered").center();
    vcx.simulate_click(button, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(*asked.lock().unwrap(), ["/repos/o/n/actions/jobs/5/logs"]);
    vcx.update(|_, cx| {
        let workspace = w.workspace.read(cx);
        let Some(detente_gui::workspace::View::Code(code)) = workspace.active_view() else {
            panic!("not a code view");
        };
        let code = code.read(cx);
        let editor = code.editor.read(cx);
        assert_eq!(
            editor.text().to_string(),
            "Run cargo test\nwarning: old\nError: it failed\n"
        );
        assert_eq!(editor.cursor_position().line, 2);
        assert_eq!(code.problem_counts(cx), (1, 1));
        assert_eq!(code.problems_marked(cx).len(), 2);
        assert_eq!(
            code.title(),
            "detente: CI - test - linux (push).log (read-only)"
        );
    });
    assert!(vcx.debug_bounds("outside-path").is_some());

    // Its errors and warnings are gone through and listed as a file's are.
    let code = |cx: &gpui::App| match w.workspace.read(cx).active_view() {
        Some(detente_gui::workspace::View::Code(code)) => code.clone(),
        _ => panic!("not a code view"),
    };
    let line = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| code(cx).read(cx).editor.read(cx).cursor_position().line)
    };
    vcx.dispatch_action(detente_gui::NextProblem);
    assert_eq!(line(vcx), 1);
    vcx.dispatch_action(detente_gui::NextProblem);
    assert_eq!(line(vcx), 2);
    vcx.dispatch_action(detente_gui::Problems);
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let code = code(cx).read(cx);
        assert_eq!(code.previews, ["warning: old", "error: it failed"]);
        assert_eq!(code.choices_title, "2 problems: 1 error, 1 warning");
    });
}

#[gpui::test]
fn failed_checks_are_run_again_once_for_each_run(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let refuses: Arc<std::sync::atomic::AtomicBool> = Arc::default();
    let (seen, refused) = (asked.clone(), refuses.clone());
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let (seen, refused) = (seen.clone(), refused.clone());
            let client = Client::new(Box::new(|_| Ok(json!({"data": {}}))));
            Ok(client.with_rest(Box::new(move |_, path| {
                // Which runs wait is read when it opens.
                if path.contains("head_sha=") {
                    return Ok(b"{}".to_vec());
                }
                seen.lock().unwrap().push(path.to_owned());
                match refused.load(std::sync::atomic::Ordering::SeqCst) {
                    true if path.contains("/8/") => Err("403: too old".into()),
                    _ => Ok(Vec::new()),
                }
            })))
        })))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    git(
        d,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.checks_state = Some("failure".into());
    let check = |name: &str, state: &str, run| Check {
        name: name.into(),
        label: None,
        state: state.into(),
        url: None,
        job: None,
        run,
    };
    // Two failed jobs of one run, one cancelled of another, and a run that passed.
    pull.checks = vec![
        check("test", "failure", Some(9)),
        check("lint", "failure", Some(9)),
        check("docs", "cancelled", Some(8)),
        check("audit", "success", Some(7)),
    ];
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();

    let button = vcx.debug_bounds("rerun-failed").expect("offered").center();
    vcx.simulate_click(button, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(
        *asked.lock().unwrap(),
        [
            "/repos/o/n/actions/runs/8/rerun-failed-jobs",
            "/repos/o/n/actions/runs/9/rerun-failed-jobs",
        ]
    );

    // One that is refused does not keep the others from it.
    asked.lock().unwrap().clear();
    refuses.store(true, std::sync::atomic::Ordering::SeqCst);
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.pull_action(PullAction::RerunFailed, window, cx)
        })
    })
    .unwrap();
    vcx.run_until_parked();
    let error = vcx.update(|_, cx| diff.read(cx).pr.sync_error.clone());
    assert_eq!(
        error.as_deref(),
        Some("could not run the failed checks again: 1 of 2 runs started; 403: too old")
    );
    assert_eq!(asked.lock().unwrap().len(), 2);
}

#[gpui::test]
fn the_header_names_a_forks_branch_and_dismisses_its_lines_and_failed_checks_come_first(
    cx: &mut TestAppContext,
) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.head_repository = Some("them/n".into());
    pull.checks_state = Some("failure".into());
    pull.checks = ["success", "in_progress", "failure", "skipped"]
        .map(|state| Check {
            name: state.into(),
            label: None,
            state: state.into(),
            url: None,
            job: None,
            run: None,
        })
        .into();
    run(
        cx,
        Command::OpenPr {
            repo: d.to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    assert!(vcx.debug_bounds("head-them/fix").is_some());

    // A long head branch is cut in a narrow window, and the base's name is not.
    let long = "a-long-name-for-a-branch-".repeat(6);
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            let pull = d.pull.as_mut().unwrap();
            pull.head_ref = long.clone();
            pull.author = Some("someone-with-a-long-login (And Their Long Name)".into());
            pull.commits = 12;
            cx.notify();
        })
    });
    let selector: &'static str = format!("head-them/{long}").leak();
    let mut widths = |width: f32| {
        vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(900.)));
        vcx.run_until_parked();
        // How much it changes stays in view.
        let [row, counts] = ["pull-summary", "pull-counts"].map(|d| vcx.debug_bounds(d).unwrap());
        assert!(counts.right() <= row.right(), "{counts:?} in {row:?}");
        [selector, "head-main", "pull-files"].map(|part| vcx.debug_bounds(part).unwrap().size.width)
    };
    let (wide, narrow) = (widths(3000.), widths(900.));
    assert!(narrow[0] < wide[0]);
    assert_eq!(narrow[1], wide[1]);
    assert!(narrow[2] < wide[2], "an icon in place of the word");

    // A long base branch is cut too where there is no room for it.
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            d.pull.as_mut().unwrap().base_ref = "release/2026-12-with-a-long-name".into();
            cx.notify();
        })
    });
    let base = "head-release/2026-12-with-a-long-name";
    let cut = [1400., 700.].map(|width| {
        vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(900.)));
        vcx.run_until_parked();
        let [row, counts, base] =
            ["pull-summary", "pull-counts", base].map(|d| vcx.debug_bounds(d).unwrap());
        assert!(counts.right() <= row.right(), "{counts:?} in {row:?}");
        base.size.width
    });
    assert!(cut[1] < cut[0], "{cut:?}");

    let top = |vcx: &mut VisualTestContext, check| vcx.debug_bounds(check).unwrap().top();
    let tops = ["check-2", "check-1", "check-0", "check-3"].map(|check| top(vcx, check));
    assert!(tops.is_sorted_by(|a, b| a < b), "{tops:?}");

    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            d.pr.sync_error = Some("could not".into());
            d.notice = Some("done".into());
            cx.notify();
        })
    });
    vcx.run_until_parked();
    let dismiss = |vcx: &mut VisualTestContext, id| {
        let button = vcx.debug_bounds(id).unwrap().center();
        vcx.simulate_click(button, gpui::Modifiers::none());
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            (d.pr.sync_error.clone(), d.notice.clone())
        })
    };
    assert_eq!(
        dismiss(vcx, "dismiss-pull-error"),
        (None, Some("done".into()))
    );
    assert_eq!(dismiss(vcx, "dismiss-pull-notice"), (None, None));
}

#[gpui::test]
fn a_check_s_name_cut_short_shows_whole_on_hover(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.checks = vec![Check {
        name: "build".into(),
        label: None,
        state: "failure".into(),
        url: None,
        job: None,
        run: None,
    }];
    let open = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("check-0").is_some());
    assert_eq!(vcx.debug_bounds("title-cut"), None);

    // Its label, which is shown where another has its name, is what has to fit.
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            let label = format!("CI / build ({})", "x".repeat(300));
            d.pull.as_mut().unwrap().checks[0].label = Some(label);
            cx.notify();
        })
    });
    vcx.run_until_parked();
    let row = vcx.debug_bounds("check-0").unwrap();
    let cut = vcx.debug_bounds("title-cut").expect("cut short");
    assert!(row.contains(&cut.center()) && cut.right() <= row.right());
}

#[gpui::test]
fn many_passed_or_skipped_checks_are_listed_when_asked_for(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.checks_state = Some("success".into());
    pull.checks = ["skipped", "success", "skipped", "skipped"]
        .map(|state| Check {
            name: state.into(),
            label: None,
            state: state.into(),
            url: None,
            job: None,
            run: None,
        })
        .into();
    let open = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let listed = |vcx: &mut VisualTestContext| -> Vec<&str> {
        vcx.run_until_parked();
        let names = ["check-0", "check-1", "check-2", "check-3"];
        let listed = names.into_iter().filter(|i| vcx.debug_bounds(i).is_some());
        listed.collect()
    };
    let click = |vcx: &mut VisualTestContext| {
        let button = vcx.debug_bounds("done-checks").unwrap();
        vcx.simulate_click(button.center(), gpui::Modifiers::none());
    };
    assert_eq!(listed(vcx), ["check-1"]);
    click(vcx);
    assert_eq!(listed(vcx), ["check-0", "check-1", "check-2", "check-3"]);
    let last = vcx.debug_bounds("check-0").unwrap().top();
    assert!(vcx.debug_bounds("check-1").unwrap().top() < last);
    click(vcx);
    assert_eq!(listed(vcx), ["check-1"]);

    // Two are few enough to show.
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            d.pull.as_mut().unwrap().checks.pop();
            cx.notify();
        })
    });
    assert_eq!(listed(vcx), ["check-0", "check-1", "check-2"]);
    assert!(vcx.debug_bounds("done-checks").is_none());

    // Many that passed are not in the way of the one that failed.
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            let checks = &mut d.pull.as_mut().unwrap().checks;
            let passed = Check {
                state: "success".into(),
                ..checks[1].clone()
            };
            checks.splice(.., vec![passed; 10]);
            checks[3].state = "failure".into();
            cx.notify();
        })
    });
    assert_eq!(listed(vcx), ["check-3"]);
    click(vcx);
    assert_eq!(listed(vcx), ["check-0", "check-1", "check-2", "check-3"]);
}

#[gpui::test]
fn a_thread_with_a_reply_not_sent_yet_is_marked_in_the_list(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.threads = vec![
        thread("a.rs", Side::Right, Some(1), "sent"),
        thread("a.rs", Side::Right, Some(1), "waits"),
    ];
    let left = d.join("outbox.json");
    let reply = detente_core::outbox::Waiting {
        id: 7,
        repository: pull.repository.clone(),
        number: pull.number,
        pull: pull.id.clone(),
        head: None,
        at: "2026-12-22T00:00:00Z".into(),
        by: None,
        write: detente_core::outbox::Write::Reply {
            thread: "T_waits".into(),
            body: "later".into(),
            in_review: false,
        },
        unanswered: false,
        refused: None,
    };
    detente_core::outbox::save(&left, &[reply]).unwrap();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(|_: &str| Err("offline".into()))));
        detente_gui::outbox::init_at(left.clone(), cx);
    });
    let open = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("thread-link-0").is_some());
    assert!(vcx.debug_bounds("thread-link-1").is_some());
    assert!(vcx.debug_bounds("unsent-not-sent-7").is_some(), "marked");
}

#[gpui::test]
fn many_resolved_threads_are_listed_when_asked_for(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    let bodies = ["a", "b", "c", "d", "e", "f", "open"];
    pull.threads = bodies
        .map(|body| ReviewThread {
            resolved: body != "open",
            ..thread("a.rs", Side::Right, Some(1), body)
        })
        .into();
    let open = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let listed = |vcx: &mut VisualTestContext| -> Vec<usize> {
        vcx.run_until_parked();
        let rows = (0..7).filter(|i| {
            vcx.debug_bounds(format!("thread-link-{i}").leak())
                .is_some()
        });
        rows.collect()
    };
    assert_eq!(listed(vcx), [6]);
    // One opened there is in the list, and 5 are few enough to show.
    let toggle = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.toggle_panel_thread(2, window, cx)))
            .unwrap();
    };
    toggle(vcx);
    assert_eq!(listed(vcx), [0, 1, 2, 3, 4, 5, 6]);
    assert!(vcx.debug_bounds("resolved-threads").is_none());
    toggle(vcx);
    assert_eq!(listed(vcx), [6]);
    let button = vcx.debug_bounds("resolved-threads").unwrap();
    vcx.simulate_click(button.center(), gpui::Modifiers::none());
    assert_eq!(listed(vcx), [0, 1, 2, 3, 4, 5, 6]);
    let open = vcx.debug_bounds("conversation-open").unwrap();
    vcx.simulate_click(open.center(), Modifiers::none());
    assert_eq!(listed(vcx), [6]);
    assert!(vcx.debug_bounds("resolved-threads").is_none());
    let waiting = vcx.debug_bounds("conversation-waiting");
    assert!(waiting.is_none(), "none waits, so it is not offered");
}

// On macOS the menu is the system's, which needs a real window.
#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn a_comment_is_linked_to_and_quoted_in_a_new_issue(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    cx.update(|cx| cx.set_global(GitHub(Arc::new(|_: &str| Err("offline".into())))));
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    let mut asked = thread("a.rs", Side::Right, Some(1), "why?");
    asked.comments[0].url = "https://github.com/o/n/pull/1#discussion_r2".into();
    // One not sent yet has no address.
    let mut unsent = asked.comments[0].clone();
    (unsent.id, unsent.url) = ("not-sent-1".into(), String::new());
    asked.comments.push(unsent);
    pull.threads = vec![asked];
    let said = "https://github.com/o/n/pull/1#issuecomment-3";
    pull.timeline = vec![TimelineItem {
        at: "2026-12-01T00:00:00Z".into(),
        actor: Some("ann (Ann Lee)".into()),
        event: Event::Comment {
            id: "IC_1".into(),
            body: "It fails\n\ntwice".into(),
            url: said.into(),
            can_edit: false,
            can_delete: false,
            hiding: Default::default(),
            reactions: Vec::new(),
        },
    }];
    let open = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let copied =
        |vcx: &mut VisualTestContext| vcx.read_from_clipboard().and_then(|item| item.text());
    // Chooses what is `keys` down a comment's right-click menu.
    let menu = |vcx: &mut VisualTestContext, comment: &'static str, keys: &str| {
        let at = vcx.debug_bounds(comment).unwrap().center();
        vcx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::none());
        vcx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::none());
        vcx.run_until_parked();
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
    };
    let written = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let forms = &w.workspace.read(cx).new_issues;
            let form = forms.values().next().expect("a new issue");
            let (title, body) = (form.title.read(cx).value(), form.body.read(cx).value());
            (title.to_string(), body.to_string())
        })
    };

    // The command is for the comment at the cursor.
    vcx.update(|window, cx| diff.read(cx).focus_handle(cx).focus(window, cx));
    vcx.simulate_keystrokes("f6");
    vcx.dispatch_action(detente_gui::CopyCommentLink);
    let asked = "https://github.com/o/n/pull/1#discussion_r2";
    assert_eq!(copied(vcx).as_deref(), Some(asked));
    let notice = vcx.update(|_, cx| diff.read(cx).notice.clone());
    assert_eq!(notice.as_deref(), Some("copied the link to what me wrote"));

    menu(vcx, "timeline-item-0", "down enter");
    assert_eq!(copied(vcx).as_deref(), Some(said));
    menu(vcx, "comment-0-0", "down enter");
    assert_eq!(copied(vcx).as_deref(), Some(asked));

    // The new issue quotes it over the login of who wrote it, and its title has the keys.
    menu(vcx, "timeline-item-0", "down down enter");
    let quoted = format!("> It fails\n>\n> twice\n\n_Originally posted by @ann in {said}_\n");
    vcx.simulate_input("Twice");
    assert_eq!(written(vcx), ("Twice".into(), quoted.clone()));
    // Another is quoted after what is written.
    vcx.update(|window, cx| diff.read(cx).focus_handle(cx).focus(window, cx));
    vcx.dispatch_action(detente_gui::NewIssueFromComment);
    vcx.run_until_parked();
    let both = format!("{quoted}\n> why?\n\n_Originally posted by @me in {asked}_\n");
    assert_eq!(written(vcx), ("Twice".into(), both.clone()));

    // An issue is written for the repository a fork was made from: not one that quotes a comment
    // of the fork.
    git(d, &["remote", "add", "origin", "git@github.com:O/N.git"]);
    git(d, &["remote", "add", "upstream", "git@github.com:up/n.git"]);
    let quote = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| diff.read(cx).focus_handle(cx).focus(window, cx));
        vcx.dispatch_action(detente_gui::NewIssueFromComment);
        vcx.run_until_parked();
    };
    quote(vcx);
    let notice = vcx.update(|_, cx| w.workspace.read(cx).notice.clone());
    let why = "the comment is of o/n, and an issue written here is for up/n";
    assert_eq!(notice.as_deref(), Some(why));
    assert_eq!(written(vcx).1, both);
    git(d, &["remote", "remove", "upstream"]);
    quote(vcx);
    assert_ne!(written(vcx).1, both);
}

#[gpui::test]
fn threads_that_wait_for_the_user_are_listed_and_stepped_through(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (fork, head, base_tip) = forked(d);
    let mut pull = pull(&base_tip, &head, "Fix");
    pull.author = Some("ann".into());
    pull.viewer = Some(Person {
        id: "U_1".into(),
        login: "me".into(),
    });
    pull.threads = vec![
        thread("b.rs", Side::Right, Some(1), "answered"),
        thread("a.rs", Side::Right, Some(1), "mine"),
        thread("a.rs", Side::Left, Some(1), "of others"),
        thread("a.rs", Side::Right, Some(1), "done"),
    ];
    let mut answer = pull.threads[0].comments[0].clone();
    (answer.id, answer.author) = ("C_answer".into(), Some("ann".into()));
    for i in [0, 3] {
        pull.threads[i].comments.push(answer.clone());
    }
    pull.threads[2].comments[0].author = Some("bob".into());
    pull.threads[3].resolved = true;
    let open = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base: fork,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let listed = |vcx: &mut VisualTestContext| -> Vec<usize> {
        vcx.run_until_parked();
        let rows = (0..4).filter(|i| {
            vcx.debug_bounds(format!("thread-link-{i}").leak())
                .is_some()
        });
        rows.collect()
    };
    let step = |vcx: &mut VisualTestContext| {
        vcx.simulate_keystrokes("f6");
        vcx.run_until_parked();
        vcx.update(|_, cx| diff.read(cx).path().display().to_string())
    };
    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let at = vcx.debug_bounds(name).unwrap().center();
        vcx.simulate_click(at, Modifiers::none());
    };
    assert_eq!(listed(vcx), [0, 1, 2, 3]);
    click(vcx, "conversation-waiting");
    assert_eq!(listed(vcx), [0]);
    vcx.update(|window, cx| diff.read(cx).focus_handle(cx).focus(window, cx));
    // Only b.rs has one: F6 stays there, until they are no longer listed.
    assert_eq!([step(vcx), step(vcx)], ["b.rs", "b.rs"]);
    let show = |vcx: &mut VisualTestContext, open: bool| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_conversation(open, window, cx)))
    };
    show(vcx, false);
    assert_eq!([step(vcx), step(vcx), step(vcx)], ["a.rs", "a.rs", "b.rs"]);
    show(vcx, true);
    vcx.run_until_parked();
    click(vcx, "conversation-open");
    assert_eq!(listed(vcx), [0, 1, 2]);
    assert_eq!([step(vcx), step(vcx)], ["a.rs", "a.rs"]);

    // The action lists them in the threads panel, and all of them again.
    let toggle = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| diff.read(cx).focus_handle(cx).focus(window, cx));
        vcx.dispatch_action(detente_gui::ToggleWaitingThreads);
    };
    show(vcx, false);
    toggle(vcx);
    assert_eq!(listed(vcx), [0]);
    assert!(vcx.debug_bounds("threads").is_some());
    // With no list in view it lists them again, not all of them behind it.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_threads(false, window, cx)));
    toggle(vcx);
    assert_eq!(listed(vcx), [0]);
    // Answered, none waits any more: F6 goes through the unresolved ones.
    let change = |vcx: &mut VisualTestContext, what: &dyn Fn(&mut Vec<ReviewThread>)| {
        vcx.update(|_, cx| {
            diff.update(cx, |d, cx| {
                what(&mut d.pull.as_mut().unwrap().threads);
                cx.notify();
            })
        })
    };
    change(vcx, &|threads| {
        threads[0].comments[1].author = Some("me".into())
    });
    assert_eq!(listed(vcx), [0; 0]);
    assert_eq!([step(vcx), step(vcx)], ["b.rs", "a.rs"]);
    toggle(vcx);
    assert_eq!(listed(vcx), [0, 1, 2, 3]);

    // One with a reply or an edit typed in the list stays there, whatever is listed.
    let reply = |vcx: &mut VisualTestContext, to: Option<usize>| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_panel_reply(to, window, cx)))
            .unwrap();
        vcx.run_until_parked();
    };
    reply(vcx, Some(1));
    vcx.simulate_input("fixed");
    click(vcx, "threads-open");
    change(vcx, &|threads| threads[1].resolved = true);
    assert_eq!(listed(vcx), [0, 1, 2]);
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.list_threads_of(ThreadsOf::Waiting, cx)));
    assert_eq!(listed(vcx), [1]);
    vcx.simulate_input(" it");
    let written = vcx.update(|_, cx| diff.read(cx).reply_text(cx));
    assert_eq!(written, "fixed it");
    reply(vcx, None);
    assert_eq!(listed(vcx), [0; 0]);
    let edit = |vcx: &mut VisualTestContext, id: Option<&str>| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.edit_comment(id, true, window, cx)))
            .unwrap();
    };
    edit(vcx, Some("C_done"));
    assert_eq!(listed(vcx), [3]);
    edit(vcx, None);
    assert_eq!(listed(vcx), [0; 0]);
}

/// A notification of finished checks leads to the pull request they are of, also when another
/// repository's of the same number is open.
#[gpui::test]
fn finished_checks_lead_to_their_own_pull_request(cx: &mut TestAppContext) {
    cx.update(|cx| {
        detente_gui::init(cx);
        cx.set_global(GitHub(Arc::new(|_: &str| Err("offline".into()))));
    });
    let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    for (n, dir) in dirs.iter().enumerate() {
        let (fork, head, base_tip) = forked(dir.path());
        let mut pull = pull(&base_tip, &head, "Fix");
        pull.repository.name = format!("r{n}");
        let open = Command::OpenPr {
            repo: dir.path().to_path_buf(),
            pull: Box::new(pull),
            base: fork,
            pane: None,
        };
        run(cx, open).unwrap();
    }
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let shown = |vcx: &mut VisualTestContext| vcx.update(|_, cx| w.workspace.read(cx).shown());
    vcx.deactivate_window();
    for view in [1, 2] {
        vcx.update(|_, cx| {
            let diff = w.workspace.read(cx).diff(view).unwrap().clone();
            diff.update(cx, |_, cx| {
                cx.emit(detente_gui::diff::ChecksFinished {
                    number: 12,
                    title: "Fix".into(),
                    passed: true,
                })
            });
        });
    }
    vcx.run_until_parked();
    let said = vcx.cx.shown_system_notifications();
    assert_eq!(said.len(), 2, "one does not replace the other");
    for (n, view) in [(0, 1), (1, 2)] {
        vcx.cx
            .simulate_system_notification_response(SystemNotificationResponse {
                tag: said[n].tag.clone(),
                action_id: None,
            });
        vcx.run_until_parked();
        assert_eq!(shown(vcx), Some(view));
    }
}
