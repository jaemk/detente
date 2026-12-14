//! Language servers in the code view, with a fake server in the test's process (ARCH-4,
//! NAVIGA-1, NAVIGA-2, NAVIGA-7, NAVIGA-8).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use detente_core::git::Repo;
use detente_core::lsp::fake::{self, Received};
use detente_core::lsp::{Servers, file_uri};
use detente_core::navigate::Location;
use detente_core::settings::{Lsp, Settings};
use detente_gui::code::{self, CodeView};
use detente_gui::lsp::LanguageServers;
use gpui::component::input::GoToDefinition;
use gpui::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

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

/// A protocol location in `file` at `line` and `character`.
fn place(file: &Path, line: u32, character: u32) -> Value {
    let at = json!({"line": line, "character": character});
    json!({"uri": file_uri(file), "range": {"start": at, "end": at}})
}

/// The app's servers: fakes answering with `answer` given the work tree, the method, and its
/// parameters. Returns them and what each fake started received.
fn fakes(
    answer: impl Fn(&Path, &str) -> Value + Send + Sync + 'static,
) -> (Arc<Servers>, Arc<Mutex<Vec<Received>>>) {
    let started: Arc<Mutex<Vec<Received>>> = Arc::default();
    let starts = started.clone();
    let answer = Arc::new(answer);
    let servers = Servers::with_starter(
        Lsp::default(),
        Box::new(move |_: &[String], root: &Path| {
            let (answer, root_dir) = (answer.clone(), root.to_owned());
            let (client, received) = fake::client(root, "utf-16", move |method, _| {
                Some(answer(&root_dir, method))
            })?;
            starts.lock().unwrap().push(received);
            Ok(client)
        }),
    );
    (Arc::new(servers), started)
}

fn open(
    cx: &mut TestAppContext,
    servers: &Arc<Servers>,
    repo: Repo,
    rev: Option<&str>,
    location: Location,
) -> (Entity<CodeView>, &'static mut VisualTestContext) {
    cx.update(detente_gui::init);
    let global = LanguageServers(servers.clone());
    cx.update(|cx| cx.set_global(global));
    let rev = rev.map(str::to_owned);
    let opening = cx.update(|cx| code::open(repo, rev, location, cx));
    let (handle, view) = cx
        .foreground_executor()
        .block_test(opening)
        .expect("open a window");
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.run_until_parked();
    (view, vcx)
}

/// Waits for the server of `path` in `root` to run: it starts on another thread.
fn wait_running(servers: &Servers, root: &Path, path: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while servers.running(root, Path::new(path)).is_none() {
        assert!(Instant::now() < deadline, "the server did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui::test]
fn a_shown_work_tree_file_starts_its_server_which_answers_first(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let (servers, started) = fakes(|root, method| match method {
        // Places the name search would not find.
        "textDocument/definition" => json!([place(&root.join("lib.rs"), 0, 4)]),
        "textDocument/references" => json!([
            place(&root.join("main.rs"), 1, 4),
            place(&root.join("main.rs"), 0, 3),
            place(&root.join("lib.rs"), 0, 7),
        ]),
        "textDocument/hover" => json!({"contents": "fn helper()"}),
        _ => Value::Null,
    });
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");

    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("lib.rs", 0, 4), "the server's answer")
    });
    let received = started.lock().unwrap()[0].clone();
    let opened = received.method("textDocument/didOpen");
    assert_eq!(
        opened[0]["params"]["textDocument"]["uri"],
        json!(file_uri(&root.join("main.rs")))
    );
    assert_eq!(
        received.method("textDocument/definition")[0]["params"]["position"],
        json!({"line": 1, "character": 6})
    );

    view.update_in(cx, |v, window, cx| v.go_back(window, cx));
    cx.simulate_keystrokes("shift-f12");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(
            v.choices,
            vec![at("lib.rs", 0, 7), at("main.rs", 0, 3), at("main.rs", 1, 4)]
        );
        assert_eq!(v.status, "3 references to helper");
    });

    // Hovers ask the server: from a key, the cursor's symbol.
    let hovers = || received.method("textDocument/hover");
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes(&format!("{0}-k {0}-i", detente_gui::SECONDARY));
    cx.run_until_parked();
    assert_eq!(hovers().len(), 1);
    assert_eq!(
        hovers()[0]["params"]["position"],
        json!({"line": 1, "character": 6})
    );
    // And with vim's `K` in normal mode, at another place.
    view.update_in(cx, |v, window, cx| {
        v.editor.update(cx, |state, cx| {
            state.set_cursor_position(gpui::component::input::Position::new(1, 5), window, cx);
        });
    });
    cx.update(|_, cx| {
        let settings = Settings::parse("vim = true").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("shift-k");
    cx.run_until_parked();
    assert_eq!(hovers().len(), 2);
    assert_eq!(
        hovers()[1]["params"]["position"],
        json!({"line": 1, "character": 5})
    );
    assert_eq!(
        started.lock().unwrap().len(),
        1,
        "one server for the work tree"
    );
}

#[gpui::test]
fn without_an_answer_or_in_other_revisions_names_are_searched(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let (servers, started) = fakes(|_, _| Value::Null);
    let (view, cx) = open(cx, &servers, repo.clone(), None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.location, at("lib.rs", 0, 7)));
    assert_eq!(
        started.lock().unwrap()[0]
            .method("textDocument/definition")
            .len(),
        1,
        "asked first"
    );

    // Other revisions neither start nor ask a server.
    let (servers, started) = fakes(|_, _| Value::Null);
    let (view, cx) = open(cx, &servers, repo, Some("HEAD"), at("main.rs", 1, 6));
    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.location, at("lib.rs", 0, 7)));
    std::thread::sleep(Duration::from_millis(50));
    assert!(started.lock().unwrap().is_empty());

    // Settings turning servers off apply to the app's servers.
    let settings = Settings {
        lsp: Lsp {
            enabled: false,
            ..Lsp::default()
        },
        ..Settings::default()
    };
    cx.update(|_, cx| detente_gui::settings::set(settings, cx));
    assert_eq!(servers.command(Path::new("main.rs")), None);
}
