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
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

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
        let choice = choice.0.clone();
        ws.update(cx, |ws, cx| ws.git_choice(choice, window, cx));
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
            "Copy Hash",
            "Switch to topic",
            "Check Out Commit",
            "New Branch Here...",
            "Merge topic into main",
            "Rebase main onto topic",
            "Cherry-Pick",
            "Revert",
        ]
    );
    // The commit checked out is not merged into itself.
    assert_eq!(
        menu(vcx, &graph, "second"),
        ["Show Changes", "Copy Hash", "New Branch Here...", "Revert"]
    );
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
