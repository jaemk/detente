//! What an issue and a pull request have besides what is said on them (REVIEW-15): milestones,
//! links, notifications, locking, hiding comments, reverting, restoring a branch, and merge
//! queues, in gpui's headless test platform.

use std::path::Path;
use std::process::Command as Std;
use std::sync::{Arc, Mutex};

use detente_core::command::{Command, Outcome, Request, Target};
use detente_core::github::{
    Client, Event, Hiding, PullRequest, PullState, Repository, Subscription, TimelineItem,
};
use detente_gui::diff::{DiffView, GitHub, PullAction};
use detente_gui::instance::Instance;
use detente_gui::start::RecentFolders;
use detente_gui::workspace::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext};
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
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// What GitHub answers about the pull request or issue shown, and what it was sent.
#[derive(Default)]
struct Hub {
    /// `issueOrPullRequest`; null fails the read.
    about: Mutex<Value>,
    /// The comments of issue 7.
    comments: Mutex<Vec<Value>>,
    sent: Mutex<Vec<(String, Value)>>,
    refuses: Mutex<bool>,
}

impl Hub {
    /// The mutations sent since the last call, each by name with its variables.
    fn sent(&self) -> Vec<(String, Value)> {
        std::mem::take(&mut *self.sent.lock().unwrap())
    }

    fn answer(&self, body: &Value) -> Result<Value, String> {
        let query = body["query"].as_str().unwrap_or_default();
        let data = if query.starts_with("mutation") {
            if *self.refuses.lock().unwrap() {
                return Err("not allowed".into());
            }
            let name = query.split(") {").nth(1).unwrap_or_default().trim();
            let name = name.split('(').next().unwrap_or_default().to_owned();
            let sent = (name, body["variables"].clone());
            self.sent.lock().unwrap().push(sent);
            json!({"revertPullRequest": {"revertPullRequest": {"number": 13}}})
        } else if query.contains("issueOrPullRequest(number: $number) { __typename }") {
            // Asked of a link: 7 is an issue, whatever is shown.
            let kind = match body["variables"]["number"].as_u64() {
                Some(7) => "Issue",
                _ => "PullRequest",
            };
            json!({"repository": {"issueOrPullRequest": {"__typename": kind}}})
        } else if query.contains("issueOrPullRequest") {
            json!({"repository": {"id": "R_1", "viewerPermission": "WRITE",
                "issueOrPullRequest": *self.about.lock().unwrap()}})
        } else if query.contains("milestones(") {
            json!({"repository": {"milestones": {"nodes": [
                {"id": "MI_1", "number": 1, "title": "1.0"},
                {"id": "MI_2", "number": 2, "title": "2.0"}]}}})
        } else if query.contains("issue(number") {
            json!({"repository": {"issue": {"id": "I_7", "number": 7, "title": "Crash",
                "body": "It does.", "url": "https://github.com/o/n/issues/7", "state": "OPEN",
                "createdAt": "2026-12-01T00:00:00Z", "author": {"login": "ann"},
                "comments": {"pageInfo": {"hasNextPage": false},
                    "nodes": *self.comments.lock().unwrap()}}}})
        } else {
            return Err("not read".into());
        };
        Ok(json!({ "data": data }))
    }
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

/// A clone of `o/n` with branch `fix`, and a GitHub that answers as `hub` says.
fn clone(cx: &mut TestAppContext, hub: &Arc<Hub>) -> (tempfile::TempDir, String, String) {
    let hub = hub.clone();
    cx.update(|cx| {
        detente_gui::init(cx);
        cx.set_global(RecentFolders {
            file: None,
            folders: Vec::new(),
        });
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let hub = hub.clone();
            Ok(Client::new(Box::new(move |body| hub.answer(&body))))
        })));
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let base = git(d, &["rev-parse", "HEAD"]);
    std::fs::write(d.join("a.rs"), "two\n").unwrap();
    git(d, &["commit", "-qam", "two"]);
    let head = git(d, &["rev-parse", "HEAD"]);
    let url = "https://github.com/o/n.git";
    git(d, &["remote", "add", "origin", url]);
    (dir, base, head)
}

fn front(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    let window = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(window.handle, cx).into_mut();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    (window.workspace, vcx)
}

fn click(vcx: &mut VisualTestContext, name: &'static str) {
    let at = vcx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("no {name}"));
    vcx.simulate_click(at.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
}

/// Pull request 12 of `o/n`, shown with its conversation open.
fn show<'a>(
    cx: &'a mut TestAppContext,
    hub: &Arc<Hub>,
    state: PullState,
) -> (
    tempfile::TempDir,
    String,
    Entity<DiffView>,
    &'a mut VisualTestContext,
) {
    let (dir, base, head) = clone(cx, hub);
    let mut pull = PullRequest::unread(Repository::new("o", "n"), 12);
    pull.id = "PR_12".into();
    pull.title = "Fix".into();
    pull.body = "Fixes it.".into();
    pull.url = "https://github.com/o/n/pull/12".into();
    pull.state = state;
    pull.base_ref = "main".into();
    pull.head_ref = "fix".into();
    pull.base_oid = base.clone();
    pull.head_oid = head.clone();
    pull.timeline = vec![TimelineItem {
        at: "2026-12-01T00:00:00Z".into(),
        actor: Some("bo".into()),
        event: Event::Comment {
            id: "C_1".into(),
            body: "First!".into(),
            url: String::new(),
            can_edit: false,
            can_delete: false,
            hiding: Hiding {
                hidden: None,
                allowed: true,
            },
            reactions: Vec::new(),
        },
    }];
    let open = Command::OpenPr {
        repo: dir.path().to_path_buf(),
        pull: Box::new(pull),
        base,
        pane: None,
    };
    run(cx, open).unwrap();
    let (ws, vcx) = front(cx);
    let diff = vcx.update(|_, cx| ws.read(cx).diff(1).unwrap().clone());
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            d.pr.conversation = true;
            cx.notify();
        })
    });
    vcx.run_until_parked();
    (dir, head, diff, vcx)
}

fn act(vcx: &mut VisualTestContext, diff: &Entity<DiffView>, action: PullAction) -> Option<String> {
    let done = vcx.update(|window, cx| diff.update(cx, |d, cx| d.pull_action(action, window, cx)));
    vcx.run_until_parked();
    done.err()
}

fn actions(vcx: &mut VisualTestContext, diff: &Entity<DiffView>) {
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.show_actions(true, cx)));
    vcx.run_until_parked();
}

fn sync_error(vcx: &mut VisualTestContext, diff: &Entity<DiffView>) -> Option<String> {
    vcx.update(|_, cx| diff.read(cx).pr.sync_error.clone())
}

#[gpui::test]
fn a_merged_pull_request_is_reverted_and_its_branch_restored(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    let (_dir, head, diff, vcx) = show(cx, &hub, PullState::Merged);

    // What could not be read says so, with a button to try again.
    assert!(vcx.debug_bounds("about-error").is_some());
    actions(vcx, &diff);
    assert!(vcx.debug_bounds("revert").is_none(), "not known yet");
    let refused = act(vcx, &diff, PullAction::Revert);
    assert_eq!(refused.as_deref(), Some("the pull request is merged"));
    *hub.about.lock().unwrap() = json!({"__typename": "PullRequest", "id": "PR_12",
        "pullState": "MERGED", "headRefName": "fix", "headRefOid": head, "headRef": null,
        "isCrossRepository": false});
    click(vcx, "about-again");
    assert!(vcx.debug_bounds("about-error").is_none());

    *hub.refuses.lock().unwrap() = true;
    click(vcx, "restore-branch");
    let error = "could not restore the branch: not allowed";
    assert_eq!(sync_error(vcx, &diff).as_deref(), Some(error));
    *hub.refuses.lock().unwrap() = false;
    click(vcx, "restore-branch");
    let restored = json!({"repository": "R_1", "name": "refs/heads/fix", "oid": head});
    assert_eq!(hub.sent(), [("createRef".to_owned(), restored)]);

    // Reverting asks first, then opens the pull request GitHub made.
    actions(vcx, &diff);
    click(vcx, "revert");
    assert_eq!(hub.sent(), []);
    click(vcx, "confirm-revert");
    let reverted = ("revertPullRequest".to_owned(), json!({"pull": "PR_12"}));
    assert_eq!(hub.sent(), [reverted]);
    let opened = vcx.update(|_, cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        let diff = window.workspace.read(cx).diff(2).cloned();
        diff.and_then(|diff| Some(diff.read(cx).pull.as_ref()?.number))
    });
    assert_eq!(opened, Some(13));
}

#[gpui::test]
fn a_pull_request_is_put_in_the_merge_queue_and_taken_out(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    let about = |queued: bool| {
        json!({"__typename": "PullRequest", "id": "PR_12", "pullState": "OPEN",
            "isMergeQueueEnabled": true, "isInMergeQueue": queued,
            "mergeQueueEntry": if queued { json!({"position": 3}) } else { Value::Null }})
    };
    *hub.about.lock().unwrap() = about(false);
    let (_dir, head, diff, vcx) = show(cx, &hub, PullState::Open);
    let refused = act(vcx, &diff, PullAction::Dequeue);
    assert_eq!(refused.as_deref(), Some("the pull request is open"));
    actions(vcx, &diff);
    assert!(vcx.debug_bounds("queue-note").is_none());
    click(vcx, "enqueue");
    let queued = json!({"pull": "PR_12", "head": head});
    assert_eq!(hub.sent(), [("enqueuePullRequest".to_owned(), queued)]);

    *hub.about.lock().unwrap() = about(true);
    let card = vcx.update(|_, cx| diff.read(cx).pr.about.clone().unwrap());
    vcx.update(|_, cx| card.update(cx, |card, cx| card.read(cx)));
    vcx.run_until_parked();
    actions(vcx, &diff);
    assert!(vcx.debug_bounds("queue-note").is_some());
    assert!(vcx.debug_bounds("enqueue").is_none());
    click(vcx, "dequeue");
    let taken = json!({"pull": "PR_12"});
    assert_eq!(hub.sent(), [("dequeuePullRequest".to_owned(), taken)]);
}

#[gpui::test]
fn the_details_card_plans_subscribes_and_locks(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    *hub.about.lock().unwrap() = json!({"__typename": "PullRequest", "id": "PR_12",
        "pullState": "OPEN", "locked": false, "viewerCanSubscribe": true,
        "viewerSubscription": "UNSUBSCRIBED",
        "milestone": {"id": "MI_1", "number": 1, "title": "1.0"},
        "closes": {"nodes": [{"number": 7, "title": "Crash", "state": "OPEN",
            "repository": {"nameWithOwner": "o/n"}}]}});
    let (_dir, _, diff, vcx) = show(cx, &hub, PullState::Open);
    let card = vcx.update(|_, cx| diff.read(cx).pr.about.clone().unwrap());

    // The milestone it is in is not among those to choose.
    click(vcx, "milestone-change");
    assert!(vcx.debug_bounds("milestone-1").is_none());
    click(vcx, "milestone-2");
    let title = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let about = card.read(cx).about.as_ref().unwrap();
            about.milestone.as_ref().map(|m| m.title.clone())
        })
    };
    assert_eq!(title(vcx).as_deref(), Some("2.0"));
    let put = json!({"id": "PR_12", "milestone": "MI_2"});
    assert_eq!(hub.sent(), [("updatePullRequest".to_owned(), put)]);
    click(vcx, "milestone-change");
    click(vcx, "milestone-none");
    assert_eq!(title(vcx), None);
    let out = json!({"id": "PR_12", "milestone": null});
    assert_eq!(hub.sent(), [("updatePullRequest".to_owned(), out)]);

    // What GitHub refuses is not shown done.
    *hub.refuses.lock().unwrap() = true;
    click(vcx, "notify-all");
    vcx.update(|_, cx| {
        let card = card.read(cx);
        let kept = card.about.as_ref().unwrap().subscription;
        assert_eq!(kept, Subscription::Participating);
        assert_eq!(card.error.as_deref(), Some("not allowed"));
    });
    *hub.refuses.lock().unwrap() = false;
    click(vcx, "notify-all");
    let all = json!({"id": "PR_12", "state": "SUBSCRIBED"});
    assert_eq!(hub.sent(), [("updateSubscription".to_owned(), all)]);

    // Locking asks first.
    click(vcx, "lock");
    assert_eq!(hub.sent(), []);
    click(vcx, "confirm-lock");
    click(vcx, "unlock");
    let names: Vec<_> = hub.sent().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["lockLockable", "unlockLockable"]);

    // An issue it closes opens here.
    click(vcx, "linked-0");
    let shown = vcx.update(|_, cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        let tabs = &window.workspace.read(cx).issue_tabs;
        tabs.keys().map(|(_, number)| *number).collect::<Vec<_>>()
    });
    assert_eq!(shown, [7]);
}

#[gpui::test]
fn a_comment_is_hidden_with_a_reason_and_shown_again(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    let (_dir, _, diff, vcx) = show(cx, &hub, PullState::Open);
    let hidden = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let pull = diff.read(cx).pull.as_ref().unwrap();
            let Event::Comment { hiding, .. } = &pull.timeline[0].event else {
                panic!("not a comment");
            };
            hiding.hidden.clone()
        })
    };
    click(vcx, "hide-C_1");
    *hub.refuses.lock().unwrap() = true;
    click(vcx, "hide-OFF_TOPIC");
    let error = "could not hide the comment: not allowed";
    assert_eq!(sync_error(vcx, &diff).as_deref(), Some(error));
    assert_eq!(hidden(vcx), None);
    *hub.refuses.lock().unwrap() = false;
    click(vcx, "hide-C_1");
    click(vcx, "hide-OFF_TOPIC");
    assert_eq!(hidden(vcx).as_deref(), Some("off-topic"));
    let sent = json!({"id": "C_1", "why": "OFF_TOPIC"});
    assert_eq!(hub.sent(), [("minimizeComment".to_owned(), sent)]);

    // It is folded until it is shown here.
    let at = |vcx: &mut VisualTestContext| vcx.debug_bounds("hide-C_1").unwrap().origin.y;
    let before = at(vcx);
    click(vcx, "show-hidden-panel-C_1");
    assert!(at(vcx) > before, "its text shows over its buttons");
    click(vcx, "hide-C_1");
    assert_eq!(hidden(vcx), None);
    let sent = json!({"id": "C_1"});
    assert_eq!(hub.sent(), [("unminimizeComment".to_owned(), sent)]);

    let refused = vcx.update(|_, cx| diff.update(cx, |d, cx| d.hide_comment("C_9", None, cx)));
    assert_eq!(refused, Err("no comment C_9".into()));
}

#[gpui::test]
fn an_issue_has_the_details_card_and_hides_comments(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    *hub.about.lock().unwrap() = json!({"__typename": "Issue", "id": "I_7", "locked": false,
        "viewerCanSubscribe": true, "parent": {"number": 1, "title": "All of it",
            "state": "OPEN", "repository": {"nameWithOwner": "o/n"}},
        "subIssues": {"totalCount": 1, "nodes": [{"number": 8, "title": "Part",
            "state": "CLOSED", "repository": {"nameWithOwner": "o/other"}}]}});
    *hub.comments.lock().unwrap() = vec![json!({"__typename": "IssueComment", "id": "C_2",
        "body": "Me too", "createdAt": "2026-12-02T00:00:00Z", "url": "c",
        "author": {"login": "bob"}, "viewerCanMinimize": true, "isMinimized": false})];
    let (dir, ..) = clone(cx, &hub);
    let open = Command::Open {
        repo: dir.path().to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, open).unwrap();
    let (ws, vcx) = front(cx);
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_issue(7, window, cx)));
    vcx.run_until_parked();
    for name in ["about-card", "parent-0", "sub-issue-0", "milestone-change"] {
        assert!(vcx.debug_bounds(name).is_some(), "{name}");
    }
    click(vcx, "milestone-change");
    click(vcx, "milestone-1");
    let put = json!({"id": "I_7", "milestone": "MI_1"});
    assert_eq!(hub.sent(), [("updateIssue".to_owned(), put)]);

    click(vcx, "hide-C_2");
    click(vcx, "hide-SPAM");
    assert!(vcx.debug_bounds("show-hidden-panel-C_2").is_some());
    click(vcx, "hide-C_2");
    assert!(vcx.debug_bounds("show-hidden-panel-C_2").is_none());
    let names: Vec<_> = hub.sent().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["minimizeComment", "unminimizeComment"]);
}
