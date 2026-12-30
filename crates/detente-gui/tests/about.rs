//! What an issue and a pull request have besides what is said on them (REVIEW-15): milestones,
//! links, notifications, locking, hiding comments, reverting, restoring a branch, and merge
//! queues, in gpui's headless test platform.

use std::path::Path;
use std::process::Command as Std;
use std::sync::{Arc, Mutex};

use detente_core::command::{Command, Outcome, Request, Target};
use detente_core::diff::Row;
use detente_core::github::{
    Client, Event, Hiding, MergeMethod, PullRequest, PullState, Repository, Subscription,
    TimelineItem,
};
use detente_gui::diff::{DiffView, GitHub, PeopleChange, PullAction};
use detente_gui::instance::Instance;
use detente_gui::picker::Choice;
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
    /// What else issue 7 has, in place of what it has by default.
    issue: Mutex<Vec<(&'static str, Value)>>,
    /// What the viewer may do in the repository, as issue 7 is read.
    permission: Mutex<Option<&'static str>>,
    sent: Mutex<Vec<(String, Value)>>,
    refuses: Mutex<bool>,
    /// Whether it takes a comment, when its answer to one is lost.
    loses: Mutex<Option<bool>>,
    /// The pull request as it is looked at once an answer was lost (`node`); null fails it.
    look: Mutex<Value>,
    /// The pull requests of the repository as they are looked through for a revert (`node`).
    reverts: Mutex<Value>,
    /// The replies the viewer saved (`savedReplies`); null refuses them for the token's scopes.
    replies: Mutex<Value>,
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
            if name == "updateIssue" {
                let mut issue = self.issue.lock().unwrap();
                for name in ["title", "body"] {
                    let now = &body["variables"][name];
                    if now.is_string() {
                        issue.retain(|(had, _)| *had != name);
                        issue.push((name, now.clone()));
                    }
                }
            }
            let sent = (name, body["variables"].clone());
            self.sent.lock().unwrap().push(sent);
            let comment = json!({"__typename": "IssueComment", "id": "C_9", "url": "c9",
                "createdAt": "2026-12-09T00:00:00Z", "author": {"login": "me"},
                "body": body["variables"]["body"]});
            if let Some(takes) = *self.loses.lock().unwrap() {
                if takes {
                    let mut comment = comment;
                    comment["viewerDidAuthor"] = true.into();
                    comment["createdAt"] = "2100-01-01T00:00:00Z".into();
                    self.comments.lock().unwrap().push(comment);
                }
                return Err("GitHub did not answer: timeout: global".into());
            }
            json!({"createLinkedBranch": {"linkedBranch": {"id": "LB_1"}},
                "revertPullRequest": {"revertPullRequest": {"number": 13}},
                "addComment": {"commentEdge": {"node": comment}}})
        } else if query.contains("... on PullRequest { state isDraft") {
            match &*self.look.lock().unwrap() {
                Value::Null => return Err("not read".into()),
                node => json!({ "node": node }),
            }
        } else if query.contains("{ defaultBranchRef { target { oid } } }") {
            json!({"repository": {"defaultBranchRef": {"target": {"oid": "abc"}}}})
        } else if query.contains("baseRefName: $branch") {
            json!({"repository": {"pullRequests": {"nodes": []}}})
        } else if query.contains("pullRequests(first: 20") {
            json!({ "node": *self.reverts.lock().unwrap() })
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
        } else if query.contains("... on Issue { comments(last: 50)") {
            json!({"node": {"comments": {"nodes": *self.comments.lock().unwrap()}}})
        } else if query.contains("... on Issue { title body }") {
            let mut node = json!({"title": "Crash", "body": "It does."});
            for (name, value) in &*self.issue.lock().unwrap() {
                node[name] = value.clone();
            }
            if body["variables"]["id"] == "R_1" {
                node = json!({"body": "Fine"});
            }
            json!({ "node": node })
        } else if query.contains("savedReplies") {
            match &*self.replies.lock().unwrap() {
                Value::Null => return Err("it has not been granted the required scopes".into()),
                replies => json!({ "viewer": { "savedReplies": { "nodes": replies } } }),
            }
        } else if query.contains("milestones(") {
            json!({"repository": {"milestones": {"nodes": [
                {"id": "MI_1", "number": 1, "title": "1.0"},
                {"id": "MI_2", "number": 2, "title": "2.0"}]}}})
        } else if query.contains("issue(number") {
            let number = &body["variables"]["number"];
            let mut issue = json!({"id": format!("I_{number}"), "number": number, "title": "Crash",
                "body": "It does.", "url": "https://github.com/o/n/issues/7", "state": "OPEN",
                "createdAt": "2026-12-01T00:00:00Z", "author": {"login": "ann"},
                "comments": {"pageInfo": {"hasNextPage": false},
                    "nodes": *self.comments.lock().unwrap()}});
            for (name, value) in &*self.issue.lock().unwrap() {
                issue[name] = value.clone();
            }
            json!({"viewer": {"id": "U_me", "login": "me"}, "repository": {"issue": issue,
                "viewerPermission": *self.permission.lock().unwrap()}})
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
fn a_saved_reply_is_written_in_a_comment_box(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    let (_dir, _, diff, vcx) = show(cx, &hub, PullState::Open);
    // Without the scope it says what to do, and the box is as it was.
    click(vcx, "saved-replies-comment");
    assert!(vcx.debug_bounds("saved-list-comment").is_some());
    assert!(vcx.debug_bounds("saved-reply-comment-0").is_none());
    click(vcx, "saved-replies-comment");
    assert!(vcx.debug_bounds("saved-list-comment").is_none());

    *hub.replies.lock().unwrap() = json!([{"title": "Thanks", "body": "Thank you."},
        {"title": "Tests", "body": "Please add a test.\r\nSee below."}]);
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_comment_text("Hi. ", window, cx)));
    vcx.run_until_parked();
    click(vcx, "saved-replies-comment");
    click(vcx, "saved-reply-comment-1");
    assert!(vcx.debug_bounds("saved-list-comment").is_none());
    let text = vcx.update(|_, cx| diff.read(cx).comment_text(cx));
    assert!(text.contains("Please add a test.\nSee below."), "{text}");
    assert!(text.contains("Hi. "), "{text}");
    // There is nothing to write in while it is previewed.
    click(vcx, "preview-comment");
    assert!(vcx.debug_bounds("saved-replies-comment").is_none());
}

#[gpui::test]
fn what_the_last_commit_was_deployed_to_opens_in_the_browser(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    let deployed = |environment: &str, state: &str, url: Value| json!({"environment": environment, "latestStatus": {"state": state, "environmentUrl": url}});
    let nodes = [
        deployed("preview", "SUCCESS", json!("https://preview.example.com")),
        deployed("live", "FAILURE", Value::Null),
    ];
    *hub.about.lock().unwrap() = json!({"__typename": "PullRequest", "id": "PR_12",
        "pullState": "OPEN",
        "last": {"nodes": [{"commit": {"deployments": {"nodes": nodes}}}]}});
    let (_dir, _, _diff, vcx) = show(cx, &hub, PullState::Open);
    click(vcx, "deployment-1");
    assert_eq!(vcx.opened_url(), None, "it has no address");
    click(vcx, "deployment-0");
    let url = "https://preview.example.com";
    assert_eq!(vcx.opened_url().as_deref(), Some(url));
}

/// What a change said that failed, not what reading the pull request again after it did: the
/// hub reads no pull request.
fn action_error(vcx: &mut VisualTestContext, diff: &Entity<DiffView>) -> Option<String> {
    sync_error(vcx, diff).filter(|said| !said.starts_with("could not refresh"))
}

fn looked_at(state: &str, draft: bool, branch: bool) -> Value {
    json!({"state": state, "isDraft": draft, "viewerCanDeleteHeadRef": branch,
        "headRef": if branch { json!({"id": "REF_1"}) } else { Value::Null },
        "headRepository": {"nameWithOwner": "o/n"}})
}

#[gpui::test]
fn what_github_may_have_done_is_looked_at_and_said_when_it_cannot_be_told(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    let (_dir, _head, diff, vcx) = show(cx, &hub, PullState::Open);
    *hub.loses.lock().unwrap() = Some(false);

    // It was closed, though the answer was lost.
    *hub.look.lock().unwrap() = looked_at("CLOSED", false, false);
    assert_eq!(act(vcx, &diff, PullAction::Close), None);
    assert_eq!(action_error(vcx, &diff), None);
    let state = vcx.update(|_, cx| diff.read(cx).pull.as_ref().map(|p| p.state));
    assert_eq!(state, Some(PullState::Closed));
    assert_eq!(
        hub.sent(),
        [("closePullRequest".to_owned(), json!({"pull": "PR_12"}))]
    );

    // It is still open: it may have been closed, and what to do is said.
    vcx.update(|_, cx| diff.update(cx, |d, _| d.pull.as_mut().unwrap().state = PullState::Open));
    *hub.look.lock().unwrap() = looked_at("OPEN", false, false);
    act(vcx, &diff, PullAction::Close);
    let said = sync_error(vcx, &diff).unwrap();
    assert!(
        said.starts_with("the pull request may have been closed, look before"),
        "{said}"
    );

    // It cannot be looked at: the same.
    *hub.look.lock().unwrap() = Value::Null;
    act(vcx, &diff, PullAction::Close);
    let said = sync_error(vcx, &diff).unwrap();
    assert!(
        said.starts_with("the pull request may have been closed, look before"),
        "{said}"
    );

    // A merge is told by the state.
    *hub.look.lock().unwrap() = looked_at("MERGED", false, false);
    let squash = PullAction::Merge(MergeMethod::Squash);
    assert_eq!(act(vcx, &diff, squash), None);
    assert_eq!(action_error(vcx, &diff), None);
    let state = vcx.update(|_, cx| diff.read(cx).pull.as_ref().map(|p| p.state));
    assert_eq!(state, Some(PullState::Merged));

    // What GitHub refuses is not looked at: it was not done.
    hub.sent();
    *hub.loses.lock().unwrap() = None;
    *hub.refuses.lock().unwrap() = true;
    vcx.update(|_, cx| diff.update(cx, |d, _| d.pull.as_mut().unwrap().state = PullState::Open));
    act(vcx, &diff, PullAction::Close);
    assert_eq!(
        sync_error(vcx, &diff).as_deref(),
        Some("could not close: not allowed")
    );
}

#[gpui::test]
fn a_revert_whose_answer_was_lost_is_found_before_another_is_offered(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    *hub.about.lock().unwrap() = json!({"__typename": "PullRequest", "id": "PR_12",
        "pullState": "MERGED", "headRefName": "fix", "headRefOid": "abc", "headRef": null,
        "isCrossRepository": false});
    let (_dir, _head, diff, vcx) = show(cx, &hub, PullState::Merged);
    *hub.loses.lock().unwrap() = Some(false);
    let node = |number: u64, mine: bool| {
        json!({"title": "Fix", "repository": {"pullRequests": {"nodes": [
            {"number": number, "title": "Revert \"Fix\"", "viewerDidAuthor": mine,
             "createdAt": "2100-01-01T00:00:00Z"}]}}})
    };
    // Not there: it may be, and the pull request is read again.
    *hub.reverts.lock().unwrap() = node(20, false);
    act(vcx, &diff, PullAction::Revert);
    let said = sync_error(vcx, &diff).unwrap();
    assert!(
        said.starts_with("the pull request may have been reverted, look before"),
        "{said}"
    );

    // There: it is opened, as when the answer came.
    *hub.reverts.lock().unwrap() = node(13, true);
    assert_eq!(act(vcx, &diff, PullAction::Revert), None);
    assert_eq!(action_error(vcx, &diff), None);
    let opened = vcx.update(|_, cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        let diff = window.workspace.read(cx).diff(2).cloned();
        diff.and_then(|diff| Some(diff.read(cx).pull.as_ref()?.number))
    });
    assert_eq!(opened, Some(13));
}

#[gpui::test]
fn a_merged_pull_request_with_its_branch_still_there_offers_to_delete_it(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    let (_dir, _head, diff, vcx) = show(cx, &hub, PullState::Merged);
    fn branch(vcx: &mut VisualTestContext, diff: &Entity<DiffView>, id: Option<&str>) {
        vcx.update(|_, cx| {
            diff.update(cx, |d, cx| {
                d.pull.as_mut().unwrap().head_ref_id = id.map(str::to_owned);
                cx.notify();
            })
        });
    }
    actions(vcx, &diff);
    assert!(
        vcx.debug_bounds("delete-merged-branch").is_none(),
        "none to delete"
    );

    branch(vcx, &diff, Some("REF_1"));
    vcx.run_until_parked();
    // It asks first.
    click(vcx, "delete-merged-branch");
    assert_eq!(hub.sent(), []);
    assert!(vcx.debug_bounds("delete-merged-branch").is_none());
    click(vcx, "confirm-delete-branch");
    assert_eq!(
        hub.sent(),
        [("deleteRef".to_owned(), json!({"branch": "REF_1"}))]
    );
    assert!(
        vcx.debug_bounds("delete-merged-branch").is_none(),
        "it is deleted"
    );

    // A lost answer is told by the branch being gone, or said when it is not.
    branch(vcx, &diff, Some("REF_1"));
    actions(vcx, &diff);
    *hub.loses.lock().unwrap() = Some(false);
    *hub.look.lock().unwrap() = looked_at("MERGED", false, true);
    click(vcx, "delete-merged-branch");
    click(vcx, "confirm-delete-branch");
    let said = sync_error(vcx, &diff).unwrap();
    assert!(
        said.starts_with("the pull request may have been left without its branch"),
        "{said}"
    );
    *hub.look.lock().unwrap() = looked_at("MERGED", false, false);
    branch(vcx, &diff, Some("REF_1"));
    actions(vcx, &diff);
    click(vcx, "delete-merged-branch");
    click(vcx, "confirm-delete-branch");
    assert_eq!(action_error(vcx, &diff), None);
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
fn what_a_review_says_is_edited_reacted_to_and_hidden(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    let (_dir, _, diff, vcx) = show(cx, &hub, PullState::Open);
    let review = |id: &str, body: &str| TimelineItem {
        at: "2026-12-02T00:00:00Z".into(),
        actor: Some("me".into()),
        event: Event::Review {
            id: id.into(),
            state: "approved".into(),
            body: body.into(),
            url: String::new(),
            can_edit: true,
            hiding: Hiding {
                hidden: None,
                allowed: true,
            },
            reactions: Vec::new(),
        },
    };
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            d.pull.as_mut().unwrap().timeline = vec![review("R_1", "Fine"), review("R_2", "")];
            cx.notify();
        })
    });
    vcx.run_until_parked();
    let says = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let pull = diff.read(cx).pull.as_ref().unwrap();
            let Event::Review {
                body,
                hiding,
                reactions,
                ..
            } = &pull.timeline[0].event
            else {
                panic!("not a review");
            };
            (body.clone(), hiding.hidden.clone(), reactions.len())
        })
    };
    assert!(
        vcx.debug_bounds("hide-R_2").is_none(),
        "one that says nothing is a line"
    );

    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.edit_comment(Some("R_1"), true, window, cx).unwrap();
            assert_eq!(d.edit_text(cx), "Fine");
            assert!(!d.has_unsent(cx), "nothing was typed yet");
            d.set_edit_text("Fine, thanks", window, cx);
            assert!(d.has_unsent(cx));
            d.save_edit(window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    let edited = json!({"id": "R_1", "body": "Fine, thanks"});
    assert_eq!(hub.sent(), [("updatePullRequestReview".to_owned(), edited)]);
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            d.toggle_reaction("R_1", "heart", cx).unwrap();
            let refused = d.delete_comment("R_1", cx);
            let error = "GitHub does not let you delete that comment";
            assert_eq!(refused, Err(error.into()));
        })
    });
    vcx.run_until_parked();
    click(vcx, "hide-R_1");
    click(vcx, "hide-OUTDATED");
    let hidden = Some("outdated".to_owned());
    assert_eq!(says(vcx), ("Fine, thanks".to_owned(), hidden, 1));
    let names: Vec<_> = hub.sent().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["addReaction", "minimizeComment"]);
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

#[gpui::test]
fn a_branch_is_made_for_an_issue_and_checked_out(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    *hub.about.lock().unwrap() = json!({"__typename": "Issue", "id": "I_7", "title": "It breaks",
        "linkedBranches": {"nodes": []}});
    let (dir, _, vcx) = show_issue(cx, &hub);
    let d = dir.path();
    assert!(vcx.debug_bounds("linked-branch-0").is_none());
    click(vcx, "new-branch");
    *hub.refuses.lock().unwrap() = true;
    click(vcx, "make-branch");
    assert!(vcx.debug_bounds("about-error").is_some());
    *hub.refuses.lock().unwrap() = false;
    // The name offered stays to try again, and enter makes it.
    let made = json!({"issue": "I_7", "name": "7-it-breaks", "oid": "abc"});
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(hub.sent(), [("createLinkedBranch".to_owned(), made)]);
    assert!(vcx.debug_bounds("make-branch").is_none());
    click(vcx, "copy-linked-0");
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied.as_deref(), Some("7-it-breaks"));

    // It is fetched, here from a repository a script reaches in place of ssh.
    git(d, &["init", "-q", "--bare", "there/o/n.git"]);
    git(d, &["push", "-q", "there/o/n.git", "main:7-it-breaks"]);
    let ssh = format!("cd '{}/there' && eval \"git ${{2#git-}}\"\n", d.display());
    std::fs::write(d.join("there/ssh.sh"), ssh).unwrap();
    let ssh = format!("sh '{}/there/ssh.sh'", d.display());
    git(d, &["config", "core.sshCommand", &ssh]);
    git(d, &["config", "ssh.variant", "simple"]);
    git(
        d,
        &["remote", "set-url", "origin", "git@github.com:o/n.git"],
    );
    vcx.executor().allow_parking();
    click(vcx, "check-out-linked-0");
    assert_eq!(git(d, &["branch", "--show-current"]), "7-it-breaks");
    let follows = git(d, &["rev-parse", "--abbrev-ref", "@{upstream}"]);
    assert_eq!(follows, "origin/7-it-breaks");
}

#[gpui::test]
fn what_is_said_of_a_commit_shows_over_its_diff_and_is_added_to(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    let (dir, _, head) = clone(cx, &hub);
    let d = dir.path();
    // What GitHub has of each commit, and what it was sent; nothing refuses.
    let said = Arc::new(Mutex::new(Some(json!([
        {"url": "u1", "createdAt": "2026-12-01T00:00:00Z", "body": "Why two?",
         "author": {"login": "ann"}, "path": null, "position": null},
        {"url": "u2", "createdAt": "2026-12-01T00:00:00Z", "body": "Here\n\n".repeat(40), "author": null,
         "path": "a.rs", "position": 2}]))));
    let (asked, posted) = (Arc::new(Mutex::new(0)), Arc::new(Mutex::new(Vec::new())));
    let (has, reads, posts, last) = (said.clone(), asked.clone(), posted.clone(), head.clone());
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let (has, reads, posts) = (has.clone(), reads.clone(), posts.clone());
            let last = last.clone();
            let client = Client::new(Box::new(move |body| {
                *reads.lock().unwrap() += 1;
                let nodes = has.lock().unwrap().clone().ok_or("not reached")?;
                let nodes = if body["variables"]["sha"] == *last {
                    nodes
                } else {
                    json!([])
                };
                Ok(json!({"data": {"repository": {"object": {"comments": {
                    "totalCount": nodes.as_array().unwrap().len(), "nodes": nodes}}}}}))
            }));
            Ok(client.with_rest(Box::new(move |method, path| {
                posts
                    .lock()
                    .unwrap()
                    .push((format!("{method:?}"), path.to_owned()));
                match posts.lock().unwrap().len() {
                    1 => Err("not allowed".into()),
                    _ => Ok(json!({"user": {"login": "me"}, "html_url": "u3",
                        "created_at": "2026-12-02T00:00:00Z"})
                    .to_string()
                    .into_bytes()),
                }
            })))
        })))
    });
    let open = Command::OpenDiff {
        repo: d.to_path_buf(),
        path: Some("".into()),
        base: Some(format!("{head}^")),
        rev: Some(head.clone()),
        lines: None,
        pane: None,
    };
    run(cx, open).unwrap();
    let (ws, vcx) = front(cx);
    let view = vcx.update(|_, cx| ws.read(cx).active_view().unwrap().diff().unwrap().clone());
    assert_eq!(*asked.lock().unwrap(), 0, "not read until it is asked for");
    let kept = said.lock().unwrap().take();
    click(vcx, "commit-comments");
    assert!(vcx.debug_bounds("talk-error").is_some());
    *said.lock().unwrap() = kept;
    click(vcx, "talk-again");
    assert!(vcx.debug_bounds("talk-error").is_none());
    assert!(vcx.debug_bounds("commit-comment-1").is_some());
    assert!(vcx.debug_bounds("said-place-0").is_none());
    click(vcx, "said-place-1");
    let at = vcx.update(|_, cx| view.read(cx).cursor_row());
    assert!(matches!(at, Some(Row::Added { .. })), "{at:?}");

    let talk = vcx.update(|_, cx| view.read(cx).commit_talk().unwrap().clone());
    let write = |vcx: &mut VisualTestContext, text: &str| {
        let text = text.to_owned();
        vcx.update(|window, cx| {
            let state = talk.read(cx).text.clone();
            state.update(cx, |state, cx| state.set_value(text, window, cx))
        });
        vcx.run_until_parked();
    };
    let written = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| talk.read(cx).text.read(cx).value().to_string())
    };
    write(vcx, "Because.");
    assert!(vcx.update(|_, cx| view.read(cx).has_unsent(cx)));
    click(vcx, "post-commit-comment");
    assert!(vcx.debug_bounds("talk-error").is_some());
    assert_eq!(written(vcx), "Because.", "refused, it stays");
    click(vcx, "post-commit-comment");
    // The list goes to it, and the box stays under the list.
    let list = vcx.debug_bounds("commit-talk-list").unwrap();
    let new = vcx.debug_bounds("commit-comment-2").unwrap();
    assert!(new.top() >= list.top() && new.bottom() <= list.bottom());
    assert!(vcx.debug_bounds("post-commit-comment").unwrap().top() >= list.bottom());
    let window = vcx.update(|window, _| window.viewport_size());
    vcx.simulate_resize(gpui::size(window.width, gpui::px(400.)));
    let low = vcx.debug_bounds("commit-talk-list").unwrap();
    assert!(low.size.height <= gpui::px(140.), "{low:?}");
    vcx.simulate_resize(window);
    assert_eq!(written(vcx), "");
    assert!(!vcx.update(|_, cx| view.read(cx).has_unsent(cx)));
    let (method, path) = posted.lock().unwrap()[1].clone();
    assert!(method.contains("Because."), "{method}");
    assert_eq!(path, format!("/repos/o/n/commits/{head}/comments"));

    // Another commit's are its own, and what is being written stays with the one it is of.
    write(vcx, "And");
    let reads = *asked.lock().unwrap();
    click(vcx, "previous-commit");
    assert_eq!(*asked.lock().unwrap(), reads + 1);
    assert!(vcx.debug_bounds("commit-talk").is_some());
    assert!(vcx.debug_bounds("commit-comment-0").is_none());
    assert!(vcx.update(|_, cx| view.read(cx).has_unsent(cx)));
    click(vcx, "next-commit");
    assert_eq!(*asked.lock().unwrap(), reads + 1);
    assert_eq!(written(vcx), "And");
    click(vcx, "commit-comments");
    assert!(vcx.debug_bounds("commit-talk").is_none());
    // Shown again, they are read again, and what is being written stays.
    *said.lock().unwrap() = Some(json!([]));
    click(vcx, "commit-comments");
    assert_eq!(*asked.lock().unwrap(), reads + 2);
    assert!(vcx.debug_bounds("commit-comment-0").is_none());
    assert_eq!(written(vcx), "And");
}

/// Issue 7 of `o/n`, shown in the list panel.
fn show_issue<'a>(
    cx: &'a mut TestAppContext,
    hub: &Arc<Hub>,
) -> (
    tempfile::TempDir,
    Entity<Workspace>,
    &'a mut VisualTestContext,
) {
    let (dir, ..) = clone(cx, hub);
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
    (dir, ws, vcx)
}

/// What is written in the comment box of the issue shown, and why something of it failed.
fn reply(vcx: &mut VisualTestContext, ws: &Entity<Workspace>) -> (String, Option<String>) {
    vcx.update(|_, cx| {
        let shown = ws.read(cx).pull_list.as_ref().unwrap().issue.as_ref();
        let shown = shown.unwrap();
        (
            shown.reply.read(cx).value().to_string(),
            shown.error.clone(),
        )
    })
}

#[gpui::test]
fn an_issue_says_what_happened_between_its_comments(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    *hub.permission.lock().unwrap() = Some("READ");
    *hub.comments.lock().unwrap() = vec![json!({"__typename": "IssueComment", "id": "C_2",
        "body": "Me too", "createdAt": "2026-12-03T00:00:00Z", "url": "c",
        "author": {"login": "bob"}, "viewerCanMinimize": true, "isMinimized": false})];
    let event = |kind: &str, at: &str, mut fields: Value| {
        fields["__typename"] = json!(kind);
        fields["createdAt"] = json!(at);
        fields["actor"] = json!({"login": "ann"});
        fields
    };
    let label = |name: &str| json!({"label": {"name": name}});
    let source = json!({"number": 12, "title": "Fix `it`", "url": "https://github.com/o/n/pull/12",
        "repository": {"nameWithOwner": "o/n"}});
    let events = [
        event("LabeledEvent", "2026-12-02T00:00:00Z", label("bug")),
        event("LabeledEvent", "2026-12-02T00:00:01Z", label("ui")),
        event(
            "CrossReferencedEvent",
            "2026-12-04T00:00:00Z",
            json!({"source": source}),
        ),
        event(
            "ClosedEvent",
            "2026-12-05T00:00:00Z",
            json!({"stateReason": "COMPLETED", "closer": source}),
        ),
    ];
    *hub.issue.lock().unwrap() = vec![
        (
            "timelineItems",
            json!({"pageInfo": {"hasNextPage": false}, "nodes": events}),
        ),
        (
            "labels",
            json!({"nodes": [{"id": "L_1", "name": "bug", "color": "d73a4a"}]}),
        ),
        ("state", json!("CLOSED")),
    ];
    let (_dir, _ws, vcx) = show_issue(cx, &hub);
    let rows = [
        "happened-2026-12-02T00:00:00Z",
        "hide-C_2",
        "happened-2026-12-04T00:00:00Z",
        "happened-2026-12-05T00:00:00Z",
    ];
    let tops = rows.map(|name| {
        let bounds = vcx.debug_bounds(name);
        bounds.unwrap_or_else(|| panic!("no {name}")).top()
    });
    assert!(tops.is_sorted(), "in the order they happened: {tops:?}");
    let second = vcx.debug_bounds("happened-2026-12-02T00:00:01Z");
    assert!(second.is_none(), "labels added together are a line");

    // Someone who may only read it is not offered what GitHub would refuse.
    for name in [
        "add-label",
        "remove-label-L_1",
        "add-assignee",
        "issue-state",
    ] {
        assert!(vcx.debug_bounds(name).is_none(), "{name}");
    }

    // What mentions it opens here.
    click(vcx, "happened-2026-12-04T00:00:00Z");
    assert_eq!(hub.sent(), []);
    let asked = vcx.opened_url();
    assert_eq!(asked, None, "not in the browser");
}

#[gpui::test]
fn an_issue_of_nobody_is_taken_in_a_click(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    *hub.permission.lock().unwrap() = Some("TRIAGE");
    let title = json!("AB-7: it fails, as AB-6 and AB-7 did");
    *hub.issue.lock().unwrap() = vec![("title", title)];
    let mut settings = detente_core::settings::Settings::default();
    let page = "https://example.com/<num>".to_owned();
    settings.tickets.insert("AB-".into(), page);
    let (_dir, ws, vcx) = show_issue(cx, &hub);
    // The tickets its title names, once each, as soon as the settings have their page.
    assert!(vcx.debug_bounds("ticket-0").is_none());
    vcx.update(|_, cx| detente_gui::settings::set(settings, cx));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("ticket-2").is_none());
    click(vcx, "ticket-1");
    assert_eq!(vcx.opened_url().as_deref(), Some("https://example.com/6"));

    let assignees = json!({"nodes": [{"id": "U_me", "login": "me"}]});
    *hub.issue.lock().unwrap() = vec![("assignees", assignees)];
    click(vcx, "assign-yourself");
    let assigned = json!({"to": "I_7", "users": ["U_me"]});
    assert_eq!(
        hub.sent(),
        [("addAssigneesToAssignable".to_owned(), assigned)]
    );
    assert_eq!(reply(vcx, &ws).1, None);
    assert!(vcx.debug_bounds("unassign-U_me").is_some());
    assert!(vcx.debug_bounds("assign-yourself").is_none());
}

#[gpui::test]
fn labels_and_people_picked_faster_than_github_answers_are_all_sent(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    *hub.permission.lock().unwrap() = Some("TRIAGE");
    let (_dir, ws, vcx) = show_issue(cx, &hub);
    let choice = |id: &str, color: Option<&str>| Choice {
        id: id.into(),
        name: id.to_lowercase(),
        color: color.map(str::to_owned),
    };
    let label = |id, add| PeopleChange::Label {
        label: choice(id, Some("d73a4a")),
        add,
    };
    let user = |id, add| PeopleChange::Assignee {
        user: choice(id, None),
        add,
    };
    let has = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            let shown = list.issue.as_ref().unwrap();
            let issue = shown.issue.as_ref().unwrap();
            let (labels, assignees) = (issue.labels.clone(), issue.assignees.clone());
            ([labels, assignees], shown.changing, shown.error.clone())
        })
    };
    let named = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    // They show at once, before the first is sent.
    vcx.update(|_, cx| {
        ws.update(cx, |ws, cx| {
            ws.change_issue_people(label("L_1", true), cx);
            ws.change_issue_people(label("L_2", true), cx);
            ws.change_issue_people(user("U_bo", true), cx);
            ws.change_issue_people(label("L_1", false), cx);
        })
    });
    let shown = [named(&["l_2"]), named(&["u_bo"])];
    assert_eq!(has(vcx), (shown, true, None));
    vcx.run_until_parked();
    let sent: Vec<_> = (hub.sent().into_iter())
        .map(|(name, vars)| {
            let of = [&vars["labels"][0], &vars["users"][0]];
            let id = of.iter().find_map(|id| id.as_str()).unwrap().to_owned();
            (name, id)
        })
        .collect();
    let expected = [
        ("addLabelsToLabelable", "L_1"),
        ("addLabelsToLabelable", "L_2"),
        ("addAssigneesToAssignable", "U_bo"),
        ("removeLabelsFromLabelable", "L_1"),
    ];
    assert_eq!(
        sent,
        expected.map(|(name, id)| (name.to_owned(), id.to_owned()))
    );

    // What GitHub refuses is put back, as the issue is read again, and said.
    *hub.refuses.lock().unwrap() = true;
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.change_issue_people(label("L_3", true), cx)));
    assert_eq!(has(vcx).0[0], ["l_3"]);
    vcx.run_until_parked();
    let error = "could not change the labels: not allowed".to_owned();
    assert_eq!(has(vcx), ([vec![], vec![]], false, Some(error)));
}

#[gpui::test]
fn an_issue_s_edit_sends_what_was_changed_and_keeps_what_is_typed_meanwhile(
    cx: &mut TestAppContext,
) {
    let hub = Arc::new(Hub::default());
    *hub.issue.lock().unwrap() = vec![("viewerCanUpdate", json!(true))];
    let (_dir, ws, vcx) = show_issue(cx, &hub);
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.edit_issue(window, cx)));
    let texts = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            list.issue.as_ref().unwrap().texts.clone()
        })
    };
    let (title, _) = texts(vcx).unwrap();
    let write = |vcx: &mut VisualTestContext, text: &'static str| {
        vcx.update(|window, cx| title.update(cx, |t, cx| t.set_value(text, window, cx)));
    };
    // Someone else edits the description on GitHub meanwhile, which is not undone.
    let edited = ("body", json!("Often."));
    hub.issue.lock().unwrap().push(edited);
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.read_issue(cx)));
    vcx.run_until_parked();
    assert!(!vcx.update(|_, cx| ws.read(cx).has_unsaved(cx)));
    write(vcx, "Crash at start");
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.save_issue_texts(window, cx)));
    write(vcx, "Crash at start on Linux");
    vcx.run_until_parked();
    let sent = |title: &str| {
        let vars = json!({"issue": "I_7", "title": title});
        ("updateIssue".to_owned(), vars)
    };
    assert_eq!(hub.sent(), [sent("Crash at start")]);
    // More was typed while it was sent: the boxes stay, until that is saved too.
    assert!(texts(vcx).is_some());
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.save_issue_texts(window, cx)));
    vcx.run_until_parked();
    assert_eq!(hub.sent(), [sent("Crash at start on Linux")]);
    assert!(texts(vcx).is_none());

    // Left while it was saved, it is not kept as text not saved, unless more was typed.
    for (more, unsaved) in [("", false), (", twice", true)] {
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.edit_issue(window, cx);
                let list = ws.pull_list.as_ref().unwrap();
                let (title, _) = list.issue.as_ref().unwrap().texts.clone().unwrap();
                title.update(cx, |t, cx| t.set_value("Crash at the end", window, cx));
                ws.save_issue_texts(window, cx);
                let typed = format!("Crash at the end{more}");
                title.update(cx, |t, cx| t.set_value(typed, window, cx));
                ws.close_issue(window, cx);
            })
        });
        vcx.run_until_parked();
        assert_eq!(hub.sent(), [sent("Crash at the end")]);
        assert_eq!(vcx.update(|_, cx| ws.read(cx).has_unsaved(cx)), unsaved);
        hub.issue
            .lock()
            .unwrap()
            .retain(|(name, _)| *name != "title");
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_issue(7, window, cx)));
        vcx.run_until_parked();
        vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.cancel_issue_edit(cx)));
    }

    // GitHub's answer lost, it may have been saved.
    *hub.loses.lock().unwrap() = Some(false);
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.edit_issue(window, cx)));
    let (title, _) = texts(vcx).unwrap();
    vcx.update(|window, cx| title.update(cx, |t, cx| t.set_value("Crashes", window, cx)));
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.save_issue_texts(window, cx)));
    vcx.run_until_parked();
    let may = "the title and description may have been saved, look before you send it again: GitHub \
               did not answer: timeout: global";
    assert_eq!(reply(vcx, &ws).1.as_deref(), Some(may));
    assert!(texts(vcx).is_some());
    *hub.loses.lock().unwrap() = None;
    hub.sent();
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.cancel_issue_edit(cx)));

    // With nothing changed there is nothing to send.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.edit_issue(window, cx)));
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.save_issue_texts(window, cx)));
    vcx.run_until_parked();
    assert_eq!(hub.sent(), []);
    assert!(texts(vcx).is_none());
}

#[gpui::test]
fn an_issue_is_closed_with_what_is_written(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    *hub.permission.lock().unwrap() = Some("READ");
    *hub.issue.lock().unwrap() = vec![("viewerDidAuthor", json!(true))];
    let (_dir, ws, vcx) = show_issue(cx, &hub);
    let write = |vcx: &mut VisualTestContext, text: &str| {
        vcx.update(|window, cx| {
            let shown = ws.read(cx).pull_list.as_ref().unwrap().issue.as_ref();
            let reply = shown.unwrap().reply.clone();
            reply.update(cx, |reply, cx| reply.set_value(text.to_owned(), window, cx));
        });
        vcx.run_until_parked();
    };
    // Its author may close it, and not label it.
    assert!(vcx.debug_bounds("add-label").is_none());
    write(vcx, "Same as the other");
    click(vcx, "issue-state");
    click(vcx, "issue-duplicate");
    vcx.simulate_input("that one");
    vcx.run_until_parked();
    click(vcx, "issue-close-duplicate");
    assert_eq!(
        reply(vcx, &ws),
        (
            "Same as the other".into(),
            Some("that is not an issue's number or link".into())
        )
    );
    assert_eq!(hub.sent(), []);
    vcx.simulate_keystrokes("secondary-a");
    vcx.simulate_input("#4");
    vcx.run_until_parked();
    click(vcx, "issue-close-duplicate");
    assert_eq!(
        hub.sent(),
        [
            (
                "addComment".to_owned(),
                json!({"pull": "I_7", "body": "Same as the other"})
            ),
            (
                "closeIssue".to_owned(),
                json!({"issue": "I_7", "of": "I_4"})
            ),
        ]
    );
    assert_eq!(reply(vcx, &ws), (String::new(), None));

    // A comment that is posted is not kept to be posted again when closing fails.
    write(vcx, "Again");
    click(vcx, "issue-state");
    click(vcx, "issue-duplicate");
    vcx.simulate_input("7");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let (left, error) = reply(vcx, &ws);
    assert_eq!(left, "");
    assert_eq!(
        error.as_deref(),
        Some("commented, but not changed: an issue cannot be a duplicate of itself")
    );
    let sent: Vec<_> = hub.sent().into_iter().map(|(name, _)| name).collect();
    assert_eq!(sent, ["addComment"]);
    // The number that was not taken is there to be mended.
    click(vcx, "issue-close-duplicate");
    let error = reply(vcx, &ws).1;
    let refused = "not changed: an issue cannot be a duplicate of itself";
    assert_eq!(error.as_deref(), Some(refused));

    // The second click of a double click on Close issue is not the answer to its question.
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.ask_issue_close(true, cx)));
    vcx.run_until_parked();
    let at = vcx.debug_bounds("issue-completed").unwrap().center();
    vcx.simulate_event(gpui::MouseDownEvent {
        position: at,
        button: gpui::MouseButton::Left,
        modifiers: gpui::Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    vcx.simulate_event(gpui::MouseUpEvent {
        position: at,
        button: gpui::MouseButton::Left,
        modifiers: gpui::Modifiers::none(),
        click_count: 2,
    });
    vcx.run_until_parked();
    assert_eq!(hub.sent(), []);
    click(vcx, "issue-completed");
    assert_eq!(hub.sent().len(), 1);

    // What GitHub did not answer may have been done.
    *hub.loses.lock().unwrap() = Some(false);
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.ask_issue_close(true, cx)));
    vcx.run_until_parked();
    click(vcx, "issue-completed");
    let error = reply(vcx, &ws).1;
    let lost = "the issue may have been changed, look before you send it again: \
                GitHub did not answer: timeout: global";
    assert_eq!(error.as_deref(), Some(lost));
}

#[gpui::test]
fn a_comment_on_an_issue_whose_answer_was_lost_is_looked_for(cx: &mut TestAppContext) {
    let hub = Arc::new(Hub::default());
    let (_dir, ws, vcx) = show_issue(cx, &hub);
    let post = |vcx: &mut VisualTestContext, text: &str| {
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                let shown = ws.pull_list.as_ref().unwrap().issue.as_ref();
                let reply = shown.unwrap().reply.clone();
                reply.update(cx, |reply, cx| reply.set_value(text.to_owned(), window, cx));
                ws.post_issue_comment(window, cx);
            })
        });
        vcx.run_until_parked();
    };
    // How many comments the issue shows.
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let shown = ws.read(cx).pull_list.as_ref().unwrap().issue.as_ref();
            shown.unwrap().issue.as_ref().unwrap().comments.len()
        })
    };
    let before = shown(vcx);

    // What is typed while a comment is sent is left in the box, without what was sent.
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            let shown = ws.pull_list.as_ref().unwrap().issue.as_ref();
            let reply = shown.unwrap().reply.clone();
            let write = |text: &str, window: &mut gpui::Window, cx: &mut gpui::App| {
                reply.update(cx, |reply, cx| reply.set_value(text.to_owned(), window, cx));
            };
            write("First.", window, cx);
            ws.post_issue_comment(window, cx);
            write("First.Second", window, cx);
        })
    });
    vcx.run_until_parked();
    assert_eq!(reply(vcx, &ws), ("Second".into(), None));
    assert_eq!(shown(vcx), before + 1);

    // GitHub has it: the issue read again shows it.
    *hub.loses.lock().unwrap() = Some(true);
    post(vcx, "Same here");
    assert_eq!(reply(vcx, &ws), (String::new(), None));
    assert_eq!(shown(vcx), before + 1);

    // GitHub does not: what it has shows, and the text stays.
    *hub.loses.lock().unwrap() = Some(false);
    let other = json!({"__typename": "IssueComment", "id": "C_10", "url": "c10", "body": "Me too",
        "createdAt": "2026-12-10T00:00:00Z", "author": {"login": "ann"}});
    hub.comments.lock().unwrap().push(other);
    post(vcx, "And here");
    let why = "the comment may have been posted, look before you send it again: GitHub did not \
               answer: timeout: global";
    assert_eq!(reply(vcx, &ws), ("And here".into(), Some(why.into())));
    assert_eq!(shown(vcx), before + 2);
}
