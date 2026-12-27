//! Fetching, pulling, and pushing the shown repository's branch (GITOPS-3), in gpui's headless
//! test platform.

use std::path::{Path, PathBuf};
use std::process::Command as Std;
use std::time::Duration;

use detente_core::command::{Command, Outcome, Request, Target};
use detente_core::git::Repo;
use detente_core::remotes::Push;
use detente_core::resolution::Session;
use detente_gui::instance::Instance;
use detente_gui::remotes::Sync;
use detente_gui::workspace::Workspace;
use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Std::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn commit(dir: &Path, text: &str) {
    std::fs::write(dir.join("a.rs"), text).unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", text.trim()]);
}

/// A bare repository and two clones of it on `main`, which has one commit.
fn clones() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "--bare", "-b", "main", "hub"]);
    let clone = |name: &str| {
        git(d, &["clone", "-q", "hub", name]);
        let clone = d.join(name);
        for (name, value) in [
            ("user.name", "Me"),
            ("user.email", "me@example.com"),
            ("commit.gpgsign", "false"),
            ("pull.rebase", "false"),
        ] {
            git(&clone, &["config", name, value]);
        }
        clone
    };
    let ours = clone("ours");
    git(&ours, &["switch", "-qC", "main"]);
    commit(&ours, "one\n");
    git(&ours, &["push", "-q", "-u", "origin", "main"]);
    let theirs = clone("theirs");
    (dir, ours, theirs)
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    d: &Path,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(detente_gui::init);
    open_in(cx, d, Target::Focused)
}

fn open_in<'a>(
    cx: &'a mut TestAppContext,
    d: &Path,
    target: Target,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let request = Request {
        id: 1,
        target,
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
    let running = cx
        .update(|cx| cx.spawn(async move |cx| detente_gui::instance::run(None, request, cx).await));
    let opened = cx.foreground_executor().block_test(running);
    assert!(matches!(opened, Ok(Outcome::Opened { .. })), "{opened:?}");
    cx.run_until_parked();
    let w = cx.update(|cx| cx.global::<Instance>().windows.last().unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    (w.workspace.clone(), vcx)
}

fn click(vcx: &mut VisualTestContext, name: &'static str) {
    let at = vcx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("no {name}"));
    vcx.simulate_click(at.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
}

fn notice(vcx: &mut VisualTestContext, ws: &Entity<Workspace>) -> String {
    vcx.update(|_, cx| ws.read(cx).notice.clone())
        .unwrap_or_default()
}

#[gpui::test]
fn the_counts_beside_the_branch_pull_and_push(cx: &mut TestAppContext) {
    let (_dir, ours, theirs) = clones();
    let (ws, vcx) = open(cx, &ours);
    for name in ["tree-pull", "tree-push"] {
        assert!(vcx.debug_bounds(name).is_none(), "{name}: up to date");
    }

    commit(&theirs, "two\n");
    git(&theirs, &["push", "-q"]);
    vcx.dispatch_action(detente_gui::FetchBranch);
    vcx.run_until_parked();
    let said = "fetched: main is 1 commit behind origin/main";
    assert_eq!(notice(vcx, &ws), said);
    click(vcx, "tree-pull");
    let said = "pulled 1 commit from origin/main into main";
    assert_eq!(notice(vcx, &ws), said);
    assert!(vcx.debug_bounds("tree-pull").is_none());
    assert_eq!(std::fs::read_to_string(ours.join("a.rs")).unwrap(), "two\n");

    // Beside the changed files too, where a commit is made.
    git(&ours, &["commit", "-q", "--allow-empty", "-m", "ours"]);
    std::fs::write(ours.join("a.rs"), "three\n").unwrap();
    for action in [
        &detente_gui::ShowChanges as &dyn gpui::Action,
        &detente_gui::FetchBranch,
    ] {
        vcx.update(|window, cx| window.dispatch_action(action.boxed_clone(), cx));
        vcx.run_until_parked();
    }
    assert!(vcx.debug_bounds("commit-box").is_some());
    click(vcx, "tree-push");
    assert_eq!(notice(vcx, &ws), "pushed 1 commit to origin/main");
    assert!(vcx.debug_bounds("tree-push").is_none());

    // A branch on no remote can be pushed, and has an upstream from then on.
    git(&ours, &["switch", "-qc", "fix"]);
    vcx.dispatch_action(detente_gui::FetchBranch);
    vcx.run_until_parked();
    click(vcx, "tree-push");
    let said = "pushed fix to origin/fix, its upstream now";
    assert_eq!(notice(vcx, &ws), said);
    assert!(vcx.debug_bounds("tree-push").is_none());

    // So can one deleted there since.
    git(&theirs, &["push", "-q", "origin", ":fix"]);
    vcx.dispatch_action(detente_gui::FetchBranch);
    vcx.run_until_parked();
    ws.read_with(vcx, |ws, _| {
        let checkout = ws.tree.checkout.clone().unwrap();
        let said = "on branch fix, tracking origin/fix, which is gone";
        assert_eq!(checkout.describe(), said);
    });
    click(vcx, "tree-push");
    let said = "pushed fix to origin/fix, which was gone";
    assert_eq!(notice(vcx, &ws), said);
    assert!(vcx.debug_bounds("tree-push").is_none());
}

#[gpui::test]
fn a_forced_push_is_asked_about(cx: &mut TestAppContext) {
    let (_dir, ours, _) = clones();
    let (_ws, vcx) = open(cx, &ours);
    git(&ours, &["commit", "-q", "--amend", "-m", "better"]);
    let there = || git(&ours, &["log", "-1", "--format=%s", "origin/main"]);
    vcx.dispatch_action(detente_gui::PushBranch);
    vcx.run_until_parked();
    let (title, detail) = vcx.pending_prompt().expect("a question");
    assert_eq!(title, "Replace what origin/main has?");
    assert!(detail.ends_with("amended, rebased, or reset."), "{detail}");
    vcx.simulate_prompt_answer("Cancel");
    vcx.run_until_parked();
    assert_eq!(there(), "one");

    vcx.dispatch_action(detente_gui::ForcePush);
    vcx.run_until_parked();
    let (title, detail) = vcx.pending_prompt().expect("a question");
    assert_eq!(title, "Push main with force?");
    let replaces = "It replaces origin/main with main of ours. ";
    assert!(detail.starts_with(replaces), "{detail}");
    vcx.simulate_prompt_answer("Cancel");
    vcx.run_until_parked();
    assert_eq!(there(), "one");
    // It is offered in the place of a pull.
    for name in ["tree-pull", "tree-push"] {
        assert!(vcx.debug_bounds(name).is_none(), "{name}");
    }
    click(vcx, "tree-force-push");
    vcx.simulate_prompt_answer("Push with Force");
    vcx.run_until_parked();
    assert_eq!(there(), "better");
    assert!(vcx.debug_bounds("tree-force-push").is_none());
}

#[gpui::test]
fn a_push_leads_to_the_pull_or_fetch_it_needs(cx: &mut TestAppContext) {
    let (_dir, ours, theirs) = clones();
    commit(&theirs, "theirs\n");
    git(&theirs, &["push", "-q"]);
    std::fs::write(ours.join("b.rs"), "b\n").unwrap();
    git(&ours, &["add", "."]);
    git(&ours, &["commit", "-qm", "ours"]);
    git(&ours, &["config", "--unset", "pull.rebase"]);
    git(&ours, &["config", "pull.ff", "only"]);
    let (ws, vcx) = open(cx, &ours);
    let asked = |vcx: &mut VisualTestContext, answer: &str| {
        vcx.run_until_parked();
        let (title, _) = vcx.pending_prompt().expect("a question");
        vcx.simulate_prompt_answer(answer);
        vcx.run_until_parked();
        title
    };
    let log = |rev: &str| git(&ours, &["log", "--format=%s", rev]);

    // With force it is not known what would be lost, and without there is something to pull.
    vcx.dispatch_action(detente_gui::ForcePush);
    assert_eq!(asked(vcx, "Push with Force"), "Push main with force?");
    assert_eq!(asked(vcx, "Cancel"), "Fetch from origin/main first?");
    assert_eq!(log("origin/main"), "one");
    vcx.dispatch_action(detente_gui::PushBranch);
    assert_eq!(asked(vcx, "Pull"), "Pull from origin/main first?");
    assert_eq!(log("origin/main"), "theirs\none");
    assert_eq!(log("main"), "ours\none");
    assert_eq!(asked(vcx, "Rebase"), "Merge or rebase main?");
    assert_eq!(log("main"), "ours\ntheirs\none");
    vcx.dispatch_action(detente_gui::PushBranch);
    vcx.run_until_parked();
    assert_eq!(notice(vcx, &ws), "pushed 1 commit to origin/main");
}

#[gpui::test]
fn a_push_to_another_branch_than_the_upstream_leads_to_that_one(cx: &mut TestAppContext) {
    let (_dir, ours, theirs) = clones();
    git(&theirs, &["switch", "-qc", "fix"]);
    commit(&theirs, "theirs\n");
    git(&theirs, &["push", "-q", "origin", "fix"]);
    let ask = |vcx: &mut VisualTestContext| {
        vcx.dispatch_action(detente_gui::PushBranch);
        vcx.run_until_parked();
        vcx.pending_prompt().expect("a question")
    };
    let log = |rev: &str| git(&ours, &["log", "--format=%s", rev]);

    // Without an upstream the pull makes it one.
    git(&ours, &["switch", "-qc", "fix"]);
    git(&ours, &["commit", "-q", "--allow-empty", "-m", "ours"]);
    let (ws, vcx) = open(cx, &ours);
    let (title, detail) = ask(vcx);
    assert_eq!(title, "Pull from origin/fix first?");
    assert!(detail.contains("makes it the upstream of fix"), "{detail}");
    vcx.simulate_prompt_answer("Pull");
    vcx.run_until_parked();
    let upstream = git(&ours, &["rev-parse", "--abbrev-ref", "fix@{upstream}"]);
    assert_eq!(upstream, "origin/fix");
    assert_eq!(log("origin/fix"), "theirs\none");
    let said = notice(vcx, &ws);
    assert!(said.contains("from origin/fix"), "{said}");
}

#[gpui::test]
fn what_failed_stays_until_something_is_begun_again(cx: &mut TestAppContext) {
    let (_dir, ours, _) = clones();
    git(&ours, &["branch", "--unset-upstream"]);
    let (ws, vcx) = open(cx, &ours);
    vcx.dispatch_action(detente_gui::PullBranch);
    vcx.run_until_parked();
    let refused = "could not pull: main has no upstream";
    vcx.executor().advance_clock(Duration::from_secs(60));
    vcx.run_until_parked();
    assert_eq!(notice(vcx, &ws), refused);
    vcx.dispatch_action(detente_gui::ForcePush);
    vcx.run_until_parked();
    assert!(vcx.pending_prompt().is_some());
    assert_eq!(notice(vcx, &ws), "");
}

#[gpui::test]
fn a_fork_s_branch_goes_to_the_fork(cx: &mut TestAppContext) {
    let (_dir, ours, _) = clones();
    let fork = ours.with_file_name("fork");
    git(&ours, &["clone", "-q", "--bare", "../hub", "../fork"]);
    git(&fork, &["branch", "fix", "main"]);
    let url = fork.to_str().unwrap();
    git(&ours, &["switch", "-qc", "them/fix"]);
    for (name, value) in [("remote", url), ("merge", "refs/heads/fix")] {
        git(
            &ours,
            &["config", &format!("branch.them/fix.{name}"), value],
        );
    }
    commit(&ours, "more\n");
    let (ws, vcx) = open(cx, &ours);
    // As `gh` left it, nothing says how far the two are apart until it is fetched or pushed.
    ws.read_with(vcx, |ws, _| {
        let head = ws.tree.checkout.clone().unwrap().head;
        assert!(head.uncounted && head.ahead == 0);
    });
    click(vcx, "tree-push");
    assert_eq!(notice(vcx, &ws), format!("pushed them/fix to {url}/fix"));
    assert!(vcx.debug_bounds("tree-push").is_none());
    let at = |rev: &str| git(&ours, &["rev-parse", rev]);
    assert_eq!(git(&fork, &["rev-parse", "fix"]), at("HEAD"));

    // One checked out before that was set asks where to.
    git(&ours, &["switch", "-q", "--detach"]);
    commit(&ours, "theirs\n");
    let head = at("HEAD");
    git(
        &ours,
        &["update-ref", "refs/detente/pull/o/n/7/head", &head],
    );
    git(&ours, &["switch", "-q", "-c", "them/other", &head]);
    for (answer, there) in [("Cancel", ""), ("Push as New Branch", "origin/them/other")] {
        vcx.dispatch_action(detente_gui::PushBranch);
        vcx.run_until_parked();
        let (title, detail) = vcx.pending_prompt().expect("a question");
        assert_eq!(title, "Push them/other to origin as a new branch?");
        assert!(detail.contains("the head of o/n#7"), "{detail}");
        vcx.simulate_prompt_answer(answer);
        vcx.run_until_parked();
        let pushed = ["branch", "-r", "--list", "origin/them/*"];
        assert_eq!(git(&ours, &pushed), there);
    }
}

#[gpui::test]
fn conflicts_in_front_are_of_the_repository_pushed(cx: &mut TestAppContext) {
    let ((_dir, first, _), (_other, second, _)) = (clones(), clones());
    let (ws, vcx) = open(cx, &first);
    commit(&first, "first\n");
    commit(&second, "second\n");
    let repo = Repo::discover(&second).unwrap();
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_conflicts(Session::default(), Some(repo), window, cx)
        })
    })
    .unwrap();
    vcx.run_until_parked();
    vcx.dispatch_action(detente_gui::PushBranch);
    vcx.run_until_parked();
    assert_eq!(notice(vcx, &ws), "pushed 1 commit to origin/main");
    let there = |clone: &Path| git(clone, &["log", "-1", "--format=%s", "origin/main"]);
    assert_eq!(
        (there(&first), there(&second)),
        ("one".into(), "second".into())
    );

    // The settings are of no repository: the tree still lists that one.
    commit(&second, "third\n");
    vcx.dispatch_action(detente_gui::ShowSettings);
    vcx.run_until_parked();
    vcx.dispatch_action(detente_gui::PushBranch);
    vcx.run_until_parked();
    assert_eq!(
        (there(&first), there(&second)),
        ("one".into(), "third".into())
    );
}

#[gpui::test]
fn a_pull_that_conflicts_shows_the_conflicts(cx: &mut TestAppContext) {
    let (_dir, ours, theirs) = clones();
    commit(&theirs, "theirs\n");
    git(&theirs, &["push", "-q"]);
    commit(&ours, "ours\n");
    let (ws, vcx) = open(cx, &ours);
    vcx.dispatch_action(detente_gui::PullBranch);
    vcx.run_until_parked();
    assert!(shows_conflicts(vcx, &ws), "{}", notice(vcx, &ws));
}

fn shows_conflicts(vcx: &mut VisualTestContext, ws: &Entity<Workspace>) -> bool {
    vcx.update(|_, cx| (ws.read(cx).active_view()).is_some_and(|v| v.conflicts().is_some()))
}

#[gpui::test]
fn a_pull_that_conflicts_with_stashed_changes_says_so(cx: &mut TestAppContext) {
    let (_dir, ours, theirs) = clones();
    git(&ours, &["config", "merge.autoStash", "true"]);
    commit(&theirs, "theirs\n");
    git(&theirs, &["push", "-q"]);
    std::fs::write(ours.join("a.rs"), "mine\n").unwrap();
    let (ws, vcx) = open(cx, &ours);
    vcx.dispatch_action(detente_gui::PullBranch);
    vcx.run_until_parked();
    assert!(shows_conflicts(vcx, &ws));
    let said = notice(vcx, &ws);
    assert!(said.starts_with("pulled 1 commit from origin/main into main, but your uncommitted"));
    assert!(!vcx.update(|_, cx| ws.read(cx).notice_is_good()));
}

#[gpui::test]
fn a_pull_offers_to_stash_the_changes_in_its_way(cx: &mut TestAppContext) {
    let (_dir, ours, theirs) = clones();
    commit(&theirs, "theirs\n");
    git(&theirs, &["push", "-q"]);
    std::fs::write(ours.join("a.rs"), "mine\n").unwrap();
    let (ws, vcx) = open(cx, &ours);
    let pull = |vcx: &mut VisualTestContext, answer: &str| {
        vcx.dispatch_action(detente_gui::PullBranch);
        vcx.run_until_parked();
        let (title, _) = vcx.pending_prompt().expect("a question");
        assert_eq!(title, "Stash your changes and pull?");
        vcx.simulate_prompt_answer(answer);
        vcx.run_until_parked();
    };
    pull(vcx, "Cancel");
    assert_eq!(git(&ours, &["log", "-1", "--format=%s"]), "one");
    pull(vcx, "Stash and Pull");
    assert!(shows_conflicts(vcx, &ws), "{}", notice(vcx, &ws));
    let said = "pulled 1 commit from origin/main into main, but your uncommitted changes conflict";
    assert!(notice(vcx, &ws).starts_with(said));
    assert!(git(&ours, &["stash", "list"]).ends_with("On main: before the pull"));
}

#[gpui::test]
fn quitting_waits_for_changes_set_aside_to_come_back(cx: &mut TestAppContext) {
    let (_dir, ours, _) = clones();
    let (_ws, vcx) = open(cx, &ours);
    let quits = std::rc::Rc::new(std::cell::Cell::new(0));
    let quit = |vcx: &mut VisualTestContext| {
        let quits = quits.clone();
        let end = move |_: &mut gpui::App| quits.set(quits.get() + 1);
        vcx.update(|_, cx| detente_gui::guard::quit_then(cx, end));
        vcx.run_until_parked();
    };
    let done = vcx.executor().timer(Duration::from_secs(5));
    let steps = |vcx: &mut VisualTestContext, done, went: fn(&()) -> bool| {
        vcx.update(|_, cx| detente_gui::busy::steps("Pulling...", true, cx, done, went))
    };
    let pulling = steps(vcx, done, |_| true);
    for (answer, quit_now) in [("Cancel", 0), ("Quit Now", 1)] {
        quit(vcx);
        let (title, detail) = vcx.pending_prompt().expect("a question");
        assert_eq!(title, "Quit before your changes are put back?");
        assert!(
            detail.starts_with("Pulling... Your changes are in the stash"),
            "{detail}"
        );
        vcx.simulate_prompt_answer(answer);
        vcx.run_until_parked();
        assert_eq!(quits.get(), quit_now, "{answer}");
    }
    assert!(!vcx.simulate_close(), "the last window asks too");
    vcx.simulate_prompt_answer("Cancel");
    quit(vcx);
    vcx.simulate_prompt_answer("Quit When Done");
    vcx.executor().advance_clock(Duration::from_secs(4));
    vcx.run_until_parked();
    assert_eq!(quits.get(), 1);
    vcx.executor().advance_clock(Duration::from_secs(2));
    vcx.run_until_parked();
    assert_eq!(quits.get(), 2);
    drop(pulling);
    quit(vcx);
    assert!(vcx.pending_prompt().is_none());
    assert_eq!(quits.get(), 3);

    // It does not when the changes are not back, to say so.
    let done = vcx.executor().timer(Duration::from_secs(5));
    let pulling = steps(vcx, done, |_| false);
    quit(vcx);
    vcx.simulate_prompt_answer("Quit When Done");
    vcx.executor().advance_clock(Duration::from_secs(6));
    vcx.run_until_parked();
    assert!(vcx.pending_prompt().is_none());
    assert_eq!(quits.get(), 3);
    drop(pulling);
    // Nor when that was so before the answer.
    let done = vcx.executor().timer(Duration::from_secs(5));
    let pulling = steps(vcx, done, |_| false);
    quit(vcx);
    vcx.executor().advance_clock(Duration::from_secs(6));
    vcx.run_until_parked();
    vcx.simulate_prompt_answer("Quit When Done");
    vcx.run_until_parked();
    assert_eq!(quits.get(), 3);
    drop(pulling);

    // What was written meanwhile is asked about then.
    let done = vcx.executor().timer(Duration::from_secs(5));
    let pulling = steps(vcx, done, |_| true);
    assert!(!vcx.simulate_close());
    vcx.simulate_prompt_answer("Quit When Done");
    vcx.run_until_parked();
    vcx.simulate_input("x");
    vcx.executor().advance_clock(Duration::from_secs(6));
    vcx.run_until_parked();
    let (title, _) = vcx.pending_prompt().expect("a question");
    assert_eq!(title, "Save unsaved edits?");
    vcx.simulate_prompt_answer("Discard");
    vcx.run_until_parked();
    assert_eq!(vcx.cx.update(|cx| cx.windows().len()), 0);
    drop(pulling);
}

#[gpui::test]
fn what_a_pull_left_is_said_in_another_window_once_its_own_is_closed(cx: &mut TestAppContext) {
    let (_dir, ours, theirs) = clones();
    commit(&theirs, "theirs\n");
    git(&theirs, &["push", "-q"]);
    std::fs::write(ours.join("a.rs"), "mine\n").unwrap();
    let (_ws, vcx) = open(cx, &ours);
    let (other, _) = open_in(&mut vcx.cx, &theirs, Target::New);
    vcx.dispatch_action(detente_gui::PullBranch);
    vcx.run_until_parked();
    vcx.simulate_prompt_answer("Stash and Pull");
    // The pull has begun, and is not done.
    while vcx.update(|_, cx| detente_gui::busy::unfinished(cx).is_none()) {
        assert!(vcx.executor().tick(), "it was not begun");
    }
    let closes = vcx.update(|window, _| window.window_handle());
    let _ = vcx
        .cx
        .update_window(closes, |_, window, _| window.remove_window());
    vcx.cx.run_until_parked();
    let said = other.read_with(&vcx.cx, |ws, _| ws.notice.clone()).unwrap();
    assert!(
        said.starts_with("ours: pulled 1 commit from origin/main into main, but"),
        "{said}"
    );
}

#[gpui::test]
fn an_answer_is_of_the_branch_it_was_asked_about(cx: &mut TestAppContext) {
    let (_dir, ours, theirs) = clones();
    commit(&theirs, "theirs\n");
    git(&theirs, &["push", "-q"]);
    commit(&ours, "ours\n");
    git(&ours, &["branch", "side"]);
    let (ws, vcx) = open(cx, &ours);
    vcx.dispatch_action(detente_gui::PushBranch);
    vcx.run_until_parked();
    let (title, _) = vcx.pending_prompt().expect("a question");
    assert_eq!(title, "Pull from origin/main first?");
    git(&ours, &["switch", "-q", "side"]);
    vcx.simulate_prompt_answer("Pull");
    vcx.run_until_parked();
    assert_eq!(notice(vcx, &ws), "main is not checked out any more");

    // Or of where that was pushed to.
    git(&ours, &["switch", "-q", "main"]);
    vcx.dispatch_action(detente_gui::ForcePush);
    vcx.run_until_parked();
    git(&ours, &["config", "branch.main.pushRemote", "../theirs"]);
    vcx.simulate_prompt_answer("Push with Force");
    vcx.run_until_parked();
    let said = notice(vcx, &ws);
    assert_eq!(said, "main is not pushed to origin/main any more");
}

#[gpui::test]
fn a_pull_is_from_where_was_asked_about(cx: &mut TestAppContext) {
    let (_dir, ours, theirs) = clones();
    git(&theirs, &["push", "-q", "origin", "main:other"]);
    commit(&theirs, "theirs\n");
    git(&theirs, &["push", "-q"]);
    git(&ours, &["fetch", "-q"]);
    commit(&ours, "ours\n");
    git(&ours, &["config", "--unset", "pull.rebase"]);
    let at = git(&ours, &["rev-parse", "main"]);
    let (ws, vcx) = open(cx, &ours);
    vcx.dispatch_action(detente_gui::PullBranch);
    vcx.run_until_parked();
    let (title, _) = vcx.pending_prompt().expect("a question");
    assert_eq!(title, "Merge or rebase main?");
    git(&ours, &["branch", "-q", "-u", "origin/other"]);
    vcx.simulate_prompt_answer("Merge");
    vcx.run_until_parked();
    let said = "origin/main is not the upstream of main any more";
    assert_eq!(notice(vcx, &ws), said);
    assert_eq!(git(&ours, &["rev-parse", "main"]), at);
}

#[gpui::test]
fn a_push_that_was_refused_is_said_in_another_window(cx: &mut TestAppContext) {
    let (_dir, ours, theirs) = clones();
    commit(&theirs, "theirs\n");
    git(&theirs, &["push", "-q"]);
    commit(&ours, "ours\n");
    let (ws, vcx) = open(cx, &ours);
    let (other, _) = open_in(&mut vcx.cx, &theirs, Target::New);
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| ws.sync(Sync::Push(Push::Plain), window, cx));
        window.remove_window();
    });
    vcx.cx.run_until_parked();
    let said = other.read_with(&vcx.cx, |ws, _| ws.notice.clone());
    let refused = "ours: main was not pushed: origin/main has commits it does not";
    assert_eq!(said.as_deref(), Some(refused));
}

#[gpui::test]
fn a_forced_push_asks_about_the_commits_of_others(cx: &mut TestAppContext) {
    let (_dir, ours, theirs) = clones();
    for text in ["1\n", "2\n", "3\n", "4\n", "5\n", "6\n"] {
        commit(&theirs, text);
    }
    git(&theirs, &["push", "-q"]);
    let theirs = git(&theirs, &["rev-parse", "HEAD"]);
    commit(&ours, "ours\n");
    git(&ours, &["fetch", "-q"]);
    let (ws, vcx) = open(cx, &ours);
    let there = || git(&ours, &["log", "-1", "--format=%s", "origin/main"]);
    let force = |vcx: &mut VisualTestContext| {
        vcx.dispatch_action(detente_gui::ForcePush);
        vcx.run_until_parked();
        vcx.simulate_prompt_answer("Push with Force");
        vcx.run_until_parked();
        vcx.pending_prompt().expect("another question")
    };
    let (title, detail) = force(vcx);
    assert_eq!(title, "Replace 6 commits of origin/main?");
    let lines: Vec<_> = detail.lines().collect();
    assert!(
        lines[1].ends_with(" 6 (by Me)") && lines.len() == 7,
        "{detail}"
    );
    assert_eq!(lines[6], "and 1 more");
    vcx.simulate_prompt_answer("Cancel");
    vcx.run_until_parked();
    assert_eq!(there(), "6");
    force(vcx);
    vcx.simulate_prompt_answer("Replace");
    vcx.run_until_parked();
    assert_eq!(there(), "ours");
    let said = notice(vcx, &ws);
    assert!(
        said.ends_with(&format!("it was at {}", &theirs[..7])),
        "{said}"
    );
}

#[gpui::test]
fn what_a_hook_says_at_length_is_shown_from_its_end(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;
    let (_dir, ours, _) = clones();
    let hook = ours.join(".git/hooks/pre-push");
    std::fs::write(&hook, "#!/bin/sh\nseq 1 200\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    commit(&ours, "two\n");
    let (ws, vcx) = open(cx, &ours);
    vcx.dispatch_action(detente_gui::PushBranch);
    vcx.run_until_parked();
    let said = notice(vcx, &ws);
    assert!(said.starts_with("could not push: 1\n2\n") && said.contains("\n200\n"));
    let shown = vcx.debug_bounds("notice").unwrap();
    let text = vcx.debug_bounds("notice-text").unwrap();
    assert!(shown.size.height <= gpui::px(160.), "{shown:?}");
    assert!(text.top() < shown.top() && text.bottom() <= shown.bottom() + gpui::px(1.));
    click(vcx, "copy-said");
    let copied = vcx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(said));
}

#[gpui::test]
fn a_stack_is_pushed_once_asked(cx: &mut TestAppContext) {
    let (_dir, ours, _) = clones();
    for name in ["low", "top"] {
        git(&ours, &["switch", "-qc", name]);
        commit(&ours, name);
    }
    let (ws, vcx) = open(cx, &ours);
    let ask = |vcx: &mut VisualTestContext| {
        ws.update(vcx, |ws, _| ws.notice = None);
        vcx.dispatch_action(detente_gui::PushStack);
        vcx.run_until_parked();
        vcx.pending_prompt()
    };
    let there = |name: &str| {
        git(
            &ours,
            &["log", "-1", "--format=%s", &format!("origin/{name}")],
        )
    };
    let (title, detail) = ask(vcx).expect("a question");
    assert_eq!(title, "Push 2 branches not on the remote yet?");
    let lines =
        "Not on the remote yet:\nlow to origin/low: 1 commit\ntop to origin/top: 2 commits\n";
    assert!(detail.starts_with(lines), "{detail}");
    vcx.simulate_prompt_answer("Push");
    vcx.run_until_parked();
    assert_eq!(notice(vcx, &ws), "pushed origin/low and origin/top");
    assert_eq!([there("low"), there("top")], ["low", "top"]);
    assert!(ask(vcx).is_none());
    assert_eq!(notice(vcx, &ws), "top and the branches below it are pushed");

    // One amended replaces what it had, beside one that is new.
    git(&ours, &["branch", "new", "low"]);
    git(&ours, &["commit", "-q", "--amend", "-m", "better"]);
    let (title, detail) = ask(vcx).expect("a question");
    assert_eq!(title, "Push 1 branch of the stack?");
    let lines = "top to origin/top: 1 commit, replacing 1\nNot on the remote yet:\nnew to ";
    assert!(detail.starts_with(lines), "{detail}");
    // An answer is of the branch it was asked about.
    git(&ours, &["switch", "-q", "low"]);
    vcx.simulate_prompt_answer("Push");
    vcx.run_until_parked();
    assert_eq!(notice(vcx, &ws), "top is not checked out any more");
    assert_eq!(there("top"), "top");
    git(&ours, &["switch", "-q", "top"]);
    ask(vcx);
    vcx.simulate_prompt_answer("Push New Ones Too");
    vcx.run_until_parked();
    assert_eq!(notice(vcx, &ws), "pushed origin/top and origin/new");
    assert_eq!([there("new"), there("top")], ["low", "better"]);
}
