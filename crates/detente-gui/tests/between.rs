//! Diffs between two revisions that are not one commit's, as a branch's (WORKSP-8).

use std::path::Path;
use std::process::Command as Std;
use std::time::Duration;

use detente_core::command::{Command, Outcome, Request, Target};
use detente_core::github::Viewed::{Dismissed, Unviewed, Viewed};
use detente_gui::diff::DiffView;
use detente_gui::instance::{Instance, WorkspaceWindow};
use gpui::{Entity, TestAppContext, VisualTestContext};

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

fn commit(dir: &Path, file: &str, text: &str, message: &str) {
    std::fs::write(dir.join(file), text).unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", message]);
}

/// A repository whose branch `work`, checked out, has two commits that `main` does not, one of
/// `a.rs` and one of `b.rs`, and `main` one that it does not.
fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    commit(d, "a.rs", "one\n", "first");
    git(d, &["checkout", "-qb", "work"]);
    commit(d, "a.rs", "one\ntwo\n", "add two");
    commit(d, "b.rs", "b\n", "add b\n\nWith a body.");
    git(d, &["checkout", "-q", "main"]);
    commit(d, "main.rs", "main\n", "on main");
    git(d, &["checkout", "-q", "work"]);
    dir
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

fn diff(repo: &Path, base: &str, rev: Option<&str>) -> Command {
    Command::OpenDiff {
        repo: repo.to_path_buf(),
        path: None,
        base: Some(base.into()),
        rev: rev.map(Into::into),
        pane: None,
        lines: None,
    }
}

/// Opens the diff, and gives its view.
fn open(
    cx: &mut TestAppContext,
    dir: &Path,
    base: &str,
    rev: Option<&str>,
) -> (WorkspaceWindow, Entity<DiffView>) {
    let Ok(Outcome::Opened { view, .. }) = run(cx, diff(dir, base, rev)) else {
        panic!("not opened");
    };
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let shown = cx.update(|cx| w.workspace.read(cx).diff(view).unwrap().clone());
    (w, shown)
}

fn polled(vcx: &mut VisualTestContext) {
    vcx.executor().advance_clock(Duration::from_secs(3));
    vcx.run_until_parked();
}

fn files(vcx: &mut VisualTestContext, view: &Entity<DiffView>) -> Vec<String> {
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let files = view.read(cx).files.iter();
        files.map(|f| f.path.display().to_string()).collect()
    })
}

fn notice(vcx: &mut VisualTestContext, view: &Entity<DiffView>) -> Option<String> {
    vcx.update(|_, cx| view.read(cx).notice.clone())
}

fn viewed(
    vcx: &mut VisualTestContext,
    view: &Entity<DiffView>,
) -> Vec<Option<detente_core::github::Viewed>> {
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let view = view.read(cx);
        (view.files.iter().map(|f| view.viewed(&f.path))).collect()
    })
}

fn label(vcx: &mut VisualTestContext, w: &WorkspaceWindow) -> String {
    vcx.update(|_, cx| w.workspace.read(cx).active_view().unwrap().label(cx))
}

#[gpui::test]
fn a_branch_is_followed_from_where_it_left_another(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let (w, view) = open(cx, d, "main...", Some("HEAD"));
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    assert_eq!(files(vcx, &view), ["a.rs", "b.rs"]);
    let name = d.file_name().unwrap().to_str().unwrap();
    assert!(label(vcx, &w).starts_with("main...HEAD ("), "{name}");

    // Another commit shows, as does where the branch is from once it has what is on main.
    commit(d, "c.rs", "c\n", "add c");
    polled(vcx);
    assert_eq!(files(vcx, &view), ["a.rs", "b.rs", "c.rs"]);
    git(d, &["rebase", "-q", "main"]);
    polled(vcx);
    assert_eq!(files(vcx, &view), ["a.rs", "b.rs", "c.rs"]);
    let base = vcx.update(|_, cx| view.read(cx).base.clone());
    assert_eq!(base, git(d, &["rev-parse", "main"]));

    // Nothing is read while nothing moves, and asking says that it was.
    vcx.dispatch_action(detente_gui::RefreshPull);
    vcx.run_until_parked();
    assert_eq!(notice(vcx, &view).as_deref(), Some("read again"));

    // One that is no longer there is said once, and the diff stays.
    git(d, &["branch", "-m", "main", "trunk"]);
    polled(vcx);
    let failed = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| view.update(cx, |view, _| view.pr.sync_error.take()))
    };
    assert!(failed(vcx).is_some());
    polled(vcx);
    assert_eq!(failed(vcx), None);
    assert_eq!(files(vcx, &view), ["a.rs", "b.rs", "c.rs"]);
    git(d, &["branch", "-m", "trunk", "main"]);

    // With nothing left of it, it says so, and comes back.
    git(d, &["reset", "-q", "--hard", "main"]);
    polled(vcx);
    assert!(files(vcx, &view).is_empty());
    commit(d, "d.rs", "d\n", "add d");
    polled(vcx);
    assert_eq!(files(vcx, &view), ["d.rs"]);
}

#[gpui::test]
fn the_work_tree_is_followed_from_where_its_branch_left(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let (w, view) = open(cx, d, "main...", None);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    assert_eq!(files(vcx, &view), ["a.rs", "b.rs"]);
    assert!(label(vcx, &w).starts_with("main...work tree ("));
    vcx.dispatch_action(detente_gui::ToggleViewed);
    assert_eq!(viewed(vcx, &view), [Some(Viewed), Some(Unviewed)]);
    // Merged, what main has is not among the changes, and what was marked still is.
    git(d, &["merge", "-q", "main", "-m", "merge"]);
    polled(vcx);
    assert_eq!(files(vcx, &view), ["a.rs", "b.rs"]);
    assert_eq!(viewed(vcx, &view), [Some(Viewed), Some(Unviewed)]);
}

#[gpui::test]
fn files_of_a_branch_are_marked_viewed(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let copies = tempfile::tempdir().unwrap();
    let kept = copies.path().join("pulls");
    cx.update(|cx| cx.set_global(detente_gui::diff::PullCopies(Some(kept.clone()))));
    let (w, view) = open(cx, d, "main...", Some("HEAD"));
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    assert_eq!(viewed(vcx, &view), [Some(Unviewed), Some(Unviewed)]);
    vcx.dispatch_action(detente_gui::MarkViewedAndNext);
    assert_eq!(viewed(vcx, &view), [Some(Viewed), Some(Unviewed)]);
    // Its changes marked read, a file is viewed.
    vcx.dispatch_action(detente_gui::MarkChangeRead);
    assert_eq!(viewed(vcx, &view), [Some(Viewed), Some(Viewed)]);
    let count = vcx.update(|_, cx| view.read(cx).progress().unwrap().viewed_files);
    assert_eq!(count, 2);

    // A commit that changes one has it as changed since; the other stays viewed.
    commit(d, "a.rs", "one\ntwo\nthree\n", "add three");
    polled(vcx);
    assert_eq!(viewed(vcx, &view), [Some(Dismissed), Some(Viewed)]);

    // They are on disk, and another diff to the same commit has its own.
    let root = detente_core::git::Repo::discover(d).unwrap();
    let marks = detente_core::saved::tree_marks(&kept, root.root(), "main.....HEAD").unwrap();
    assert_eq!(marks.viewed.len(), 2);
    let (_, other) = open(&mut vcx.cx, d, "main~1", Some("HEAD"));
    assert_eq!(viewed(vcx, &other), [Some(Unviewed), Some(Unviewed)]);
    // Asked for again, it is the same tab.
    let (_, again) = open(&mut vcx.cx, d, "main...", Some("HEAD"));
    assert_eq!(again, view);

    // A commit's own files are not.
    let (_, one) = open(&mut vcx.cx, d, "HEAD^", Some("HEAD"));
    assert_eq!(viewed(vcx, &one), [None]);
    vcx.dispatch_action(detente_gui::RefreshPull);
    vcx.run_until_parked();
    let said = notice(vcx, &one).unwrap();
    assert!(said.contains("stay as they are"), "{said}");
}

#[gpui::test]
fn a_branch_is_gone_through_by_its_commits(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let (w, view) = open(cx, d, "main...", Some("HEAD"));
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("part-bar").is_none());
    let limited = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| view.read(cx).limited_to())
    };

    // The revisions in the header lead to the first commit.
    let revs = vcx.debug_bounds("revs").unwrap().center();
    vcx.simulate_click(revs, gpui::Modifiers::none());
    let said = limited(vcx);
    assert!(said.starts_with("commit 1 of 2: "), "{said}");
    assert!(said.ends_with(" add two"), "{said}");
    assert_eq!(files(vcx, &view), ["a.rs"]);
    assert!(vcx.debug_bounds("part-bar").is_some());
    assert!(vcx.debug_bounds("commit-bar").is_none());
    assert!(label(vcx, &w).starts_with("main...HEAD ("));
    // Another commit can have changed the file too: it is marked with all the changes shown. Why
    // it is not leaves by itself.
    vcx.dispatch_action(detente_gui::ToggleViewed);
    assert_eq!(viewed(vcx, &view), [Some(Unviewed)]);
    let refused = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| view.read(cx).pr.sync_error.clone())
    };
    assert!(refused(vcx).unwrap().contains("show all commits"));
    vcx.executor().advance_clock(Duration::from_secs(13));
    assert_eq!(refused(vcx), None);

    let next = vcx.debug_bounds("next-commit").unwrap().center();
    vcx.simulate_click(next, gpui::Modifiers::none());
    assert!(limited(vcx).ends_with(" add b"));
    assert_eq!(files(vcx, &view), ["b.rs"]);
    vcx.dispatch_action(detente_gui::NextCommit);
    assert!(limited(vcx).ends_with(" add b"));
    assert_eq!(
        notice(vcx, &view).as_deref(),
        Some("that was the last commit")
    );

    // A commit made meanwhile waits until all the changes show again.
    commit(d, "c.rs", "c\n", "add c");
    polled(vcx);
    assert_eq!(files(vcx, &view), ["b.rs"]);
    let all = vcx.debug_bounds("all-changes").unwrap().center();
    vcx.simulate_click(all, gpui::Modifiers::none());
    vcx.run_until_parked();
    polled(vcx);
    assert_eq!(files(vcx, &view), ["a.rs", "b.rs", "c.rs"]);
    assert_eq!(
        viewed(vcx, &view),
        [Some(Unviewed), Some(Unviewed), Some(Unviewed)]
    );
    assert_eq!(vcx.update(|_, cx| view.read(cx).commits().len()), 3);

    // Read again, or asked for again, while it is limited, it shows all of them.
    vcx.dispatch_action(detente_gui::PreviousCommit);
    assert!(limited(vcx).starts_with("commit 3 of 3: "));
    vcx.dispatch_action(detente_gui::RefreshPull);
    assert_eq!(files(vcx, &view).len(), 3);
    vcx.dispatch_action(detente_gui::NextCommit);
    assert!(limited(vcx).starts_with("commit 1 of 3: "));
    let (_, again) = open(&mut vcx.cx, d, "main...", Some("HEAD"));
    assert_eq!(again, view);
    assert_eq!(files(vcx, &view).len(), 3);
    assert!(vcx.debug_bounds("part-bar").is_none());
}
