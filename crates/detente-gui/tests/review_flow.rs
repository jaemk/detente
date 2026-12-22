//! Getting through a review in fewer steps: one key per step, approving and merging at once, and
//! marking many files or threads at once (REVIEW-3, REVIEW-5, REVIEW-6).

use std::path::Path;
use std::process::Command as Process;
use std::sync::{Arc, Mutex};

use detente_core::command::{Command, Request, Target};
use detente_core::github::{
    Client, MergeMethod, MergeState, PullFile, PullRequest, Repository, ReviewComment,
    ReviewThread, Side, Viewed,
};
use detente_gui::diff::{DiffView, Finish, GitHub};
use detente_gui::instance::{self, Instance};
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
            reactions: vec![],
        }],
    }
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
    let request = Request {
        id: 1,
        target: Target::Focused,
        session: None,
        named: false,
        command: opens,
    };
    let running = cx.update(|cx| cx.spawn(async move |cx| instance::run(None, request, cx).await));
    cx.foreground_executor().block_test(running).unwrap();
    cx.run_until_parked();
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
        if !query.contains("statusCheckRollup { state } } } } } }") {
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
                d.pr.sync_error = None;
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

    // The approval is not counted at once.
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
        let refused = vars["path"] == "b.rs" || vars.to_string().contains("T_3");
        refused.then(|| json!({"errors": [{"message": "no"}]}))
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
    let marked: Vec<_> = marked.iter().map(|v| v["path"].as_str().unwrap()).collect();
    assert_eq!(marked, ["Cargo.lock", "a.rs", "b.rs"]);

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
