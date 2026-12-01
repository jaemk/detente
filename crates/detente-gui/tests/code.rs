//! The code view in gpui's headless test platform (NAVIGA-1, NAVIGA-3, NAVIGA-8).

use std::path::Path;
use std::process::Command;

use detente_core::git::Repo;
use detente_core::navigate::Location;
use detente_gui::code::{self, CodeView};
use gpui::component::input::GoToDefinition;
use gpui::{Entity, TestAppContext, VisualTestContext};

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "init.defaultBranch=main"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

/// A repository where `main.rs` calls `helper`, defined in `lib.rs`.
fn repo() -> (tempfile::TempDir, Repo) {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    std::fs::write(d.join("lib.rs"), "pub fn helper() {}\n").unwrap();
    std::fs::write(d.join("main.rs"), "fn main() {\n    helper();\n}\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let repo = Repo::discover(d).unwrap();
    (dir, repo)
}

fn at(path: &str, line: usize, column: usize) -> Location {
    Location {
        path: path.into(),
        line,
        column,
    }
}

fn open(
    cx: &mut TestAppContext,
    repo: Repo,
    rev: Option<&str>,
    location: Location,
) -> (Entity<CodeView>, &'static mut VisualTestContext) {
    cx.update(detente_gui::init);
    let rev = rev.map(str::to_owned);
    let (handle, view) = cx
        .update(|cx| code::open(repo, rev, location, cx))
        .expect("open a window");
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.run_until_parked();
    (view, vcx)
}

fn text(view: &Entity<CodeView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |v, cx| v.editor.read(cx).value().to_string())
}

#[gpui::test]
fn go_to_definition_then_back_and_forward(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 6));
    assert_eq!(
        cx.window_title().as_deref(),
        Some("detente: main.rs @ work tree")
    );
    assert_eq!(text(&view, cx), "fn main() {\n    helper();\n}\n");

    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("lib.rs", 0, 7));
        assert_eq!(v.back, vec![at("main.rs", 1, 6)]);
        assert_eq!(v.status, "lib.rs:1");
    });
    assert_eq!(text(&view, cx), "pub fn helper() {}\n");
    assert_eq!(
        cx.window_title().as_deref(),
        Some("detente: lib.rs @ work tree")
    );

    cx.simulate_keystrokes(&format!("{}-alt-left", detente_gui::SECONDARY));
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("main.rs", 1, 6));
        assert_eq!(v.forward, vec![at("lib.rs", 0, 7)]);
        assert!(v.back.is_empty());
    });

    cx.simulate_keystrokes(&format!("{}-alt-right", detente_gui::SECONDARY));
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("lib.rs", 0, 7));
        assert!(v.forward.is_empty());
    });
}

#[gpui::test]
fn not_an_identifier_goes_nowhere(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 0));
    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("main.rs", 1, 0));
        assert!(v.back.is_empty());
    });
}

#[gpui::test]
fn revisions_read_from_git_objects(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("lib.rs"), "// moved\n").unwrap();
    std::fs::write(dir.path().join("util.rs"), "pub fn helper() {}\n").unwrap();
    let (view, cx) = open(cx, repo, Some("HEAD"), at("main.rs", 1, 6));
    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("lib.rs", 0, 7), "HEAD's definition");
    });
    assert_eq!(text(&view, cx), "pub fn helper() {}\n");
    assert_eq!(cx.window_title().as_deref(), Some("detente: lib.rs @ HEAD"));
}

#[gpui::test]
fn a_missing_file_is_reported(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, Some("HEAD"), at("gone.rs", 0, 0));
    view.read_with(cx, |v, _| {
        assert!(v.status.contains("gone.rs"), "{}", v.status);
    });
}
