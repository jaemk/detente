//! Text written and not sent, kept while it is typed and given back after a crash (ARCH-5).

use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::Arc;
use std::time::Duration;

use detente_core::command::{Command, Request, Target};
use detente_core::github::{Client, PullRequest, Repository, ReviewComment, ReviewThread, Side};
use detente_core::unsent::{self, Unsent};
use detente_gui::diff::{DiffView, GitHub, Read};
use detente_gui::instance::{self, Instance};
use detente_gui::pulls::Recent;
use detente_gui::workspace::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Process::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// A repository in `d` whose pull request changes a line of `a.rs`, with a thread on it, and the
/// commit the pull request is from.
fn repository(d: &Path) -> (PullRequest, String) {
    git(d, &["init", "-q", "-b", "main"]);
    let origin = "https://github.com/o/n.git";
    git(d, &["remote", "add", "origin", origin]);
    std::fs::write(d.join("a.rs"), "one\ntwo\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let base = git(d, &["rev-parse", "HEAD"]);
    std::fs::write(d.join("a.rs"), "one\n2\n").unwrap();
    git(d, &["commit", "-qam", "fix"]);
    let mut pull = PullRequest::unread(Repository::new("o", "n"), 12);
    pull.id = "PR_12".into();
    pull.base_oid = base.clone();
    pull.head_oid = git(d, &["rev-parse", "HEAD"]);
    pull.threads = vec![ReviewThread {
        id: "T_1".into(),
        path: "a.rs".into(),
        side: Side::Right,
        line: Some(2),
        start_line: None,
        start_side: None,
        original_line: Some(2),
        resolved: false,
        outdated: false,
        file: false,
        comments: vec![ReviewComment {
            id: "C_1".into(),
            author: Some("them".into()),
            body: "why".into(),
            created_at: "2026-12-01T00:00:00Z".into(),
            url: "u".into(),
            pending: false,
            can_edit: false,
            can_delete: false,
            reactions: vec![],
        }],
    }];
    (pull, base)
}

/// Starts an app that keeps what is not sent in `file`, with its crash log at `log`, and a
/// window on `a.rs` of the repository at `d`.
fn start<'a>(
    cx: &'a mut TestAppContext,
    d: &Path,
    file: &Path,
    log: &Path,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(detente_gui::init);
    cx.update(|cx| {
        detente_gui::unsent::init_at(file.to_path_buf(), Some(log.to_path_buf()), cx);
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(|_: &str| {
            Ok(Client::new(Box::new(|body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                match query.contains("issue(number: $number)") {
                    true => Ok(json!({"data": {"repository": {"issue": {
                        "id": "I_7", "number": 7, "title": "t", "body": "b", "url": "u",
                        "state": "OPEN", "createdAt": "2026-12-20T00:00:00Z",
                        "comments": {"nodes": []}}}}})),
                    false => Err("not faked".into()),
                }
            })))
        })));
    });
    let request = Request {
        id: 1,
        target: Target::Focused,
        session: None,
        named: false,
        command: Command::Open {
            repo: d.to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    };
    let running = cx.update(|cx| cx.spawn(async move |cx| instance::run(None, request, cx).await));
    cx.foreground_executor().block_test(running).unwrap();
    cx.run_until_parked();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    (w.workspace, vcx)
}

fn open_pull(
    ws: &Entity<Workspace>,
    vcx: &mut VisualTestContext,
    d: &Path,
    (pull, base): (PullRequest, String),
) -> Entity<DiffView> {
    let repo = detente_core::git::Repo::discover(d).unwrap();
    let read = Read::new(&repo, &base, Some(&pull.head_oid), None).unwrap();
    let diff = vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_pull(repo, pull, base, read, None, window, cx)
                .unwrap();
            ws.active_view().unwrap().diff().unwrap().clone()
        })
    });
    vcx.run_until_parked();
    diff
}

/// What is in the file at `path` once it is written.
fn kept(vcx: &mut VisualTestContext, path: &Path) -> Vec<Unsent> {
    vcx.run_until_parked();
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
    unsent::load(path)
}

fn state() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let (file, log) = (dir.path().join("unsent.json"), dir.path().join("crash.log"));
    (dir, file, log)
}

fn notice(vcx: &mut VisualTestContext, ws: &Entity<Workspace>) -> Option<String> {
    vcx.update(|_, cx| ws.read(cx).notice.clone())
}

#[gpui::test]
fn a_pull_requests_boxes_are_back_after_a_crash(
    first: &mut TestAppContext,
    second: &mut TestAppContext,
) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let pull = repository(d);

    let (ws, vcx) = start(first, d, &file, &log);
    assert_eq!(notice(vcx, &ws), None);
    let diff = open_pull(&ws, vcx, d, pull.clone());
    assert_eq!(kept(vcx, &file), [], "nothing is written");
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            diff.set_summary_text("fine", window, cx);
            diff.set_comment_text("hm", window, cx);
            diff.open_reply(Some(0), window, cx).unwrap();
            diff.set_reply_text("because", window, cx);
            diff.show_file(Path::new("a.rs"), Some(2), window, cx)
                .unwrap();
            diff.open_draft(window, cx).unwrap();
            diff.set_draft_text("why 2?", window, cx);
        })
    });
    let written = kept(vcx, &file);
    let [Unsent::Pull(text)] = &written[..] else {
        panic!("{written:?}");
    };
    assert_eq!(
        text.said(),
        "a review summary, a comment, a new comment on a.rs:2, and a reply"
    );

    // What one app wrote, and the mark of its panic, are what the next finds.
    let (_next, next, next_log) = state();
    std::fs::copy(&file, &next).unwrap();
    std::fs::write(next_log.with_extension("ended"), "").unwrap();
    let (ws, vcx) = start(second, d, &next, &next_log);
    assert_eq!(
        notice(vcx, &ws).as_deref(),
        Some(
            "detente quit unexpectedly. What you had not sent is kept for o/n#12, and is back \
             when you open it."
        )
    );
    vcx.executor().advance_clock(Duration::from_secs(60));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("notice-more").is_some(), "Open Log stays");
    assert_eq!(kept(vcx, &next), written, "kept until it is opened");

    let diff = open_pull(&ws, vcx, d, pull);
    let texts = vcx.update(|_, cx| {
        let d = diff.read(cx);
        [d.summary_text(cx), d.comment_text(cx), d.draft_text(cx)]
    });
    assert_eq!(texts, ["fine", "hm", "why 2?"]);
    let said = vcx.update(|_, cx| diff.read(cx).notice.clone());
    let back = format!("back from before detente quit: {}", text.said());
    assert_eq!(said, Some(back));
    assert_eq!(kept(vcx, &next), written, "kept while it is in the boxes");
    let reply = vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            diff.open_reply(Some(0), window, cx).unwrap();
            diff.reply_text(cx)
        })
    });
    assert_eq!(reply, "because");

    // Sent or dropped, it is kept no more.
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            diff.open_reply(None, window, cx).unwrap();
            diff.set_summary_text("", window, cx);
            diff.set_comment_text("", window, cx);
            diff.close_draft(window, cx);
        })
    });
    assert_eq!(kept(vcx, &next), []);
    assert!(!next.exists());
}

#[gpui::test]
fn what_is_for_the_agent_and_for_issues_is_back_after_a_crash(
    first: &mut TestAppContext,
    second: &mut TestAppContext,
) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    repository(d);
    let note = |vcx: &mut VisualTestContext, ws: &Entity<Workspace>, text: &str| {
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.compose_message(window, cx);
                let note = ws.composing.as_ref().unwrap().note.clone();
                note.update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
            })
        });
    };

    let (ws, vcx) = start(first, d, &file, &log);
    note(vcx, &ws, "look here");
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.send_message(window, cx)))
        .unwrap();
    note(vcx, &ws, "and th");
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.start_new_issue(window, cx).unwrap();
            let title = ws.new_issues.values().next().unwrap().title.clone();
            title.update(cx, |state, cx| state.set_value("It fails", window, cx));
            ws.open_issue(7, window, cx);
            let shown = ws.pull_list.as_ref().unwrap().issue.as_ref().unwrap();
            let reply = shown.reply.clone();
            reply.update(cx, |state, cx| state.set_value("me too", window, cx));
        })
    });
    let written = kept(vcx, &file);
    assert_eq!(written.len(), 3, "{written:?}");

    let (_next, next, next_log) = state();
    std::fs::copy(&file, &next).unwrap();
    let (ws, vcx) = start(second, d, &next, &next_log);
    let said = notice(vcx, &ws).unwrap();
    assert!(
        said.starts_with("What you had not sent is kept for issue #7 of "),
        "not said to be a crash: {said}"
    );
    let (messages, writing, selected) = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        let notes: Vec<_> = ws.messages.iter().map(|m| m.note.clone()).collect();
        let composing = ws.composing.as_ref().unwrap();
        let writing = composing.note.read(cx).value().to_string();
        (notes, writing, composing.selection.is_some())
    });
    assert_eq!(messages, ["look here"]);
    assert_eq!((writing.as_str(), selected), ("and th", true));
    let texts = vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.start_new_issue(window, cx).unwrap();
            let form = ws.new_issues.values().next().unwrap();
            let title = form.title.read(cx).value().to_string();
            ws.open_issue(7, window, cx);
            let shown = ws.pull_list.as_ref().unwrap().issue.as_ref().unwrap();
            (title, shown.reply.read(cx).value().to_string())
        })
    });
    assert_eq!(texts, ("It fails".into(), "me too".into()));
    assert_eq!(kept(vcx, &next).len(), 3, "still not sent");

    // A window closed takes what was in it: it asked first.
    let second = vcx.cx.clone();
    vcx.update(|window, _| window.remove_window());
    drop(ws);
    second.run_until_parked();
    second.executor().advance_clock(Duration::from_secs(1));
    second.run_until_parked();
    assert_eq!(unsent::load(&next), []);
}

#[gpui::test]
fn a_new_pull_request_is_back_after_a_crash(cx: &mut TestAppContext) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    repository(d);
    let left = Unsent::NewPull {
        root: detente_core::git::Repo::discover(d)
            .unwrap()
            .root()
            .to_path_buf(),
        title: "Fix".into(),
        body: "It was broken.".into(),
    };
    unsent::save(&file, std::slice::from_ref(&left)).unwrap();
    let (ws, vcx) = start(cx, d, &file, &log);
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.start_new_pull(window, cx)))
        .unwrap();
    vcx.run_until_parked();
    let texts = vcx.update(|_, cx| {
        let form = ws.read(cx).new_pulls.values().next().unwrap();
        let body = form.body.read(cx).value().to_string();
        (form.title.read(cx).value().to_string(), body)
    });
    // What the form suggests does not replace it.
    assert_eq!(texts, ("Fix".into(), "It was broken.".into()));
    assert_eq!(kept(vcx, &file), [left]);
}
