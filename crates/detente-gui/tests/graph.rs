//! The commit graph (GITOPS-8) and the operations started from it (GITOPS-5), in gpui's headless
//! test platform.

use std::path::Path;
use std::process::Command as Std;
use std::time::Duration;

use detente_core::command::{Command, Outcome, Request, Target};
use detente_gui::branches::GitChoice;
use detente_gui::graph::GraphView;
use detente_gui::instance::Instance;
use detente_gui::workspace::Workspace;
use gpui::{Entity, Focusable, Modifiers, TestAppContext, VisualTestContext};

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

fn commit(dir: &Path, file: &str, text: &str, subject: &str) {
    std::fs::write(dir.join(file), text).unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", subject]);
}

/// A repository on `main` with "first" and "second", and a branch `topic` with "aside" made on
/// "first".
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
    commit(d, "a.rs", "one\n", "first");
    git(d, &["switch", "-qc", "topic"]);
    commit(d, "b.rs", "aside\n", "aside");
    git(d, &["switch", "-q", "main"]);
    commit(d, "a.rs", "two\n", "second");
    dir
}

/// A window on `d` with its commit graph in front.
fn open<'a>(
    cx: &'a mut TestAppContext,
    d: &Path,
) -> (
    Entity<Workspace>,
    Entity<GraphView>,
    &'a mut VisualTestContext,
) {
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
    vcx.dispatch_action(detente_gui::ShowGraph);
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let graph = vcx.update(|_, cx| {
        let view = ws.read(cx).active_view().unwrap();
        view.graph().expect("a graph in front").clone()
    });
    (ws, graph, vcx)
}

fn click(vcx: &mut VisualTestContext, name: &'static str) {
    let at = vcx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("no {name}"));
    vcx.simulate_click(at.center(), Modifiers::default());
    vcx.run_until_parked();
}

fn notice(vcx: &mut VisualTestContext, ws: &Entity<Workspace>) -> String {
    vcx.update(|_, cx| ws.read(cx).notice.clone())
        .unwrap_or_default()
}

fn subjects(vcx: &mut VisualTestContext, graph: &Entity<GraphView>) -> Vec<String> {
    vcx.update(|_, cx| {
        let commits = &graph.read(cx).commits;
        commits.iter().map(|c| c.subject.clone()).collect()
    })
}

/// The titles in the menu of the commit with `subject`.
fn menu(vcx: &mut VisualTestContext, graph: &Entity<GraphView>, subject: &str) -> Vec<String> {
    vcx.update(|_, cx| {
        let graph = graph.read(cx);
        let commit = graph.commits.iter().find(|c| c.subject == subject);
        let items = graph.menu(commit.unwrap()).into_iter().flatten();
        items.map(|(title, _)| title).collect()
    })
}

/// Does `title` of that menu, with the graph in front.
fn choose(
    vcx: &mut VisualTestContext,
    ws: &Entity<Workspace>,
    graph: &Entity<GraphView>,
    subject: &str,
    title: &str,
) {
    vcx.dispatch_action(detente_gui::ShowGraph);
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        let action = {
            let graph = graph.read(cx);
            let commit = graph.commits.iter().find(|c| c.subject == subject);
            let mut items = graph.menu(commit.unwrap()).into_iter().flatten();
            let found = items.find(|(t, _)| t == title);
            found.unwrap_or_else(|| panic!("no {title}")).1
        };
        let choice = action.as_any().downcast_ref::<GitChoice>().unwrap();
        let (choice, repo) = (choice.0.clone(), choice.1.clone());
        ws.update(cx, |ws, cx| ws.git_choice(choice, repo, window, cx));
    });
    vcx.run_until_parked();
}

#[gpui::test]
fn the_graph_lists_commits_and_shows_what_one_changed(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    let (ws, graph, vcx) = open(cx, d);
    let mut all = subjects(vcx, &graph);
    assert_eq!(all.pop().as_deref(), Some("first"));
    all.sort();
    assert_eq!(all, ["aside", "second"]);

    click(vcx, "graph-all");
    assert_eq!(subjects(vcx, &graph), ["second", "first"]);

    // The keys go to a commit, and enter shows what it changed.
    click(vcx, "graph-view");
    vcx.dispatch_action(detente_gui::ShowGraph);
    vcx.run_until_parked();
    vcx.simulate_keystrokes("up up down down");
    vcx.run_until_parked();
    let first = git(d, &["rev-parse", "main~"]);
    let selected = vcx.update(|_, cx| graph.read(cx).selected.clone());
    assert_eq!(selected, Some(first));
    let tabs = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).panes()[0].tabs.len());
    let before = tabs(vcx);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let shown = vcx.update(|_, cx| {
        let diff = ws.read(cx).active_view().unwrap().diff();
        diff.expect("a diff").read(cx).files.len()
    });
    assert_eq!(shown, 1);

    // Asked for again, it is the same tab.
    let after = tabs(vcx);
    assert!(after >= before);
    vcx.dispatch_action(detente_gui::ShowGraph);
    vcx.run_until_parked();
    assert_eq!(tabs(vcx), after);
    let front = vcx.update(|_, cx| ws.read(cx).active_view().unwrap().graph().cloned());
    assert_eq!(front, Some(graph));
}

#[gpui::test]
fn a_shallow_clone_says_that_older_commits_were_not_fetched(cx: &mut TestAppContext) {
    let whole = repo();
    let into = tempfile::tempdir().unwrap();
    let from = format!("file://{}", whole.path().display());
    git(into.path(), &["clone", "-q", "--depth", "1", &from, "c"]);
    let (ws, graph, vcx) = open(cx, &into.path().join("c"));
    assert_eq!(subjects(vcx, &graph), ["second"]);
    assert!(vcx.debug_bounds("shallow").is_some());

    click(vcx, "graph-view");
    vcx.dispatch_action(detente_gui::ShowGraph);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| ws.read(cx).active_view().unwrap().diff().unwrap().clone());
    assert!(vcx.debug_bounds("commit-bar").is_some());
    click(vcx, "previous-commit");
    let said = vcx.update(|_, cx| diff.read(cx).notice.clone());
    let why = "older commits were not fetched: this clone is shallow";
    assert_eq!(said.as_deref(), Some(why));
}

#[gpui::test]
fn a_search_lists_commits_and_leads_back_to_the_graph(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    let (ws, graph, vcx) = open(cx, d);
    let wait = |vcx: &mut VisualTestContext| {
        vcx.executor().advance_clock(Duration::from_millis(300));
        vcx.run_until_parked();
    };
    let selected =
        |vcx: &mut VisualTestContext| vcx.update(|_, cx| graph.read(cx).selected.clone().unwrap());
    vcx.simulate_keystrokes(match cfg!(target_os = "macos") {
        true => "cmd-f",
        false => "ctrl-f",
    });
    vcx.simulate_input("author:me S");
    wait(vcx);
    let mut found = subjects(vcx, &graph);
    found.sort();
    assert_eq!(found, ["aside", "first", "second"]);
    vcx.simulate_input("ide");
    wait(vcx);
    assert_eq!(subjects(vcx, &graph), ["aside"]);
    // Not known to be in the branch or out of it, so what needs to know is not offered.
    assert!(!menu(vcx, &graph, "aside").contains(&"Merge topic into main".to_owned()));

    // Enter in the box shows what the selected one changed.
    assert_eq!(selected(vcx), git(d, &["rev-parse", "topic"]));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let changed = vcx.update(|_, cx| {
        let diff = ws.read(cx).active_view().unwrap().diff();
        diff.expect("a diff").read(cx).files.len()
    });
    assert_eq!(changed, 1);

    // Escape lists the graph again, at the commit found.
    vcx.dispatch_action(detente_gui::ShowGraph);
    vcx.run_until_parked();
    vcx.simulate_keystrokes("escape");
    wait(vcx);
    assert_eq!(subjects(vcx, &graph).len(), 3);
    assert_eq!(selected(vcx), git(d, &["rev-parse", "topic"]));
    let text = vcx.update(|_, cx| graph.read(cx).search.read(cx).value());
    assert_eq!(text, "");

    // The keys are back at the rows.
    let before = selected(vcx);
    vcx.simulate_keystrokes("up up up down down");
    assert_ne!(selected(vcx), before);
}

#[gpui::test]
fn a_commit_found_is_picked_into_the_branch_that_is_not_listed(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    let (ws, graph, vcx) = open(cx, d);
    vcx.update(|window, cx| graph.update(cx, |g, cx| g.search_for("aside", window, cx)));
    vcx.executor().advance_clock(Duration::from_millis(300));
    vcx.run_until_parked();
    assert_eq!(subjects(vcx, &graph), ["aside"]);
    choose(vcx, &ws, &graph, "aside", "Cherry-Pick");
    assert_eq!(git(d, &["log", "-1", "--format=%s", "main"]), "aside");
    let said = notice(vcx, &ws);
    assert!(said.starts_with("cherry-picked "), "{said}");
}

#[gpui::test]
fn enter_presses_the_button_with_the_focus(cx: &mut TestAppContext) {
    let dir = repo();
    let (ws, graph, vcx) = open(cx, dir.path());
    vcx.dispatch_action(detente_gui::ShowGraph);
    vcx.run_until_parked();
    vcx.simulate_keystrokes("up down");
    vcx.run_until_parked();
    let tabs = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).panes()[0].tabs.len());
    let before = tabs(vcx);
    assert!(vcx.update(|_, cx| graph.read(cx).selected.is_some()));
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(tabs(vcx), before, "not the selected commit");
}

#[gpui::test]
fn the_graph_follows_commits_made_elsewhere(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    let (_ws, graph, vcx) = open(cx, d);
    commit(d, "a.rs", "three\n", "third");
    vcx.executor().advance_clock(Duration::from_secs(3));
    vcx.run_until_parked();
    assert_eq!(subjects(vcx, &graph)[0], "third");
}

#[gpui::test]
fn a_repository_without_commits_says_so(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    let (_ws, graph, vcx) = open(cx, d);
    vcx.update(|_, cx| {
        let graph = graph.read(cx);
        assert_eq!((graph.commits.len(), graph.error.clone()), (0, None));
    });
}

#[gpui::test]
fn a_commits_menu_offers_what_applies_to_it(cx: &mut TestAppContext) {
    let dir = repo();
    let (_ws, graph, vcx) = open(cx, dir.path());
    assert_eq!(
        menu(vcx, &graph, "aside"),
        [
            "Show Changes",
            "Compare with Work Tree",
            "Open Pull Request",
            "Copy Hash",
            "Switch to topic",
            "Check Out Commit",
            "New Branch Here...",
            "New Tag Here...",
            "Merge topic into main",
            "Rebase main onto topic",
            "Cherry-Pick",
            "Reset main to Here...",
        ]
    );
    // One in the branch is not merged into it.
    assert_eq!(
        menu(vcx, &graph, "second"),
        [
            "Show Changes",
            "Compare with Work Tree",
            "Open Pull Request",
            "Copy Hash",
            "New Branch Here...",
            "New Tag Here...",
            "Revert",
            "Interactive Rebase from Here...",
        ]
    );
    assert_eq!(
        menu(vcx, &graph, "first"),
        [
            "Show Changes",
            "Compare with Work Tree",
            "Open Pull Request",
            "Copy Hash",
            "Check Out Commit",
            "New Branch Here...",
            "New Tag Here...",
            "Revert",
            "Interactive Rebase from Here...",
            "Reset main to Here...",
        ]
    );
}

#[gpui::test]
fn a_switch_to_a_branch_with_a_folder_shows_that(cx: &mut TestAppContext) {
    let (dir, beside) = (repo(), tempfile::tempdir().unwrap());
    let d = dir.path();
    let folder = std::fs::canonicalize(beside.path()).unwrap().join("topic");
    let add = ["worktree", "add", "-q", folder.to_str().unwrap(), "topic"];
    git(d, &add);
    let (ws, graph, vcx) = open(cx, d);
    choose(vcx, &ws, &graph, "aside", "Switch to topic");
    let roots = vcx.update(|_, cx| {
        let windows = &cx.global::<Instance>().windows;
        let roots = (windows.iter()).map(|w| w.workspace.read(cx).tree_repository(cx));
        roots.collect::<Vec<_>>()
    });
    assert_eq!(roots[1..], [Some(folder)], "{}", notice(vcx, &ws));
    assert_eq!(git(d, &["branch", "--show-current"]), "main");
}

#[gpui::test]
fn a_branch_is_reset_and_tags_made_at_a_commit(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    let (ws, graph, vcx) = open(cx, d);
    let subject = || git(d, &["log", "-1", "--format=%s"]);

    choose(vcx, &ws, &graph, "first", "New Tag Here...");
    vcx.simulate_input("v1");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(git(d, &["log", "-1", "--format=%s", "v1"]), "first");
    // One there is told of, and the box stays.
    choose(vcx, &ws, &graph, "first", "New Tag Here...");
    vcx.simulate_input("v1");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let offered = vcx.update(|_, cx| {
        let palette = ws.read(cx).palette.as_ref().expect("the box");
        let titles = palette.entries.iter().map(|e| e.title.clone());
        titles.collect::<Vec<_>>()
    });
    assert_eq!(offered, ["v1 is there already"]);
    vcx.simulate_keystrokes("escape");
    choose(vcx, &ws, &graph, "first", "Delete Tag v1");
    assert_eq!(git(d, &["tag"]), "");

    let reset = "Reset main to Here...";
    choose(vcx, &ws, &graph, "first", reset);
    let (title, detail) = vcx.pending_prompt().expect("a question");
    let first = git(d, &["rev-parse", "main~1"]);
    assert_eq!(
        title,
        format!("Reset main to {}?", detente_gui::short_rev(&first))
    );
    assert!(
        detail.starts_with("1 commit of main will no longer be in it. It is on no other branch."),
        "{detail}"
    );
    vcx.simulate_prompt_answer("Cancel");
    vcx.run_until_parked();
    assert_eq!(subject(), "second");

    // Another branch, checked out before the answer, is not moved.
    choose(vcx, &ws, &graph, "first", reset);
    git(d, &["switch", "-q", "-c", "other"]);
    vcx.simulate_prompt_answer("Drop Changes");
    vcx.run_until_parked();
    let said = notice(vcx, &ws);
    assert!(said.ends_with("main is not checked out any more"), "{said}");
    assert_eq!(subject(), "second");
    git(d, &["switch", "-q", "main"]);
    git(d, &["branch", "-q", "-D", "other"]);

    choose(vcx, &ws, &graph, "first", reset);
    vcx.simulate_prompt_answer("Keep Changes");
    vcx.run_until_parked();
    assert_eq!(subject(), "first");
    assert_eq!(git(d, &["diff", "--cached", "--name-only"]), "a.rs");
    // They show over the commits, and a click on them shows what they are.
    vcx.dispatch_action(detente_gui::ShowGraph);
    vcx.run_until_parked();
    vcx.update(|_, cx| assert_eq!(graph.read(cx).changed, 1));
    click(vcx, "graph-changed");
    let diff = vcx.update(|_, cx| ws.read(cx).active_view().unwrap().diff().is_some());
    assert!(diff, "{}", notice(vcx, &ws));

    git(d, &["checkout", "-q", "HEAD", "--", "a.rs"]);
    // Forward, to what no commit is left behind for.
    choose(vcx, &ws, &graph, "aside", reset);
    let (_, detail) = vcx.pending_prompt().expect("a question");
    assert!(detail.starts_with("It moves main forward."), "{detail}");
    vcx.simulate_prompt_answer("Reset");
    vcx.run_until_parked();
    assert_eq!(subject(), "aside");
    vcx.dispatch_action(detente_gui::ShowGraph);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("graph-changed").is_none());
}

/// Where the menu is drawn in the window, not the system's.
#[cfg(target_os = "linux")]
#[gpui::test]
fn a_right_clicks_menu_takes_the_keys(cx: &mut TestAppContext) {
    let dir = repo();
    let (ws, graph, vcx) = open(cx, dir.path());
    let selected = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| graph.read(cx).selected.clone().expect("a commit"))
    };
    let row = vcx.debug_bounds("commit-1").expect("a row").center();
    let right = |vcx: &mut VisualTestContext| {
        vcx.simulate_mouse_down(row, gpui::MouseButton::Right, Modifiers::default());
        vcx.simulate_mouse_up(row, gpui::MouseButton::Right, Modifiers::default());
        vcx.run_until_parked();
    };
    right(vcx);
    let at = selected(vcx);
    vcx.simulate_keystrokes("down down");
    assert_eq!(selected(vcx), at);
    // Escape closes it and gives the keys back.
    vcx.simulate_keystrokes("escape down");
    vcx.run_until_parked();
    let next = selected(vcx);
    assert_ne!(next, at);
    right(vcx);
    vcx.simulate_keystrokes("down enter");
    vcx.run_until_parked();
    let diff = vcx.update(|_, cx| ws.read(cx).active_view().unwrap().diff().is_some());
    assert!(diff, "{}", notice(vcx, &ws));
}

#[gpui::test]
fn operations_start_from_a_commit(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    let (ws, graph, vcx) = open(cx, d);
    let subject = || git(d, &["log", "-1", "--format=%s"]);

    choose(vcx, &ws, &graph, "aside", "Cherry-Pick");
    assert_eq!(subject(), "aside");
    assert!(notice(vcx, &ws).starts_with("cherry-picked "));
    // Read again at once.
    assert_eq!(subjects(vcx, &graph).len(), 4);

    choose(vcx, &ws, &graph, "second", "Revert");
    assert_eq!(subject(), "Revert \"second\"");
    choose(vcx, &ws, &graph, "first", "Check Out Commit");
    assert_eq!(git(d, &["branch", "--show-current"]), "");
    assert_eq!(subject(), "first");

    choose(vcx, &ws, &graph, "first", "New Branch Here...");
    vcx.simulate_input("fresh");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(git(d, &["branch", "--show-current"]), "fresh");

    // Another commit's change of the same line stops the merge of main.
    commit(d, "a.rs", "mine\n", "mine");
    vcx.dispatch_action(detente_gui::MergeBranch);
    vcx.run_until_parked();
    let at = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        let entries = &ws.palette.as_ref().expect("a list").entries;
        entries.iter().map(|e| e.title.clone()).collect::<Vec<_>>()
    });
    assert_eq!(at.len(), 2, "{at:?}");
    let main = at.iter().position(|t| t == "main");
    git(d, &["switch", "-q", "main"]);
    commit(d, "a.rs", "theirs\n", "theirs");
    git(d, &["switch", "-q", "fresh"]);
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.palette_run(main, window, cx)));
    vcx.run_until_parked();
    let conflicts = vcx.update(|_, cx| ws.read(cx).active_view().unwrap().conflicts().is_some());
    assert!(conflicts, "{}", notice(vcx, &ws));
    assert!(d.join(".git/MERGE_HEAD").exists());
}

/// What the rebase being edited does with each commit: `pick second`.
fn steps(vcx: &mut VisualTestContext, graph: &Entity<GraphView>) -> Vec<String> {
    use detente_core::rebase::Action;
    vcx.update(|_, cx| {
        let planning = graph.read(cx).planning.as_ref().expect("a rebase");
        let steps = planning.plan.steps.iter().map(|step| {
            let action = match step.action {
                Action::Pick => "pick",
                Action::Reword(_) => "reword",
                Action::Squash => "squash",
                Action::Fixup => "fixup",
                Action::Drop => "drop",
            };
            format!("{action} {}", step.subject())
        });
        steps.collect()
    })
}

fn keys(vcx: &mut VisualTestContext, keys: &str) {
    // Each drawn before the next: a box just opened takes the keys once it is.
    for key in keys.split(' ') {
        vcx.simulate_keystrokes(&key.replace("secondary", detente_gui::SECONDARY));
        vcx.run_until_parked();
    }
}

const EDIT: &str = "Interactive Rebase from Here...";

#[gpui::test]
fn commits_are_edited_and_rebased(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    for name in ["third", "fourth", "fifth"] {
        commit(d, name, name, name);
    }
    let (ws, graph, vcx) = open(cx, d);
    choose(vcx, &ws, &graph, "second", EDIT);
    let all = ["pick second", "pick third", "pick fourth", "pick fifth"];
    assert_eq!(steps(vcx, &graph), all);

    // Nothing edited: escape leaves.
    keys(vcx, "escape");
    assert!(vcx.update(|_, cx| graph.read(cx).planning.is_none()));

    // A message being written is an edit, and is the commit's when another's is opened.
    choose(vcx, &ws, &graph, "second", EDIT);
    keys(vcx, "r");
    vcx.simulate_input("typed ");
    vcx.update(|window, cx| window.focus(&graph.focus_handle(cx), cx));
    keys(vcx, "escape");
    assert!(vcx.update(|_, cx| graph.read(cx).planning.is_some()));
    keys(vcx, "down r");
    let listed = steps(vcx, &graph);
    assert!(
        listed[0].starts_with("reword") && listed[0].contains("typed "),
        "{listed:?}"
    );
    vcx.update(|window, cx| {
        graph.update(cx, |graph, _| graph.planning = None);
        window.focus(&graph.focus_handle(cx), cx);
    });

    choose(vcx, &ws, &graph, "second", EDIT);
    // The first has none before it to be added to.
    keys(vcx, "s secondary-enter");
    let refused = vcx.update(|_, cx| {
        let planning = graph.read(cx).planning.as_ref().unwrap();
        (planning.error.clone(), planning.running)
    });
    assert!(refused.0.is_some() && !refused.1);
    // The letters are typed in the message's box.
    keys(vcx, "p r");
    vcx.simulate_input("fps ");
    keys(vcx, "secondary-enter");
    keys(vcx, "down f down alt-down d");
    let edited = ["reword", "fixup third", "pick fifth", "drop fourth"];
    let listed = steps(vcx, &graph);
    assert!(listed[0].starts_with(edited[0]) && listed[0].contains("fps "));
    assert_eq!(listed[1..], edited[1..]);
    let subject = listed[0].trim_start_matches("reword ").to_owned();

    // One escape does not lose that.
    keys(vcx, "escape");
    assert_eq!(steps(vcx, &graph), listed);
    // Nor does closing the tab, before a question.
    let closed = vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            let id = ws
                .tabs()
                .find(|t| t.view.modified(cx))
                .expect("the graph")
                .id;
            ws.close(id, window, cx)
        })
    });
    assert!(closed.unwrap_err().contains("edited list of commits"));
    // Nor does asking for the commits again.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.edit_commits(None, window, cx)));
    vcx.run_until_parked();
    assert_eq!(steps(vcx, &graph), listed);
    click(vcx, "rebase-start");
    let log = git(d, &["log", "--reverse", "--format=%s"]);
    assert_eq!(log, format!("first\n{subject}\nfifth"));
    assert!(notice(vcx, &ws).starts_with("rebased: the branch was at "));
    assert!(d.join("third").exists() && !d.join("fourth").exists());
    vcx.update(|_, cx| assert!(graph.read(cx).planning.is_none()));
    // The graph shows what was made.
    assert_eq!(subjects(vcx, &graph)[0], "fifth");
}

#[gpui::test]
fn a_merge_or_rebase_is_of_the_branch_the_menu_names(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    let (ws, graph, vcx) = open(cx, d);
    vcx.dispatch_action(detente_gui::ShowGraph);
    vcx.run_until_parked();
    let choices: Vec<GitChoice> = vcx.update(|_, cx| {
        let graph = graph.read(cx);
        let commit = graph.commits.iter().find(|c| c.subject == "aside");
        let items = graph.menu(commit.expect("the other branch's")).into_iter();
        let begins = ["Merge ", "Rebase ", "Cherry-Pick"];
        let started = (items.flatten())
            .filter(|(title, _)| begins.iter().any(|begin| title.starts_with(begin)));
        started
            .map(|(_, action)| {
                let choice = action.as_any().downcast_ref::<GitChoice>().unwrap();
                GitChoice(choice.0.clone(), choice.1.clone())
            })
            .collect()
    });
    assert_eq!(choices.len(), 3);
    git(d, &["switch", "-q", "-c", "other"]);
    let refs = || git(d, &["for-each-ref"]);
    let before = refs();
    for GitChoice(choice, repo) in choices {
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.notice = None;
                ws.git_choice(choice, repo, window, cx)
            });
        });
        vcx.run_until_parked();
        assert_eq!(notice(vcx, &ws), "main is not checked out any more");
    }
    assert_eq!(refs(), before);
}

#[gpui::test]
fn a_rebase_that_conflicts_shows_the_conflicts(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    commit(d, "a.rs", "three\n", "third");
    let (ws, graph, vcx) = open(cx, d);
    choose(vcx, &ws, &graph, "second", EDIT);
    keys(vcx, "d secondary-enter");
    let conflicts = vcx.update(|_, cx| ws.read(cx).active_view().unwrap().conflicts().is_some());
    assert!(conflicts, "{}", notice(vcx, &ws));
    assert!(d.join(".git/rebase-merge").exists());

    // Another does not start meanwhile.
    vcx.dispatch_action(detente_gui::InteractiveRebase);
    vcx.run_until_parked();
    let error = vcx.update(|_, cx| graph.read(cx).error.clone());
    assert_eq!(error.as_deref(), Some("a rebase is in progress"));
}

#[gpui::test]
fn a_rebase_offers_to_stash_the_changes_in_its_way(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    commit(d, "third", "third", "third");
    let (ws, graph, vcx) = open(cx, d);
    std::fs::write(d.join("a.rs"), "mine\n").unwrap();
    choose(vcx, &ws, &graph, "second", EDIT);
    keys(vcx, "down d");
    let listed = steps(vcx, &graph);
    for answer in ["Cancel", "Stash and Rebase"] {
        assert_eq!(steps(vcx, &graph), listed);
        click(vcx, "rebase-start");
        let (title, _) = vcx.pending_prompt().expect("a question");
        assert_eq!(title, "Stash your changes and rebase?");
        vcx.simulate_prompt_answer(answer);
        vcx.run_until_parked();
    }
    let said = notice(vcx, &ws);
    assert!(said.ends_with("and put your changes back"), "{said}");
    assert!(!d.join("third").exists());
    assert_eq!(std::fs::read_to_string(d.join("a.rs")).unwrap(), "mine\n");
}

#[gpui::test]
fn commits_are_dragged_to_another_place(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    commit(d, "third", "third", "third");
    let (ws, graph, vcx) = open(cx, d);
    choose(vcx, &ws, &graph, "first", EDIT);
    let from = vcx.debug_bounds("step-0").unwrap().center();
    let to = vcx.debug_bounds("step-2").unwrap().center();
    let none = Modifiers::default();
    let left = gpui::MouseButton::Left;
    vcx.simulate_mouse_down(from, left, none);
    vcx.simulate_mouse_move(from + gpui::point(gpui::px(0.), gpui::px(10.)), left, none);
    vcx.simulate_mouse_move(to, left, none);
    vcx.simulate_mouse_up(to, left, none);
    vcx.run_until_parked();
    let moved = ["pick second", "pick third", "pick first"];
    assert_eq!(steps(vcx, &graph), moved);
    click(vcx, "rebase-cancel");
    vcx.update(|_, cx| assert!(graph.read(cx).planning.is_none()));
}

#[gpui::test]
fn a_narrow_graph_shows_fewer_labels(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    // `second` has a branch with its remote's, and two more names.
    git(d, &["update-ref", "refs/remotes/origin/main", "main"]);
    git(d, &["tag", "v1", "main"]);
    git(d, &["branch", "spare", "main"]);
    let (_ws, graph, vcx) = open(cx, d);
    let all = subjects(vcx, &graph);
    let at = all.iter().position(|s| s == "second").expect("second");
    let labels: Vec<&'static str> = (0..4)
        .map(|n| &*Box::leak(format!("label-{at}-{n}").into_boxed_str()))
        .collect();
    let mut shown = |width: f32| -> Vec<bool> {
        vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(700.)));
        vcx.run_until_parked();
        (labels.iter().map(|id| vcx.debug_bounds(id).is_some())).collect()
    };
    // The remote's `main` is in the local one's label.
    assert_eq!(shown(1400.), [true, true, true, false]);
    // One, and a count of the rest.
    assert_eq!(shown(720.), [true, true, false, false]);
    assert_eq!(shown(1400.), [true, true, true, false]);
}

#[gpui::test]
fn the_branches_at_the_commits_move_along_when_ticked(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    commit(d, "third", "third", "third");
    commit(d, "fourth", "fourth", "fourth");
    let (ws, graph, vcx) = open(cx, d);
    let moves = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            graph
                .read(cx)
                .planning
                .as_ref()
                .unwrap()
                .plan
                .moves_branches
        })
    };
    // None is there to move.
    choose(vcx, &ws, &graph, "third", EDIT);
    assert!(vcx.debug_bounds("move-branches").is_none());
    keys(vcx, "b");
    assert!(!moves(vcx));
    keys(vcx, "escape");

    git(d, &["branch", "low", "HEAD~1"]);
    let low = git(d, &["rev-parse", "low"]);
    choose(vcx, &ws, &graph, "second", EDIT);
    keys(vcx, "b");
    assert!(moves(vcx));
    keys(vcx, "b");
    assert!(!moves(vcx));
    click(vcx, "move-branches");
    assert!(moves(vcx));
    keys(vcx, "d");
    click(vcx, "rebase-start");
    let said = notice(vcx, &ws);
    let ends = format!(", with low (was at {}) moved along", &low[..8]);
    assert!(said.ends_with(&ends), "{said}");
    assert_eq!(
        git(d, &["rev-parse", "low"]),
        git(d, &["rev-parse", "HEAD~1"])
    );
}

/// Puts 600 commits on `main` of [`repo`], more than are read at first: "first" and "second" are
/// past those.
fn lengthen(d: &Path) {
    let mut stream = String::new();
    for i in 0..600 {
        let from = if i == 0 {
            "from refs/heads/main^0\n"
        } else {
            ""
        };
        let at = 1_700_000_000 + i;
        stream += &format!(
            "commit refs/heads/main\ncommitter Me <me@example.com> {at} +0000\ndata 4\nc{i:03}\n{from}\n"
        );
    }
    let commits = d.join(".git/commits");
    std::fs::write(&commits, stream).unwrap();
    let done = Std::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(d)
        .stdin(std::fs::File::open(&commits).unwrap())
        .status()
        .unwrap();
    assert!(done.success());
}

fn look_again(vcx: &mut VisualTestContext) {
    vcx.executor().advance_clock(Duration::from_secs(3));
    vcx.run_until_parked();
}

#[gpui::test]
fn names_of_commits_not_listed_are_known(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    let first = git(d, &["rev-parse", "main~1"]);
    lengthen(d);
    git(
        d,
        &["remote", "add", "origin", "https://example.com/o/n.git"],
    );
    git(d, &["update-ref", "refs/remotes/origin/fix", "topic"]);
    let (ws, graph, vcx) = open(cx, d);
    assert!(!subjects(vcx, &graph).contains(&"first".to_owned()));
    let switches = |vcx: &mut VisualTestContext| {
        let menu = menu(vcx, &graph, "aside").into_iter();
        menu.filter(|title| title.starts_with("Switch to "))
            .collect::<Vec<_>>()
    };
    assert_eq!(switches(vcx).len(), 2, "{:?}", switches(vcx));

    // A branch of that name is there, so it can not be made of the remote's.
    git(d, &["branch", "fix", &first]);
    look_again(vcx);
    assert_eq!(switches(vcx), ["Switch to topic"]);

    // A tag with the branch's name is not what is merged.
    git(d, &["tag", "topic", &first]);
    look_again(vcx);
    choose(vcx, &ws, &graph, "aside", "Merge heads/topic into main");
    let merged = git(d, &["rev-parse", "main^2"]);
    assert_eq!(merged, git(d, &["rev-parse", "refs/heads/topic"]));
}

#[gpui::test]
fn older_commits_that_can_not_be_read_are_asked_for_once_a_look(cx: &mut TestAppContext) {
    let dir = repo();
    let d = dir.path();
    lengthen(d);
    let (_ws, graph, vcx) = open(cx, d);
    let count = |vcx: &mut VisualTestContext| subjects(vcx, &graph).len();
    assert_eq!(count(vcx), 500);
    // Asked for over and over, this would not end.
    let (objects, away) = (d.join(".git/objects"), d.join(".git/away"));
    std::fs::rename(&objects, &away).unwrap();
    vcx.dispatch_action(detente_gui::vim::FileEnd);
    vcx.run_until_parked();
    vcx.update(|_, cx| assert!(graph.read(cx).error.is_some()));
    assert_eq!(count(vcx), 500);

    std::fs::rename(&away, &objects).unwrap();
    look_again(vcx);
    vcx.update(|_, cx| assert_eq!(graph.read(cx).error, None));
    assert_eq!(count(vcx), 603);
}
