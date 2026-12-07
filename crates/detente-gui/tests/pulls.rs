//! Pull requests shown in workspace windows (REVIEW-1), in gpui's headless test platform.

use std::path::Path;
use std::process::Command as Std;
use std::sync::{Arc, Mutex};

use detente_core::command::{Command, Outcome, Request, Target};
use detente_core::diff::Row;
use detente_core::github::{
    Client, PullFile, PullRequest, PullState, Repository, ReviewComment, ReviewThread, Side, Viewed,
};
use detente_gui::diff::{GitHub, Item};
use detente_gui::instance::{Instance, execute};
use gpui::{TestAppContext, VisualTestContext};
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
        command,
    };
    let result = cx.update(|cx| execute(request, cx));
    cx.run_until_parked();
    result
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
        repository: Repository {
            owner: "o".into(),
            name: "n".into(),
        },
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
        additions: 2,
        deletions: 2,
        files: vec![
            file("a.rs", Viewed::Viewed),
            file("b.rs", Viewed::Dismissed),
        ],
        threads: Vec::new(),
        pending_review: None,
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
            highlight: None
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
                diff.description,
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
            highlight: None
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
        },
    );
    assert_eq!(
        diff,
        Ok(Outcome::Opened {
            window: 1,
            view: 2,
            highlight: None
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
        original_line: Some(1),
        resolved: false,
        outdated: line.is_none(),
        comments: vec![ReviewComment {
            id: format!("C_{body}"),
            author: Some("me".into()),
            body: body.into(),
            created_at: "2026-12-01T00:00:00Z".into(),
            url: "u".into(),
            pending: false,
        }],
    }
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
}

#[gpui::test]
fn files_are_marked_viewed_here_and_on_github(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // GitHub refuses changes to b.rs.
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move || {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let refused = body["variables"]["path"] == "b.rs";
                record.lock().unwrap().push(body);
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
            (viewed, diff.sync_error.clone())
        })
    };

    // a.rs is shown first and viewed: the key binding unmarks it.
    vcx.simulate_keystrokes("alt-v");
    vcx.run_until_parked();
    assert_eq!(state(vcx), ([Viewed::Unviewed, Viewed::Dismissed], None));
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.set_viewed(Path::new("b.rs"), true, cx)))
        .unwrap();
    vcx.run_until_parked();
    assert_eq!(
        state(vcx),
        (
            [Viewed::Unviewed, Viewed::Dismissed],
            Some("b.rs: no".into())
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
fn threads_are_replied_to_and_resolved_here_and_on_github(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // GitHub refuses changes to thread T_bad, and answers replies with the comment sent.
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move || {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                record.lock().unwrap().push(body.clone());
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
            (resolved, comments, d.replying, d.sync_error.clone())
        })
    };

    vcx.update(|_, cx| diff.update(cx, |d, cx| d.set_resolved(0, true, cx)))
        .unwrap();
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.set_resolved(1, true, cx)))
        .unwrap();
    vcx.run_until_parked();
    let (resolved, _, _, error) = state(vcx);
    assert_eq!(resolved, [true, false], "the refused thread goes back");
    assert_eq!(error, Some("could not resolve the thread: no".into()));

    let open = |vcx: &mut VisualTestContext, index| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_reply(index, window, cx)))
    };
    let write = |vcx: &mut VisualTestContext, text: &str| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_reply_text(text, window, cx)))
    };
    let send = |vcx: &mut VisualTestContext| {
        let result = vcx.update(|_, cx| diff.update(cx, |d, cx| d.send_reply(cx)));
        vcx.run_until_parked();
        result
    };
    assert_eq!(send(vcx), Err("no reply is open".into()));
    assert_eq!(open(vcx, Some(9)), Err("no review thread 9".into()));
    open(vcx, Some(0)).unwrap();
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
}
