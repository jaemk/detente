//! Branches (GITOPS-4) and stashes (GITOPS-7), in gpui's headless test platform.

use std::path::Path;
use std::process::Command as Std;

use detente_core::command::{Command, Outcome, Request, Target};
use detente_gui::instance::Instance;
use detente_gui::workspace::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext};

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

/// A repository on `main` with two commits, and a branch `old` at the first.
fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    for (name, value) in [
        ("user.name", "Me"),
        ("user.email", "me@example.com"),
        ("commit.gpgsign", "false"),
    ] {
        git(d, &["config", name, value]);
    }
    commit(d, "one\n");
    git(d, &["branch", "old"]);
    commit(d, "two\n");
    dir
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    d: &Path,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(detente_gui::init);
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
    let running = cx
        .update(|cx| cx.spawn(async move |cx| detente_gui::instance::run(None, request, cx).await));
    let opened = cx.foreground_executor().block_test(running);
    assert!(matches!(opened, Ok(Outcome::Opened { .. })), "{opened:?}");
    cx.run_until_parked();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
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

/// The titles listed in the palette.
fn listed(vcx: &mut VisualTestContext, ws: &Entity<Workspace>) -> Vec<String> {
    vcx.update(|_, cx| {
        let ws = ws.read(cx);
        let palette = ws.palette.as_ref().expect("a list");
        let title = |&at: &usize| palette.entries[at].title.clone();
        palette.shown.iter().map(title).collect()
    })
}

/// Chooses the entry titled `title`.
fn choose(vcx: &mut VisualTestContext, ws: &Entity<Workspace>, title: &str) {
    let titles = listed(vcx, ws);
    let at = titles.iter().position(|t| t == title);
    let at = at.unwrap_or_else(|| panic!("no {title:?} in {titles:?}"));
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.palette_run(Some(at), window, cx)));
    vcx.run_until_parked();
}

fn list(vcx: &mut VisualTestContext, action: impl gpui::Action) {
    vcx.dispatch_action(action);
    vcx.run_until_parked();
}

fn head(d: &Path) -> String {
    git(d, &["branch", "--show-current"])
}

#[gpui::test]
fn branches_are_switched_made_renamed_and_deleted(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    let (ws, vcx) = open(cx, d);
    click(vcx, "tree-branch");
    assert_eq!(listed(vcx, &ws), ["main", "old"]);
    choose(vcx, &ws, "old");
    assert_eq!(
        (notice(vcx, &ws).as_str(), head(d).as_str()),
        ("switched to old", "old")
    );

    // A name no branch has makes one.
    list(vcx, detente_gui::SwitchBranch);
    vcx.simulate_input("mai");
    assert_eq!(listed(vcx, &ws), ["main", "New branch mai"]);
    vcx.simulate_input("n");
    assert_eq!(listed(vcx, &ws), ["main"]);
    vcx.simulate_input("-fix");
    assert_eq!(listed(vcx, &ws), ["New branch main-fix"]);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(head(d), "main-fix");
    commit(d, "three\n");

    list(vcx, detente_gui::RenameBranch);
    choose(vcx, &ws, "main-fix");
    vcx.simulate_input("-2");
    choose(vcx, &ws, "Rename main-fix to main-fix-2");
    assert_eq!(head(d), "main-fix-2");

    // The one checked out is not offered; one whose commits are elsewhere goes at once.
    list(vcx, detente_gui::DeleteBranch);
    assert_eq!(listed(vcx, &ws), ["main", "old"]);
    choose(vcx, &ws, "old");
    assert!(notice(vcx, &ws).starts_with("deleted branch old"));
    git(d, &["switch", "-q", "main"]);
    list(vcx, detente_gui::DeleteBranch);
    choose(vcx, &ws, "main-fix-2");
    let branches = || git(d, &["branch", "--format=%(refname:short)"]);
    assert_eq!(branches(), "main\nmain-fix-2");
    let (title, detail) = vcx.pending_prompt().unwrap();
    assert_eq!(title, "Delete main-fix-2?");
    assert_eq!(detail, "It has 1 commit no other branch has.");
    vcx.simulate_prompt_answer("Delete");
    vcx.run_until_parked();
    assert_eq!(branches(), "main");
}

#[gpui::test]
fn commits_made_on_no_branch_are_asked_about_before_they_are_left(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    git(d, &["switch", "-q", "--detach"]);
    commit(d, "three\n");
    let at = git(d, &["rev-parse", "--short=7", "HEAD"]);
    let (ws, vcx) = open(cx, d);
    let switch = |vcx: &mut VisualTestContext, answer: &str| {
        list(vcx, detente_gui::SwitchBranch);
        choose(vcx, &ws, "old");
        let (title, detail) = vcx.pending_prompt().expect("a question");
        assert_eq!(title, "Leave 1 commit on no branch?");
        assert!(
            detail.ends_with(&format!("keeps it, up to {at}.")),
            "{detail}"
        );
        vcx.simulate_prompt_answer(answer);
        vcx.run_until_parked();
    };
    switch(vcx, "Cancel");
    assert_eq!(head(d), "");

    // It is what the changes in the way are asked about after.
    std::fs::write(d.join("a.rs"), "mine\n").unwrap();
    switch(vcx, "Leave");
    let (title, _) = vcx.pending_prompt().expect("another question");
    assert_eq!(title, "Stash your changes and switch to old?");
    vcx.simulate_prompt_answer("Stash and Switch");
    vcx.run_until_parked();
    assert_eq!(head(d), "old");

    git(d, &["switch", "-q", "--detach", &at]);
    switch(vcx, "New Branch...");
    vcx.simulate_input("kept");
    choose(vcx, &ws, "New branch kept");
    assert_eq!(head(d), "kept");
    assert_eq!(git(d, &["log", "-1", "--format=%s"]), "three");
}

/// What the palette lists once `text` is typed over what is there.
fn typed(vcx: &mut VisualTestContext, ws: &Entity<Workspace>, text: &str) -> Vec<String> {
    vcx.simulate_keystrokes("secondary-a backspace");
    vcx.simulate_input(text);
    vcx.run_until_parked();
    listed(vcx, ws)
}

#[gpui::test]
fn a_name_that_cannot_be_is_told_where_it_is_typed(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    git(d, &["branch", "fix/a"]);
    git(d, &["update-ref", "refs/remotes/up/theirs", "main"]);
    git(d, &["config", "remote.up.url", "up"]);
    let (ws, vcx) = open(cx, d);

    list(vcx, detente_gui::NewBranch);
    assert!(listed(vcx, &ws).is_empty());
    for (text, offered) in [
        ("main", "main is there already"),
        ("fix", "git cannot have fix beside fix/a"),
        ("a..b", "a name has no .."),
        ("fix/b", "New branch fix/b"),
        // A remote's name is free here.
        ("theirs", "New branch theirs"),
        ("mend the  tests", "New branch mend-the-tests"),
    ] {
        assert_eq!(typed(vcx, &ws, text), [offered], "{text}");
    }
    assert!(typed(vcx, &ws, "fix/").is_empty(), "the rest is to come");
    typed(vcx, &ws, "main");
    vcx.simulate_keystrokes("enter");
    assert_eq!(head(d), "main");
    vcx.simulate_input(" 2");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(head(d), "main-2");

    // In the list to switch in, one there is only listed.
    list(vcx, detente_gui::SwitchBranch);
    assert_eq!(typed(vcx, &ws, "main 2"), ["main-2"]);
    assert_eq!(typed(vcx, &ws, "up/theirs"), ["up/theirs"]);
    assert_eq!(typed(vcx, &ws, "a:b"), ["a name has no :"]);
    vcx.simulate_keystrokes("escape");

    list(vcx, detente_gui::RenameBranch);
    choose(vcx, &ws, "main-2");
    assert!(listed(vcx, &ws).is_empty(), "its own name");
    assert_eq!(typed(vcx, &ws, "main"), ["main is there already"]);
    // Its own name is not in the way.
    assert_eq!(typed(vcx, &ws, "main-2/b"), ["Rename main-2 to main-2/b"]);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(head(d), "main-2/b");
}

#[gpui::test]
fn a_branch_in_a_folder_of_its_own_is_shown_there_and_deleted_with_it(cx: &mut TestAppContext) {
    let (dir, beside) = (repo(), tempfile::tempdir().unwrap());
    let d = dir.path();
    let folder = std::fs::canonicalize(beside.path()).unwrap().join("old");
    git(
        d,
        &["worktree", "add", "-q", folder.to_str().unwrap(), "old"],
    );
    let (ws, vcx) = open(cx, d);
    list(vcx, detente_gui::SwitchBranch);
    choose(vcx, &ws, "old");
    assert_eq!(head(d), "main");
    let roots = vcx.update(|_, cx| {
        let windows = &cx.global::<Instance>().windows;
        let root =
            |w: &detente_gui::instance::WorkspaceWindow| w.workspace.read(cx).tree_repository(cx);
        windows.iter().map(root).collect::<Vec<_>>()
    });
    assert_eq!(roots[1..], [Some(folder.clone())]);

    // Not with what is not committed there.
    commit(&folder, "three\n");
    std::fs::write(folder.join("new"), "").unwrap();
    let delete = |vcx: &mut VisualTestContext| {
        list(vcx, detente_gui::DeleteBranch);
        choose(vcx, &ws, "old");
        let (title, detail) = vcx.pending_prompt().unwrap();
        assert_eq!(title, "Delete old and its folder?");
        // Its commit is on no other branch.
        let lost = "It has 1 commit no other branch has. It is checked out in ";
        assert!(detail.starts_with(lost), "{detail}");
        vcx.simulate_prompt_answer("Delete Both");
        vcx.run_until_parked();
    };
    delete(vcx);
    let kept = notice(vcx, &ws);
    assert!(kept.contains("is kept: it has changes"), "{kept}");
    assert!(folder.join("new").exists());
    std::fs::remove_file(folder.join("new")).unwrap();
    delete(vcx);
    assert!(!folder.exists());
    assert!(!vcx.has_pending_prompt());
    assert_eq!(git(d, &["branch", "--format=%(refname:short)"]), "main");
}

#[gpui::test]
fn what_was_asked_of_one_repository_is_not_done_in_another(cx: &mut TestAppContext) {
    let (dir, other) = (repo(), repo());
    let branches = |d: &Path| git(d, &["branch", "--format=%(refname:short)"]);
    for d in [dir.path(), other.path()] {
        git(d, &["switch", "-qc", "fix"]);
        commit(d, "three\n");
        git(d, &["switch", "-q", "main"]);
    }
    let (ws, vcx) = open(cx, dir.path());
    list(vcx, detente_gui::DeleteBranch);
    choose(vcx, &ws, "fix");
    assert!(vcx.has_pending_prompt());
    // An agent shows another one before the answer.
    let shown = detente_core::git::Repo::discover(other.path()).unwrap();
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_text(shown, None, "a.rs".into(), None, None, None, window, cx)
        })
    })
    .unwrap();
    vcx.run_until_parked();
    vcx.simulate_prompt_answer("Delete");
    vcx.run_until_parked();
    assert_eq!(branches(dir.path()), "main\nold");
    assert_eq!(branches(other.path()), "fix\nmain\nold");
}

#[gpui::test]
fn changes_in_the_way_are_stashed_and_brought_back(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    let (ws, vcx) = open(cx, d);
    let read = || std::fs::read_to_string(d.join("a.rs")).unwrap();
    std::fs::write(d.join("a.rs"), "mine\n").unwrap();
    list(vcx, detente_gui::SwitchBranch);
    choose(vcx, &ws, "old");
    assert_eq!(head(d), "main");
    vcx.simulate_prompt_answer("Stash and Switch");
    vcx.run_until_parked();
    assert_eq!((head(d), read()), ("old".into(), "one\n".into()));

    git(d, &["switch", "-q", "main"]);
    list(vcx, detente_gui::ListStashes);
    let stash = "On main: before switching to old";
    choose(vcx, &ws, stash);
    choose(vcx, &ws, "Show what it changes");
    let shown = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        let diff = ws.active_view().and_then(|v| v.diff()).unwrap().read(cx);
        diff.files.len()
    });
    assert_eq!(shown, 1);
    list(vcx, detente_gui::ListStashes);
    choose(vcx, &ws, stash);
    choose(vcx, &ws, "Apply and drop it");
    assert_eq!(read(), "mine\n");
    list(vcx, detente_gui::ListStashes);
    assert_eq!(notice(vcx, &ws), "there are no stashes");

    list(vcx, detente_gui::StashChanges);
    assert_eq!(listed(vcx, &ws), ["Stash without a message"]);
    vcx.simulate_input("for later");
    choose(vcx, &ws, "Stash as \"for later\"");
    assert_eq!(read(), "two\n");
    list(vcx, detente_gui::ListStashes);
    choose(vcx, &ws, "On main: for later");
    choose(vcx, &ws, "Drop it");
    assert_eq!(git(d, &["stash", "list"]), "");
}

#[gpui::test]
fn a_stash_that_conflicts_is_taken_out_again(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    let (ws, vcx) = open(cx, d);
    let read = || std::fs::read_to_string(d.join("a.rs")).unwrap();
    std::fs::write(d.join("a.rs"), "mine\n").unwrap();
    git(d, &["stash", "-q"]);
    commit(d, "three\n");
    list(vcx, detente_gui::ListStashes);
    let made = listed(vcx, &ws).remove(0);
    choose(vcx, &ws, &made);
    choose(vcx, &ws, "Apply and drop it");
    let left = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let view = ws.read(cx).active_view().unwrap();
            let conflicts = view.conflicts().expect("the conflicts").read(cx);
            (conflicts.session.left(), conflicts.status.clone())
        })
    };
    assert_eq!(left(vcx).0, 1);
    click(vcx, "take-stash-out");
    assert!(left(vcx).1.contains("the stash is kept"));
    assert!(read().contains("<<<<<<<"));
    click(vcx, "confirm-stash-out");
    let said = "took the stash out again: it is still in Git > Stashes...";
    assert_eq!(left(vcx), (0, said.into()));
    assert_eq!(
        (read(), git(d, &["status", "-s"])),
        ("three\n".into(), String::new())
    );
    assert_eq!(git(d, &["stash", "list"]).lines().count(), 1);
    assert!(vcx.debug_bounds("take-stash-out").is_none());
}

#[gpui::test]
fn a_stash_asks_about_unsaved_edits(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    let (ws, vcx) = open(cx, d);
    vcx.update(|window, cx| {
        let view = ws.read(cx).active_view().unwrap().code().unwrap().clone();
        let editor = view.read(cx).editor.clone();
        editor.update(cx, |state, cx| state.set_value("typed\n", window, cx));
    });
    let stash = |vcx: &mut VisualTestContext, answer: &str| {
        list(vcx, detente_gui::StashChanges);
        choose(vcx, &ws, "Stash without a message");
        let (_, detail) = vcx.pending_prompt().expect("a question");
        let why = "a.rs has unsaved edits, which the stash would not have.";
        assert_eq!(detail, why);
        vcx.simulate_prompt_answer(answer);
        vcx.run_until_parked();
    };
    stash(vcx, "Back");
    stash(vcx, "Stash Without Them");
    assert_eq!(git(d, &["stash", "list"]), "", "nothing is changed");
    stash(vcx, "Save and Stash");
    let stashed = git(d, &["show", "stash@{0}:a.rs"]);
    let read = std::fs::read_to_string(d.join("a.rs")).unwrap();
    assert_eq!((stashed.as_str(), read.as_str()), ("typed", "two\n"));
}

#[gpui::test]
fn a_merge_offers_to_stash_the_changes_in_its_way(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    git(d, &["switch", "-q", "old"]);
    let (ws, vcx) = open(cx, d);
    std::fs::write(d.join("a.rs"), "mine\n").unwrap();
    std::fs::write(d.join("new"), "n\n").unwrap();
    git(d, &["add", "new"]);
    list(vcx, detente_gui::MergeBranch);
    choose(vcx, &ws, "main");
    let (title, _) = vcx.pending_prompt().expect("a question");
    assert_eq!(title, "Stash your changes and merge?");
    git(d, &["checkout", "-q", "a.rs"]);
    vcx.simulate_prompt_answer("Stash and Merge");
    vcx.run_until_parked();
    let said = notice(vcx, &ws);
    assert!(said.ends_with("and put your changes back"), "{said}");
    assert_eq!(std::fs::read_to_string(d.join("a.rs")).unwrap(), "two\n");
    assert_eq!(git(d, &["status", "--porcelain"]), "A  new");
}

#[gpui::test]
fn a_merge_is_into_the_branch_it_was_asked_about(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    git(d, &["branch", "side", "old"]);
    git(d, &["switch", "-q", "old"]);
    let (ws, vcx) = open(cx, d);
    std::fs::write(d.join("a.rs"), "mine\n").unwrap();
    list(vcx, detente_gui::MergeBranch);
    choose(vcx, &ws, "main");
    vcx.pending_prompt().expect("a question");
    git(d, &["switch", "-q", "side"]);
    vcx.simulate_prompt_answer("Stash and Merge");
    vcx.run_until_parked();
    assert_eq!(notice(vcx, &ws), "old is not checked out any more");
    assert_eq!(
        git(d, &["rev-parse", "side"]),
        git(d, &["rev-parse", "old"])
    );
    assert_eq!(std::fs::read_to_string(d.join("a.rs")).unwrap(), "mine\n");
}

#[gpui::test]
fn a_remote_s_branch_that_differs_is_offered_to_merge(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    git(d, &["config", "remote.origin.url", "."]);
    let fetch = "+refs/heads/*:refs/remotes/origin/*";
    git(d, &["config", "remote.origin.fetch", fetch]);
    for (branch, at) in [("main", "main"), ("old", "main"), ("theirs", "old")] {
        git(
            d,
            &["update-ref", &format!("refs/remotes/origin/{branch}"), at],
        );
    }
    git(d, &["switch", "-q", "old"]);
    let (ws, vcx) = open(cx, d);
    list(vcx, detente_gui::MergeBranch);
    let mut shown = listed(vcx, &ws);
    assert_eq!(shown.remove(0), "origin/old");
    shown.sort();
    // `origin/main` is where `main` is.
    assert_eq!(shown, ["main", "origin/theirs"]);
    list(vcx, detente_gui::SwitchBranch);
    assert!(!listed(vcx, &ws).contains(&"origin/old".to_owned()));
    list(vcx, detente_gui::RebaseBranch);
    choose(vcx, &ws, "origin/old");
    assert!(notice(vcx, &ws).starts_with("rebased onto origin/old"));
}

/// [`repo`] with branches `low` and `top`, each a commit on the one before from `old`, `top`
/// checked out.
fn stack() -> tempfile::TempDir {
    let dir = repo();
    let d = dir.path();
    git(d, &["switch", "-q", "old"]);
    for name in ["low", "top"] {
        git(d, &["switch", "-qc", name]);
        std::fs::write(d.join(name), name).unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", name]);
    }
    dir
}

#[gpui::test]
fn a_rebase_asks_whether_the_branches_under_it_move_along(cx: &mut TestAppContext) {
    let dir = stack();
    let d = dir.path();
    let at = |rev: &str| git(d, &["rev-parse", &format!("refs/heads/{rev}")]);
    let [low, top] = ["low", "top"].map(at);
    let (ws, vcx) = open(cx, d);
    let ask = |vcx: &mut VisualTestContext| {
        list(vcx, detente_gui::RebaseBranch);
        choose(vcx, &ws, "main");
        vcx.pending_prompt()
    };
    let (title, detail) = ask(vcx).expect("a question");
    assert_eq!(title, "Move low along?");
    assert!(
        detail.starts_with("It is at a commit to rebase"),
        "{detail}"
    );
    vcx.simulate_prompt_answer("Cancel");
    vcx.run_until_parked();
    assert_eq!([at("low"), at("top")], [low.clone(), top.clone()]);

    ask(vcx);
    vcx.simulate_prompt_answer("Leave");
    vcx.run_until_parked();
    let said = notice(vcx, &ws);
    assert!(said.starts_with("rebased onto main, was at "), "{said}");
    assert_eq!(at("low"), low);
    assert_eq!(git(d, &["rev-parse", "top~2"]), at("main"));
    git(d, &["reset", "-q", "--hard", &top]);

    // With changes in the way the answer is kept for after that question.
    std::fs::write(d.join("a.rs"), "mine\n").unwrap();
    ask(vcx);
    vcx.simulate_prompt_answer("Move Along");
    vcx.run_until_parked();
    let (title, _) = vcx.pending_prompt().expect("another question");
    assert_eq!(title, "Stash your changes and rebase?");
    git(d, &["checkout", "-q", "a.rs"]);
    std::fs::write(d.join("top"), "mine\n").unwrap();
    vcx.simulate_prompt_answer("Stash and Rebase");
    vcx.run_until_parked();
    let said = notice(vcx, &ws);
    let ends = format!(
        ", with low (was at {}) moved along, and put your changes back",
        &low[..8]
    );
    assert!(said.ends_with(&ends), "{said}");
    assert_eq!(git(d, &["rev-parse", "top~1"]), at("low"));

    // On it already, there is nothing to ask.
    git(d, &["checkout", "-q", "--", "top"]);
    assert!(ask(vcx).is_none(), "{}", notice(vcx, &ws));
}
