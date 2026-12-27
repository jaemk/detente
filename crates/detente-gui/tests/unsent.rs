//! Text written and not sent, kept while it is typed and given back after a crash (ARCH-5), and
//! what was written without a connection, sent once there is one (REVIEW-13).

use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use detente_core::command::{Command, Request, Target};
use detente_core::github::{
    Client, Event, NewThread, PullFile, PullRequest, PullState, Repository, ReviewComment,
    ReviewEvent, ReviewThread, Side, Viewed,
};
use detente_core::outbox::{self, Waiting};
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
            hiding: Default::default(),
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
    let github = GitHub(Arc::new(|_: &str| {
        Ok(Client::new(Box::new(|body: Value| {
            let query = body["query"].as_str().unwrap_or_default();
            match query.contains("issue(number: $number)") {
                true => Ok(json!({"data": {"repository": {"issue": {
                    "id": "I_7", "number": 7, "title": "t", "body": "b", "url": "u",
                    "state": "OPEN", "createdAt": "2026-12-20T00:00:00Z",
                    "viewerCanUpdate": true,
                    "comments": {"nodes": [{"__typename": "IssueComment", "id": "IC_1",
                        "body": "mine", "url": "c", "createdAt": "2026-12-20T00:00:00Z",
                        "author": {"login": "me"}, "viewerCanUpdate": true}]}}}}})),
                false => Err("not faked".into()),
            }
        })))
    }));
    start_with(cx, d, file, log, github)
}

/// [`start`], with `github` as GitHub, and what waits to be sent in `outbox.json` beside `file`.
fn start_with<'a>(
    cx: &'a mut TestAppContext,
    d: &Path,
    file: &Path,
    log: &Path,
    github: GitHub,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(detente_gui::init);
    cx.update(|cx| {
        detente_gui::unsent::init_at(file.to_path_buf(), Some(log.to_path_buf()), cx);
        cx.set_global(Recent(None));
        cx.set_global(github);
        detente_gui::outbox::init_at(file.with_file_name("outbox.json"), cx);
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

fn click(vcx: &mut VisualTestContext, name: &'static str) {
    let at = (vcx.debug_bounds(name)).unwrap_or_else(|| panic!("no {name}"));
    vcx.simulate_click(at.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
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
    // It is not said to wait for being opened any more, and Open Log stays.
    let quit = notice(vcx, &ws);
    assert_eq!(quit.as_deref(), Some("detente quit unexpectedly."));
    assert!(vcx.debug_bounds("notice-log").is_some());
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
fn a_new_comment_is_open_again_on_the_lines_it_was_begun_on(
    first: &mut TestAppContext,
    second: &mut TestAppContext,
) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    // `a.rs` is one, two removed, 2 added; `b.rs` is shown after it.
    let (mut pull, base) = repository(d);
    std::fs::write(d.join("b.rs"), "b\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "more"]);
    pull.head_oid = git(d, &["rev-parse", "HEAD"]);
    let pull = (pull, base);
    // The rows its box is on, what is in it, and what is said.
    let draft = |vcx: &mut VisualTestContext, diff: &Entity<DiffView>| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            (d.drafting.clone(), d.draft_text(cx), d.notice.clone())
        })
    };
    let show = |vcx: &mut VisualTestContext, diff: &Entity<DiffView>, path: &str| {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| d.show_file(Path::new(path), None, window, cx))
        })
        .unwrap();
        vcx.run_until_parked();
    };

    let (ws, vcx) = start(first, d, &file, &log);
    let diff = open_pull(&ws, vcx, d, pull.clone());
    click(vcx, "row-1");
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.open_draft(window, cx).unwrap();
            d.set_draft_text("why not two?", window, cx);
        })
    });
    let on_the_old_line = (Some(1..2), "why not two?".to_owned());
    // Away and back, it is where it was.
    show(vcx, &diff, "b.rs");
    let (rows, text, said) = draft(vcx, &diff);
    assert_eq!((rows, text.as_str()), (None, "why not two?"));
    assert!(said.unwrap().starts_with("the new comment is kept"));
    show(vcx, &diff, "a.rs");
    let (rows, text, _) = draft(vcx, &diff);
    assert_eq!((rows, text), on_the_old_line);
    kept(vcx, &file);

    let (_next, next, next_log) = state();
    std::fs::copy(&file, &next).unwrap();
    let (ws, vcx) = start(second, d, &next, &next_log);
    let diff = open_pull(&ws, vcx, d, pull);
    let (rows, text, said) = draft(vcx, &diff);
    assert_eq!((rows, text), on_the_old_line);
    let back = "back from before detente quit: a new comment on a.rs, old line 2";
    assert_eq!(said.as_deref(), Some(back));

    // On other lines, it says that it was begun on these.
    show(vcx, &diff, "b.rs");
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_draft(window, cx)))
        .unwrap();
    let (rows, text, said) = draft(vcx, &diff);
    assert_eq!((rows, text.as_str()), (Some(0..1), "why not two?"));
    let moved = "this is the comment you began on a.rs, old line 2";
    assert_eq!(said.as_deref(), Some(moved));
    // It is on those from now on, and once dropped on none.
    show(vcx, &diff, "a.rs");
    assert_eq!(draft(vcx, &diff).0, None);
    show(vcx, &diff, "b.rs");
    assert_eq!(draft(vcx, &diff).0, Some(0..1));
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.close_draft(window, cx)));
    show(vcx, &diff, "a.rs");
    show(vcx, &diff, "b.rs");
    assert_eq!(draft(vcx, &diff).0, None);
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
fn edits_of_what_is_on_github_are_back_after_a_crash(
    first: &mut TestAppContext,
    second: &mut TestAppContext,
) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (mut pull, base) = repository(d);
    (pull.title, pull.body) = ("Fix".into(), "It fails.".into());
    pull.can_edit = true;
    pull.threads[0].comments[0].can_edit = true;
    let pull = (pull, base);
    // What is in the boxes of the pull request: the title, the description, and the comment.
    let of_pull = |vcx: &mut VisualTestContext, diff: &Entity<DiffView>| {
        vcx.update(|_, cx| {
            let diff = diff.read(cx);
            let pr = &diff.pr;
            let title = pr.pull_title.read(cx).value().to_string();
            let body = pr.pull_description.read(cx).value().to_string();
            let edited = pr.editing.clone().map(|(id, _)| id);
            let texts = [title, body, diff.edit_text(cx)];
            (pr.editing_pull, edited, texts)
        })
    };
    // The same of issue 7.
    let of_issue = |vcx: &mut VisualTestContext, ws: &Entity<Workspace>| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let shown = ws.read(cx).pull_list.as_ref().unwrap().issue.as_ref();
            let shown = shown.unwrap();
            let (title, body) = shown.texts.clone()?;
            let texts = [title.read(cx).value(), body.read(cx).value()];
            let comment = shown.edit.read(cx).value().to_string();
            Some((texts.map(|t| t.to_string()), shown.editing.clone(), comment))
        })
    };

    let (ws, vcx) = start(first, d, &file, &log);
    let diff = open_pull(&ws, vcx, d, pull.clone());
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            diff.edit_pull(window, cx).unwrap();
            let body = diff.pr.pull_description.clone();
            body.update(cx, |state, cx| state.set_value("It hangs.", window, cx));
            diff.edit_comment(Some("C_1"), false, window, cx).unwrap();
        })
    });
    assert_eq!(kept(vcx, &file).len(), 1, "the comment is as it was");
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| d.set_edit_text("why not", window, cx));
        ws.update(cx, |ws, cx| {
            ws.list_pulls(cx).unwrap();
            ws.open_issue(7, window, cx);
        });
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.edit_issue(window, cx);
            ws.edit_issue_comment(Some("IC_1"), window, cx);
            let shown = ws.pull_list.as_ref().unwrap().issue.as_ref().unwrap();
            let (title, edit) = (shown.texts.clone().unwrap().0, shown.edit.clone());
            title.update(cx, |state, cx| state.set_value("It fails", window, cx));
            edit.update(cx, |state, cx| state.set_value("mine too", window, cx));
        })
    });
    let written = kept(vcx, &file);
    let [Unsent::Issue { number: 7, .. }, Unsent::Pull(text)] = &written[..] else {
        panic!("{written:?}");
    };
    assert_eq!(
        text.said(),
        "an edit of the description and an edit of a comment"
    );

    let (_next, next, next_log) = state();
    std::fs::copy(&file, &next).unwrap();
    let (ws, vcx) = start(second, d, &next, &next_log);
    assert!(
        notice(vcx, &ws)
            .unwrap()
            .ends_with("and o/n#12, and is back when you open it.")
    );
    let diff = open_pull(&ws, vcx, d, pull);
    let texts = ["Fix", "It hangs.", "why not"].map(str::to_owned);
    assert_eq!(of_pull(vcx, &diff), (true, Some("C_1".into()), texts));
    let left = notice(vcx, &ws).unwrap();
    assert!(!left.contains("o/n#12"), "that is open: {left}");
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.list_pulls(cx).unwrap();
            ws.open_issue(7, window, cx);
        })
    });
    let texts = ["It fails", "b"].map(str::to_owned);
    let edits = (texts, Some("IC_1".to_owned()), "mine too".to_owned());
    assert_eq!(of_issue(vcx, &ws), Some(edits));
    assert_eq!(notice(vcx, &ws), None);
    assert_eq!(kept(vcx, &next), written, "kept while it is in the boxes");

    // Once dropped they are kept no more.
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            diff.cancel_pull_edit(window, cx);
            diff.edit_comment(None, false, window, cx).unwrap();
        });
        ws.update(cx, |ws, cx| {
            ws.cancel_issue_edit(cx);
            ws.edit_issue_comment(None, window, cx);
        });
    });
    assert_eq!(kept(vcx, &next), []);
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

/// The text of the code view in front, its status, and whether it has unsaved edits.
fn shown(vcx: &mut VisualTestContext, ws: &Entity<Workspace>) -> (String, String, bool) {
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let code = ws.read(cx).active_view().unwrap().code().unwrap().read(cx);
        let text = code.editor.read(cx).text().to_string();
        (text, code.status.clone(), code.modified(cx))
    })
}

/// Has the view in front show `path` with `text` typed in place of its own.
fn edit(vcx: &mut VisualTestContext, ws: &Entity<Workspace>, path: &str, text: &str) {
    vcx.update(|window, cx| {
        let code = ws.read(cx).active_view().unwrap().code().unwrap().clone();
        code.update(cx, |code, cx| {
            let to = detente_core::navigate::Location {
                path: path.into(),
                line: 0,
                column: 0,
            };
            code.navigate(to, window, cx);
            let editor = code.editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_value(text.to_owned(), window, cx)
            });
        })
    });
    vcx.run_until_parked();
}

/// [`kept`], once the view's check of its edits has run too.
fn edits(vcx: &mut VisualTestContext, path: &Path) -> Vec<Unsent> {
    kept(vcx, path);
    kept(vcx, path)
}

#[gpui::test]
fn edits_of_files_are_back_after_a_crash(first: &mut TestAppContext, second: &mut TestAppContext) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    repository(d);
    std::fs::write(d.join("b.rs"), "b\n").unwrap();
    std::fs::write(d.join("c.rs"), "c\n").unwrap();
    let repo = detente_core::git::Repo::discover(d).unwrap();
    let of = |path: &str, read: &str, text: &str| {
        Unsent::file(repo.root(), path.as_ref(), read, text).unwrap()
    };

    let (ws, vcx) = start(first, d, &file, &log);
    assert_eq!(edits(vcx, &file), [], "nothing is edited");
    edit(vcx, &ws, "c.rs", "c, edited\n");
    edit(vcx, &ws, "b.rs", "b, edited\n");
    edit(vcx, &ws, "a.rs", "a, edited\n");
    let left = [
        of("a.rs", "one\n2\n", "a, edited\n"),
        of("b.rs", "b\n", "b, edited\n"),
        of("c.rs", "c\n", "c, edited\n"),
    ];
    assert_eq!(edits(vcx, &file), left, "the shown one and those left");
    let on_disk = |path: &str| std::fs::read_to_string(d.join(path)).unwrap();
    assert_eq!(on_disk("a.rs"), "one\n2\n", "not in the repository");

    // One changed and one saved since, by other programs.
    let (_next, next, next_log) = state();
    std::fs::copy(&file, &next).unwrap();
    std::fs::write(d.join("b.rs"), "b, theirs\n").unwrap();
    std::fs::write(d.join("c.rs"), "c, edited\n").unwrap();
    let (ws, vcx) = start(second, d, &next, &next_log);
    let name = repo.root().file_name().unwrap().to_string_lossy();
    // `a.rs` is open, and says so itself.
    let said =
        format!("What you had not saved is kept for b.rs of {name}, and is back when you open it.");
    assert_eq!(notice(vcx, &ws), Some(said));
    let back = "your edits from before detente quit are back, not saved";
    assert_eq!(
        shown(vcx, &ws),
        ("a, edited\n".into(), back.into(), true),
        "opened on it"
    );
    vcx.executor().advance_clock(Duration::from_millis(600));
    vcx.run_until_parked();
    assert_eq!(unsent::load(&next).len(), 2, "written before the next look");
    assert_eq!(edits(vcx, &next).len(), 2, "kept until they are saved");
    vcx.update(|window, cx| {
        let code = ws.read(cx).active_view().unwrap().code().unwrap().clone();
        code.update(cx, |code, cx| code.save(window, cx));
    });
    assert_eq!(on_disk("a.rs"), "a, edited\n");
    assert_eq!(edits(vcx, &next), left[1..2]);

    // The change made to the other one is not written over at once.
    let open = |vcx: &mut VisualTestContext, path: &str| {
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.open(repo.clone(), None, path.into(), None, None, window, cx)
                    .unwrap();
            })
        });
    };
    open(vcx, "b.rs");
    let changed = format!("{back}; the file changed on disk since");
    let b = ("b, edited\n".to_owned(), changed, true);
    assert_eq!(shown(vcx, &ws), b);
    assert_eq!(edits(vcx, &next), left[1..2]);
    assert_eq!(shown(vcx, &ws), b, "said once");
    let save = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            let code = ws.read(cx).active_view().unwrap().code().unwrap().clone();
            code.update(cx, |code, cx| code.save(window, cx));
        });
        on_disk("b.rs")
    };
    assert_eq!(save(vcx), "b, theirs\n");
    assert_eq!(
        shown(vcx, &ws).1,
        "changed on disk; save again to overwrite it"
    );
    assert_eq!(save(vcx), "b, edited\n");
    assert_eq!(edits(vcx, &next), []);

    // A window closed takes its edits: it asked first.
    edit(vcx, &ws, "c.rs", "c, again\n");
    assert_eq!(edits(vcx, &next).len(), 1);
    let second = vcx.cx.clone();
    vcx.update(|window, _| window.remove_window());
    drop(ws);
    second.run_until_parked();
    second.executor().advance_clock(Duration::from_secs(1));
    second.run_until_parked();
    assert_eq!(unsent::load(&next), []);
}

#[gpui::test]
fn the_tab_of_a_deleted_file_is_back_with_the_edits_a_crash_left(cx: &mut TestAppContext) {
    use detente_core::recent::{Reopen, SavedNode, SavedTab, SavedTabs};
    let (state, file, _) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    repository(d);
    let repo = detente_core::git::Repo::discover(d).unwrap();
    let tab = |path: &str| SavedTab {
        what: Reopen::Code {
            root: repo.root().to_path_buf(),
            rev: None,
            path: path.into(),
            line: 0,
        },
        title: path.into(),
    };
    let saved = SavedTabs {
        root: repo.root().to_path_buf(),
        layout: SavedNode::Pane {
            tabs: vec![tab("gone.rs"), tab("edited.rs")],
            active: 1,
        },
        expanded: Vec::new(),
        focused: 0,
    };
    let tabs = state.path().join("tabs");
    detente_core::recent::save_tabs(&tabs, &saved).unwrap();
    let left = Unsent::file(repo.root(), "edited.rs".as_ref(), "was\n", "is\n").unwrap();
    unsent::save(&file, &[left]).unwrap();

    cx.update(detente_gui::init);
    cx.update(|cx| {
        detente_gui::unsent::init_at(file.clone(), None, cx);
        detente_gui::restore::init_at(tabs, cx);
        cx.set_global(Recent(None));
    });
    let opening = cx.update(|cx| detente_gui::start::open_window(repo, None, cx));
    cx.foreground_executor().block_test(opening).unwrap();
    cx.run_until_parked();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let (text, said, modified) = shown(vcx, &w.workspace);
    assert_eq!((text.as_str(), modified), ("is\n", true));
    assert_eq!(
        said,
        "your edits from before detente quit are back, not saved"
    );
    let tabs = vcx.update(|_, cx| {
        let ws = w.workspace.read(cx);
        let code = ws.active_view().unwrap().code().unwrap().read(cx);
        (ws.tabs().count(), code.gone())
    });
    assert_eq!(tabs, (1, true), "without the other one");
}

#[gpui::test]
fn edits_left_of_files_are_opened_or_discarded_from_the_notice(
    first: &mut TestAppContext,
    second: &mut TestAppContext,
) {
    let (_state, file, log) = state();
    let (dir, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    repository(dir.path());
    repository(other.path());
    let of = |dir: &Path, path: &str| {
        let repo = detente_core::git::Repo::discover(dir).unwrap();
        Unsent::file(repo.root(), path.as_ref(), "was\n", "is\n").unwrap()
    };
    let left = [of(dir.path(), "gone.rs"), of(other.path(), "a.rs")];
    unsent::save(&file, &left).unwrap();
    let (_next, next, next_log) = state();
    unsent::save(&next, &left).unwrap();

    let (ws, vcx) = start(first, dir.path(), &file, &log);
    click(vcx, "notice-kept");
    assert_eq!(notice(vcx, &ws), None);
    let mut texts = vcx.update(|_, cx| {
        let tabs = ws.read(cx).tabs();
        let codes = tabs.filter_map(|tab| tab.view.code());
        let text = |code: &Entity<detente_gui::code::CodeView>| {
            let code = code.read(cx);
            (code.editor.read(cx).text().to_string(), code.modified(cx))
        };
        codes.map(text).collect::<Vec<_>>()
    });
    texts.sort();
    let is = ("is\n".to_owned(), true);
    assert_eq!(texts, [is.clone(), is, ("one\n2\n".into(), false)]);
    assert_eq!(edits(vcx, &file).len(), 2, "kept until they are saved");

    let (ws, vcx) = start(second, dir.path(), &next, &next_log);
    click(vcx, "notice-drop-kept");
    let (title, detail) = vcx.pending_prompt().unwrap();
    assert_eq!(title, "Discard the edits kept?");
    assert!(detail.starts_with("Those of gone.rs of "), "{detail}");
    vcx.simulate_prompt_answer("Cancel");
    assert_eq!(edits(vcx, &next).len(), 2);
    click(vcx, "notice-drop-kept");
    vcx.simulate_prompt_answer("Discard");
    assert_eq!(edits(vcx, &next), []);
    assert_eq!(notice(vcx, &ws), None);
}

#[gpui::test]
fn what_is_not_saved_stays_kept_when_the_app_ends_without_asking(
    first: &mut TestAppContext,
    second: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    repository(dir.path());
    let (_state, file, log) = state();
    let (ws, vcx) = start(first, dir.path(), &file, &log);
    edit(vcx, &ws, "a.rs", "a, edited\n");
    assert_eq!(edits(vcx, &file).len(), 1);
    // As when the user logs out. Not by `vcx`, which this drops.
    first.quit();
    assert_eq!(unsent::load(&file).len(), 1);

    let (_state, file, log) = state();
    let (ws, vcx) = start(second, dir.path(), &file, &log);
    edit(vcx, &ws, "a.rs", "a, edited\n");
    assert_eq!(edits(vcx, &file).len(), 1);
    vcx.update(|_, cx| detente_gui::guard::quit(cx));
    vcx.run_until_parked();
    vcx.simulate_prompt_answer("Discard");
    vcx.run_until_parked();
    second.quit();
    assert_eq!(unsent::load(&file), [], "the user was asked");
}

/// GitHub, with a connection to it that can be cut.
#[derive(Default)]
struct Remote {
    connected: AtomicBool,
    /// Whether it refuses what it is sent.
    refuses: AtomicBool,
    /// Whether its answers to writes are lost, but for the one that starts a review.
    loses: AtomicBool,
    /// The text of a comment it fails at each time.
    fails: Mutex<Option<&'static str>>,
    /// Whether `a.rs` was changed since.
    changed: AtomicBool,
    /// Who is signed in.
    viewer: Mutex<&'static str>,
    /// Each write it took: the mutation's name and its variables.
    took: Mutex<Vec<(String, Value)>>,
    /// How many times it was asked for the pull request, which it does not give.
    asked: AtomicUsize,
}

impl Remote {
    fn client(self: &Arc<Self>) -> GitHub {
        let remote = self.clone();
        GitHub(Arc::new(move |_: &str| {
            let remote = remote.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                if !remote.connected.load(Ordering::Relaxed) {
                    return Err("could not reach GitHub: no route to host".into());
                }
                let (query, vars) = (body["query"].as_str().unwrap(), &body["variables"]);
                if query.contains("squashMergeAllowed") {
                    remote.asked.fetch_add(1, Ordering::Relaxed);
                    return Ok(json!({"errors": [{"message": "not faked"}]}));
                }
                if query.contains("{ viewer { login } }") {
                    let viewer = *remote.viewer.lock().unwrap();
                    return Ok(json!({"data": {"viewer": {"login": viewer}}}));
                }
                if !query.contains("mutation") {
                    let file = |oid: &str| json!({"oid": "c", "file": {"oid": oid}});
                    let now = match remote.changed.load(Ordering::Relaxed) {
                        true => file("2"),
                        false => file("1"),
                    };
                    let comments = |by: &str| -> Vec<Value> {
                        let took = remote.took.lock().unwrap();
                        (took.iter().filter(|(name, _)| name == by))
                            .map(|(_, vars)| {
                                json!({"id": "C_2", "body": vars["body"], "viewerDidAuthor": true,
                                    "createdAt": "2100-01-01T00:00:00Z"})
                            })
                            .collect()
                    };
                    let node = if query.contains("reviews(states: [PENDING], first: 1)") {
                        json!({"reviews": {"nodes": []}})
                    } else if query.contains("was: object") {
                        json!({"commits": {"nodes": [{"commit": now}]},
                            "repository": {"was": file("1")}})
                    } else if query.contains("on PullRequestReviewThread {") {
                        json!({"comments": {"nodes": comments("addPullRequestReviewThreadReply")}})
                    } else if query.contains("reviewThreads(last: 100)") {
                        let threads = (comments("addPullRequestReviewThread").into_iter())
                            .map(|first| json!({"path": "a.rs", "comments": {"nodes": [first]}}));
                        json!({"reviewThreads": {"nodes": threads.collect::<Vec<_>>()}})
                    } else if query.contains("comments(last: 50)") {
                        json!({"comments": {"nodes": comments("addComment")}})
                    } else {
                        return Ok(json!({"errors": [{"message": "not faked"}]}));
                    };
                    return Ok(json!({"data": {"node": node}}));
                }
                if remote.refuses.load(Ordering::Relaxed) {
                    return Ok(json!({"errors": [{"message": "it is locked"}]}));
                }
                if (remote.fails.lock().unwrap()).is_some_and(|text| vars["body"] == text) {
                    return Err("GitHub answered 502 Bad Gateway: oops".into());
                }
                let name = (query.split("(input").next().unwrap())
                    .rsplit([' ', '{'])
                    .next()
                    .unwrap();
                let threads = {
                    let mut took = remote.took.lock().unwrap();
                    took.push((name.to_owned(), vars.clone()));
                    let thread =
                        |(name, _): &&(String, Value)| *name == "addPullRequestReviewThread";
                    took.iter().filter(thread).count()
                };
                if remote.loses.load(Ordering::Relaxed) && name != "addPullRequestReview" {
                    return Err("GitHub did not answer: timeout: global".into());
                }
                let comment = json!({"__typename": "IssueComment", "id": "C_2",
                    "author": {"login": "me"}, "body": vars["body"],
                    "createdAt": "2026-12-22T00:00:00Z", "url": "u", "state": "PENDING",
                    "viewerCanUpdate": true, "viewerCanDelete": true, "reactionGroups": []});
                Ok(json!({"data": {
                    "addPullRequestReview": {"pullRequestReview": {"id": "R_1"}},
                    "addPullRequestReviewThread": {"thread": {
                        "id": format!("T_{}", threads + 1), "path": "a.rs",
                        "diffSide": "RIGHT", "line": 2, "startLine": null, "originalLine": 2,
                        "isResolved": false, "isOutdated": false,
                        "comments": {"nodes": [comment]}}},
                    "addPullRequestReviewThreadReply": {"comment": comment},
                    "addComment": {"commentEdge": {"node": comment}},
                }}))
            })))
        }))
    }

    fn set(&self, connected: bool, refuses: bool) {
        self.connected.store(connected, Ordering::Relaxed);
        self.refuses.store(refuses, Ordering::Relaxed);
    }

    /// The names of the writes it took.
    fn names(&self) -> Vec<String> {
        let took = self.took.lock().unwrap();
        took.iter().map(|(name, _)| name.clone()).collect()
    }

    /// The texts of the comments it took.
    fn bodies(&self) -> Vec<String> {
        let took = self.took.lock().unwrap();
        let body = |(_, vars): &(String, Value)| vars["body"].as_str().map(str::to_owned);
        took.iter().filter_map(body).collect()
    }
}

/// [`repository`], with its file listed in the pull request.
fn listed(d: &Path) -> (PullRequest, String) {
    let (mut pull, base) = repository(d);
    pull.files = vec![PullFile {
        path: "a.rs".into(),
        additions: 1,
        deletions: 1,
        viewed: Viewed::Unviewed,
    }];
    (pull, base)
}

fn wait(vcx: &mut VisualTestContext, seconds: u64) {
    vcx.run_until_parked();
    vcx.executor().advance_clock(Duration::from_secs(seconds));
    vcx.run_until_parked();
}

fn comment_on_line(vcx: &mut VisualTestContext, diff: &Entity<DiffView>, text: &str, review: bool) {
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            diff.show_file(Path::new("a.rs"), Some(2), window, cx)
                .unwrap();
            diff.open_draft(window, cx).unwrap();
            diff.set_draft_text(text, window, cx);
            diff.post_draft(review, window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
}

/// Comments on the pull request.
fn comment(vcx: &mut VisualTestContext, diff: &Entity<DiffView>, text: &str) {
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            diff.set_comment_text(text, window, cx);
            diff.post_comment(window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
}

/// The bodies of the comments the pull request shows, with their ids.
fn comments(vcx: &mut VisualTestContext, diff: &Entity<DiffView>) -> Vec<(String, String)> {
    vcx.update(|_, cx| {
        let pull = diff.read(cx).pull.as_ref().unwrap();
        let threads = pull.threads.iter().flat_map(|t| &t.comments);
        (threads.map(|c| (c.id.clone(), c.body.clone())))
            .chain(pull.timeline.iter().filter_map(|item| match &item.event {
                Event::Comment { id, body, .. } => Some((id.clone(), body.clone())),
                _ => None,
            }))
            .collect()
    })
}

fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
    let owned = |(a, b): &(&str, &str)| ((*a).to_owned(), (*b).to_owned());
    all.iter().map(owned).collect()
}

#[gpui::test]
fn what_is_written_without_a_connection_is_sent_once_there_is_one(
    first: &mut TestAppContext,
    second: &mut TestAppContext,
) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let pull = listed(d);
    let head = pull.0.head_oid.clone();
    let remote = Arc::new(Remote::default());
    let (ws, vcx) = start_with(first, d, &file, &log, remote.client());
    let diff = open_pull(&ws, vcx, d, pull.clone());

    comment_on_line(vcx, &diff, "why 2?", true);
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            assert_eq!(diff.draft_text(cx), "", "the box is done with");
            diff.open_reply(Some(0), window, cx).unwrap();
            diff.set_reply_text("becuase", window, cx);
            diff.send_reply(true, window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            assert_eq!(diff.pr.replying, None);
            diff.set_comment_text("hm", window, cx);
            diff.post_comment(window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        diff.update(cx, |diff, cx| {
            diff.set_viewed(Path::new("a.rs"), true, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    let written = pairs(&[
        ("C_1", "why"),
        ("not-sent-2", "becuase"),
        ("not-sent-1", "why 2?"),
        ("not-sent-3", "hm"),
    ]);
    assert_eq!(comments(vcx, &diff), written);
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            assert_eq!(diff.pr.sync_error, None);
            assert!(!diff.has_unsent(cx), "closing it loses nothing");
            assert_eq!(diff.viewed(Path::new("a.rs")), Some(Viewed::Viewed));
            let unsent = "GitHub does not have that comment yet";
            assert_eq!(diff.open_reply(Some(1), window, cx), Err(unsent.into()));
            assert_eq!(diff.set_resolved(1, true, cx), Err(unsent.into()));
            let react = diff.toggle_reaction("not-sent-1", "heart", cx);
            assert_eq!(react, Err(unsent.into()));
            let submit = diff.submit_review(ReviewEvent::Comment, window, cx);
            assert_eq!(
                submit.err().as_deref(),
                Some("comments of the review are not sent yet: send them first")
            );

            // Edited and deleted here, as one GitHub has.
            diff.edit_comment(Some("not-sent-2"), false, window, cx)
                .unwrap();
            diff.set_edit_text("because", window, cx);
            diff.save_edit(window, cx).unwrap();
            diff.delete_comment("not-sent-3", cx).unwrap();
        })
    });
    wait(vcx, 60);
    assert!(vcx.debug_bounds("waiting").is_some(), "the header says so");
    let written = pairs(&[
        ("C_1", "why"),
        ("not-sent-2", "because"),
        ("not-sent-1", "why 2?"),
    ]);
    assert_eq!(comments(vcx, &diff), written);
    assert_eq!(remote.names(), [""; 0]);

    // The next run shows and sends it, in the order it was written.
    let left = file.with_file_name("outbox.json");
    assert_eq!(
        outbox::said(&outbox::load(&left)),
        "2 comments and 1 viewed mark"
    );
    let (_next, next, next_log) = state();
    std::fs::copy(&left, next.with_file_name("outbox.json")).unwrap();
    let remote = Arc::new(Remote::default());
    let (ws, vcx) = start_with(second, d, &next, &next_log, remote.client());
    let diff = open_pull(&ws, vcx, d, pull);
    assert_eq!(comments(vcx, &diff), written);
    let viewed = vcx.update(|_, cx| diff.read(cx).viewed(Path::new("a.rs")));
    assert_eq!(viewed, Some(Viewed::Viewed));
    remote.set(true, false);
    wait(vcx, 15);
    assert_eq!(
        remote.names(),
        [
            "addPullRequestReview",
            "addPullRequestReviewThread",
            "addPullRequestReview",
            "addPullRequestReviewThreadReply",
            "markFileAsViewed",
        ],
        "the fake never has a review pending"
    );
    let commit = remote.took.lock().unwrap()[0].1["commit"].clone();
    assert_eq!(commit, head.as_str(), "of the version that was read");
    let sent = pairs(&[("C_1", "why"), ("C_2", "because"), ("C_2", "why 2?")]);
    assert_eq!(comments(vcx, &diff), sent);
    assert!(vcx.debug_bounds("waiting").is_none());
    wait(vcx, 60);
    assert_eq!(remote.names().len(), 5, "sent once");
    assert!(!next.with_file_name("outbox.json").exists());
}

#[gpui::test]
fn a_pull_request_stays_open_while_the_comment_to_close_it_with_waits(cx: &mut TestAppContext) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let pull = listed(d);
    let remote = Arc::new(Remote::default());
    let (ws, vcx) = start_with(cx, d, &file, &log, remote.client());
    let diff = open_pull(&ws, vcx, d, pull);
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            diff.show_conversation(true, window, cx);
            diff.set_comment_text("Not needed.", window, cx);
        })
    });
    // The second click confirms.
    for _ in 0..2 {
        vcx.run_until_parked();
        let button = vcx.debug_bounds("end-with-comment").unwrap();
        vcx.simulate_click(button.center(), gpui::Modifiers::none());
    }
    vcx.run_until_parked();
    let shown = comments(vcx, &diff);
    assert_eq!(shown[1..], pairs(&[("not-sent-1", "Not needed.")]));
    vcx.update(|_, cx| {
        let diff = diff.read(cx);
        assert_eq!(diff.pull.as_ref().unwrap().state, PullState::Open);
        let why = diff.pr.sync_error.as_deref();
        assert_eq!(why, Some("could not close: the comment is not sent yet"));
    });
}

#[gpui::test]
fn what_github_refuses_later_is_said_and_kept(cx: &mut TestAppContext) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let pull = listed(d);
    let remote = Arc::new(Remote::default());
    let (ws, vcx) = start_with(cx, d, &file, &log, remote.client());
    let diff = open_pull(&ws, vcx, d, pull.clone());
    comment_on_line(vcx, &diff, "why 2?", false);
    vcx.update(|_, cx| {
        diff.update(cx, |diff, cx| {
            diff.set_viewed(Path::new("a.rs"), true, cx).unwrap()
        })
    });
    vcx.run_until_parked();
    remote.set(true, true);
    wait(vcx, 15);
    // The mark goes back, the comment stays until it is sent again or deleted.
    let (viewed, error) = vcx.update(|_, cx| {
        let diff = diff.read(cx);
        (diff.viewed(Path::new("a.rs")), diff.pr.sync_error.clone())
    });
    assert_eq!(viewed, Some(Viewed::Unviewed));
    assert_eq!(
        error.as_deref(),
        Some("could not mark a.rs viewed: it is locked")
    );
    let refused = |vcx: &mut VisualTestContext| {
        wait(vcx, 1);
        let left: Vec<Waiting> = outbox::load(&file.with_file_name("outbox.json"));
        left.into_iter().map(|w| w.refused).collect::<Vec<_>>()
    };
    assert_eq!(refused(vcx), [Some("it is locked".to_owned())]);
    let tried = remote.names().len();
    remote.set(true, false);
    wait(vcx, 60);
    assert_eq!(remote.names().len(), tried, "not by itself");

    let button = vcx.debug_bounds("send-waiting").unwrap();
    vcx.simulate_click(button.center(), gpui::Modifiers::none());
    wait(vcx, 1);
    assert_eq!(refused(vcx), []);
    assert_eq!(
        remote.names(),
        [
            "addPullRequestReview",
            "addPullRequestReviewThread",
            "submitPullRequestReview"
        ]
    );
    let sent = pairs(&[("C_1", "why"), ("C_2", "why 2?")]);
    assert_eq!(comments(vcx, &diff), sent);

    // With the pull request closed, the window says it.
    remote.set(false, true);
    comment_on_line(vcx, &diff, "and?", false);
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            let tab = ws.tabs().find(|t| t.view.diff() == Some(&diff)).unwrap().id;
            ws.close(tab, window, cx).unwrap();
        })
    });
    drop(diff);
    remote.set(true, true);
    wait(vcx, 15);
    assert_eq!(
        notice(vcx, &ws).as_deref(),
        Some("could not send 1 comment on o/n#12: it is locked")
    );
}

#[gpui::test]
fn a_comment_whose_answer_was_lost_is_looked_for_before_it_is_sent_again(cx: &mut TestAppContext) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let pull = listed(d);
    let remote = Arc::new(Remote::default());
    let (ws, vcx) = start_with(cx, d, &file, &log, remote.client());
    let diff = open_pull(&ws, vcx, d, pull);
    comment(vcx, &diff, "hm");
    remote.set(true, false);
    remote.loses.store(true, Ordering::Relaxed);
    wait(vcx, 15);
    assert_eq!(remote.names(), ["addComment"]);
    wait(vcx, 1);
    let left = outbox::load(&file.with_file_name("outbox.json"));
    let unanswered: Vec<_> = left.iter().map(|w| (w.unanswered, &w.refused)).collect();
    assert_eq!(unanswered, [(true, &None)]);

    // Its text stays as sent until it is known whether GitHub has it.
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            diff.edit_comment(Some("not-sent-1"), true, window, cx)
                .unwrap();
            diff.set_edit_text("hmm", window, cx);
            let error = diff.save_edit(window, cx).unwrap_err();
            assert!(error.contains("may have the comment"), "{error}");
        })
    });
    remote.loses.store(false, Ordering::Relaxed);
    wait(vcx, 15);
    assert_eq!(remote.names(), ["addComment"], "posted once");
    vcx.update(|_, cx| {
        let diff = diff.read(cx);
        let editing = diff.pr.editing.as_ref();
        assert_eq!(editing.map(|(id, _)| id.as_str()), Some("C_2"));
        assert_eq!(diff.edit_text(cx), "hmm", "what was typed is kept");
    });
    wait(vcx, 1);
    assert!(!file.with_file_name("outbox.json").exists());

    // Another written meanwhile does not wait for that edit.
    remote.set(false, false);
    comment(vcx, &diff, "also");
    remote.set(true, false);
    wait(vcx, 15);
    assert_eq!(remote.bodies(), ["hm", "also"]);
}

#[gpui::test]
fn a_reply_whose_thread_is_gone_is_shown_edited_and_posted_as_a_comment(cx: &mut TestAppContext) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let pull = listed(d);
    let reply = Waiting {
        id: 5,
        repository: pull.0.repository.clone(),
        number: pull.0.number,
        pull: pull.0.id.clone(),
        head: None,
        at: "2026-12-22T00:00:00Z".into(),
        by: None,
        write: outbox::Write::Reply {
            thread: "T_gone".into(),
            body: "later".into(),
            in_review: false,
        },
        unanswered: false,
        refused: None,
    };
    outbox::save(&file.with_file_name("outbox.json"), &[reply]).unwrap();
    let remote = Arc::new(Remote::default());
    let (ws, vcx) = start_with(cx, d, &file, &log, remote.client());
    let diff = open_pull(&ws, vcx, d, pull);
    let said = comments(vcx, &diff);
    assert_eq!(said[1..], pairs(&[("not-sent-5", "later")]));
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_conversation(true, window, cx)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("unsent-not-sent-5").is_some(), "marked");

    // It is edited like any other that waits.
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            diff.edit_comment(Some("not-sent-5"), true, window, cx)
                .unwrap();
            diff.set_edit_text("later, edited", window, cx);
            diff.save_edit(window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    assert_eq!(
        comments(vcx, &diff)[1..],
        pairs(&[("not-sent-5", "later, edited")])
    );

    // GitHub would refuse a reply to a thread that is gone: posted on the pull request, it is not.
    remote.set(true, false);
    click(vcx, "post-reply-0");
    wait(vcx, 15);
    assert_eq!(remote.names(), ["addComment"]);
    assert_eq!(remote.bodies(), ["later, edited"]);
}

#[gpui::test]
fn what_someone_else_wrote_is_not_sent_as_who_is_signed_in(cx: &mut TestAppContext) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (mut pull, base) = listed(d);
    let hers = Waiting {
        id: 5,
        repository: pull.repository.clone(),
        number: pull.number,
        pull: pull.id.clone(),
        head: None,
        at: "2026-12-22T00:00:00Z".into(),
        by: Some("ann".into()),
        write: outbox::Write::Comment {
            body: "hers".into(),
        },
        unanswered: false,
        refused: None,
    };
    outbox::save(&file.with_file_name("outbox.json"), &[hers]).unwrap();
    let remote = Arc::new(Remote::default());
    *remote.viewer.lock().unwrap() = "me";
    let (ws, vcx) = start_with(cx, d, &file, &log, remote.client());
    pull.viewer = Some(detente_core::github::Person {
        id: "U_me".into(),
        login: "me".into(),
    });
    let diff = open_pull(&ws, vcx, d, (pull, base));
    let said = |vcx: &mut VisualTestContext| {
        let by = vcx.update(|_, cx| {
            let pull = diff.read(cx).pull.clone().unwrap();
            let actors = pull.timeline.into_iter().filter_map(|item| item.actor);
            actors.collect::<Vec<_>>()
        });
        (by, vcx.debug_bounds("send-waiting").is_some())
    };
    assert_eq!(said(vcx), (vec!["ann".to_owned()], true));
    comment(vcx, &diff, "mine");
    remote.set(true, false);
    wait(vcx, 15);
    assert_eq!(remote.bodies(), ["mine"]);
    let left = |vcx: &mut VisualTestContext| {
        wait(vcx, 1);
        let left = outbox::load(&file.with_file_name("outbox.json"));
        left.into_iter()
            .map(|w| (w.by, w.refused))
            .collect::<Vec<_>>()
    };
    assert_eq!(left(vcx), [(Some("ann".into()), None)]);

    // Another of one's own does not wait for that to be looked at again.
    remote.set(false, false);
    comment(vcx, &diff, "more");
    assert_eq!(left(vcx)[1], (Some("me".into()), None));
    remote.set(true, false);
    wait(vcx, 15);
    assert_eq!(remote.bodies(), ["mine", "more"]);

    // Who wrote it is signed in again.
    *remote.viewer.lock().unwrap() = "Ann";
    click(vcx, "send-waiting");
    assert_eq!(remote.bodies(), ["mine", "more", "hers"]);
    assert_eq!(left(vcx), []);
}

/// Writes `text` in the reply box of the thread and sends it.
fn send_reply(vcx: &mut VisualTestContext, diff: &Entity<DiffView>, text: &str) {
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            diff.open_reply(Some(0), window, cx).unwrap();
            diff.set_reply_text(text, window, cx);
            diff.send_reply(false, window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
}

#[gpui::test]
fn what_github_has_though_its_answer_was_lost_counts_as_sent(cx: &mut TestAppContext) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let pull = listed(d);
    let remote = Arc::new(Remote::default());
    let (ws, vcx) = start_with(cx, d, &file, &log, remote.client());
    let diff = open_pull(&ws, vcx, d, pull);
    remote.set(true, false);
    remote.loses.store(true, Ordering::Relaxed);
    // It is read again to show it, which fails here.
    let read_again = |vcx: &mut VisualTestContext, asked: usize| {
        let error = vcx.update(|_, cx| diff.read(cx).pr.sync_error.clone());
        let error = error.unwrap_or_default();
        assert!(error.starts_with("could not refresh: "), "{error}");
        assert!(remote.asked.load(Ordering::Relaxed) > asked);
    };
    let asked = || remote.asked.load(Ordering::Relaxed);

    let before = asked();
    comment(vcx, &diff, "hm");
    assert_eq!(vcx.update(|_, cx| diff.read(cx).comment_text(cx)), "");
    read_again(vcx, before);

    let before = asked();
    send_reply(vcx, &diff, "because");
    assert_eq!(vcx.update(|_, cx| diff.read(cx).pr.replying), None);
    read_again(vcx, before);

    let before = asked();
    comment_on_line(vcx, &diff, "why 2?", true);
    assert_eq!(vcx.update(|_, cx| diff.read(cx).drafting.clone()), None);
    read_again(vcx, before);
    assert_eq!(remote.bodies(), ["hm", "because", "why 2?"]);
}

#[gpui::test]
fn what_github_may_have_is_said_and_the_pull_request_read_again(cx: &mut TestAppContext) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let pull = listed(d);
    let remote = Arc::new(Remote::default());
    let (ws, vcx) = start_with(cx, d, &file, &log, remote.client());
    let diff = open_pull(&ws, vcx, d, pull);
    remote.set(true, false);
    *remote.fails.lock().unwrap() = Some("hm");
    // What the header says once `send` was done, which has the pull request read again.
    let said = |vcx: &mut VisualTestContext, send: &dyn Fn(&mut VisualTestContext)| {
        let asked = remote.asked.load(Ordering::Relaxed);
        send(vcx);
        assert!(remote.asked.load(Ordering::Relaxed) > asked, "read again");
        vcx.update(|_, cx| diff.read(cx).pr.sync_error.clone())
            .unwrap()
    };
    let look = "look before you send it again: GitHub answered 502 Bad Gateway: oops";

    let error = said(vcx, &|vcx| comment(vcx, &diff, "hm"));
    assert_eq!(error, format!("the comment may have been posted, {look}"));
    assert_eq!(vcx.update(|_, cx| diff.read(cx).comment_text(cx)), "hm");

    // The boxes stay open with their text.
    let error = said(vcx, &|vcx| send_reply(vcx, &diff, "hm"));
    assert_eq!(error, format!("the reply may have been posted, {look}"));
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            assert_eq!(diff.reply_text(cx), "hm");
            assert_eq!(diff.pr.replying, Some(0));
            diff.open_reply(None, window, cx).unwrap();
        })
    });
    let error = said(vcx, &|vcx| comment_on_line(vcx, &diff, "hm", true));
    assert_eq!(error, format!("the comment may have been posted, {look}"));
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            assert_eq!(diff.draft_text(cx), "hm");
            assert!(diff.drafting.is_some());
            diff.close_draft(window, cx);
        })
    });

    // Of several, only those that may be there.
    let error = said(vcx, &|vcx| {
        let new = |line: u64, body: &str| NewThread {
            path: "a.rs".into(),
            side: Side::Right,
            line: Some(line),
            start_line: None,
            start_side: None,
            body: body.into(),
        };
        vcx.update(|window, cx| {
            diff.update(cx, |diff, cx| {
                diff.add_to_review(vec![new(1, "hm"), new(2, "ok")], window, cx)
                    .unwrap()
                    .detach();
            })
        });
        vcx.run_until_parked();
    });
    assert_eq!(
        error,
        format!("the comment on a.rs:1 may have been added, {look}")
    );

    remote.loses.store(true, Ordering::Relaxed);
    let error = said(vcx, &|vcx| {
        vcx.update(|window, cx| {
            diff.update(cx, |diff, cx| {
                diff.submit_review(ReviewEvent::Approve, window, cx)
                    .unwrap()
                    .detach();
            })
        });
        vcx.run_until_parked();
    });
    let lost = "GitHub did not answer: timeout: global";
    assert_eq!(
        error,
        format!("the review may have been submitted, look before you send it again: {lost}")
    );
}

#[gpui::test]
fn a_comment_github_fails_at_does_not_hold_back_the_others(cx: &mut TestAppContext) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let pull = listed(d);
    let remote = Arc::new(Remote::default());
    let (ws, vcx) = start_with(cx, d, &file, &log, remote.client());
    let diff = open_pull(&ws, vcx, d, pull);
    for text in ["one", "two", "three"] {
        comment(vcx, &diff, text);
    }
    *remote.fails.lock().unwrap() = Some("one");
    remote.set(true, false);
    // All of GitHub may be failing: no other is tried right after.
    wait(vcx, 15);
    assert_eq!(remote.bodies(), [""; 0]);
    wait(vcx, 1);
    let left = outbox::load(&file.with_file_name("outbox.json"));
    let unanswered: Vec<_> = left.iter().map(|w| w.unanswered).collect();
    assert_eq!(unanswered, [true, false, false]);
    wait(vcx, 15);
    assert_eq!(remote.bodies(), ["two", "three"]);
    *remote.fails.lock().unwrap() = None;
    wait(vcx, 15);
    assert_eq!(remote.bodies(), ["two", "three", "one"]);
}

#[gpui::test]
fn a_reply_box_stays_on_its_thread_while_others_come_and_go(cx: &mut TestAppContext) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let pull = listed(d);
    let remote = Arc::new(Remote::default());
    let (ws, vcx) = start_with(cx, d, &file, &log, remote.client());
    let diff = open_pull(&ws, vcx, d, pull);
    let threads = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let threads = &diff.read(cx).pull.as_ref().unwrap().threads;
            threads.iter().map(|t| t.id.clone()).collect::<Vec<_>>()
        })
    };
    let reply = |vcx: &mut VisualTestContext, to: usize, text: &str| {
        vcx.update(|window, cx| {
            diff.update(cx, |diff, cx| {
                diff.open_reply(Some(to), window, cx).unwrap();
                diff.set_reply_text(text, window, cx);
            })
        })
    };
    let replying = |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).pr.replying);

    comment_on_line(vcx, &diff, "why 2?", false);
    remote.set(true, false);
    comment_on_line(vcx, &diff, "or 3?", false);
    assert_eq!(threads(vcx), ["T_1", "not-sent-1", "T_2"]);
    reply(vcx, 2, "2");
    wait(vcx, 15);
    assert_eq!(threads(vcx), ["T_1", "T_2", "T_3"]);
    assert_eq!(replying(vcx), Some(1));

    // It closes once its reply is sent, also when one before it went meanwhile.
    remote.set(false, false);
    comment_on_line(vcx, &diff, "or 4?", false);
    remote.set(true, false);
    comment_on_line(vcx, &diff, "or 5?", false);
    assert_eq!(threads(vcx), ["T_1", "T_2", "T_3", "not-sent-2", "T_4"]);
    reply(vcx, 4, "no");
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            diff.send_reply(false, window, cx).unwrap();
            diff.delete_comment("not-sent-2", cx).unwrap();
        })
    });
    vcx.run_until_parked();
    assert_eq!(threads(vcx), ["T_1", "T_2", "T_3", "T_4"]);
    assert_eq!(replying(vcx), None);
}

#[gpui::test]
fn a_file_changed_since_it_was_viewed_is_not_marked(cx: &mut TestAppContext) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let pull = listed(d);
    let remote = Arc::new(Remote::default());
    let (ws, vcx) = start_with(cx, d, &file, &log, remote.client());
    let diff = open_pull(&ws, vcx, d, pull);
    let view = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            diff.update(cx, |diff, cx| {
                diff.set_viewed(Path::new("a.rs"), true, cx).unwrap();
            })
        })
    };
    view(vcx);
    vcx.run_until_parked();
    remote.changed.store(true, Ordering::Relaxed);
    remote.set(true, false);
    wait(vcx, 15);
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let diff = diff.read(cx);
            (diff.viewed(Path::new("a.rs")), diff.pr.sync_error.clone())
        })
    };
    let why = "could not mark a.rs viewed: it changed since";
    assert_eq!(shown(vcx), (Some(Viewed::Unviewed), Some(why.into())));
    assert_eq!(remote.names(), [""; 0]);

    // A mark whose answer was lost is made again.
    remote.changed.store(false, Ordering::Relaxed);
    remote.loses.store(true, Ordering::Relaxed);
    view(vcx);
    vcx.run_until_parked();
    assert_eq!(shown(vcx), (Some(Viewed::Viewed), None));
    remote.loses.store(false, Ordering::Relaxed);
    wait(vcx, 15);
    assert_eq!(remote.names(), ["markFileAsViewed"; 2]);
    wait(vcx, 1);
    assert!(!file.with_file_name("outbox.json").exists());
}

#[gpui::test]
fn a_discarded_review_takes_its_comments_not_sent_along(cx: &mut TestAppContext) {
    let (_state, file, log) = state();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (mut pull, base) = listed(d);
    pull.pending_review = Some("R_1".into());
    let left = file.with_file_name("outbox.json");
    let elsewhere = Waiting {
        id: 1,
        repository: pull.repository.clone(),
        number: 13,
        pull: "PR_13".into(),
        head: None,
        at: "2026-12-22T00:00:00Z".into(),
        by: None,
        write: outbox::Write::Comment { body: "x".into() },
        unanswered: false,
        refused: Some("no".into()),
    };
    outbox::save(&left, std::slice::from_ref(&elsewhere)).unwrap();
    let remote = Arc::new(Remote::default());
    let (ws, vcx) = start_with(cx, d, &file, &log, remote.client());
    let diff = open_pull(&ws, vcx, d, (pull, base));
    comment_on_line(vcx, &diff, "why 2?", true);
    remote.set(true, true);
    wait(vcx, 15);
    let refused = |vcx: &mut VisualTestContext| {
        wait(vcx, 1);
        let left = outbox::load(&left).into_iter();
        left.map(|w| (w.number, w.refused.unwrap_or_default()))
            .collect::<Vec<_>>()
    };
    let both = [(13, "no".to_owned()), (12, "it is locked".to_owned())];
    assert_eq!(refused(vcx), both);

    // Send now is for the pull request shown.
    let button = vcx.debug_bounds("send-waiting").unwrap();
    vcx.simulate_click(button.center(), gpui::Modifiers::none());
    assert_eq!(refused(vcx), both, "the other was not tried");

    remote.set(true, false);
    vcx.update(|window, cx| diff.update(cx, |diff, cx| diff.discard_review(window, cx)))
        .unwrap();
    assert_eq!(refused(vcx), both[..1]);
    assert_eq!(comments(vcx, &diff), pairs(&[("C_1", "why")]));
}
