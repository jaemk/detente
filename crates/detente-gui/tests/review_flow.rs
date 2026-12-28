//! Getting through a review in fewer steps: one key per step, approving and merging at once, and
//! marking many files or threads at once (REVIEW-3, REVIEW-5, REVIEW-6).

use std::path::Path;
use std::process::Command as Process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use detente_core::command::{Command, Request, Target};
use detente_core::diff::Row;
use detente_core::github::{
    Client, Event, MergeMethod, MergeState, PullFile, PullRequest, PullState, PullStatus,
    Repository, RestMethod, ReviewComment, ReviewThread, Side, TimelineItem, Viewed,
};
use detente_gui::diff::{DiffView, Finish, GitHub, PeopleChange, PullAction, Read};
use detente_gui::instance::{self, Instance};
use detente_gui::picker::Choice;
use detente_gui::workspace::Workspace;
use gpui::{Context, Entity, Focusable as _, TestAppContext, VisualTestContext, Window};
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

/// What was sent to GitHub, as the mutation's or query's body.
type Sent = Arc<Mutex<Vec<Value>>>;

/// Answers GitHub with what `answer` gives for a body, else with nothing said.
fn github(
    cx: &mut TestAppContext,
    answer: impl Fn(&str, &Value) -> Option<Value> + Send + Sync + 'static,
) -> Sent {
    let sent = Sent::default();
    let (record, answer) = (sent.clone(), Arc::new(answer));
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let (record, answer) = (record.clone(), answer.clone());
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap().to_owned();
                let said = answer(&query, &body["variables"]);
                record.lock().unwrap().push(body);
                Ok(said.unwrap_or_else(|| {
                    json!({"data": {"addPullRequestReview":
                        {"pullRequestReview": {"id": "PRR_1"}}}})
                }))
            })))
        })))
    });
    sent
}

/// The variables of what was sent whose query has `name` in it.
fn sent_as(sent: &Sent, name: &str) -> Vec<Value> {
    (sent.lock().unwrap().iter())
        .filter(|body| body["query"].as_str().unwrap().contains(name))
        .map(|body| body["variables"].clone())
        .collect()
}

/// A repository in `d` whose pull request changes `a.rs` in two places, `b.rs`, and
/// `Cargo.lock`, and that pull request with the commit it is from.
fn repository(d: &Path) -> (PullRequest, String) {
    let lines = |edit: &str| {
        let lines = (1..=40).map(|i| match i {
            2 | 38 => format!("{edit}{i}\n"),
            _ => format!("line{i}\n"),
        });
        lines.collect::<String>()
    };
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), lines("old")).unwrap();
    std::fs::write(d.join("b.rs"), "b\n").unwrap();
    std::fs::write(d.join("Cargo.lock"), "1\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let base = git(d, &["rev-parse", "HEAD"]);
    git(d, &["checkout", "-q", "-b", "fix"]);
    std::fs::write(d.join("a.rs"), lines("new")).unwrap();
    std::fs::write(d.join("b.rs"), "b2\n").unwrap();
    std::fs::write(d.join("Cargo.lock"), "2\n").unwrap();
    git(d, &["commit", "-qam", "fix"]);
    let mut pull = PullRequest::unread(Repository::new("o", "n"), 12);
    pull.id = "PR_12".into();
    pull.title = "Fix".into();
    pull.base_ref = "main".into();
    pull.head_ref = "fix".into();
    pull.base_oid = base.clone();
    pull.head_oid = git(d, &["rev-parse", "HEAD"]);
    pull.files = ["Cargo.lock", "a.rs", "b.rs"]
        .map(|path| PullFile {
            path: path.into(),
            additions: 1,
            deletions: 1,
            viewed: Viewed::Unviewed,
        })
        .into();
    (pull, base)
}

fn thread(id: &str, outdated: bool) -> ReviewThread {
    ReviewThread {
        id: id.into(),
        path: "a.rs".into(),
        side: Side::Right,
        line: (!outdated).then_some(2),
        start_line: None,
        start_side: None,
        original_line: Some(2),
        resolved: false,
        outdated,
        file: false,
        comments: vec![ReviewComment {
            id: format!("C_{id}"),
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
    }
}

fn run(cx: &mut TestAppContext, command: Command) {
    let request = Request {
        id: 1,
        target: Target::Focused,
        session: None,
        named: false,
        command,
    };
    let running = cx.update(|cx| cx.spawn(async move |cx| instance::run(None, request, cx).await));
    cx.foreground_executor().block_test(running).unwrap();
    cx.run_until_parked();
}

/// Opens `pull`, whose commits are in `d`, diffed from `base`, in a window.
fn open<'a>(
    cx: &'a mut TestAppContext,
    d: &Path,
    pull: PullRequest,
    base: String,
) -> (Entity<DiffView>, &'a mut VisualTestContext) {
    let opens = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base,
        pane: None,
    };
    run(cx, opens);
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    (diff, vcx)
}

/// Presses `keys`, `secondary` being the platform's.
fn press(vcx: &mut VisualTestContext, keys: &str) {
    vcx.simulate_keystrokes(&keys.replace("secondary", detente_gui::SECONDARY));
    vcx.run_until_parked();
}

fn error(vcx: &mut VisualTestContext, diff: &Entity<DiffView>) -> Option<String> {
    vcx.update(|_, cx| diff.read(cx).pr.sync_error.clone())
}

#[gpui::test]
fn a_pull_request_is_reviewed_with_one_key_each(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let sent = github(cx, |_, _| None);
    let dir = tempfile::tempdir().unwrap();
    let (mut pull, base) = repository(dir.path());
    pull.threads = vec![thread("T_1", false)];
    let (diff, vcx) = open(cx, dir.path(), pull, base);
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            let a = d.files.iter().position(|f| f.path == Path::new("a.rs"));
            d.select(a.unwrap(), window, cx);
        })
    });
    vcx.run_until_parked();
    let place = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            (d.path().display().to_string(), d.change_place())
        })
    };

    let first = place(vcx);
    press(vcx, "space");
    let second = place(vcx);
    assert_eq!(second.0, "a.rs");
    assert_ne!(first, second, "went to the next change");
    press(vcx, "shift-space");
    assert_eq!(place(vcx), first, "and back");

    // The change's removed line, then the added one the thread is on.
    press(vcx, "down");
    press(vcx, "e");
    assert!(vcx.update(|_, cx| diff.read(cx).pull.as_ref().unwrap().threads[0].resolved));

    // The box takes the letters.
    press(vcx, "c");
    press(vcx, "a v space e");
    assert_eq!(
        vcx.update(|_, cx| diff.read(cx).draft_text(cx)),
        "av e",
        "typed, not run"
    );
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.close_draft(window, cx)));
    vcx.run_until_parked();

    press(vcx, "v");
    assert_eq!(place(vcx).0, "b.rs", "the next file not viewed");
    let viewed = sent_as(&sent, "markFileAsViewed");
    assert_eq!(viewed[0]["path"], "a.rs");

    press(vcx, "a");
    let finish = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let pr = &diff.read(cx).pr;
            (pr.finishing, pr.finish)
        })
    };
    assert_eq!(finish(vcx), (true, Finish::Approve));
    assert!(sent_as(&sent, "submitPullRequestReview").is_empty());
    press(vcx, "secondary-enter");
    let submitted = sent_as(&sent, "submitPullRequestReview");
    assert_eq!(submitted[0]["event"], "APPROVE");
    assert!(sent_as(&sent, "mergePullRequest").is_empty());
    assert!(!finish(vcx).0);

    // The box opened as usual comments again.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_finish(true, window, cx)));
    assert_eq!(finish(vcx), (true, Finish::Comment));
}

#[gpui::test]
fn what_is_approved_is_merged_when_github_says_it_can_be(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // How GitHub says it stands each time it is asked, the last again after.
    let states = Arc::new(Mutex::new(Vec::<&str>::new()));
    let said = states.clone();
    let sent = github(cx, move |query, _| {
        if !query.contains("{ ... on PullRequest { updatedAt ") {
            return None;
        }
        let mut states = said.lock().unwrap();
        let state = match states.len() {
            1 => states[0],
            _ => states.remove(0),
        };
        Some(json!({"data": {"node": {
            "updatedAt": "2026-12-21T00:00:00Z", "state": "OPEN",
            "mergeable": "MERGEABLE", "mergeStateStatus": state,
        }}}))
    });
    let dir = tempfile::tempdir().unwrap();
    let (mut pull, base) = repository(dir.path());
    pull.merge_methods = vec![MergeMethod::Rebase, MergeMethod::Squash];
    pull.merge_state = Some(MergeState::Blocked);
    let shown = pull.clone();
    let (diff, vcx) = open(cx, dir.path(), pull, base);

    // Approves `pull` and merges it as `states` go, giving what was merged and turned on, and
    // the error.
    let run = |vcx: &mut VisualTestContext, pull: &PullRequest, now: &[&'static str]| {
        *states.lock().unwrap() = now.to_vec();
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.pull = Some(pull.clone());
                d.ask_approve_and_merge(window, cx).unwrap();
                assert_eq!(d.pr.finish, Finish::Merge(MergeMethod::Rebase));
            })
        });
        vcx.run_until_parked();
        sent.lock().unwrap().clear();
        press(vcx, "secondary-enter");
        for _ in 0..8 {
            vcx.executor()
                .advance_clock(std::time::Duration::from_secs(2));
            vcx.run_until_parked();
        }
        assert_eq!(
            sent_as(&sent, "submitPullRequestReview")[0]["event"],
            "APPROVE"
        );
        (
            sent_as(&sent, "mergePullRequest"),
            sent_as(&sent, "enablePullRequestAutoMerge"),
            error(vcx, &diff),
        )
    };

    // The approval is not counted at once. The header says what is under way, with nothing to
    // press.
    *states.lock().unwrap() = vec!["BLOCKED"];
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.ask_approve_and_merge(window, cx)))
        .unwrap();
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("submit-approve-merge").is_some());
    press(vcx, "secondary-enter");
    let doing = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        let said = vcx.update(|_, cx| diff.read(cx).pr.acting.clone());
        assert_eq!(vcx.debug_bounds("acting").is_some(), said.is_some());
        said.map(String::from)
    };
    let approved = Some("Approved. Rebasing it onto main...".to_owned());
    assert_eq!(doing(vcx), approved);
    let refused = vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.show_actions(true, cx);
            d.check_out_pull(window, cx)
        })
    });
    assert!(refused.is_err());
    assert_eq!(doing(vcx), approved);
    assert!(vcx.debug_bounds("standing").is_none());
    for _ in 0..6 {
        let wait = std::time::Duration::from_secs(2);
        vcx.executor().advance_clock(wait);
        vcx.run_until_parked();
    }
    assert_eq!(doing(vcx), None);
    assert!(vcx.debug_bounds("standing").is_some(), "the panel is back");

    let (merged, auto, _) = run(vcx, &shown, &["BLOCKED", "UNKNOWN", "CLEAN"]);
    assert_eq!((merged.len(), auto.len()), (1, 0));
    assert_eq!(
        (&merged[0]["method"], &merged[0]["head"]),
        (&json!("REBASE"), &json!(shown.head_oid))
    );

    // It waits for its checks, which GitHub can do.
    let mut waits = shown.clone();
    waits.can_enable_auto_merge = true;
    let (merged, auto, _) = run(vcx, &waits, &["BLOCKED"]);
    assert_eq!((merged.len(), auto.len()), (0, 1));
    assert_eq!(auto[0]["head"], json!(shown.head_oid));

    // Anything else is left to the user.
    let (merged, auto, error) = run(vcx, &shown, &["UNSTABLE"]);
    assert_eq!((merged.len(), auto.len()), (0, 0));
    let unstable = "approved, but not merged: Checks that are not required failed or have not \
                    finished.";
    assert_eq!(error.as_deref(), Some(unstable));
    let (merged, auto, error) = run(vcx, &shown, &["BLOCKED"]);
    assert_eq!((merged.len(), auto.len()), (0, 0));
    assert!(error.unwrap().contains("Merging is blocked"));

    // What is known to be missing is named, but not reviews: they were read before this one.
    let mut ruled = shown.clone();
    ruled.rules.approvals = 1;
    ruled.rules.checks = vec!["test".into()];
    let (_, _, error) = run(vcx, &ruled, &["BLOCKED"]);
    let said =
        "approved, but not merged: Merging is blocked: required check test has not finished.";
    assert_eq!(error.as_deref(), Some(said));
}

#[gpui::test]
fn a_review_started_elsewhere_is_found_and_not_submitted_unseen(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let sent = github(cx, |query, _| {
        if query.contains("addPullRequestReview(") {
            let error = "User can only have one pending review per pull request";
            return Some(json!({"errors": [{"message": error}]}));
        }
        (query.contains("reviews(states: [PENDING]"))
            .then(|| json!({"data": {"node": {"reviews": {"nodes": [{"id": "PRR_9"}]}}}}))
    });
    let dir = tempfile::tempdir().unwrap();
    let (pull, base) = repository(dir.path());
    let head = pull.head_oid.clone();
    let (diff, vcx) = open(cx, dir.path(), pull.clone(), base);
    let pending = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| diff.read(cx).pull.as_ref().unwrap().pending_review.clone())
    };

    // A comment that GitHub does not post at once can be added to it.
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.open_file_draft(window, cx)?;
            d.set_draft_text("why", window, cx);
            d.post_draft(false, window, cx)
        })
    })
    .unwrap();
    vcx.run_until_parked();
    let refused = "could not comment: User can only have one pending review per pull request. Add \
                   it to the review you started, or submit that first";
    assert_eq!(error(vcx, &diff).as_deref(), Some(refused));
    assert_eq!(pending(vcx).as_deref(), Some("PRR_9"));
    let asked = sent_as(&sent, "addPullRequestReview(");
    assert_eq!(asked, [json!({"pull": "PR_12", "commit": head})]);
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.close_draft(window, cx);
            d.pull = Some(pull.clone());
        })
    });

    // A review is submitted with it only once its comments were asked for, as they are now that
    // the box is closed.
    let approve = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.open_finish(true, window, cx);
                d.submit_from_box(Finish::Approve, window, cx);
            })
        });
        vcx.run_until_parked();
    };
    approve(vcx);
    assert!(sent_as(&sent, "submitPullRequestReview").is_empty());
    let said = error(vcx, &diff).unwrap();
    assert!(said.contains("started elsewhere"), "{said}");
    assert_eq!(pending(vcx).as_deref(), Some("PRR_9"));
    approve(vcx);
    let submitted = json!({"review": "PRR_9", "event": "APPROVE", "body": ""});
    assert_eq!(sent_as(&sent, "submitPullRequestReview"), [submitted]);
}

#[gpui::test]
fn a_merge_is_asked_about_again_when_commits_are_pushed(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let _sent = github(cx, |_, _| None);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (mut pull, base) = repository(d);
    pull.commits = 1;
    let shown = pull.clone();
    let (diff, vcx) = open(cx, d, pull, base.clone());
    let read_as = |vcx: &mut VisualTestContext, pull: &PullRequest| {
        let repo = detente_core::git::Repo::discover(d).unwrap();
        let read = Read::listed(&repo, &base, Some(&pull.head_oid), None).unwrap();
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.update_pull(pull.clone(), base.clone(), read, window, cx)
            })
        });
        vcx.run_until_parked();
        vcx.update(|_, cx| diff.read(cx).pr.merging)
    };
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.show_actions(true, cx);
            d.ask_merge(Some(MergeMethod::Squash), window, cx);
        })
    });
    assert_eq!(read_as(vcx, &shown), Some(MergeMethod::Squash));

    std::fs::write(d.join("b.rs"), "b3\n").unwrap();
    git(d, &["commit", "-qam", "more"]);
    let mut pushed = shown;
    pushed.head_oid = git(d, &["rev-parse", "HEAD"]);
    pushed.commits = 2;
    assert_eq!(read_as(vcx, &pushed), None);
    let said = notice(vcx, &diff);
    let pushed = "a commit was pushed: look at it before you go on";
    assert_eq!(said.as_deref(), Some(pushed));
}

#[gpui::test]
fn what_is_approved_goes_into_the_merge_queue_of_its_base(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let queued = Arc::new(Mutex::new(false));
    let queue = queued.clone();
    let sent = github(cx, move |query, _| {
        if query.contains("issueOrPullRequest") {
            return Some(
                json!({"data": {"repository": {"id": "R_1", "viewerPermission": "WRITE",
                "issueOrPullRequest": {"__typename": "PullRequest", "id": "PR_12",
                    "pullState": "OPEN", "isMergeQueueEnabled": true,
                    "isInMergeQueue": *queue.lock().unwrap(),
                    "mergeQueueEntry": {"position": 1}}}}}),
            );
        }
        query
            .contains("{ ... on PullRequest { updatedAt ")
            .then(|| {
                json!({"data": {"node": {"updatedAt": "2026-12-21T00:00:00Z", "state": "OPEN",
                "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN"}}})
            })
    });
    let dir = tempfile::tempdir().unwrap();
    let (mut pull, base) = repository(dir.path());
    pull.merge_state = Some(MergeState::Blocked);
    let shown = pull.clone();
    let (diff, vcx) = open(cx, dir.path(), pull, base);
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_finish(true, window, cx)));
    vcx.run_until_parked();
    let bounds = vcx.debug_bounds("approve-merge").expect("offered");
    vcx.simulate_click(bounds.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    press(vcx, "secondary-enter");
    vcx.run_until_parked();
    let into = sent_as(&sent, "enqueuePullRequest");
    assert_eq!(into, [json!({"pull": "PR_12", "head": shown.head_oid})]);
    assert!(sent_as(&sent, "mergePullRequest").is_empty());

    // One in the queue already is not offered to be merged.
    *queued.lock().unwrap() = true;
    vcx.update(|_, cx| {
        diff.update(cx, |d, _| d.pull = Some(shown.clone()));
        let card = diff.read(cx).pr.about.clone().unwrap();
        card.update(cx, |card, cx| card.read(cx));
    });
    vcx.run_until_parked();
    let refused =
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.ask_approve_and_merge(window, cx)));
    assert_eq!(refused.unwrap_err(), "it is in the merge queue");
}

#[gpui::test]
fn approving_and_merging_is_refused_when_it_cannot_be(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let sent = github(cx, |_, _| None);
    let dir = tempfile::tempdir().unwrap();
    let (pull, base) = repository(dir.path());
    let shown = pull.clone();
    let (diff, vcx) = open(cx, dir.path(), pull, base);
    let mut ask = |change: &dyn Fn(&mut PullRequest)| {
        let mut pull = shown.clone();
        change(&mut pull);
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.pull = Some(pull);
                let asked = d.ask_approve_and_merge(window, cx);
                assert!(!d.pr.finishing);
                asked.unwrap_err()
            })
        })
    };
    assert_eq!(ask(&|p| p.draft = true), "the pull request is a draft");
    assert_eq!(
        ask(&|p| p.merge_state = Some(MergeState::Conflicts)),
        "it conflicts with main"
    );
    assert_eq!(
        ask(&|p| p.permission = "READ".into()),
        "only those who can write to o/n can merge it"
    );
    assert_eq!(
        ask(&|p| p.viewer_is_author = true),
        "GitHub does not take this on your own pull request"
    );
    assert!(sent_as(&sent, "mutation").is_empty());
}

#[gpui::test]
fn many_files_are_marked_viewed_and_threads_resolved_at_once(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // GitHub refuses b.rs and thread T_3.
    let sent = github(cx, |_, vars| {
        let vars = vars.as_object().unwrap().iter();
        let refused = vars.filter(|(_, value)| *value == "b.rs" || *value == "T_3");
        let errors = refused.map(|(name, _)| json!({"message": "no", "path": [name]}));
        Some(json!({"data": {}, "errors": errors.collect::<Vec<_>>()}))
    });
    let dir = tempfile::tempdir().unwrap();
    let (mut pull, base) = repository(dir.path());
    pull.threads = vec![
        thread("T_1", true),
        thread("T_2", false),
        thread("T_3", true),
    ];
    let (diff, vcx) = open(cx, dir.path(), pull, base);
    let viewed = |vcx: &mut VisualTestContext| -> Vec<bool> {
        vcx.update(|_, cx| {
            let pull = diff.read(cx).pull.as_ref().unwrap();
            let files = pull.files.iter();
            files.map(|f| f.viewed == Viewed::Viewed).collect()
        })
    };

    vcx.dispatch_action(detente_gui::MarkGeneratedViewed);
    vcx.run_until_parked();
    assert_eq!(viewed(vcx), [true, false, false]);
    let notice = vcx.update(|_, cx| diff.read(cx).notice.clone());
    assert_eq!(notice.as_deref(), Some("marked 1 generated file viewed"));
    vcx.dispatch_action(detente_gui::MarkGeneratedViewed);
    vcx.run_until_parked();
    let none = "no generated file is left to view";
    assert_eq!(error(vcx, &diff).as_deref(), Some(none));

    // Only what the filter lists; what GitHub refuses goes back.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_filter("*.rs", window, cx)));
    vcx.dispatch_action(detente_gui::MarkListedViewed);
    vcx.run_until_parked();
    assert_eq!(viewed(vcx), [true, true, false]);
    let refused = error(vcx, &diff).unwrap();
    assert!(
        refused.starts_with("could not mark 1 file viewed"),
        "{refused}"
    );
    let marked = sent_as(&sent, "markFileAsViewed");
    let asked = [
        json!({"pull": "PR_12", "of0": "Cargo.lock"}),
        json!({"pull": "PR_12", "of0": "a.rs", "of1": "b.rs"}),
    ];
    assert_eq!(marked, asked);

    vcx.dispatch_action(detente_gui::ResolveOutdatedThreads);
    vcx.run_until_parked();
    let resolved: Vec<bool> = vcx.update(|_, cx| {
        let pull = diff.read(cx).pull.as_ref().unwrap();
        pull.threads.iter().map(|t| t.resolved).collect()
    });
    assert_eq!(resolved, [true, false, false]);
    let refused = error(vcx, &diff).unwrap();
    assert!(
        refused.starts_with("could not resolve 1 thread"),
        "{refused}"
    );
}

/// A window of a repository in `dir` where `requested` ask for review, but for those reviewed
/// ([`pushed_to`]), not listed yet.
fn asked_for_reviews<'a>(
    cx: &'a mut TestAppContext,
    d: &Path,
    requested: Vec<Value>,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(detente_gui::init);
    cx.update(|cx| cx.set_global(detente_gui::pulls::Recent(None)));
    let (pull, base) = repository(d);
    let origin = "https://github.com/o/n.git";
    git(d, &["remote", "add", "origin", origin]);
    let head = pull.head_oid.clone();
    let (reviewed, requested): (Vec<Value>, Vec<Value>) =
        (requested.into_iter()).partition(|pull| pull["viewerLatestReview"].is_object());
    github(cx, move |query, vars| {
        if query.contains("mutation") {
            return None;
        }
        let Some(number) = vars["number"].as_u64() else {
            return Some(json!({"data": {
                "requested": {"nodes": requested}, "reviewed": {"nodes": reviewed},
                "mine": {"nodes": []},
            }}));
        };
        Some(json!({"data": {"repository": {"pullRequest": {
            "id": format!("PR_{number}"), "number": number, "title": format!("T{number}"),
            "body": "", "url": "u", "state": "OPEN", "isDraft": false,
            "author": {"login": "them"}, "baseRefName": "main", "headRefName": "fix",
            "updatedAt": "t", "baseRefOid": base, "headRefOid": head,
            "additions": 1, "deletions": 1,
            "files": {"pageInfo": {"hasNextPage": false}, "nodes": []},
        }}}}))
    });
    run(
        cx,
        Command::Open {
            repo: d.to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    );
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|_, cx| ws.update(cx, |ws, _| ws.pull_list = None));
    (ws, vcx)
}

/// Pull request `n`, asking for review, from the branch `head` into `base`.
fn asking(n: u64, head: &str, base: &str) -> Value {
    json!({"number": n, "title": format!("T{n}"), "url": "u", "isDraft": false,
        "updatedAt": "t", "author": {"login": "them"}, "baseRefName": base, "headRefName": head})
}

/// Pull request `n`, reviewed and pushed to since.
fn pushed_to(n: u64) -> Value {
    let mut pull = asking(n, &format!("b{n}"), "main");
    pull["headRefOid"] = json!("h1");
    pull["viewerLatestReview"] = json!({"state": "APPROVED", "commit": {"oid": "h0"}});
    pull
}

/// Goes to the next pull request asking for review, giving the one shown then, and the notice.
fn next_asking(ws: &Entity<Workspace>, vcx: &mut VisualTestContext) -> (u64, String) {
    press(vcx, "secondary-alt-n");
    vcx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let ws = ws.read(cx);
        let diff = ws.active_view().unwrap().diff().unwrap().read(cx);
        (
            diff.pull.as_ref().unwrap().number,
            ws.notice.clone().unwrap_or_default(),
        )
    })
}

/// Approves the one shown, giving the one it offers next, with how many are left.
fn approve(ws: &Entity<Workspace>, vcx: &mut VisualTestContext) -> Option<(u64, String, usize)> {
    let diff = vcx.update(|_, cx| ws.read(cx).active_view().unwrap().diff().unwrap().clone());
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| d.submit_from_box(Finish::Approve, window, cx))
    });
    vcx.run_until_parked();
    assert_eq!(error(vcx, &diff), None);
    vcx.update(|_, cx| {
        let next = diff.read(cx).pr.next_review.clone();
        next.map(|next| (next.number, next.title, next.left))
    })
}

#[gpui::test]
fn what_is_begun_while_a_pull_request_is_read_again_is_not_dropped(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let (pull, base) = repository(dir.path());
    let (base_oid, head) = (base.clone(), pull.head_oid.clone());
    github(cx, move |query, _| {
        (!query.contains("mutation")).then(|| {
            json!({"data": {"repository": {"pullRequest": {
                "id": "PR_12", "number": 12, "title": "Newer", "body": "", "url": "u",
                "state": "OPEN", "isDraft": false, "author": {"login": "them"},
                "baseRefName": "main", "headRefName": "fix", "updatedAt": "t",
                "baseRefOid": base_oid, "headRefOid": head, "additions": 1, "deletions": 1,
                "files": {"pageInfo": {"hasNextPage": false}, "nodes": []},
            }}}})
        })
    });
    let (diff, vcx) = open(cx, dir.path(), pull, base);
    let title = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| diff.read(cx).pull.as_ref().unwrap().title.clone())
    };
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            let a = d.files.iter().position(|f| f.path == Path::new("a.rs"));
            d.select(a.unwrap(), window, cx);
            d.refresh_asked(window, cx).unwrap();
            d.scroll_to_line(2, window, cx).unwrap();
            d.open_draft(window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    assert_eq!(title(vcx), "Fix");
    vcx.simulate_input("why");
    let (written, notice) = vcx.update(|_, cx| {
        let d = diff.read(cx);
        (d.draft_text(cx), d.notice.clone())
    });
    assert_eq!(written, "why");
    let changed = "the pull request changed on GitHub; Refresh reads it";
    assert_eq!(notice.as_deref(), Some(changed));
    // Once it is done, what changed shows.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.close_draft(window, cx)));
    vcx.run_until_parked();
    assert_eq!(title(vcx), "Newer");
}

/// GitHub answers the read first, or what was done, by the seed.
#[gpui::test(iterations = 8)]
fn what_is_done_while_a_pull_request_is_read_is_still_said_after(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let (pull, base) = repository(dir.path());
    let (base_oid, head) = (base.clone(), pull.head_oid.clone());
    let refuses = Arc::new(AtomicBool::new(true));
    let refused = refuses.clone();
    let sent = github(cx, move |query, _| {
        if query.contains("mutation") {
            let refused = refused.load(Ordering::Relaxed);
            return refused.then(|| json!({"errors": [{"message": "no"}]}));
        }
        Some(json!({"data": {"repository": {"pullRequest": {
            "id": "PR_12", "number": 12, "title": "Fix", "body": "", "url": "u",
            "state": "OPEN", "isDraft": false, "author": {"login": "them"},
            "baseRefName": "main", "headRefName": "fix", "updatedAt": "t",
            "baseRefOid": base_oid, "headRefOid": head, "additions": 1, "deletions": 1,
            "files": {"pageInfo": {"hasNextPage": false}, "nodes": []},
        }}}}))
    });
    let (diff, vcx) = open(cx, dir.path(), pull, base);
    let closed = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.refresh_asked(window, cx).unwrap();
                d.pull_action(PullAction::Close, window, cx).unwrap();
            })
        });
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            assert!(!d.pr.refreshing && !d.pr.held);
            (d.pr.sync_error.clone(), d.notice.clone())
        })
    };
    assert_eq!(closed(vcx), (Some("could not close: no".into()), None));
    refuses.store(false, Ordering::Relaxed);
    let done = "the pull request was closed".to_owned();
    assert_eq!(closed(vcx), (None, Some(done)));

    // A change found while it is read has it read once more.
    let reads = || sent_as(&sent, "squashMergeAllowed").len();
    let before = reads();
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.refresh_asked(window, cx).unwrap();
            for at in ["T1", "T2"] {
                let status = PullStatus {
                    updated_at: at.into(),
                    checks_state: None,
                    merge_state: None,
                };
                d.polled(status, window, cx);
            }
        })
    });
    vcx.run_until_parked();
    assert_eq!(reads(), before + 2);
}

#[gpui::test]
fn a_diff_limited_to_commits_stays_so_until_the_user_asks_for_more(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (mut pull, base) = repository(d);
    let first = pull.head_oid.clone();
    std::fs::write(d.join("b.rs"), "b3\n").unwrap();
    git(d, &["commit", "-qam", "again"]);
    pull.head_oid = git(d, &["rev-parse", "HEAD"]);
    pull.can_edit = true;
    pull.timeline = vec![TimelineItem {
        at: "2026-12-01T00:00:00Z".into(),
        actor: Some("them".into()),
        event: Event::Review {
            id: "R_1".into(),
            state: "approved".into(),
            body: String::new(),
            url: String::new(),
            can_edit: false,
            hiding: Default::default(),
            reactions: vec![],
        },
    }];
    let (base_oid, head) = (base.clone(), pull.head_oid.clone());
    github(cx, move |query, vars| {
        if query.contains("mutation") {
            let refused = query.contains("mergePullRequest") || vars["labels"] == json!(["L_no"]);
            return refused.then(|| json!({"data": {}, "errors": [{"message": "no"}]}));
        }
        Some(json!({"data": {"repository": {"pullRequest": {
            "id": "PR_12", "number": 12, "title": "Newer", "body": "", "url": "u",
            "state": "OPEN", "isDraft": false, "author": {"login": "them"},
            "baseRefName": "main", "headRefName": "fix", "updatedAt": "t",
            "baseRefOid": base_oid, "headRefOid": head, "additions": 1, "deletions": 1,
            "files": {"pageInfo": {"hasNextPage": false}, "nodes": [
                {"path": "a.rs", "additions": 1, "deletions": 1, "viewerViewedState": "UNVIEWED"}]},
        }}}}))
    });
    let part = (first, pull.head_oid.clone());
    let (diff, vcx) = open(cx, d, pull, base);
    // Does something to the view, then says whether the diff is limited, and the title shown.
    type Does<'a> = &'a dyn Fn(&mut DiffView, &mut Window, &mut Context<DiffView>);
    let after = |vcx: &mut VisualTestContext, does: Does| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| does(d, window, cx)));
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            let title = d.pull.as_ref().unwrap().title.clone();
            (d.pr.full_range.is_some(), title)
        })
    };
    let limit: Does = &|d, window, cx| d.limit(Some(part.clone()), window, cx).unwrap();
    let all: Does = &|d, window, cx| d.limit(None, window, cx).unwrap();
    let (limited, whole) = ((true, "Fix".to_owned()), (false, "Newer".to_owned()));
    assert_eq!(after(vcx, limit), limited);

    // What is done shows at once, and what is refused goes back, without a read that would drop
    // the range.
    let label = |id: &str| PeopleChange::Label {
        label: Choice {
            id: id.into(),
            name: id.into(),
            color: None,
        },
        add: true,
    };
    let labels = |vcx: &mut VisualTestContext| -> Vec<String> {
        vcx.update(|_, cx| {
            let labels = &diff.read(cx).pull.as_ref().unwrap().labels;
            labels.iter().map(|label| label.id.clone()).collect()
        })
    };
    let add = after(vcx, &|d, window, cx| {
        d.change_people(label("L_1"), window, cx).unwrap()
    });
    assert_eq!((add, labels(vcx)), (limited.clone(), vec!["L_1".into()]));
    let refused = after(vcx, &|d, window, cx| {
        for id in ["L_no", "L_2"] {
            d.change_people(label(id), window, cx).unwrap();
        }
    });
    let two = vec!["L_1".to_owned(), "L_2".into()];
    assert_eq!((refused, labels(vcx)), (limited.clone(), two));
    let why = error(vcx, &diff).unwrap();
    assert!(why.starts_with("could not change the labels"), "{why}");
    let dismissed = after(vcx, &|d, window, cx| {
        d.ask_dismiss(Some("R_1"), window, cx);
        d.pr.dismiss_why.update(cx, |why, cx| {
            why.set_value("Fixed since", window, cx);
        });
        d.dismiss_review(window, cx).unwrap();
    });
    assert_eq!(dismissed, limited);
    let changed = after(vcx, &|d, window, cx| {
        d.ask_base(Some("next".into()), cx);
        d.change_base(window, cx).unwrap();
    });
    assert_eq!(changed, limited);
    for action in [PullAction::Merge(MergeMethod::Squash), PullAction::Close] {
        let acted = after(vcx, &|d, window, cx| {
            d.pull_action(action, window, cx).unwrap()
        });
        assert_eq!(acted, limited, "{action:?}");
    }
    vcx.update(|_, cx| {
        let pull = diff.read(cx).pull.as_ref().unwrap();
        assert_eq!(
            (&*pull.base_ref, pull.state),
            ("next", PullState::Closed),
            "shown at once"
        );
        let Event::Review { state, .. } = &pull.timeline[0].event else {
            panic!("no review");
        };
        assert_eq!(state, "dismissed");
    });
    // All that is read once all the changes show, or once the user asks for it.
    assert_eq!(after(vcx, all), whole);
    assert!(after(vcx, limit).0);
    assert_eq!(
        after(vcx, &|d, window, cx| d.refresh_asked(window, cx).unwrap()),
        whole
    );

    // Limited while it is read, with a write that has it read once more, it stays too.
    vcx.update(|_, cx| {
        diff.update(cx, |d, _| {
            d.pull.as_mut().unwrap().title = "Fix".into();
        })
    });
    let meanwhile = after(vcx, &|d, window, cx| {
        d.refresh_asked(window, cx).unwrap();
        d.set_viewed(Path::new("a.rs"), true, cx).unwrap();
        d.limit(Some(part.clone()), window, cx).unwrap();
    });
    assert_eq!(meanwhile, limited);
    assert_eq!(after(vcx, all), whole);
}

#[gpui::test]
fn code_owners_are_those_at_the_pull_requests_base(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    github(cx, |_, _| None);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (mut pull, base) = repository(d);
    let owned_by = |owner: &str| {
        std::fs::write(d.join("CODEOWNERS"), format!("* {owner}\n")).unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", owner]);
        git(d, &["rev-parse", "HEAD"])
    };
    // The base branch went on since, and the pull request changes them.
    let first = owned_by("@fix");
    std::fs::write(d.join("b.rs"), "b3\n").unwrap();
    git(d, &["commit", "-qam", "again"]);
    pull.head_oid = git(d, &["rev-parse", "HEAD"]);
    git(d, &["checkout", "-q", "main"]);
    pull.base_oid = owned_by("@main");
    let part = (first, pull.head_oid.clone());
    let (diff, vcx) = open(cx, d, pull, base);
    let owners = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| diff.read(cx).owners_of(Path::new("b.rs")).to_vec())
    };
    assert_eq!(owners(vcx), ["@main"]);
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.limit(Some(part), window, cx)))
        .unwrap();
    vcx.run_until_parked();
    assert_eq!(owners(vcx), ["@main"]);
}

#[gpui::test]
fn a_box_left_for_another_tab_has_the_keys_again(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    github(cx, |_, _| None);
    let dir = tempfile::tempdir().unwrap();
    let (pull, base) = repository(dir.path());
    let (diff, vcx) = open(cx, dir.path(), pull, base);
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            let a = d.files.iter().position(|f| f.path == Path::new("a.rs"));
            d.select(a.unwrap(), window, cx);
            d.scroll_to_line(2, window, cx).unwrap();
            d.open_draft(window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    vcx.simulate_input("why");
    let written = |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).draft_text(cx));
    let other = Command::Open {
        repo: dir.path().to_path_buf(),
        path: "b.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(vcx, other);
    let ws = vcx.update(|_, cx| cx.global::<Instance>().windows[0].workspace.clone());
    let front = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).shown());
    assert_ne!(front(vcx), Some(1));
    vcx.simulate_input("not ");
    let back = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.focus_view(Some(1), None, window, cx)))
            .unwrap();
        vcx.run_until_parked();
    };
    back(vcx);
    vcx.simulate_input(" so");
    assert_eq!(written(vcx), "why so");

    // Not once it is closed: the keys are the diff's.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.close_draft(window, cx)));
    vcx.run_until_parked();
    let code = vcx.update(|_, cx| ws.read(cx).tabs().last().unwrap().id);
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.focus_view(Some(code), None, window, cx)))
        .unwrap();
    back(vcx);
    let diffs = vcx.update(|window, cx| diff.read(cx).focus_handle(cx).is_focused(window));
    assert!(diffs);
}

#[gpui::test]
fn the_next_pull_request_asking_for_review_opens_until_none_does(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let requested = [1, 2, 3].map(|n| asking(n, &format!("b{n}"), "main"));
    let (ws, vcx) = asked_for_reviews(cx, dir.path(), requested.to_vec());

    // Listed first, when they are not.
    assert_eq!(next_asking(&ws, vcx), (1, String::new()));
    // One passed over still asks.
    assert_eq!(next_asking(&ws, vcx), (2, String::new()));
    assert_eq!(approve(&ws, vcx), Some((3, "T3".into(), 2)));
    assert_eq!(next_asking(&ws, vcx), (3, String::new()));
    assert_eq!(approve(&ws, vcx), Some((1, "T1".into(), 1)));
    assert_eq!(next_asking(&ws, vcx), (1, String::new()));
    assert_eq!(approve(&ws, vcx), None);
    let none = "no other pull request asks for your review";
    assert_eq!(next_asking(&ws, vcx), (1, none.into()));
}

#[gpui::test]
fn the_next_review_goes_on_into_those_pushed_to_since_the_last(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let requested = vec![pushed_to(7), asking(1, "b1", "main"), pushed_to(8)];
    let (ws, vcx) = asked_for_reviews(cx, dir.path(), requested);
    let mut passed = || next_asking(&ws, vcx).0;
    assert_eq!([passed(), passed(), passed(), passed()], [1, 7, 8, 1]);

    let offered = |vcx: &mut VisualTestContext| {
        approve(&ws, vcx);
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let diff = ws.active_view().unwrap().diff().unwrap().read(cx);
            diff.pr.next_review.as_ref().map(|next| next.text())
        })
    };
    let next = offered(vcx);
    assert_eq!(next.as_deref(), Some("#7 T7 (2 pushed since your review)"));
    assert_eq!(next_asking(&ws, vcx).0, 7);
    let next = offered(vcx);
    assert_eq!(
        next.as_deref(),
        Some("#8 T8 (1 pushed since your review)"),
        "one reviewed again is out of it"
    );
    assert_eq!(next_asking(&ws, vcx).0, 8);
    assert_eq!(offered(vcx), None);
}

#[gpui::test]
fn a_stack_asking_for_review_is_reviewed_from_its_lowest_up(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    // main <- a (1) <- b (2) <- c (3) <- d (4), listed the highest first, and 5 on its own.
    let requested = vec![
        asking(4, "d", "c"),
        asking(3, "c", "b"),
        asking(2, "b", "a"),
        asking(1, "a", "main"),
        asking(5, "e", "main"),
    ];
    let (ws, vcx) = asked_for_reviews(cx, dir.path(), requested);
    let mut passed = || next_asking(&ws, vcx).0;
    assert_eq!([passed(), passed(), passed()], [1, 2, 3]);
    // The one on it is next, though what it was on is no longer listed.
    assert_eq!(approve(&ws, vcx), Some((4, "T4".into(), 4)));
    let mut passed = || next_asking(&ws, vcx).0;
    assert_eq!([passed(), passed(), passed(), passed()], [4, 1, 2, 5]);
}

#[gpui::test]
fn a_pull_request_opens_where_it_was_left(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    github(cx, |_, _| None);
    let copies = tempfile::tempdir().unwrap();
    let kept = copies.path().to_path_buf();
    cx.update(|cx| cx.set_global(detente_gui::diff::PullCopies(Some(kept))));
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (pull, base) = repository(d);
    let place = |vcx: &mut VisualTestContext, diff: &Entity<DiffView>| {
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            (d.path().display().to_string(), d.cursor_row())
        })
    };

    let (diff, vcx) = open(cx, d, pull.clone(), base.clone());
    assert_eq!(place(vcx, &diff).0, "Cargo.lock", "the first file");
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.show_file(Path::new("a.rs"), Some(38), window, cx)
        })
    })
    .unwrap();
    let was = place(vcx, &diff);
    assert_eq!(was, ("a.rs".into(), Some(Row::Added { new: 38 })));
    drop(diff);
    let close = |vcx: &mut VisualTestContext| {
        vcx.dispatch_action(detente_gui::CloseTab);
        vcx.run_until_parked();
    };
    close(vcx);

    // As the command line opens it.
    let ws = vcx.update(|_, cx| cx.global::<Instance>().windows[0].workspace.clone());
    let diff = vcx.update(|window, cx| {
        let repo = detente_core::git::Repo::discover(d).unwrap();
        let read = detente_gui::diff::Read::new(&repo, &base, Some(&pull.head_oid), None);
        let (pull, base, read) = (pull.clone(), base.clone(), read.unwrap());
        ws.update(cx, |ws, cx| {
            ws.open_pull(repo, pull, base, read, None, window, cx)
                .unwrap();
            ws.active_view().unwrap().diff().unwrap().clone()
        })
    });
    vcx.run_until_parked();
    assert_eq!(place(vcx, &diff), was);
    let since = vcx.update(|_, cx| diff.read(cx).pr.since_left.clone());
    assert_eq!(since, None);
    drop(diff);
    close(vcx);

    // Commits pushed since are offered.
    std::fs::write(d.join("b.rs"), "b3\n").unwrap();
    git(d, &["commit", "-qam", "more"]);
    let mut pushed = pull.clone();
    pushed.head_oid = git(d, &["rev-parse", "HEAD"]);
    let start = |vcx: &mut VisualTestContext, pull: &PullRequest| {
        let repo = detente_core::git::Repo::discover(d).unwrap();
        let (pull, base) = (pull.clone(), base.clone());
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.start_pull(repo, pull, Some(base), window, cx).unwrap();
                ws.active_view().unwrap().diff().unwrap().clone()
            })
        })
    };
    let diff = start(vcx, &pushed);
    vcx.run_until_parked();
    assert_eq!(place(vcx, &diff), was);
    let since = vcx.update(|_, cx| diff.read(cx).pr.since_left.clone());
    let since = since.expect("something changed since");
    assert_eq!((since.from, since.files), (pull.head_oid.clone(), 1));
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.since_left(window, cx)))
        .unwrap();
    vcx.run_until_parked();
    assert_eq!(place(vcx, &diff).0, "b.rs");
    drop(diff);
    close(vcx);

    // A file no longer changed is not gone to.
    let mut undone = pull.clone();
    git(d, &["checkout", "-q", "HEAD~1"]);
    git(d, &["checkout", "-q", &base, "--", "b.rs"]);
    git(d, &["commit", "-qam", "undo"]);
    undone.head_oid = git(d, &["rev-parse", "HEAD"]);
    let diff = start(vcx, &undone);
    vcx.run_until_parked();
    assert_eq!(place(vcx, &diff).0, "Cargo.lock");
}

#[gpui::test]
fn a_stack_is_named_listed_and_stepped_through(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let stacked = |number: u64, head: &str, base: &str| {
        json!({ "number": number, "title": format!("Part {number}"), "author": { "login": "ann" },
            "isDraft": false, "isCrossRepository": false, "baseRefName": base,
            "headRefName": head })
    };
    // main <- one (11) <- fix (12) <- three (13)
    github(cx, move |query, variables| {
        query.contains("defaultBranchRef").then(|| {
            let mut read = json!({ "defaultBranchRef": { "name": "main" } });
            if variables["down"] == "one" {
                read["down"] = json!({ "nodes": [stacked(11, "one", "main")] });
            }
            if variables["up0"] == "fix" {
                let mut three = stacked(13, "three", "fix");
                three["isDraft"] = true.into();
                let commit = json!({ "statusCheckRollup": { "state": "FAILURE" } });
                three["commits"] = json!({ "nodes": [{ "commit": commit }] });
                read["up0"] = json!({ "nodes": [three] });
            }
            json!({ "data": { "repository": read } })
        })
    });
    let dir = tempfile::tempdir().unwrap();
    let (mut pull, base) = repository(dir.path());
    pull.base_ref = "one".into();
    pull.head_repository = Some("o/n".into());
    let (diff, vcx) = open(cx, dir.path(), pull, base);
    let ws = vcx.update(|_, cx| cx.global::<Instance>().windows[0].workspace.clone());

    let bounds = vcx
        .debug_bounds("stack")
        .expect("the header names the stack");
    vcx.simulate_click(bounds.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    let listed = vcx.update(|_, cx| {
        let palette = ws.read(cx).palette.as_ref().expect("a list");
        let entries = palette.entries.iter();
        let listed = entries.map(|e| (e.title.clone(), e.doc.clone().unwrap()));
        (listed.collect::<Vec<_>>(), palette.chosen)
    });
    let entry = |title: &str, doc: &str| (title.to_owned(), doc.to_owned());
    let all = vec![
        entry("#13 Part 13", "into fix, draft, checks fail"),
        entry("#12 Fix", "into one"),
        entry("#11 Part 11", "into main"),
    ];
    assert_eq!(listed, (all, 1), "the highest first, at the one shown");

    // The tabs' pull requests, and the number of the one in front.
    let tabs = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let pulls = ws.tabs().filter_map(|t| t.view.diff());
            pulls
                .filter_map(|d| d.read(cx).pull.as_ref())
                .map(|p| (p.number, p.title.clone()))
                .collect::<Vec<_>>()
        })
    };
    press(vcx, "down enter");
    let both = [(12, "Fix".to_owned()), (11, "Part 11".to_owned())];
    assert_eq!(tabs(vcx), both);

    vcx.update(|_, cx| diff.update(cx, |d, cx| d.step_stack(1, cx)));
    vcx.run_until_parked();
    assert_eq!(tabs(vcx).last().unwrap().0, 13);
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.step_stack(-1, cx)));
    vcx.run_until_parked();
    assert_eq!(tabs(vcx).len(), 3, "one shown already is gone to");
}

/// GitHub with pull requests 11 (`one`), 12 (`fix`), and 13 (`three`), each opened into the one
/// before it, in stack 5 or in none.
#[derive(Default)]
struct Stacks {
    linked: Mutex<bool>,
    /// Whether the lowest was merged, its branch still there.
    landed: Mutex<bool>,
    /// What each of them is given beside the rest.
    under: Mutex<Value>,
    /// The answers to asking what came of a merge, the last one first.
    merges: Mutex<Vec<Value>>,
    asked: Mutex<Vec<(&'static str, String, Value)>>,
}

impl Stacks {
    fn asked(&self) -> Vec<(&'static str, String, Value)> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }

    fn node(&self, number: u64) -> Value {
        let (head, base) = match number {
            11 => ("one", "main"),
            12 => ("fix", "one"),
            _ => ("three", "fix"),
        };
        let mut node = json!({ "number": number, "title": format!("Part {number}"),
            "author": { "login": "ann" }, "isDraft": false, "isCrossRepository": false,
            "baseRefName": base, "headRefName": head, "state": "OPEN",
            "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN",
            "additions": 3, "deletions": 1 });
        if *self.linked.lock().unwrap() {
            node["stackEntry"] =
                json!({ "position": number - 10, "stack": { "number": 5, "size": 3 } });
        }
        if number == 11 {
            let under = self.under.lock().unwrap();
            for (name, value) in under.as_object().into_iter().flatten() {
                node[name] = value.clone();
            }
        }
        node
    }

    fn graphql(&self, variables: &Value) -> Value {
        let mut read = json!({ "defaultBranchRef": { "name": "main" } });
        if *self.linked.lock().unwrap() {
            let entries: Vec<Value> = (1..=3)
                .map(|at| json!({ "position": at, "pullRequest": self.node(at + 10) }))
                .collect();
            read["pullRequest"] = json!({ "stackEntry": { "position": 2,
                "stack": { "number": 5, "size": 3, "entries": { "nodes": entries } } } });
        }
        if variables["down"] == "one" && *self.landed.lock().unwrap() {
            read["landed"] = json!({ "nodes":
                [{ "number": 11, "baseRefName": "main", "headRefOid": "tip" }] });
            read["base"] = json!({ "target": { "oid": "tip" } });
        } else if variables["down"] == "one" {
            read["down"] = json!({ "nodes": [self.node(11)] });
        }
        if variables["up0"] == "fix" {
            read["up0"] = json!({ "nodes": [self.node(13)] });
        }
        json!({ "data": { "repository": read } })
    }

    fn rest(&self, method: RestMethod, path: &str) -> Result<Vec<u8>, String> {
        let path = path.trim_start_matches("/repos/o/n/").to_owned();
        let (name, body) = match method {
            RestMethod::Get => ("get", Value::Null),
            RestMethod::Post(body) => ("post", body.unwrap_or_default()),
            RestMethod::Put(body) => ("put", body),
            RestMethod::Patch | RestMethod::Delete | RestMethod::DeleteOf(_) => {
                return Err(format!("405: {path}"));
            }
        };
        if path.starts_with("actions/") {
            return Ok(json!({ "workflow_runs": [] }).to_string().into_bytes());
        }
        let merge = path.contains("merge-async");
        self.asked.lock().unwrap().push((name, path, body));
        let answer = match merge {
            true => self.merges.lock().unwrap().pop(),
            false => Some(json!({})),
        };
        match answer {
            // An error of asking.
            Some(Value::String(error)) => Err(error),
            answer => Ok(answer.ok_or("405: not mergeable")?.to_string().into_bytes()),
        }
    }
}

/// Pull request 12 of [`Stacks`] shown with its actions, on a GitHub that has them linked.
fn in_a_stack<'a>(
    cx: &'a mut TestAppContext,
    d: &Path,
    linked: bool,
) -> (Arc<Stacks>, Entity<DiffView>, &'a mut VisualTestContext) {
    let stacks = Stacks {
        linked: Mutex::new(linked),
        ..Stacks::default()
    };
    on_stacks(cx, d, stacks)
}

/// [`in_a_stack`], with the others as `stacks` has them.
fn on_stacks<'a>(
    cx: &'a mut TestAppContext,
    d: &Path,
    stacks: Stacks,
) -> (Arc<Stacks>, Entity<DiffView>, &'a mut VisualTestContext) {
    cx.update(detente_gui::init);
    let stacks = Arc::new(stacks);
    let answers = stacks.clone();
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let (graphql, rest) = (answers.clone(), answers.clone());
            let client = Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap();
                if query.contains("defaultBranchRef") {
                    return Ok(graphql.graphql(&body["variables"]));
                }
                if query.contains("mutation") {
                    let sent = ("graphql", query.to_owned(), body["variables"].clone());
                    graphql.asked.lock().unwrap().push(sent);
                    return Ok(json!({ "data": {} }));
                }
                if query.contains("baseRefName: $branch") {
                    let into = body["variables"]["branch"] == "fix";
                    let nodes: Vec<Value> = (into.then(|| json!({ "id": "PR_13", "number": 13 })))
                        .into_iter()
                        .collect();
                    return Ok(json!({ "data": { "repository": {
                        "pullRequests": { "nodes": nodes } } } }));
                }
                Err("not read".into())
            }));
            Ok(client.with_rest(Box::new(move |method, path| rest.rest(method, path))))
        })));
    });
    let (mut pull, base) = repository(d);
    pull.base_ref = "one".into();
    pull.head_repository = Some("o/n".into());
    pull.head_ref_id = Some("REF_fix".into());
    pull.can_edit = true;
    pull.merge_state = Some(MergeState::Clean);
    let (diff, vcx) = open(cx, d, pull, base);
    (stacks, diff, vcx)
}

fn click(vcx: &mut VisualTestContext, selector: &'static str) {
    let bounds = (vcx.debug_bounds(selector)).unwrap_or_else(|| panic!("no {selector}"));
    vcx.simulate_click(bounds.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
}

fn notice(vcx: &mut VisualTestContext, diff: &Entity<DiffView>) -> Option<String> {
    vcx.update(|_, cx| diff.read(cx).notice.clone())
}

#[gpui::test]
fn the_stack_s_card_shows_and_links_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (stacks, diff, vcx) = in_a_stack(cx, dir.path(), false);
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.show_conversation(true, window, cx)));
    vcx.run_until_parked();

    // The highest first, over the branch they are for.
    let rows = ["stacked-13", "stacked-12", "stacked-11", "stack-base"];
    let tops = rows.map(|row| vcx.debug_bounds(row).expect(row).top());
    assert!(tops.is_sorted(), "{tops:?}");
    assert!(vcx.debug_bounds("unstack").is_none(), "it is not linked");

    *stacks.linked.lock().unwrap() = true;
    click(vcx, "link-stack");
    let linked = json!({ "pull_requests": [11, 12, 13] });
    assert_eq!(stacks.asked(), [("post", "stacks".into(), linked)]);
    let said = notice(vcx, &diff);
    assert_eq!(
        said.as_deref(),
        Some("the pull requests were linked as a stack")
    );
    assert!(vcx.debug_bounds("link-stack").is_none(), "all are linked");

    // Unlinking asks first.
    click(vcx, "unstack");
    assert_eq!(stacks.asked(), []);
    *stacks.linked.lock().unwrap() = false;
    click(vcx, "confirm-unstack");
    let unstacked = ("post", "stacks/5/unstack".into(), Value::Null);
    assert_eq!(stacks.asked(), [unstacked]);
    assert!(vcx.debug_bounds("link-stack").is_some());

    // Folded, only its heading is left.
    click(vcx, "fold-Stack");
    assert!(vcx.debug_bounds("stacked-13").is_none());
    click(vcx, "fold-Stack");
    click(vcx, "stacked-13");
    let front = vcx.update(|_, cx| {
        let ws = cx.global::<Instance>().windows[0].workspace.clone();
        let ws = ws.read(cx);
        let pulls = ws.tabs().filter_map(|t| t.view.diff());
        let numbers = pulls.filter_map(|d| d.read(cx).pull.as_ref().map(|p| p.number));
        numbers.collect::<Vec<_>>()
    });
    assert_eq!(front, [12, 13]);
}

#[gpui::test]
fn one_in_a_stack_merges_with_those_below_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (stacks, diff, vcx) = in_a_stack(cx, dir.path(), true);
    let head = vcx.update(|_, cx| diff.read(cx).pull.as_ref().unwrap().head_oid.clone());
    let merge = |vcx: &mut VisualTestContext, method| {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.show_actions(true, cx);
                d.ask_merge(Some(method), window, cx);
                // Ticked before the ones standing on it were known.
                d.pr.delete_branch = true;
            })
        });
        vcx.run_until_parked();
        for shown in ["stack-note", "branch-kept"] {
            assert!(vcx.debug_bounds(shown).is_some(), "no {shown}");
        }
        assert!(vcx.debug_bounds("delete-branch").is_none());
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.pull_action(PullAction::Merge(method), window, cx)
            })
        })
        .unwrap();
        vcx.run_until_parked();
    };
    let body = json!({ "sha": head, "merge_action": "direct_merge", "merge_method": "squash" });
    let put = ("put", "pulls/12/merge-async".to_owned(), body);
    let pending = json!({ "status": "pending", "details": { "uuid": "u1" } });

    // GitHub is asked again until it has merged them.
    *stacks.merges.lock().unwrap() = vec![json!({ "status": "merged" }), pending.clone(), pending];
    merge(vcx, MergeMethod::Squash);
    assert_eq!(stacks.asked(), std::slice::from_ref(&put));
    let doing = vcx.update(|_, cx| diff.read(cx).pr.acting.clone());
    // Into the branch the lowest is for.
    assert_eq!(doing.as_deref(), Some("Squashing #11 and #12 into main..."));
    let get = ("get", "pulls/12/merge-async/u1".to_owned(), Value::Null);
    for _ in 0..2 {
        vcx.executor().advance_clock(Duration::from_secs(2));
        vcx.run_until_parked();
        assert_eq!(stacks.asked(), std::slice::from_ref(&get));
    }
    let said = notice(vcx, &diff);
    let done = "the pull request was squashed and merged, with #11";
    assert_eq!(said.as_deref(), Some(done), "{:?}", error(vcx, &diff));

    // Also when it once does not say how far it is.
    let open = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            diff.update(cx, |d, _| {
                d.pull.as_mut().unwrap().state = PullState::Open;
            })
        });
    };
    open(vcx);
    let failed = json!("GitHub answered 502 Bad Gateway: no message");
    let pending = json!({ "status": "pending", "details": { "uuid": "u1" } });
    *stacks.merges.lock().unwrap() = vec![json!({ "status": "merged" }), failed, pending];
    merge(vcx, MergeMethod::Squash);
    for _ in 0..2 {
        assert_eq!(notice(vcx, &diff), None);
        vcx.executor().advance_clock(Duration::from_secs(2));
        vcx.run_until_parked();
    }
    assert_eq!(notice(vcx, &diff).as_deref(), Some(done));

    // One queued is said to be, and one refused why.
    open(vcx);
    *stacks.merges.lock().unwrap() = vec![json!({ "status": "enqueued" })];
    merge(vcx, MergeMethod::Squash);
    let said = notice(vcx, &diff);
    let queued = "the pull request was added to the merge queue, with #11";
    assert_eq!(said.as_deref(), Some(queued));
    *stacks.merges.lock().unwrap() =
        vec![json!({ "status": "failed", "details": { "message": "#11 has conflicts" } })];
    merge(vcx, MergeMethod::Squash);
    assert_eq!(
        error(vcx, &diff).as_deref(),
        Some("could not merge: #11 has conflicts")
    );
}

/// The mutations sent, by name, with what they were sent.
fn mutations(stacks: &Stacks) -> Vec<(&'static str, Value)> {
    let names = ["mergePullRequest", "updatePullRequest", "deleteRef"];
    let named = |(_, query, sent): (&'static str, String, Value)| {
        let name = names
            .into_iter()
            .find(|n| query.contains(&format!("{n}(input")));
        Some((name?, sent))
    };
    stacks.asked().into_iter().filter_map(named).collect()
}

#[gpui::test]
fn what_is_opened_into_a_merged_branch_is_moved_as_the_branch_goes(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (stacks, diff, vcx) = in_a_stack(cx, dir.path(), false);
    let moved = [
        (
            "updatePullRequest",
            json!({ "pull": "PR_13", "base": "one" }),
        ),
        ("deleteRef", json!({ "branch": "REF_fix" })),
    ];
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.show_actions(true, cx);
            d.ask_merge(Some(MergeMethod::Squash), window, cx);
        })
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("branch-kept").is_none());
    click(vcx, "delete-branch");
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            assert!(d.pr.delete_branch);
            d.pull_action(PullAction::Merge(MergeMethod::Squash), window, cx)
        })
    })
    .unwrap();
    vcx.run_until_parked();
    let sent = mutations(&stacks);
    assert_eq!(sent[0].0, "mergePullRequest");
    assert_eq!(sent[1..], moved);
    let done =
        "the pull request was squashed and merged, its branch deleted, and #13 opened into one";
    assert_eq!(notice(vcx, &diff).as_deref(), Some(done));

    // Also when it is deleted later.
    vcx.update(|_, cx| {
        diff.update(cx, |d, cx| {
            let pull = d.pull.as_mut().unwrap();
            pull.state = PullState::Merged;
            pull.head_ref_id = Some("REF_fix".into());
            d.show_actions(true, cx);
        })
    });
    vcx.run_until_parked();
    click(vcx, "delete-merged-branch");
    click(vcx, "confirm-delete-branch");
    assert_eq!(mutations(&stacks), moved);
    let done = "the pull request was left without its branch, and #13 opened into one";
    assert_eq!(notice(vcx, &diff).as_deref(), Some(done));
}

#[gpui::test]
fn one_opened_into_a_merged_branch_is_said_to_be_and_goes_on_with_it(
    first: &mut TestAppContext,
    second: &mut TestAppContext,
) {
    fn actions(vcx: &mut VisualTestContext, diff: &Entity<DiffView>) {
        vcx.update(|_, cx| diff.update(cx, |d, cx| d.show_actions(true, cx)));
        vcx.run_until_parked();
    }
    let dir = tempfile::tempdir().unwrap();
    let (_, diff, vcx) = in_a_stack(first, dir.path(), false);
    actions(vcx, &diff);
    assert!(vcx.debug_bounds("follow-base").is_none(), "#11 is open");

    let landed = Stacks {
        landed: Mutex::new(true),
        ..Stacks::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let (stacks, diff, vcx) = on_stacks(second, dir.path(), landed);
    actions(vcx, &diff);
    assert!(vcx.debug_bounds("stack-note").is_some());
    click(vcx, "follow-base");
    let sent = mutations(&stacks);
    assert_eq!(
        sent,
        [(
            "updatePullRequest",
            json!({ "pull": "PR_12", "base": "main" })
        )]
    );
    let done = "the pull request's base is now main";
    assert_eq!(notice(vcx, &diff).as_deref(), Some(done));
}

#[gpui::test]
fn a_merge_that_takes_long_is_left_to_github(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (stacks, diff, vcx) = in_a_stack(cx, dir.path(), true);
    let pending = json!({ "status": "pending", "details": { "uuid": "u1" } });
    *stacks.merges.lock().unwrap() = vec![pending; 100];
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.pull_action(PullAction::Merge(MergeMethod::Merge), window, cx)
        })
    })
    .unwrap();
    for _ in 0..60 {
        vcx.run_until_parked();
        vcx.executor().advance_clock(Duration::from_secs(2));
    }
    vcx.run_until_parked();
    assert!(vcx.update(|_, cx| diff.read(cx).pr.acting.is_none()));
    assert_eq!(stacks.asked().len(), 46, "it is not asked for ever");
}

#[gpui::test]
fn changes_are_marked_read_one_by_one(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let kept = tempfile::tempdir().unwrap();
    let copies = kept.path().to_path_buf();
    cx.update(|cx| cx.set_global(detente_gui::diff::PullCopies(Some(copies.clone()))));
    let sent = github(cx, |_, _| None);
    let dir = tempfile::tempdir().unwrap();
    let (pull, base) = repository(dir.path());
    let repository = pull.repository.clone();
    let (diff, vcx) = open(cx, dir.path(), pull, base);
    let show = |vcx: &mut VisualTestContext, name: &str| {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| d.show_file(Path::new(name), None, window, cx))
        })
        .unwrap();
        vcx.run_until_parked();
    };
    // The file, the change in it, and the lines viewed.
    let place = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            let place = d.change_place().unwrap_or_default();
            let lines = d.progress().unwrap().viewed_lines;
            (d.path().display().to_string(), place, lines)
        })
    };
    let at = |path: &str, change: &str, lines| (path.to_owned(), change.to_owned(), lines);
    let marked = |sent: &Sent, name: &str| sent_as(sent, name).len();
    show(vcx, "a.rs");
    assert_eq!(place(vcx), at("a.rs", "change 1 of 2", 0));
    press(vcx, "x");
    assert_eq!(place(vcx), at("a.rs", "change 2 of 2", 2));
    press(vcx, "shift-space");
    assert_eq!(place(vcx), at("a.rs", "change 1 of 2, read", 2));
    assert_eq!(marked(&sent, "markFileAsViewed"), 0);
    let on_disk = || detente_core::saved::read_hunks(&copies, &repository, 12);
    assert_eq!(on_disk().len(), 1);

    // On a read one the mark goes.
    press(vcx, "x");
    assert_eq!(place(vcx), at("a.rs", "change 1 of 2", 0));
    assert!(on_disk().is_empty());

    // From the last one, the unread one before it; then the file is viewed.
    press(vcx, "space");
    press(vcx, "x");
    assert_eq!(place(vcx), at("a.rs", "change 1 of 2", 2));
    press(vcx, "x");
    assert_eq!(place(vcx), at("b.rs", "change 1 of 1", 4));
    assert_eq!(sent_as(&sent, "markFileAsViewed")[0]["path"], "a.rs");

    // One unread again, the file is not viewed, and its other one stays read.
    show(vcx, "a.rs");
    assert_eq!(place(vcx), at("a.rs", "change 1 of 2, read", 4));
    press(vcx, "x");
    assert_eq!(place(vcx), at("a.rs", "change 1 of 2", 2));
    assert_eq!(marked(&sent, "unmarkFileAsViewed"), 1);
    // Marked not viewed, none of its changes is read.
    press(vcx, "alt-v");
    press(vcx, "alt-v");
    assert_eq!(place(vcx), at("a.rs", "change 1 of 2", 0));

    // Every one the selection touches.
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            let rows = d.diff.rows.len();
            d.extend_by(rows as isize, window, cx);
        })
    });
    press(vcx, "x");
    assert_eq!(place(vcx), at("b.rs", "change 1 of 1", 4));
}

#[gpui::test]
fn a_change_of_the_work_tree_stays_read_until_its_lines_change(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    repository(d);
    let file = d.join("a.rs");
    let text = std::fs::read_to_string(&file).unwrap();
    let write = |two: &str, last: &str| {
        let text = text.replace("new2", two).replace("new38", last);
        std::fs::write(&file, text).unwrap();
    };
    write("mine", "mine");
    let open = Command::OpenDiff {
        repo: d.to_path_buf(),
        base: Some("HEAD".into()),
        rev: None,
        path: None,
        pane: None,
        lines: None,
    };
    run(cx, open);
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let read = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.reload(window, cx).unwrap();
            })
        });
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            let hunks = d.diff.hunks();
            let read = hunks.into_iter().map(|row| d.is_read(row));
            (read.collect::<Vec<_>>(), d.lines_read(Path::new("a.rs")))
        })
    };
    press(vcx, "x");
    assert_eq!(read(vcx), (vec![true, false], 2));
    // Lines over it, and another change, leave it read.
    std::fs::write(
        &file,
        format!("top\n{}", std::fs::read_to_string(&file).unwrap()),
    )
    .unwrap();
    assert_eq!(read(vcx), (vec![false, true, false], 2));
    write("other", "mine");
    assert_eq!(read(vcx), (vec![false, false], 0));
    // Its marks are dropped: back as it was, it is to be read again.
    write("mine", "mine");
    assert_eq!(read(vcx), (vec![false, false], 0));
}

#[gpui::test]
fn a_comment_is_written_on_when_a_question_closes(cx: &mut TestAppContext) {
    use detente_core::command::{Choice, Question};
    cx.update(detente_gui::init);
    github(cx, |_, _| None);
    let dir = tempfile::tempdir().unwrap();
    let (pull, base) = repository(dir.path());
    let (diff, vcx) = open(cx, dir.path(), pull, base);
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            let a = d.files.iter().position(|f| f.path == Path::new("a.rs"));
            d.select(a.unwrap(), window, cx);
            d.scroll_to_line(2, window, cx).unwrap();
            d.open_draft(window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    vcx.simulate_input("why");
    let ask = |free_text| Command::Ask {
        question: Question {
            text: "which?".into(),
            options: vec![Choice {
                label: "a".into(),
                anchor: None,
                patch: None,
            }],
            multiple: false,
            free_text,
        },
    };
    run(vcx, ask(false));
    run(vcx, ask(true));
    vcx.simulate_input(" not");
    // The next one takes an answer in a box of its own.
    for typed in [" ev", "er"] {
        vcx.dispatch_action(detente_gui::DismissQuestion);
        vcx.run_until_parked();
        vcx.simulate_input(typed);
    }
    let written = vcx.update(|_, cx| diff.read(cx).draft_text(cx));
    assert_eq!(written, "why not ever");
}

#[gpui::test]
fn escape_closes_what_is_open_under_the_header(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    github(cx, |_, _| None);
    let dir = tempfile::tempdir().unwrap();
    let (pull, base) = repository(dir.path());
    let (diff, vcx) = open(cx, dir.path(), pull, base);
    vcx.run_until_parked();
    let shown = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let pr = &diff.read(cx).pr;
            [pr.actions_open, pr.finishing]
        })
    };
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            window.focus(&d.focus_handle(cx), cx);
            d.show_actions(true, cx);
        })
    });
    assert_eq!(shown(vcx), [true, false]);
    vcx.simulate_keystrokes("escape");
    assert_eq!(shown(vcx), [false, false]);

    // From the review's box, first back to the diff. What was written is kept.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_finish(true, window, cx)));
    assert_eq!(shown(vcx), [false, true]);
    vcx.simulate_input("fine");
    vcx.simulate_keystrokes("escape");
    assert_eq!(shown(vcx), [false, true]);
    vcx.simulate_keystrokes("escape");
    assert_eq!(shown(vcx), [false, false]);
    assert_eq!(vcx.update(|_, cx| diff.read(cx).summary_text(cx)), "fine");
}

/// Answers GitHub with what `answer` gives for a query: its error when it gives one, else its
/// answer, else a started review.
fn github_that_loses(
    cx: &mut TestAppContext,
    answer: impl Fn(&str) -> Option<Result<Value, String>> + Send + Sync + 'static,
) {
    let answer = Arc::new(answer);
    cx.update(|cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let answer = answer.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap().to_owned();
                answer(&query).unwrap_or_else(|| {
                    Ok(json!({"data": {"addPullRequestReview":
                        {"pullRequestReview": {"id": "PRR_1"}}}}))
                })
            })))
        })))
    });
}

/// `pull` as read with a review of the viewer `me`, who is the author of it when `by` says so.
fn read_with_review(pull: &PullRequest, state: &str, body: &str, by: &str) -> PullRequest {
    let mut read = pull.clone();
    read.viewer = Some(detente_core::github::Person {
        id: "U_me".into(),
        login: "me".into(),
    });
    read.timeline = vec![TimelineItem {
        at: "2099-01-01T00:00:00Z".into(),
        actor: Some(by.into()),
        event: Event::Review {
            id: "PRR_7".into(),
            state: state.into(),
            body: body.into(),
            url: "u".into(),
            can_edit: false,
            hiding: Default::default(),
            reactions: vec![],
        },
    }];
    read
}

#[gpui::test]
fn a_review_whose_answer_was_lost_is_closed_once_the_read_has_it(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    github_that_loses(cx, |query| {
        query
            .contains("submitPullRequestReview")
            .then(|| Err("GitHub did not answer: timeout: global".to_owned()))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (pull, base) = repository(d);
    let (diff, vcx) = open(cx, d, pull.clone(), base.clone());
    let read_with = |vcx: &mut VisualTestContext, state: &str, body: &str, by: &str| {
        let read = read_with_review(&pull, state, body, by);
        let repo = detente_core::git::Repo::discover(d).unwrap();
        let files = Read::listed(&repo, &base, Some(&read.head_oid), None).unwrap();
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.update_pull(read.clone(), base.clone(), files, window, cx)
            })
        });
        vcx.run_until_parked();
    };
    let finishing = |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).pr.finishing);

    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.open_finish(true, window, cx);
            d.set_summary_text("lgtm", window, cx);
            d.submit_from_box(Finish::Approve, window, cx);
        })
    });
    vcx.run_until_parked();
    let said = error(vcx, &diff).unwrap();
    assert!(
        said.starts_with("the review may have been submitted"),
        "{said}"
    );
    assert!(finishing(vcx), "the box is open");

    // Another review, another text, or another author is not it.
    read_with(vcx, "approved", "other", "me");
    read_with(vcx, "approved", "lgtm", "ann");
    read_with(vcx, "commented", "lgtm", "me");
    assert!(finishing(vcx), "still open");

    read_with(vcx, "approved", "lgtm", "me");
    assert!(!finishing(vcx), "closed");
    assert_eq!(vcx.update(|_, cx| diff.read(cx).summary_text(cx)), "");
    assert_eq!(error(vcx, &diff), None);
    assert_eq!(
        notice(vcx, &diff).as_deref(),
        Some("submitted the approval")
    );
}

#[gpui::test]
fn an_equal_review_that_was_there_before_is_not_taken_for_the_lost_one(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    github_that_loses(cx, |query| {
        query
            .contains("submitPullRequestReview")
            .then(|| Err("GitHub did not answer: timeout: global".to_owned()))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (pull, base) = repository(d);
    // The viewer approved before, a few minutes ago by the clocks, and approves again.
    let mut before = read_with_review(&pull, "approved", "", "me");
    before.timeline[0].at = jiff::Timestamp::now().to_string();
    let (diff, vcx) = open(cx, d, before.clone(), base.clone());
    let read_with = |vcx: &mut VisualTestContext, read: &PullRequest| {
        let repo = detente_core::git::Repo::discover(d).unwrap();
        let files = Read::listed(&repo, &base, Some(&read.head_oid), None).unwrap();
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.update_pull(read.clone(), base.clone(), files, window, cx)
            })
        });
        vcx.run_until_parked();
    };
    let finishing = |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).pr.finishing);
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.open_finish(true, window, cx);
            d.submit_from_box(Finish::Approve, window, cx);
        })
    });
    vcx.run_until_parked();
    assert!(error(vcx, &diff).is_some());

    read_with(vcx, &before);
    assert!(finishing(vcx), "the approval that was there is not it");
    assert_eq!(notice(vcx, &diff), None);

    let mut again = before.clone();
    let mut second = again.timeline[0].clone();
    if let Event::Review { id, .. } = &mut second.event {
        *id = "PRR_8".into();
    }
    again.timeline.push(second);
    read_with(vcx, &again);
    assert!(!finishing(vcx), "a new one is");
}

#[gpui::test]
fn an_approval_whose_answer_was_lost_goes_on_with_its_merge_once_found(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    github_that_loses(cx, |query| {
        query
            .contains("submitPullRequestReview")
            .then(|| Err("GitHub did not answer: timeout: global".to_owned()))
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (pull, base) = repository(d);
    let (diff, vcx) = open(cx, d, pull.clone(), base.clone());
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.open_finish(true, window, cx);
            d.submit_from_box(Finish::Merge(MergeMethod::Squash), window, cx);
        })
    });
    vcx.run_until_parked();
    assert!(error(vcx, &diff).is_some());

    let read = read_with_review(&pull, "approved", "", "me");
    let repo = detente_core::git::Repo::discover(d).unwrap();
    let files = Read::listed(&repo, &base, Some(&read.head_oid), None).unwrap();
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.update_pull(read, base.clone(), files, window, cx)
        })
    });
    let doing = vcx.update(|_, cx| diff.read(cx).pr.acting.clone());
    assert!(
        doing.is_some_and(|doing| doing.starts_with("Approved.")),
        "the merge goes on"
    );
}

#[gpui::test]
fn an_approval_found_later_is_not_followed_by_the_merge(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    // GitHub's answer to the first is lost, and it refuses the next, having that.
    let sends = std::sync::atomic::AtomicUsize::new(0);
    github_that_loses(cx, move |query| {
        query.contains("submitPullRequestReview").then(|| {
            let before = sends.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Err(match before % 2 {
                0 => "GitHub did not answer: timeout: global".to_owned(),
                _ => "it was submitted".to_owned(),
            })
        })
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (pull, base) = repository(d);
    let (diff, vcx) = open(cx, d, pull.clone(), base.clone());
    let read = |vcx: &mut VisualTestContext, read: &PullRequest| {
        let repo = detente_core::git::Repo::discover(d).unwrap();
        let files = Read::listed(&repo, &base, Some(&read.head_oid), None).unwrap();
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.update_pull(read.clone(), base.clone(), files, window, cx);
                d.pr.acting.clone()
            })
        })
    };
    let submit = |vcx: &mut VisualTestContext, finish: Finish| {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.open_finish(true, window, cx);
                d.submit_from_box(finish, window, cx);
            })
        });
        vcx.run_until_parked();
        error(vcx, &diff).unwrap()
    };
    let approved = read_with_review(&pull, "approved", "", "me");
    let mut without = approved.clone();
    without.timeline.clear();
    let merge = Finish::Merge(MergeMethod::Squash);
    let not_merged = Some("submitted the approval, and did not merge after it");

    // Sent again, GitHub refuses it: the first one is found, and what was asked for is done.
    submit(vcx, merge);
    let refused = submit(vcx, Finish::Approve);
    assert_eq!(refused, "could not submit the review: it was submitted");
    assert_eq!(read(vcx, &approved), None);
    assert_eq!(notice(vcx, &diff).as_deref(), not_merged);
    assert_eq!(error(vcx, &diff), None);
    assert!(!vcx.update(|_, cx| diff.read(cx).pr.finishing));

    // The first read did not have it, the box was closed, or it is found after a while.
    let later: [&dyn Fn(&mut VisualTestContext); 3] = [
        &|vcx| assert_eq!(read(vcx, &without), None),
        &|vcx| vcx.update(|window, cx| diff.update(cx, |d, cx| d.open_finish(false, window, cx))),
        &|vcx| vcx.executor().advance_clock(Duration::from_secs(121)),
    ];
    for wait in later {
        read(vcx, &without);
        submit(vcx, merge);
        wait(vcx);
        assert_eq!(read(vcx, &approved), None);
        assert_eq!(notice(vcx, &diff).as_deref(), not_merged);
        submit(vcx, Finish::Approve);
    }
}

#[gpui::test]
fn what_is_approved_is_merged_though_its_tab_is_closed(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let states = Arc::new(Mutex::new(vec!["CLEAN", "BLOCKED"]));
    let sent = github(cx, move |query, _| {
        if !query.contains("{ ... on PullRequest { updatedAt ") {
            return None;
        }
        Some(json!({"data": {"node": {
            "updatedAt": "2026-12-21T00:00:00Z", "state": "OPEN", "mergeable": "MERGEABLE",
            "mergeStateStatus": states.lock().unwrap().pop(),
        }}}))
    });
    let dir = tempfile::tempdir().unwrap();
    let (mut pull, base) = repository(dir.path());
    pull.merge_methods = vec![MergeMethod::Squash];
    pull.merge_state = Some(MergeState::Blocked);
    let (diff, vcx) = open(cx, dir.path(), pull, base);
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.ask_approve_and_merge(window, cx)))
        .unwrap();
    vcx.run_until_parked();
    press(vcx, "secondary-enter");
    assert!(vcx.update(|_, cx| diff.read(cx).pr.acting.is_some()));
    let kept = diff.downgrade();
    drop(diff);
    let ws = vcx.update(|_, cx| cx.global::<Instance>().windows[0].workspace.clone());
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.close(1, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    assert!(sent_as(&sent, "mergePullRequest").is_empty());

    vcx.executor().advance_clock(Duration::from_secs(2));
    vcx.run_until_parked();
    assert_eq!(sent_as(&sent, "mergePullRequest").len(), 1);
    let said = vcx.update(|_, cx| ws.read(cx).notice.clone());
    let merged = "#12: the pull request was squashed and merged";
    assert_eq!(said.as_deref(), Some(merged));
    vcx.executor().advance_clock(Duration::from_secs(60));
    vcx.run_until_parked();
    assert!(kept.upgrade().is_none(), "it is kept no longer");
}

#[gpui::test]
fn quitting_waits_for_the_merge_after_an_approval(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let states = Arc::new(Mutex::new(vec!["BLOCKED"]));
    let next = states.clone();
    let sent = github(cx, move |query, _| {
        if !query.contains("{ ... on PullRequest { updatedAt ") {
            return None;
        }
        let state = next.lock().unwrap().pop().unwrap_or("CLEAN");
        Some(json!({"data": {"node": {
            "updatedAt": "2026-12-21T00:00:00Z", "state": "OPEN", "mergeable": "MERGEABLE",
            "mergeStateStatus": state,
        }}}))
    });
    let dir = tempfile::tempdir().unwrap();
    let (mut pull, base) = repository(dir.path());
    pull.merge_methods = vec![MergeMethod::Squash];
    pull.merge_state = Some(MergeState::Blocked);
    let (diff, vcx) = open(cx, dir.path(), pull, base);
    let approve = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.ask_approve_and_merge(window, cx)))
            .unwrap();
        vcx.run_until_parked();
        press(vcx, "secondary-enter");
    };
    let quits = std::rc::Rc::new(std::cell::Cell::new(0));
    let quit_when_done = |vcx: &mut VisualTestContext| {
        let quits = quits.clone();
        let end = move |_: &mut gpui::App| quits.set(quits.get() + 1);
        vcx.update(|_, cx| detente_gui::guard::quit_then(cx, end));
        vcx.run_until_parked();
        let (title, detail) = vcx.pending_prompt().expect("a question");
        assert_eq!(title, "Quit before GitHub has it?");
        assert_eq!(
            detail,
            "Approved. Squashing it into main... GitHub may not get all of it if detente \
             quits now."
        );
        vcx.simulate_prompt_answer("Quit When Done");
        vcx.run_until_parked();
    };
    approve(vcx);
    quit_when_done(vcx);
    assert_eq!(quits.get(), 0);
    for _ in 0..3 {
        vcx.executor().advance_clock(Duration::from_secs(1));
        vcx.run_until_parked();
    }
    assert_eq!(sent_as(&sent, "mergePullRequest").len(), 1);
    assert_eq!(quits.get(), 1);

    // It does not when it is not merged, for that to be read.
    vcx.update(|_, cx| {
        diff.update(cx, |d, _| {
            d.pull.as_mut().unwrap().state = PullState::Open;
        })
    });
    *states.lock().unwrap() = vec!["DIRTY", "BLOCKED"];
    approve(vcx);
    quit_when_done(vcx);
    for _ in 0..3 {
        vcx.executor().advance_clock(Duration::from_secs(1));
        vcx.run_until_parked();
    }
    assert_eq!(sent_as(&sent, "mergePullRequest").len(), 1);
    let error = error(vcx, &diff).unwrap();
    assert!(error.starts_with("approved, but not merged: "), "{error}");
    assert_eq!(quits.get(), 1);
}

#[gpui::test]
fn some_commits_changes_are_not_all_of_a_file(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let sent = github(cx, |_, _| None);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (mut pull, base) = repository(d);
    let first = pull.head_oid.clone();
    let text = std::fs::read_to_string(d.join("a.rs")).unwrap();
    std::fs::write(d.join("a.rs"), text.replace("new2\n", "newer2\n")).unwrap();
    std::fs::write(d.join("b.rs"), "b3\n").unwrap();
    git(d, &["commit", "-qam", "again"]);
    pull.head_oid = git(d, &["rev-parse", "HEAD"]);
    pull.reviewed_oid = Some(first.clone());
    let part = (first, pull.head_oid.clone());
    let (diff, vcx) = open(cx, d, pull, base);
    let shown = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| diff.read(cx).path().display().to_string())
    };
    let marked = |sent: &Sent| {
        let marked = sent_as(sent, "markFileAsViewed").into_iter();
        marked.map(|vars| vars["path"].clone()).collect::<Vec<_>>()
    };
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.limit(Some(part), window, cx)))
        .unwrap();
    assert_eq!(shown(vcx), "a.rs");

    // The next one shows, and none is marked.
    press(vcx, "v");
    assert_eq!(shown(vcx), "b.rs");
    press(vcx, "v");
    let notice = vcx.update(|_, cx| diff.read(cx).notice.clone());
    assert_eq!(notice.as_deref(), Some("no file after this one"));
    vcx.dispatch_action(detente_gui::ToggleViewed);
    vcx.run_until_parked();
    let why = error(vcx, &diff).unwrap();
    assert!(
        why.starts_with("these are not all the file's changes"),
        "{why}"
    );
    assert_eq!(marked(&sent), [Value::Null; 0]);

    // A comment on a line put in place of another is on the new one: the old one's number is of
    // the commit the part starts from.
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.pr.sync_error = None;
            assert!(matches!(
                d.diff.rows[..],
                [Row::Removed { .. }, Row::Added { .. }]
            ));
            // Refused on the old line alone, where the cursor stays.
            d.comment_on(0, window, cx);
            assert_eq!(
                (d.drafting.clone(), d.pr.sync_error.take().is_some()),
                (None, true)
            );
        })
    });
    press(vcx, "shift-down");
    press(vcx, "c");
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            assert_eq!(d.drafting, Some(0..2));
            d.set_draft_text("why?", window, cx);
            d.post_draft(true, window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    let thread = &sent_as(&sent, "addPullRequestReviewThread(")[0];
    assert_eq!(
        (&thread["line"], &thread["side"]),
        (&json!(1), &json!("RIGHT"))
    );
    assert!(
        thread["startLine"].is_null() && thread["startSide"].is_null(),
        "{thread}"
    );
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.close_draft(window, cx)));

    // What changed since the review is all there is left to see.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.since_review(window, cx)))
        .unwrap();
    vcx.run_until_parked();
    let at = shown(vcx);
    press(vcx, "v");
    assert_eq!(marked(&sent), [json!(at)]);
}
