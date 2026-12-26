//! Notifications of what others did on GitHub (WORKSP-7).

use std::path::Path;
use std::process::Command as Process;
use std::sync::{Arc, Mutex};

use detente_core::command::{Command, Request, Target};
use detente_core::github::Client;
use detente_core::settings::Settings;
use detente_gui::diff::GitHub;
use detente_gui::instance::{self, Instance};
use gpui::{SystemNotificationResponse, TestAppContext, VisualTestContext};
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

/// Pull request `number` as the search for what is new gives it, with `more`.
fn found(number: u64, more: Value) -> Value {
    let mut found = json!({"number": number, "title": format!("T{number}"),
        "author": {"login": "ann"}, "repository": {"name": "n", "owner": {"login": "o"}}});
    for (name, value) in more.as_object().unwrap() {
        found[name] = value.clone();
    }
    found
}

/// A thread of the user's that `bob` replied in `replies` times, at a time still to come.
fn thread(replies: usize) -> Value {
    let reply = |i: usize| {
        json!({"id": format!("C{i}"), "viewerDidAuthor": false, "state": "SUBMITTED",
            "createdAt": "2999-01-01T00:00:00Z", "author": {"login": "bob"},
            "bodyText": format!("\nreply {i}\nmore")})
    };
    json!({"nodes": [{"id": "T_1", "first": {"nodes": [{"viewerDidAuthor": true}]},
        "comments": {"nodes": (0..replies).map(reply).collect::<Vec<_>>()}}]})
}

#[gpui::test]
fn what_others_did_is_notified_and_opens_at_its_thread(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    cx.update(|cx| cx.set_global(detente_gui::pulls::Recent(None)));
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let lines = |edit: &str| {
        let lines = (1..=40).map(|i| match i {
            2 | 38 => format!("{edit}{i}\n"),
            _ => format!("line{i}\n"),
        });
        lines.collect::<String>()
    };
    git(d, &["init", "-q", "-b", "main"]);
    for name in ["a.rs", "b.rs"] {
        std::fs::write(d.join(name), lines("old")).unwrap();
    }
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let base = git(d, &["rev-parse", "HEAD"]);
    for name in ["a.rs", "b.rs"] {
        std::fs::write(d.join(name), lines("new")).unwrap();
    }
    git(d, &["commit", "-qam", "fix"]);
    let head = git(d, &["rev-parse", "HEAD"]);
    git(
        d,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );

    // What is new, or why it cannot be read; anything else read is the pull request.
    let news: Arc<Mutex<Result<Value, String>>> = Arc::new(Mutex::new(Ok(json!({}))));
    let since = Arc::new(Mutex::new(Vec::new()));
    let (said, asked) = (news.clone(), since.clone());
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |host: &str| {
            assert_eq!(host, "github.com");
            let (said, asked) = (said.clone(), asked.clone());
            let (base, head) = (base.clone(), head.clone());
            Ok(Client::new(Box::new(move |body: Value| {
                if let Some(search) = body["variables"]["in"].as_str() {
                    asked.lock().unwrap().push(search.to_owned());
                    let said = said.lock().unwrap().clone();
                    return said.map(|data| json!({ "data": data }));
                }
                let end = json!({"hasNextPage": false});
                let comment = json!({"id": "C0", "author": {"login": "bob"}, "body": "reply",
                    "createdAt": "2026-12-01T00:00:00Z", "url": "u"});
                Ok(json!({"data": {"repository": {"pullRequest": {
                    "id": "PR_12", "number": 12, "title": "T12", "body": "", "url": "u",
                    "state": "OPEN", "isDraft": false, "author": {"login": "ann"},
                    "baseRefName": "main", "headRefName": "fix", "updatedAt": "t",
                    "baseRefOid": base, "headRefOid": head, "additions": 4, "deletions": 4,
                    "files": {"pageInfo": end, "nodes": []},
                    "reviewThreads": {"pageInfo": end, "nodes": [{
                        "id": "T_1", "isResolved": false, "isOutdated": false, "path": "b.rs",
                        "line": 38, "originalLine": 38, "startLine": null,
                        "diffSide": "RIGHT", "startDiffSide": null, "subjectType": "LINE",
                        "comments": {"pageInfo": end, "nodes": [comment]}}]},
                }}}}))
            })))
        })))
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
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();

    // What a look, with `data` to find, notifies of, as TAG, TITLE, BODY.
    let look = |vcx: &mut VisualTestContext, data: Result<Value, String>| {
        *news.lock().unwrap() = data;
        let before = vcx.cx.shown_system_notifications().len();
        let looking = vcx.update(|_, cx| {
            cx.spawn(async move |cx| {
                detente_gui::news::look(cx).await;
            })
        });
        looking.detach();
        vcx.run_until_parked();
        let shown = vcx.cx.shown_system_notifications();
        (shown[before..].iter())
            .map(|n| [&n.tag, &n.title, &n.body].map(|text| text.to_string()))
            .collect::<Vec<_>>()
    };
    let at = "2999-01-01T00:00:00Z";
    let review = |id: usize, state: &str, text: &str, comments: usize| {
        json!({"id": format!("R{id}"), "state": state, "viewerDidAuthor": false,
            "submittedAt": at, "author": {"login": "cy"}, "bodyText": text,
            "url": format!("https://github.com/o/n/pull/5#pullrequestreview-{id}"),
            "comments": {"totalCount": comments, "nodes": [{"replyTo": null}]}})
    };
    let reviews = json!({"nodes": [review(1, "APPROVED", "Nice\nand small", 0),
        review(2, "COMMENTED", "", 2)]});
    let comments = json!({"nodes": [{"id": "I1", "viewerDidAuthor": false, "createdAt": at,
        "author": {"__typename": "User", "login": "bob"}, "bodyText": "hi @me",
        "url": "https://github.com/o/n/pull/5#issuecomment-3"}]});
    let replied = |replies| found(12, json!({"reviewThreads": thread(replies)}));
    let first = json!({"asking": {"nodes": [found(3, json!({}))]}});
    assert!(look(vcx, Ok(first)).is_empty(), "there when first read");
    assert!(look(vcx, Err("offline".into())).is_empty());
    let more = json!({
        "asking": {"nodes": [found(3, json!({})), found(4, json!({}))]},
        "in": {"nodes": [
            replied(1),
            found(5, json!({"viewerDidAuthor": true, "reviews": reviews, "comments": comments})),
        ]},
        "viewer": {"login": "me"},
    });
    let told = look(vcx, Ok(more.clone()));
    let expected = [
        [
            "news:github.com/o/n#4",
            "detente: your review is asked for",
            "#4 T4 (o/n) by ann",
        ],
        [
            "news:github.com/o/n#12@T_1",
            "detente: bob replied",
            "reply 0\n#12 T12 (o/n)",
        ],
        [
            "news:github.com/o/n#5@issuecomment-3",
            "detente: bob mentioned you",
            "hi @me\n#5 T5 (o/n)",
        ],
        [
            "news:github.com/o/n#5@pullrequestreview-1",
            "detente: cy approved",
            "Nice\n#5 T5 (o/n)",
        ],
        [
            "news:github.com/o/n#5@pullrequestreview-2",
            "detente: cy reviewed",
            "2 comments\n#5 T5 (o/n)",
        ],
    ];
    assert_eq!(told, expected);
    assert!(look(vcx, Ok(more)).is_empty(), "told once");
    assert_eq!(since.lock().unwrap().len(), 4);

    // Clicking the reply opens its pull request, at the thread once it is read.
    let click = |vcx: &mut VisualTestContext| {
        vcx.cx
            .simulate_system_notification_response(SystemNotificationResponse {
                tag: expected[1][0].into(),
                action_id: None,
            });
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let ws = w.workspace.read(cx);
            let diff = ws.active_view().unwrap().diff().expect("the diff").read(cx);
            let pull = diff.pull.as_ref().unwrap();
            let rows = diff.threads()[0].1.clone().expect("on a line");
            assert_eq!(diff.selected_rows().start, rows.start);
            (
                pull.number,
                diff.path().display().to_string(),
                ws.tabs().count(),
            )
        })
    };
    assert_eq!(click(vcx), (12, "b.rs".into(), 2));

    // Not of the pull request in front, while its window is active.
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    let reply = |replies| Ok(json!({"in": {"nodes": [replied(replies)]}}));
    assert!(look(vcx, reply(2)).is_empty());
    vcx.deactivate_window();
    assert_eq!(look(vcx, reply(3)).len(), 1);
    // One in a tab already goes to the thread again.
    let to_top = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            let ws = w.workspace.read(cx);
            let diff = ws.active_view().unwrap().diff().unwrap().clone();
            diff.update(cx, |d, cx| d.show_file(Path::new("a.rs"), None, window, cx))
        })
    };
    to_top(vcx).unwrap();
    assert_eq!(click(vcx), (12, "b.rs".into(), 2));

    // Turned off it does not ask, and on again it starts over.
    let turn = |vcx: &mut VisualTestContext, on: bool| {
        let settings = Settings::parse(&format!("[notify]\nreviews = {on}")).unwrap();
        vcx.update(|_, cx| detente_gui::settings::set(settings, cx));
    };
    let asked = since.lock().unwrap().len();
    turn(vcx, false);
    assert!(look(vcx, reply(4)).is_empty());
    assert_eq!(since.lock().unwrap().len(), asked);
    turn(vcx, true);
    assert!(look(vcx, reply(5)).is_empty());
    assert_eq!(since.lock().unwrap().len(), asked + 1);
}
