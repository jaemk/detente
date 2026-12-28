//! Language servers in the code view, with a fake server in the test's process (ARCH-4,
//! NAVIGA-1, NAVIGA-2, NAVIGA-7, NAVIGA-8, NAVIGA-10).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command as Std;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use detente_core::command::{Command, Lines, Outcome, Owner, Request, Style, Target};
use detente_core::diff::Row;
use detente_core::git::Repo;
use detente_core::github::PullRequest;
use detente_core::lsp::fake::{self, Received};
use detente_core::lsp::{Client, Servers, State, file_uri};
use detente_core::navigate::Location;
use detente_core::settings::{Lsp, Settings};
use detente_gui::FormatDocument;
use detente_gui::GoToSymbol;
use detente_gui::TogglePullServer;
use detente_gui::code::{self, CodeView};
use detente_gui::diff::RowProblem;
use detente_gui::hidden::{self, HiddenTrees};
use detente_gui::instance::Instance;
use detente_gui::lsp::{Ask, LanguageServers};
use gpui::base::input::DiagnosticSeverity;
use gpui::component::input::GoToDefinition;
use gpui::{AppContext, Entity, Modifiers, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

fn git(dir: &Path, args: &[&str]) {
    let ok = Std::new("git")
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
        Box::new(move |_: &[String], root: &Path, _: &Value| {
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
fn go_to_symbol_asks_the_server_then_searches_names(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let answer = Arc::new(AtomicBool::new(true));
    let answers = answer.clone();
    let (servers, started) = fakes(move |root, method| match method {
        // A symbol the name search would not find.
        "workspace/symbol" if answers.load(Ordering::SeqCst) => json!([
            {"name": "helper", "kind": 12, "location": place(&root.join("main.rs"), 1, 4)},
        ]),
        _ => Value::Null,
    });
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let settle = |cx: &mut VisualTestContext| {
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
    };

    cx.dispatch_action(GoToSymbol);
    settle(cx);
    view.read_with(cx, |v, _| {
        assert_eq!(v.choices_title, "Symbols: 1 from the language server");
        assert_eq!(v.previews, ["function helper"]);
        assert_eq!(v.choices, [at("main.rs", 1, 4)]);
    });
    let asked = started.lock().unwrap()[0].method("workspace/symbol");
    assert_eq!(asked[0]["params"], json!({"query": "helper"}));

    // A server without an answer: found by name.
    answer.store(false, Ordering::SeqCst);
    cx.simulate_keystrokes("end");
    cx.simulate_input("s");
    cx.simulate_keystrokes("backspace");
    settle(cx);
    view.read_with(cx, |v, _| {
        assert_eq!(
            v.choices_title,
            "Symbols: 1 by name (the language server found none)"
        );
        assert_eq!(v.previews, ["fn helper"]);
        assert_eq!(v.choices, [at("lib.rs", 0, 7)]);
    });
}

#[gpui::test]
fn go_to_symbol_searches_names_in_languages_whose_server_is_not_ready(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    std::fs::write(dir.path().join("a.py"), "def helper():\n    pass\n").unwrap();
    std::fs::write(dir.path().join("b.py"), "def helper_two():\n    pass\n").unwrap();
    let knows = Arc::new(AtomicBool::new(true));
    let known = knows.clone();
    let start = move |command: &[String], root: &Path, _: &Value| {
        let (dir, rust) = (root.to_owned(), command[0] == "rust-analyzer");
        let known = known.clone();
        let (client, _) = fake::client(root, "utf-16", move |method, _| {
            let progress = |value: Value| {
                let params = json!({"token": 1, "value": value});
                json!({"method": "$/progress", "params": params})
            };
            let helper = |file: &str, column| {
                let at = place(&dir.join(file), 0, column);
                json!([{"name": "helper", "kind": 12, "location": at}])
            };
            Some(match method {
                "workspace/symbol" if rust => helper("lib.rs", 7),
                // Not yet the one in b.py.
                "workspace/symbol" if known.load(Ordering::SeqCst) => helper("a.py", 4),
                "a/index" => progress(json!({"kind": "begin", "title": "Indexing"})),
                "a/indexed" => progress(json!({"kind": "end"})),
                _ => Value::Null,
            })
        })?;
        Ok(client)
    };
    let servers = Arc::new(Servers::with_starter(Lsp::default(), Box::new(start)));
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let python = servers.get(&root, Path::new("a.py")).unwrap().unwrap();
    cx.dispatch_action(GoToSymbol);
    let asked = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("end");
        cx.simulate_input("s");
        cx.simulate_keystrokes("backspace");
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        view.read_with(cx, |v, _| (v.choices_title.clone(), v.choices.clone()))
    };
    let (a, b, lib) = (at("a.py", 0, 4), at("b.py", 0, 4), at("lib.rs", 0, 7));

    python.notify("a/index", Value::Null).unwrap();
    wait_until("it is indexing", || python.indexing().is_some());
    let (title, found) = asked(cx);
    assert_eq!(
        title,
        "Symbols: 2 from the language server, 1 by name (python's is still indexing)"
    );
    assert_eq!(found, [a.clone(), lib.clone(), b.clone()], "each once");

    python.notify("a/indexed", Value::Null).unwrap();
    wait_until("it is done", || python.indexing().is_none());
    let (title, found) = asked(cx);
    assert_eq!(title, "Symbols: 2 from the language server");
    assert_eq!(found, [a.clone(), lib.clone()]);

    knows.store(false, Ordering::SeqCst);
    let (title, found) = asked(cx);
    assert_eq!(
        title,
        "Symbols: 1 from the language server, 2 by name (python's found none)"
    );
    assert_eq!(found, [a, lib, b]);
}

/// A protocol text edit replacing `line`'s characters `from` to `to` with `text`.
fn text_edit(line: u32, from: u32, to: u32, text: &str) -> Value {
    json!({"range": {"start": {"line": line, "character": from},
                     "end": {"line": line, "character": to}},
           "newText": text})
}

#[gpui::test]
fn renames_and_code_actions_edit_the_text_and_the_work_tree(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let (servers, started) = fakes(|root, method| match method {
        "textDocument/rename" => json!({"changes": {
            file_uri(&root.join("main.rs")): [text_edit(1, 4, 10, "assist")],
            file_uri(&root.join("lib.rs")): [text_edit(0, 7, 13, "assist")],
        }}),
        "textDocument/codeAction" => json!([{
            "title": "Add a doc comment",
            "edit": {"changes": {file_uri(&root.join("main.rs")): [text_edit(0, 0, 0, "/// Runs.\n")]}},
        }]),
        "textDocument/hover" => json!({"contents": "fn helper()"}),
        _ => Value::Null,
    });
    let (view, cx) = open(cx, &servers, repo.clone(), None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let text = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| v.editor.read(cx).text().to_string())
    };

    // F2 asks for the new name by the old one, which it starts with, in place of its hover.
    cx.simulate_keystrokes(&format!("{0}-k {0}-i", detente_gui::SECONDARY));
    cx.run_until_parked();
    view.read_with(cx, |v, cx| {
        assert!(v.editor.read(cx).hover_popover().is_some())
    });
    cx.simulate_keystrokes("f2");
    cx.run_until_parked();
    let name = view.read_with(cx, |v, cx| {
        let editor = v.editor.read(cx);
        assert!(v.renaming && editor.hover_popover().is_none());
        assert_eq!(v.rename_box.read(cx).value().as_ref(), "helper");
        let at = editor.text().to_string().find("helper").unwrap();
        editor.range_to_bounds(&(at..at + 6)).unwrap()
    });
    let panel = cx.debug_bounds("rename").expect("the box");
    assert_eq!(panel.top(), name.bottom(), "under the name");
    assert!(panel.left() < name.left() && name.left() < panel.right());

    // The same name is nothing to ask for, and a click elsewhere closes the box.
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!((v.renaming, v.status.as_str()), (false, ""))
    });
    cx.simulate_keystrokes("f2");
    cx.run_until_parked();
    let below = gpui::point(name.left(), panel.bottom() + gpui::px(40.));
    cx.simulate_click(below, gpui::Modifiers::none());
    view.update_in(cx, |v, window, cx| {
        assert!(!v.renaming);
        v.navigate(at("main.rs", 1, 6), window, cx);
    });

    // Enter renames it in the shown text and in the other file on disk, the cursor at the name.
    cx.simulate_keystrokes("f2");
    cx.simulate_input("assist");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(text(cx), "fn main() {\n    assist();\n}\n");
    assert_eq!(
        std::fs::read_to_string(root.join("lib.rs")).unwrap(),
        "pub fn assist() {}\n"
    );
    view.read_with(cx, |v, cx| {
        assert!(!v.renaming);
        assert_eq!(v.status, "renamed 2 places in 2 files, 1 of them saved");
        let at = v.editor.read(cx).cursor_position();
        assert_eq!((at.line, at.character), (1, 4));
    });
    let received = started.lock().unwrap()[0].clone();
    assert_eq!(
        received.method("textDocument/rename")[0]["params"]["newName"],
        "assist"
    );
    // One edit of the text, undone at once.
    cx.simulate_keystrokes(&format!("{}-z", detente_gui::SECONDARY));
    assert_eq!(text(cx), "fn main() {\n    helper();\n}\n");

    // Code actions list in the picker; enter makes the one chosen.
    cx.simulate_keystrokes(&format!("{}-.", detente_gui::SECONDARY));
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "1 code action");
        assert_eq!(v.previews, ["Add a doc comment"]);
    });
    let panel = cx.debug_bounds("picker").expect("the list");
    assert_eq!(panel.top(), name.bottom(), "under the cursor's line");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(text(cx).starts_with("/// Runs.\nfn main()"));
    view.read_with(cx, |v, _| {
        assert!(v.choices.is_empty() && v.actions.is_empty());
        assert_eq!(v.status, "Add a doc comment");
    });

    // Other revisions are not renamed in.
    let (view, cx) = open(cx, &servers, repo, Some("HEAD"), at("main.rs", 1, 6));
    cx.simulate_keystrokes("f2");
    view.read_with(cx, |v, _| {
        assert!(!v.renaming);
        assert_eq!(v.status, "rename is for the work tree");
    });
}

/// The app's servers: fakes that rename `helper` to `assist` where `lib.rs` and `main.rs` have
/// it, in the text of each that they were given, or for one not open the disk's when they last heard
/// of a change there. A code action does the same.
fn renaming() -> Arc<Servers> {
    let start = |_: &[String], root: &Path, _: &Value| {
        let dir = root.to_owned();
        let texts: Mutex<[HashMap<String, String>; 2]> = Mutex::default();
        let (client, _) = fake::client(root, "utf-16", move |method, params| {
            let mut texts = texts.lock().unwrap();
            let [open, read] = &mut *texts;
            let document = &params["textDocument"];
            let uri = document["uri"].as_str().unwrap_or_default().to_owned();
            let given = |text: &Value| text.as_str().unwrap().to_owned();
            match method {
                "textDocument/didOpen" => {
                    open.insert(uri, given(&document["text"]));
                }
                "textDocument/didChange" => {
                    open.insert(uri, given(&params["contentChanges"][0]["text"]));
                }
                "textDocument/didClose" => {
                    open.remove(&uri);
                }
                "workspace/didChangeWatchedFiles" => read.clear(),
                _ => {}
            }
            let edits = ["lib.rs", "main.rs"].map(|file| {
                let uri = file_uri(&dir.join(file));
                let disk = || std::fs::read_to_string(dir.join(file)).unwrap();
                let known = read.entry(uri.clone()).or_insert_with(disk);
                let text = open.get(&uri).unwrap_or(known);
                let edits: Vec<Value> = (text.lines().enumerate())
                    .filter_map(|(line, text)| Some((line as u32, text.find("helper")? as u32)))
                    .map(|(line, at)| text_edit(line, at, at + 6, "assist"))
                    .collect();
                (uri, json!(edits))
            });
            let edit = json!({"changes": serde_json::Map::from_iter(edits)});
            match method {
                "textDocument/rename" => Some(edit),
                "textDocument/codeAction" => {
                    Some(json!([{"title": "Rename to assist", "edit": edit}]))
                }
                _ => Some(Value::Null),
            }
        })?;
        Ok(client)
    };
    Arc::new(Servers::with_starter(Lsp::default(), Box::new(start)))
}

fn text_of(view: &Entity<CodeView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |v, cx| v.editor.read(cx).text().to_string())
}

/// Types `text` at the start of the shown file.
fn add_above(view: &Entity<CodeView>, text: &'static str, cx: &mut VisualTestContext) {
    view.update_in(cx, |v, window, cx| {
        let focused = window.focused(cx);
        v.editor.update(cx, |state, cx| {
            state.set_cursor_position(gpui::component::input::Position::new(0, 0), window, cx);
            state.replace(text, window, cx);
        });
        // Moving the cursor takes the keys.
        if let Some(focused) = focused {
            window.focus(&focused, cx);
        }
    });
    cx.run_until_parked();
}

/// Renames `helper`, on the second line of the shown `main.rs`, to `assist`.
fn rename_helper(view: &Entity<CodeView>, cx: &mut VisualTestContext) {
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("main.rs", 1, 6), window, cx)
    });
    cx.simulate_keystrokes("f2");
    cx.simulate_input("assist");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

#[gpui::test]
fn a_rename_edits_the_unsaved_text_of_a_file_left(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let servers = renaming();
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    let disk = || std::fs::read_to_string(root.join("lib.rs")).unwrap();

    // lib.rs, left with a line typed above what is renamed, stays open in the server as it is.
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("lib.rs", 0, 0), window, cx)
    });
    add_above(&view, "// added\n", cx);
    rename_helper(&view, cx);
    let lib = Path::new("lib.rs");
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "renamed 2 places in 2 files");
        assert_eq!(v.unsaved[lib].1, "// added\npub fn assist() {}\n");
    });
    assert_eq!(text_of(&view, cx), "fn main() {\n    assist();\n}\n");
    assert_eq!(disk(), "pub fn helper() {}\n", "not written");
    assert!(client.holds(lib, "// added\npub fn assist() {}\n"));

    // Saved, it is closed there.
    view.update_in(cx, |v, window, cx| v.save_all(window, cx).unwrap());
    cx.run_until_parked();
    assert_eq!(disk(), "// added\npub fn assist() {}\n");
    assert!(!client.is_open(lib));
    assert!(client.is_open(Path::new("main.rs")));
}

#[gpui::test]
fn undoing_a_rename_takes_all_of_it_back(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let (one, two) = ("fn main() {\n    helper();\n", "    helper();\n}\n");
    let was = format!("{one}    one();\n    two();\n{two}");
    std::fs::write(root.join("main.rs"), &was).unwrap();
    let servers = renaming();
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let read = |file: &str| std::fs::read_to_string(root.join(file)).unwrap();
    view.update(cx, |v, cx| {
        let lines = |start, end| Lines { start, end };
        for (id, lines) in [(1, lines(2, 2)), (2, lines(3, 4))] {
            v.highlight(id, lines, Style::Info, Owner::Agent, None, cx);
        }
    });
    let marked = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            let lines = v.highlights.iter().map(|h| h.lines.to_string());
            lines.collect::<Vec<_>>().join(" ")
        })
    };
    let undo = format!("{}-z", detente_gui::SECONDARY);
    let status = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.status.clone());

    rename_helper(&view, cx);
    let now = was.replace("helper", "assist");
    assert_eq!(text_of(&view, cx), now);
    assert_eq!(read("lib.rs"), "pub fn assist() {}\n");
    assert_eq!(status(cx), "renamed 3 places in 2 files, 1 of them saved");
    assert_eq!(marked(cx), "2 3-4", "where they were");

    // The file written is written back, and nothing is selected for the next key to replace.
    cx.simulate_keystrokes(&undo);
    cx.run_until_parked();
    assert_eq!(text_of(&view, cx), was);
    assert_eq!(read("lib.rs"), "pub fn helper() {}\n");
    assert_eq!(status(cx), "undone in 1 other file too");
    assert_eq!(marked(cx), "2 3-4");
    view.read_with(cx, |v, cx| {
        assert!(v.editor.read(cx).selected_range().is_empty())
    });

    cx.dispatch_action(gpui::component::input::Redo);
    cx.run_until_parked();
    assert_eq!(text_of(&view, cx), now);
    assert_eq!(read("lib.rs"), "pub fn assist() {}\n");

    // One changed since is left as it is.
    std::fs::write(root.join("lib.rs"), "mine\n").unwrap();
    cx.simulate_keystrokes(&undo);
    cx.run_until_parked();
    assert_eq!(text_of(&view, cx), was);
    assert_eq!(read("lib.rs"), "mine\n");
    assert_eq!(status(cx), "not undone in lib.rs, changed since");
}

#[gpui::test]
fn edits_are_asked_for_once_the_server_heard_of_changes_on_disk(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let servers = renaming();
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let lib = root.join("lib.rs");
    let disk = || std::fs::read_to_string(&lib).unwrap();
    cx.update(|_, cx| detente_gui::lsp::check_disk(cx));
    cx.run_until_parked();

    // Changed just before, with nothing having looked since.
    std::fs::write(&lib, "// added\npub fn helper() {}\n").unwrap();
    rename_helper(&view, cx);
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "renamed 2 places in 2 files, 1 of them saved")
    });
    assert_eq!(disk(), "// added\npub fn assist() {}\n");

    std::fs::write(&lib, "// a\n// b\npub fn helper() {}\n").unwrap();
    std::fs::write(root.join("main.rs"), "fn main() {\n    helper();\n}\n").unwrap();
    view.update_in(cx, |v, window, cx| {
        v.check_disk(window, cx);
        v.code_actions_start(window, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(disk(), "// a\n// b\npub fn assist() {}\n");
}

#[gpui::test]
fn a_rename_leaves_a_file_unsaved_in_another_view(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let servers = renaming();
    let (a, cx) = open(cx, &servers, repo.clone(), None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let opening = cx.update(|_, cx| code::open(repo, None, at("lib.rs", 0, 0), cx));
    let (handle, b) = cx
        .foreground_executor()
        .block_test(opening)
        .expect("open a window");
    let bcx = VisualTestContext::from_window(handle, cx).into_mut();
    bcx.run_until_parked();
    add_above(&b, "// added\n", bcx);
    let disk = || std::fs::read_to_string(root.join("lib.rs")).unwrap();

    rename_helper(&a, cx);
    a.read_with(cx, |v, _| {
        assert_eq!(v.status, "lib.rs has unsaved edits: save it first");
    });
    assert_eq!(text_of(&a, cx), "fn main() {\n    helper();\n}\n");
    assert_eq!(disk(), "pub fn helper() {}\n");

    // Once saved it is renamed in too, and again after that: the server is given what is written.
    b.update_in(bcx, |v, window, cx| v.save(window, cx));
    bcx.run_until_parked();
    rename_helper(&a, cx);
    a.read_with(cx, |v, _| {
        assert_eq!(v.status, "renamed 2 places in 2 files, 1 of them saved")
    });
    assert_eq!(disk(), "// added\npub fn assist() {}\n");
    let client = servers.running(&root, Path::new("lib.rs")).unwrap();
    assert!(client.holds(Path::new("lib.rs"), &disk()));
}

#[gpui::test]
fn a_rename_leaves_a_file_the_server_has_another_text_of(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let servers = renaming();
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    let lib = Path::new("lib.rs");
    client.sync(lib, "// had\npub fn helper() {}\n").unwrap();
    let disk = || std::fs::read_to_string(root.join(lib)).unwrap();

    rename_helper(&view, cx);
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "lib.rs changed meanwhile; try again")
    });
    assert_eq!(disk(), "pub fn helper() {}\n");
    rename_helper(&view, cx);
    assert_eq!(disk(), "pub fn assist() {}\n");
}

#[gpui::test]
fn a_rename_is_of_what_an_open_file_has_on_disk_by_then(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let servers = renaming();
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    let lib = Path::new("lib.rs");
    client.sync(lib, "pub fn helper() {}\n").unwrap();
    std::fs::write(root.join(lib), "// added\npub fn helper() {}\n").unwrap();
    let disk = || std::fs::read_to_string(root.join(lib)).unwrap();

    rename_helper(&view, cx);
    assert_eq!(disk(), "// added\npub fn assist() {}\n");
}

#[gpui::test]
fn a_code_action_is_made_only_in_the_text_it_was_offered_for(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let servers = renaming();
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let disk = || std::fs::read_to_string(root.join("lib.rs")).unwrap();
    let offer = |cx: &mut VisualTestContext| {
        view.update_in(cx, |v, window, cx| v.code_actions_start(window, cx));
        cx.run_until_parked();
        view.read_with(cx, |v, _| assert_eq!(v.previews, ["Rename to assist"]));
    };
    let refused = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        view.read_with(cx, |v, _| {
            assert_eq!(
                v.status,
                "the files changed meanwhile; ask for code actions again"
            );
            assert!(v.actions.is_empty() && v.choices.is_empty());
        });
    };

    // The shown text changes while they are listed, then the other file.
    offer(cx);
    add_above(&view, "// added\n", cx);
    refused(cx);
    offer(cx);
    std::fs::write(root.join("lib.rs"), "// more\npub fn helper() {}\n").unwrap();
    refused(cx);
    let main = "// added\nfn main() {\n    helper();\n}\n";
    assert_eq!(text_of(&view, cx), main);
    assert_eq!(disk(), "// more\npub fn helper() {}\n");

    offer(cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(text_of(&view, cx), main.replace("helper", "assist"));
    assert_eq!(disk(), "// more\npub fn assist() {}\n");
}

#[gpui::test]
fn formatting_edits_the_text_in_one_step(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    // What the formatter does: 0 adds and reindents lines, 1 nothing, 2 replaces the text.
    let formatted = Arc::new(Mutex::new(0));
    let done = formatted.clone();
    let (servers, started) = fakes(move |_, method| match method {
        "initialize" => json!({"capabilities": {"documentFormattingProvider": true}}),
        "textDocument/formatting" => match *done.lock().unwrap() {
            0 => json!([text_edit(0, 0, 0, "// Runs.\n"), text_edit(1, 0, 4, "  ")]),
            1 => json!([]),
            _ => json!([{
                "range": {"start": {"line": 0, "character": 0},
                          "end": {"line": 3, "character": 0}},
                "newText": "fn main() {\n\thelper();\n}\n",
            }]),
        },
        _ => Value::Null,
    });
    let (view, cx) = open(cx, &servers, repo.clone(), None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let state = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| {
            let editor = v.editor.read(cx);
            let at = editor.cursor_position();
            let text = editor.text().to_string();
            (text, (at.line, at.character), v.status.clone())
        })
    };
    cx.dispatch_action(FormatDocument);
    cx.run_until_parked();
    let (text, cursor, status) = state(cx);
    assert_eq!(text, "// Runs.\nfn main() {\n  helper();\n}\n");
    assert_eq!((cursor, status.as_str()), ((2, 4), "formatted"));
    let received = started.lock().unwrap()[0].clone();
    assert_eq!(
        received.method("textDocument/formatting")[0]["params"]["options"],
        json!({"tabSize": 4, "insertSpaces": true})
    );
    assert_eq!(
        std::fs::read_to_string(root.join("main.rs")).unwrap(),
        "fn main() {\n    helper();\n}\n",
        "not saved"
    );
    *formatted.lock().unwrap() = 1;
    cx.dispatch_action(FormatDocument);
    cx.run_until_parked();
    assert_eq!(state(cx).2, "already formatted");
    cx.simulate_keystrokes(&format!("{}-z", detente_gui::SECONDARY));
    assert_eq!(state(cx).0, "fn main() {\n    helper();\n}\n");

    // With the cursor in what is replaced, it stays on its line.
    *formatted.lock().unwrap() = 2;
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("main.rs", 1, 6), window, cx)
    });
    cx.dispatch_action(FormatDocument);
    cx.run_until_parked();
    let (text, cursor, _) = state(cx);
    assert_eq!(text, "fn main() {\n\thelper();\n}\n");
    assert_eq!(cursor, (1, 6));

    // Other revisions are not formatted.
    let (view, cx) = open(cx, &servers, repo, Some("HEAD"), at("main.rs", 1, 6));
    cx.dispatch_action(FormatDocument);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "formatting is for the work tree");
    });
}

#[gpui::test]
fn a_server_without_a_formatter_says_so(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let (servers, started) = fakes(|_, _| Value::Null);
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    cx.dispatch_action(FormatDocument);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "rust-analyzer does not format");
    });
    let received = started.lock().unwrap()[0].clone();
    assert!(received.method("textDocument/formatting").is_empty());
}

#[gpui::test]
fn without_an_answer_or_in_other_revisions_names_are_searched(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let begins = |title: &str| {
        let begins = json!({"kind": "begin", "title": title});
        json!({"method": "$/progress", "params": {"token": title, "value": begins}})
    };
    let (servers, started) = fakes(move |_, method| match method {
        // Not what the question is answered with.
        "textDocument/references" => json!(1),
        "a/check" => begins("cargo check"),
        "a/index" => begins("Indexing"),
        _ => Value::Null,
    });
    let (view, cx) = open(cx, &servers, repo.clone(), None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("lib.rs", 0, 7));
        let why = "the language server found none";
        assert_eq!(v.status, format!("definition of helper by name ({why})"));
    });
    // The status and the list say why a search stands in.
    view.update_in(cx, |v, window, cx| v.find_references(window, cx));
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        let why = "the language server did not answer";
        assert_eq!(v.status, format!("2 references to helper by name ({why})"));
        assert_eq!(v.choices_title, v.status);
    });
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    let peeked = |why: &str, cx: &mut VisualTestContext| {
        view.update_in(cx, |v, window, cx| v.peek_definition(window, cx));
        cx.run_until_parked();
        view.read_with(cx, |v, _| {
            assert_eq!(v.status, format!("definition of helper by name ({why})"));
        });
    };
    // It knows its symbols during a check of the code.
    client.notify("a/check", Value::Null).unwrap();
    wait_until("it is busy", || client.busy().is_some());
    peeked("the language server found none", cx);
    client.notify("a/index", Value::Null).unwrap();
    wait_until("it is indexing", || client.indexing().is_some());
    peeked("the language server found none yet", cx);
    assert_eq!(
        started.lock().unwrap()[0]
            .method("textDocument/definition")
            .len(),
        3,
        "asked first"
    );

    // Other revisions neither start nor ask a server.
    let (servers, started) = fakes(|_, _| Value::Null);
    let (view, cx) = open(cx, &servers, repo, Some("HEAD"), at("main.rs", 1, 6));
    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("lib.rs", 0, 7));
        assert_eq!(v.status, "definition of helper by name");
    });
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

#[gpui::test]
fn a_definition_only_outside_the_work_tree_is_not_searched_for(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    // The server knows `helper` from a library, in no file of its own; the work tree has
    // another of that name.
    let (servers, _) = fakes(|_, method| match method {
        "textDocument/definition" => {
            let at = json!({"line": 0, "character": 0});
            json!([{"uri": "jdt://contents/Lib.class", "range": {"start": at, "end": at}}])
        }
        _ => Value::Null,
    });
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(
            v.location,
            at("main.rs", 1, 6),
            "not the work tree's helper"
        );
        assert_eq!(v.status, "helper is defined outside the work tree");
    });
}

#[gpui::test]
fn a_definition_in_a_library_opens_read_only(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let library = tempfile::tempdir().unwrap();
    let outside = library.path().join("dep.rs");
    let source = "pub fn helper() {}\n\npub fn helped() {\n    helper();\n}\n";
    std::fs::write(&outside, source).unwrap();
    let there = outside.clone();
    let (servers, _) = fakes(move |_, method| match method {
        "textDocument/definition" => json!([place(&there, 0, 7)]),
        _ => Value::Null,
    });
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    let text = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| v.editor.read(cx).text().to_string())
    };
    view.read_with(cx, |v, cx| {
        assert_eq!(v.outside(), Some(outside.as_path()), "{}", v.status);
        assert_eq!((v.location.line, v.location.column), (0, 7));
        assert_eq!(v.title(), "detente: dep.rs (read-only)");
        assert!(!v.modified(cx));
    });
    assert_eq!(text(cx), source);

    // Typing does nothing, and saving and blame say why.
    cx.simulate_input("x");
    cx.run_until_parked();
    assert_eq!(text(cx), source);
    cx.dispatch_action(detente_gui::Save);
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "a file outside the repository is read-only");
    });
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), source);
    cx.dispatch_action(detente_gui::ToggleBlame);
    view.read_with(cx, |v, _| {
        assert!(!v.blaming);
        assert_eq!(v.status, "a file outside the repository has no blame");
    });

    // Its server is asked about it too.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.navigate(at(outside.to_str().unwrap(), 3, 6), window, cx)
        })
    });
    cx.run_until_parked();
    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!((v.location.line, v.location.column), (0, 7));
    });

    for _ in 0..3 {
        cx.dispatch_action(detente_gui::GoBack);
        cx.run_until_parked();
    }
    view.read_with(cx, |v, _| {
        assert_eq!(v.outside(), None);
        assert_eq!(v.location, at("main.rs", 1, 6), "back where it was asked");
    });
}

#[gpui::test]
fn a_server_that_stops_is_started_again_while_its_file_shows(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let (servers, started) = fakes(|root, method| match method {
        "textDocument/didOpen" => json!({
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": file_uri(&root.join("main.rs")), "diagnostics": []},
        }),
        _ => Value::Null,
    });
    let (_view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    poll(cx, &client, 1);

    // The server exits; the next check starts another, which is given the file.
    client.notify("exit", Value::Null).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !client.stopped() {
        assert!(Instant::now() < deadline, "the server did not stop");
        std::thread::sleep(Duration::from_millis(10));
    }
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    wait_running(&servers, &root, "main.rs");
    let again = servers.running(&root, Path::new("main.rs")).unwrap();
    poll(cx, &again, 1);
    assert_eq!(started.lock().unwrap().len(), 2);
    let received = started.lock().unwrap()[1].clone();
    assert_eq!(received.method("textDocument/didOpen").len(), 1);
}

#[gpui::test]
fn a_server_that_stops_too_often_says_why_and_is_left_until_restarted(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    // Answers `initialize`, then logs a line.
    let answer = r#"{"jsonrpc":"2.0","id":1,"result":{"capabilities":{}}}"#;
    let script = format!(
        "read -r _; printf 'Content-Length: {}\\r\\n\\r\\n%s' '{answer}'; echo boom >&2; exec sleep 600",
        answer.len()
    );
    let servers = Arc::new(Servers::with_starter(
        Lsp::default(),
        Box::new(move |_: &[String], root: &Path, settings: &Value| {
            let command = ["sh", "-c", &script].map(str::to_owned);
            Client::spawn(&command, root, settings)
        }),
    ));
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    let stop = |cx: &mut VisualTestContext| {
        wait_running(&servers, &root, "main.rs");
        // It is seen to run.
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        let client = servers.running(&root, Path::new("main.rs")).unwrap();
        wait_until("the log", || !client.logged().is_empty());
        client.kill();
        wait_until("the end", || client.stopped());
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        view.read_with(cx, |v, _| v.status.clone())
    };
    for _ in 0..3 {
        assert_eq!(stop(cx), "restarting rust-analyzer, which stopped: boom");
    }
    assert_eq!(stop(cx), "rust-analyzer stopped: boom");
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    let state = servers.state(&root, Path::new("main.rs"));
    assert_eq!(state, State::Stopped("boom".into()), "left as it is");
    assert!(cx.debug_bounds("language-server").is_some(), "drawn");

    cx.dispatch_action(detente_gui::RestartLanguageServer);
    cx.run_until_parked();
    wait_running(&servers, &root, "main.rs");
    servers.kill_all();
}

#[gpui::test]
fn the_status_bar_says_where_the_server_is_and_restarts_it(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let (servers, started) = fakes(|_, method| match method {
        "textDocument/didOpen" => json!({
            "method": "$/progress",
            "params": {"token": 1, "value": {"kind": "begin", "title": "Indexing"}},
        }),
        _ => Value::Null,
    });
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let state = |view: &Entity<CodeView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            v.server_state()
                .map(|(program, state)| (program.to_owned(), state.clone()))
        })
    };
    let busy = Some(("rust-analyzer".into(), State::Busy("Indexing".into())));
    let until = |cx: &mut VisualTestContext| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while state(&view, cx) != busy {
            assert!(Instant::now() < deadline, "{:?}", state(&view, cx));
            std::thread::sleep(Duration::from_millis(10));
            cx.executor().advance_clock(Duration::from_millis(300));
            cx.run_until_parked();
        }
    };
    until(cx);
    assert!(cx.debug_bounds("language-server").is_some(), "drawn");

    let first = servers.running(&root, Path::new("main.rs")).unwrap();
    cx.dispatch_action(detente_gui::RestartLanguageServer);
    cx.run_until_parked();
    wait_running(&servers, &root, "main.rs");
    let second = servers.running(&root, Path::new("main.rs")).unwrap();
    assert!(!Arc::ptr_eq(&first, &second), "another one");
    until(cx);
    assert_eq!(started.lock().unwrap().len(), 2);
    let received = started.lock().unwrap()[1].clone();
    assert_eq!(
        received.method("textDocument/didOpen").len(),
        1,
        "given the file again"
    );

    // A file with no server names none.
    view.update_in(cx, |v, window, cx| {
        std::fs::write(root.join("notes.txt"), "hi\n").unwrap();
        v.navigate(at("notes.txt", 0, 0), window, cx)
    });
    cx.run_until_parked();
    assert_eq!(state(&view, cx), None);
}

#[gpui::test]
fn a_server_that_did_not_start_is_named_with_why(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let tries: Arc<Mutex<u32>> = Arc::default();
    let counted = tries.clone();
    let servers = Arc::new(Servers::with_starter(
        Lsp::default(),
        Box::new(move |_: &[String], _: &Path, _: &Value| {
            *counted.lock().unwrap() += 1;
            Err("no such server".into())
        }),
    ));
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    let failed = State::Failed("no such server".into());
    let until_failed = |cx: &mut VisualTestContext, after: u32| {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            cx.executor().advance_clock(Duration::from_millis(300));
            cx.run_until_parked();
            let named = view.read_with(cx, |v, _| v.server_state().map(|(_, s)| s.clone()));
            if *tries.lock().unwrap() > after && named.as_ref() == Some(&failed) {
                break;
            }
            assert!(Instant::now() < deadline, "{named:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    until_failed(cx, 0);
    // Restarting tries it again.
    cx.dispatch_action(detente_gui::RestartLanguageServer);
    until_failed(cx, 1);
}

#[gpui::test]
fn a_file_the_view_leaves_is_closed_in_its_server(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let (servers, started) = fakes(|root, method| match method {
        "textDocument/didOpen" => json!({
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": file_uri(&root.join("main.rs")), "diagnostics": []},
        }),
        _ => Value::Null,
    });
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    poll(cx, &client, 1);
    assert!(client.is_open(Path::new("main.rs")));

    view.update_in(cx, |v, window, cx| {
        v.navigate(at("lib.rs", 0, 0), window, cx)
    });
    cx.run_until_parked();
    let deadline = Instant::now() + Duration::from_secs(5);
    while client.is_open(Path::new("main.rs")) {
        assert!(Instant::now() < deadline, "main.rs stays open");
        std::thread::sleep(Duration::from_millis(10));
    }
    // A request after the close: the fake has read it once it answers.
    client
        .hover(Path::new("lib.rs"), "", 0, Duration::from_secs(5))
        .ok();
    let received = started.lock().unwrap()[0].clone();
    let closed = received.method("textDocument/didClose");
    assert_eq!(
        closed[0]["params"]["textDocument"]["uri"],
        json!(file_uri(&root.join("main.rs")))
    );
}

#[gpui::test]
fn a_result_editor_closing_leaves_the_file_open_for_its_view(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let (servers, started) = fakes(|root, method| match method {
        "textDocument/didOpen" => json!({
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": file_uri(&root.join("main.rs")), "diagnostics": []},
        }),
        _ => Value::Null,
    });
    let (_view, cx) = open(cx, &servers, repo.clone(), None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    poll(cx, &client, 1);

    // A conflict's result editor for the same file comes and goes.
    let scratch = cx.update(|window, cx| {
        cx.new(|cx| {
            CodeView::scratch(
                repo,
                "main.rs".into(),
                "fn main() {}\n".into(),
                (0, 0),
                window,
                cx,
            )
        })
    });
    cx.run_until_parked();
    let gone = scratch.downgrade();
    drop(scratch);
    // An update releases what was dropped.
    cx.update(|_, _| {});
    cx.run_until_parked();
    assert!(gone.upgrade().is_none(), "the result editor is released");

    // A request after anything sent before: the fake has read those once it answers.
    client
        .hover(Path::new("lib.rs"), "", 0, Duration::from_secs(5))
        .ok();
    let received = started.lock().unwrap()[0].clone();
    assert!(received.method("textDocument/didClose").is_empty());
    assert!(client.is_open(Path::new("main.rs")));
}

#[gpui::test]
fn two_views_of_a_file_share_its_server_document(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    // Nothing wrong with the file as opened; an error once it is edited.
    let (servers, started) = fakes(|root, method| {
        let diagnostics = match method {
            "textDocument/didOpen" => json!([]),
            "textDocument/didChange" => json!([diagnostic(0, 0, 2, 1, "edited")]),
            _ => return Value::Null,
        };
        json!({
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": file_uri(&root.join("main.rs")), "diagnostics": diagnostics},
        })
    });
    let (a, cx) = open(cx, &servers, repo.clone(), None, at("main.rs", 0, 0));
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    poll(cx, &client, 1);
    // A second view of the file, in another window.
    let opening = cx.update(|_, cx| code::open(repo, None, at("main.rs", 0, 0), cx));
    let (handle, b) = cx
        .foreground_executor()
        .block_test(opening)
        .expect("open a window");
    let bcx = VisualTestContext::from_window(handle, cx).into_mut();
    bcx.run_until_parked();

    // An edit in one gives the server its text: its diagnostics are not the other's.
    b.update_in(bcx, |v, window, cx| {
        v.editor
            .update(cx, |state, cx| state.replace("// added\n", window, cx));
    });
    poll(bcx, &client, 2);
    poll(cx, &client, 2);
    assert_eq!(b.read_with(bcx, |v, cx| v.problem_counts(cx)), (1, 0));
    assert_eq!(a.read_with(cx, |v, cx| v.problem_counts(cx)), (0, 0));
    let a_text = text_of(&a, cx);

    // One leaving the file, with nothing unsaved in it, keeps it open in the server for the other.
    b.update_in(bcx, |v, window, cx| {
        let saved = a_text.clone();
        v.editor
            .update(cx, |state, cx| state.set_value(saved, window, cx));
        v.navigate(at("lib.rs", 0, 0), window, cx)
    });
    bcx.run_until_parked();
    // A request after anything sent before: the fake has read those once it answers.
    let barrier = |client: &Client| {
        client
            .hover(Path::new("lib.rs"), "", 0, Duration::from_secs(5))
            .ok();
    };
    barrier(&client);
    let received = started.lock().unwrap()[0].clone();
    assert!(received.method("textDocument/didClose").is_empty());
    assert!(client.is_open(Path::new("main.rs")));

    // The last one leaving closes it.
    a.update_in(cx, |v, window, cx| {
        v.navigate(at("lib.rs", 0, 0), window, cx)
    });
    cx.run_until_parked();
    let deadline = Instant::now() + Duration::from_secs(5);
    while client.is_open(Path::new("main.rs")) {
        assert!(Instant::now() < deadline, "main.rs stays open");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui::test]
fn previews_show_the_unsaved_text_the_server_was_given(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    // A line added above `helper();` moves it to line 3, which on disk is `}`.
    let (servers, _) = fakes(|root, method| match method {
        "textDocument/references" => json!([place(&root.join("main.rs"), 2, 4)]),
        _ => Value::Null,
    });
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 0, 0));
    wait_running(&servers, &root, "main.rs");
    view.update_in(cx, |v, window, cx| {
        v.editor
            .update(cx, |state, cx| state.replace("// added\n", window, cx));
        let at = gpui::component::input::Position::new(2, 6);
        v.editor
            .update(cx, |state, cx| state.set_cursor_position(at, window, cx));
    });
    cx.simulate_keystrokes("shift-f12");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.choices, vec![at("main.rs", 2, 4)]);
        assert_eq!(v.previews, vec!["helper();".to_owned()]);
    });
}

#[gpui::test]
fn diagnostics_follow_the_shown_text(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    // An error at `helper` in main.rs when it is opened, none once it changes.
    let (servers, started) = fakes(|root, method| {
        let diagnostics = match method {
            "textDocument/didOpen" => json!([{
                "range": {"start": {"line": 1, "character": 4},
                          "end": {"line": 1, "character": 10}},
                "severity": 1, "source": "fake", "message": "cannot find `helper`",
            }, {
                "range": {"start": {"line": 0, "character": 3},
                          "end": {"line": 0, "character": 7}},
                "severity": 2, "message": "unused",
            }]),
            "textDocument/didChange" => json!([]),
            _ => return Value::Null,
        };
        json!({
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": file_uri(&root.join("main.rs")), "diagnostics": diagnostics},
        })
    });
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    let received = started.lock().unwrap()[0].clone();
    let changes = || received.method("textDocument/didChange");
    poll(cx, &client, 1);
    view.read_with(cx, |v, cx| {
        assert_eq!(v.problem_counts(cx), (1, 1));
        let problem = v.problem(cx).expect("the cursor is on one");
        assert_eq!(problem.message.as_str(), "cannot find `helper`");
        assert_eq!(problem.range, 16..22);
    });

    // An edit undone before the server is told keeps them: the editor dropped them, and the
    // server publishes nothing new.
    view.update_in(cx, |v, window, cx| {
        let at = gpui::component::input::Position::new(1, 6);
        v.editor
            .update(cx, |state, cx| state.set_cursor_position(at, window, cx));
    });
    cx.simulate_keystrokes("x backspace");
    poll(cx, &client, 1);
    view.read_with(cx, |v, cx| assert_eq!(v.problem_counts(cx), (1, 1)));
    assert!(changes().is_empty());

    // An edit goes to the server, whose diagnostics replace the old ones.
    cx.simulate_keystrokes("x");
    poll(cx, &client, 2);
    view.read_with(cx, |v, cx| {
        assert_eq!(v.problem_counts(cx), (0, 0));
        assert!(v.problem(cx).is_none());
    });
    let text = &changes()[0]["params"]["contentChanges"][0]["text"];
    assert_eq!(*text, "fn main() {\n    hexlper();\n}\n");

    // So does the file read again after it changed on disk.
    view.update_in(cx, |v, window, cx| v.save(window, cx));
    std::fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
    cx.executor().advance_clock(Duration::from_millis(1100));
    cx.run_until_parked();
    poll(cx, &client, 3);
    let text = &changes()[1]["params"]["contentChanges"][0]["text"];
    assert_eq!(*text, "fn main() {}\n");
}

/// Lets the code views poll, waits for `client`'s `published`th publication, and lets them
/// poll again to show it.
fn poll(cx: &mut VisualTestContext, client: &Client, published: u64) {
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    let deadline = Instant::now() + Duration::from_secs(5);
    while client.published() < published {
        assert!(Instant::now() < deadline, "not published");
        std::thread::sleep(Duration::from_millis(10));
    }
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
}

/// A diagnostic at line `line` and characters `from..to`, as published.
fn diagnostic(line: u32, from: u32, to: u32, severity: u32, message: &str) -> Value {
    json!({
        "range": {"start": {"line": line, "character": from},
                  "end": {"line": line, "character": to}},
        "severity": severity, "message": message,
    })
}

#[gpui::test]
fn problems_list_what_the_servers_published(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    // Opening main.rs reports an error in it; saving it, a warning in lib.rs.
    let (servers, _) = fakes(|root, method| {
        let (file, diagnostics) = match method {
            "textDocument/didOpen" => (
                "main.rs",
                json!([diagnostic(1, 4, 10, 1, "no `helper`\nmore")]),
            ),
            "textDocument/didSave" => ("lib.rs", json!([diagnostic(0, 7, 13, 2, "unused")])),
            _ => return Value::Null,
        };
        json!({
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": file_uri(&root.join(file)), "diagnostics": diagnostics},
        })
    });
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 0, 0));
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    poll(cx, &client, 1);

    let keys = format!("{}-shift-m", detente_gui::SECONDARY);
    cx.simulate_keystrokes(&keys);
    view.read_with(cx, |v, _| {
        assert_eq!(v.choices, vec![at("main.rs", 1, 4)]);
        assert_eq!(v.previews, ["error: no `helper`"]);
        assert_eq!(v.status, "1 problem: 1 error");
    });
    cx.simulate_keystrokes("escape");

    // Saving runs the server's check of the work tree.
    view.update_in(cx, |v, window, cx| v.save(window, cx));
    poll(cx, &client, 2);
    cx.simulate_keystrokes(&keys);
    view.read_with(cx, |v, _| {
        assert_eq!(v.choices, vec![at("lib.rs", 0, 7), at("main.rs", 1, 4)]);
        assert_eq!(v.previews, ["warning: unused", "error: no `helper`"]);
        assert_eq!(v.status, "2 problems: 1 error, 1 warning");
    });
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |v, _| assert_eq!(v.location, at("lib.rs", 0, 7)));
}

#[gpui::test]
fn diagnostics_of_the_same_text_show_as_the_most_severe(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    // As rust-analyzer does, a compiler's help comes as a hint where its error is.
    let (servers, _) = fakes(|root, method| match method {
        "textDocument/didOpen" => json!({
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": file_uri(&root.join("main.rs")),
                "diagnostics": [
                    diagnostic(1, 4, 10, 4, "did you mean `helped`"),
                    diagnostic(1, 4, 10, 1, "no `helper`"),
                    diagnostic(1, 4, 10, 1, "no `helper`"),
                    diagnostic(1, 4, 12, 3, "a call"),
                    diagnostic(0, 3, 7, 2, "unused"),
                ],
            },
        }),
        _ => Value::Null,
    });
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    poll(cx, &client, 1);
    view.read_with(cx, |v, cx| {
        let shown = v.editor.read(cx).diagnostics().unwrap();
        let ranges: Vec<_> = shown.iter().map(|d| d.range.clone()).collect();
        assert_eq!(ranges, [3..7, 16..22, 16..24]);
        let problem = v.problem(cx).expect("the cursor is on one");
        assert_eq!(problem.severity, DiagnosticSeverity::Error);
        assert_eq!(
            problem.message.as_str(),
            "no `helper`\n\nhint: did you mean `helped`"
        );
        assert_eq!(v.problem_counts(cx), (2, 1));
        // The errors and the warning are marked beside the scrollbar, the errors last.
        assert_eq!(v.problems_marked(cx), [3..3, 16..16, 16..16]);
    });

    // The counts list the problems, how many there are of each severity over them.
    let counts = cx.debug_bounds("problem-counts").expect("the counts");
    cx.simulate_click(counts.center(), Default::default());
    view.read_with(cx, |v, _| {
        assert_eq!(v.previews.len(), 5);
        assert_eq!(v.status, "5 problems: 2 errors, 1 warning, 1 info, 1 hint");
    });
    cx.simulate_keystrokes("escape");

    // A file without any has no marks.
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("lib.rs", 0, 0), window, cx)
    });
    cx.run_until_parked();
    view.read_with(cx, |v, cx| assert!(v.problems_marked(cx).is_empty()));
    assert!(cx.debug_bounds("problem-counts").is_none());
}

#[gpui::test]
fn stepping_goes_through_the_errors_and_warnings_of_every_file(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    // Opening main.rs reports a hint, a warning, and an error in it; saving it, a warning in
    // lib.rs.
    let (servers, _) = fakes(|root, method| {
        let (file, diagnostics) = match method {
            "textDocument/didOpen" => (
                "main.rs",
                json!([
                    diagnostic(1, 4, 10, 1, "no `helper`"),
                    diagnostic(0, 0, 2, 4, "a hint"),
                    diagnostic(0, 3, 7, 2, "unused"),
                ]),
            ),
            "textDocument/didSave" => ("lib.rs", json!([diagnostic(0, 7, 13, 2, "unused")])),
            _ => return Value::Null,
        };
        json!({
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": file_uri(&root.join(file)), "diagnostics": diagnostics},
        })
    });
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 0, 0));
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    poll(cx, &client, 1);
    let step = |cx: &mut VisualTestContext, keys: &str| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        view.read_with(cx, |v, cx| {
            let to = v.editor.read(cx).cursor_position();
            let to = at("", to.line as usize, to.character as usize);
            let path = v.location.path.clone();
            (Location { path, ..to }, v.status.clone())
        })
    };
    let said = |to: Location, status: &str| (to, status.to_owned());
    assert_eq!(step(cx, "f8"), said(at("main.rs", 0, 3), "problem 1 of 2"));
    assert_eq!(step(cx, "f8"), said(at("main.rs", 1, 4), "problem 2 of 2"));
    // Past the last is the first.
    assert_eq!(step(cx, "f8"), said(at("main.rs", 0, 3), "problem 1 of 2"));

    view.update_in(cx, |v, window, cx| v.save(window, cx));
    poll(cx, &client, 2);
    assert_eq!(
        step(cx, "shift-f8"),
        said(at("lib.rs", 0, 7), "problem 1 of 3")
    );
    assert_eq!(
        step(cx, "shift-f8"),
        said(at("main.rs", 1, 4), "problem 3 of 3")
    );
    // Going to another file is remembered; stepping within one is not.
    cx.dispatch_action(detente_gui::GoBack);
    view.read_with(cx, |v, _| assert_eq!(v.location, at("lib.rs", 0, 7)));
}

#[gpui::test]
fn lists_of_files_count_their_errors_and_warnings(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let d = dir.path();
    std::fs::create_dir_all(d.join("src/deep")).unwrap();
    std::fs::write(d.join("src/deep/a.rs"), "fn a() {}\n").unwrap();
    std::fs::write(d.join("src/b.rs"), "fn b() {}\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "two"]);
    std::fs::write(d.join("src/b.rs"), "fn b() { c() }\n").unwrap();
    std::fs::write(d.join("main.rs"), "fn main() { helper() }\n").unwrap();
    let root: PathBuf = repo.root().to_owned();
    // Each notification publishes for one file: opening one for a file in a directory, saving
    // one for main.rs, and changing one for the first, which has none left.
    let (servers, _) = fakes(|root, method| {
        let (file, diagnostics) = match method {
            "textDocument/didOpen" => (
                "src/b.rs",
                json!([
                    diagnostic(0, 9, 10, 1, "no `c`"),
                    diagnostic(0, 3, 4, 2, "unused"),
                    diagnostic(0, 9, 10, 4, "a hint"),
                ]),
            ),
            "textDocument/didSave" => ("main.rs", json!([diagnostic(0, 3, 7, 2, "unused")])),
            "textDocument/didChange" => ("src/b.rs", json!([])),
            _ => return Value::Null,
        };
        json!({
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": file_uri(&root.join(file)), "diagnostics": diagnostics},
        })
    });
    cx.update(detente_gui::init);
    let global = LanguageServers(servers.clone());
    cx.update(|cx| cx.set_global(global));
    let open = Command::OpenDiff {
        repo: d.to_path_buf(),
        path: None,
        base: None,
        rev: None,
        pane: None,
        lines: None,
    };
    assert!(run(cx, open).is_ok());
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let diff = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    poll(vcx, &client, 1);

    // The changed files beside the diff.
    let of = |vcx: &mut VisualTestContext, path: &str| {
        vcx.update(|_, cx| diff.read(cx).file_problems.of(Path::new(path)))
    };
    assert_eq!(of(vcx, "src/b.rs"), (1, 1));
    assert_eq!(of(vcx, "main.rs"), (0, 0));
    assert!(vcx.debug_bounds("problems-src/b.rs").is_some());
    assert!(vcx.debug_bounds("problems-main.rs").is_none());

    // The file tree has them at the closed directory a file is in, and at the file once it is
    // open.
    let open = Command::Open {
        repo: d.to_path_buf(),
        path: "main.rs".into(),
        lines: None,
        rev: None,
        pane: None,
    };
    assert!(run(cx, open).is_ok());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    poll(vcx, &client, 1);
    let tree = |vcx: &mut VisualTestContext, path: &str| {
        vcx.update(|_, cx| w.workspace.read(cx).tree.problems.of(Path::new(path)))
    };
    assert_eq!(tree(vcx, "src"), (1, 1));
    assert_eq!(tree(vcx, "src/deep"), (0, 0));
    assert!(vcx.debug_bounds("problems-src").is_some());
    assert!(vcx.debug_bounds("problems-src/b.rs").is_none());
    let src = vcx.debug_bounds("tree-src").expect("the directory");
    vcx.simulate_click(src.center(), Default::default());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("problems-src").is_none());
    assert!(vcx.debug_bounds("problems-src/b.rs").is_some());

    // They follow what the server publishes.
    client.saved(Path::new("main.rs")).unwrap();
    poll(vcx, &client, 2);
    assert_eq!(tree(vcx, "main.rs"), (0, 1));
    assert!(vcx.debug_bounds("problems-main.rs").is_some());
    vcx.update(|window, cx| {
        let view = w.workspace.read(cx).active_view().unwrap();
        let view = view.code().expect("the file").clone();
        let editor = view.read(cx).editor.clone();
        editor.update(cx, |state, cx| state.replace("// ", window, cx));
    });
    poll(vcx, &client, 3);
    assert_eq!(tree(vcx, "src"), (0, 0));
    assert!(vcx.debug_bounds("problems-src/b.rs").is_none());
}

#[gpui::test]
fn problems_need_a_running_server(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("README"), "notes\n").unwrap();
    let (servers, _) = fakes(|_, _| Value::Null);
    // A file of no language with a server starts none.
    let (view, cx) = open(cx, &servers, repo, None, at("README", 0, 0));
    cx.simulate_keystrokes(&format!("{}-shift-m", detente_gui::SECONDARY));
    view.read_with(cx, |v, _| {
        assert!(v.choices.is_empty());
        assert_eq!(v.status, "no language server is running");
    });
    view.update(cx, |v, _| v.status.clear());
    cx.simulate_keystrokes("f8");
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "no language server is running");
    });
}

#[gpui::test]
fn a_server_in_trouble_is_said_and_not_that_there_are_no_problems(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let (servers, _) = fakes(|root, method| {
        let says = |health: &str, quiescent: bool| {
            json!({
                "method": "experimental/serverStatus",
                "params": {"health": health, "quiescent": quiescent, "message": "It broke.\nHere."},
            })
        };
        match method {
            "a/load" => says("ok", false),
            "a/break" => says("error", true),
            "a/mend" => says("ok", true),
            "a/check" => json!({
                "method": "textDocument/publishDiagnostics",
                "params": {"uri": file_uri(&root.join("main.rs")),
                           "diagnostics": [diagnostic(1, 4, 10, 1, "no `helper`")]},
            }),
            _ => Value::Null,
        }
    });
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 0, 0));
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    let list = format!("{}-shift-m", detente_gui::SECONDARY);
    // What the list and the key to the next problem say once `method` is told and `done` is so.
    let said = |cx: &mut VisualTestContext, method: &str, done: &dyn Fn() -> bool| {
        client.notify(method, Value::Null).unwrap();
        wait_until(method, done);
        ["f8", list.as_str()].map(|key| {
            view.update(cx, |v, _| v.status.clear());
            cx.simulate_keystrokes(key);
            view.read_with(cx, |v, _| v.status.clone())
        })
    };
    let loading = "no problems so far (rust-analyzer: loading)";
    assert_eq!(
        said(cx, "a/load", &|| client.busy().is_some()),
        [loading; 2]
    );
    let broke = "rust-analyzer: It broke.";
    assert_eq!(
        said(cx, "a/break", &|| client.trouble().is_some()),
        [broke; 2]
    );
    // It is named beside the file too, where the mouse has all of it.
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    view.read_with(cx, |v, _| match v.server_state() {
        Some((_, State::Troubled(trouble))) => assert_eq!(trouble.message, "It broke.\nHere."),
        state => panic!("{state:?}"),
    });
    assert!(cx.debug_bounds("language-server").is_some(), "drawn");

    // The problems it knows are fewer than there are.
    let [_, listed] = said(cx, "a/check", &|| client.published() == 1);
    assert_eq!(listed, "1 problem: 1 error (rust-analyzer: It broke.)");
    cx.simulate_keystrokes("escape");
    let [_, listed] = said(cx, "a/mend", &|| client.trouble().is_none());
    assert_eq!(listed, "1 problem: 1 error");
}

#[gpui::test]
fn a_problem_between_characters_underlines_one(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    std::fs::write(root.join("main.rs"), "fn a() {\n    helper()\n\n}\n").unwrap();
    let (servers, _) = fakes(|root, method| match method {
        "textDocument/didOpen" => json!({
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": file_uri(&root.join("main.rs")),
                "diagnostics": [
                    diagnostic(1, 12, 12, 1, "expected `;`"),
                    diagnostic(1, 4, 4, 1, "expected *this*"),
                    diagnostic(2, 0, 0, 1, "nothing here"),
                ],
            },
        }),
        _ => Value::Null,
    });
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 12));
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    poll(cx, &client, 1);
    view.read_with(cx, |v, cx| {
        let shown = v.editor.read(cx).diagnostics().unwrap();
        let ranges: Vec<_> = shown.iter().map(|d| d.range.clone()).collect();
        assert_eq!(ranges, [13..14, 20..21, 22..22]);
        let problem = v.problem(cx).expect("at the end of the line");
        assert_eq!(problem.message.as_str(), "expected `;`");
        // The editor's box reads it as Markdown.
        let boxed: Vec<_> = shown.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(
            boxed,
            ["expected \\*this\\*", "expected \\`\\;\\`", "nothing here"]
        );
    });
}

#[gpui::test]
fn the_text_of_a_problem_leaves_the_cursors_line_in_view(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let lines: String = (0..200).map(|n| format!("// {n}\n")).collect();
    std::fs::write(root.join("main.rs"), lines).unwrap();
    let (servers, _) = fakes(|root, method| {
        let long = vec!["a long story"; 60].join("\n");
        let all: Vec<_> = (0..200).map(|n| diagnostic(n, 0, 2, 1, &long)).collect();
        match method {
            "textDocument/didOpen" => json!({
                "method": "textDocument/publishDiagnostics",
                "params": {"uri": file_uri(&root.join("main.rs")), "diagnostics": all},
            }),
            _ => Value::Null,
        }
    });
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 0, 5));
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    poll(cx, &client, 1);
    assert!(cx.debug_bounds("problem-line").is_none(), "beside it");

    // The cursor goes onto the problem of the last line in view.
    let last = view.read_with(cx, |v, cx| {
        let editor = v.editor.read(cx);
        let (first, view) = (
            editor.range_to_bounds(&(0..0)).unwrap(),
            editor.input_bounds(),
        );
        ((view.bottom() - first.top()) / first.size.height) as u32 - 1
    });
    assert!(last > 10, "{last}");
    view.update_in(cx, |v, window, cx| {
        let at = gpui::component::input::Position::new(last, 1);
        v.editor
            .update(cx, |state, cx| state.set_cursor_position(at, window, cx));
    });
    cx.run_until_parked();
    let strip = cx.debug_bounds("problem-line").expect("the problem's text");
    let shown = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| {
            let editor = v.editor.read(cx);
            let (at, view) = (editor.cursor(), editor.input_bounds());
            let line = editor.range_to_bounds(&(at..at)).expect("in view");
            (line.top() >= view.top() && line.bottom() <= view.bottom() + gpui::px(1.))
                .then_some(view)
        })
    };
    let editor = shown(cx).expect("the cursor's line is whole");
    assert!(strip.top() >= editor.bottom() - gpui::px(1.));
    assert!(strip.size.height < gpui::px(120.), "{:?}", strip.size);
}

#[gpui::test]
fn the_list_of_code_actions_takes_the_place_of_a_problems_box(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let (servers, _) = fakes(|root, method| match method {
        "textDocument/didOpen" => json!({
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": file_uri(&root.join("main.rs")),
                       "diagnostics": [diagnostic(1, 4, 10, 1, "no `helper`")]},
        }),
        "textDocument/codeAction" => json!([{
            "title": "Import it",
            "edit": {"changes": {file_uri(&root.join("main.rs")): [text_edit(0, 0, 0, "use x;\n")]}},
        }]),
        _ => Value::Null,
    });
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    poll(cx, &client, 1);
    let name = view.read_with(cx, |v, cx| {
        v.editor.read(cx).range_to_bounds(&(16..22)).unwrap()
    });
    cx.simulate_mouse_move(name.center(), None, gpui::Modifiers::none());
    let boxed = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| v.editor.read(cx).diagnostic_popover().is_some())
    };
    assert!(boxed(cx));
    cx.simulate_keystrokes(&format!("{}-.", detente_gui::SECONDARY));
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.previews, ["Import it"]));
    assert!(!boxed(cx));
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

#[gpui::test]
fn agents_ask_the_server_about_the_text_the_user_sees(cx: &mut TestAppContext) {
    use detente_core::command::{Diagnostic, SourcePlace, SymbolAsk};
    let (dir, _repo) = repo();
    let (servers, started) = fakes(|root, method| match method {
        "textDocument/definition" => json!([place(&root.join("lib.rs"), 0, 7)]),
        "textDocument/implementation" => json!([place(&root.join("lib.rs"), 0, 7)]),
        "textDocument/hover" => json!({"contents": {"kind": "markdown", "value": "fn helper()"}}),
        "textDocument/didOpen" => json!({
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": file_uri(&root.join("main.rs")),
                       "diagnostics": [diagnostic(1, 4, 10, 1, "no `helper`")]},
        }),
        _ => Value::Null,
    });
    cx.update(detente_gui::init);
    cx.update(|cx| cx.set_global(LanguageServers(servers.clone())));
    let symbol = |ask| Command::Symbol {
        repo: dir.path().to_path_buf(),
        path: "main.rs".into(),
        line: 2,
        column: 7,
        ask,
    };

    // No view shows main.rs: its file is read, and closed in the server after.
    assert_eq!(
        run(cx, symbol(SymbolAsk::Definition)),
        Ok(Outcome::Places {
            places: vec![SourcePlace {
                path: "lib.rs".into(),
                line: 1,
                column: 8
            }],
            indexing: None,
            by_name: false,
        })
    );
    let received = started.lock().unwrap()[0].clone();
    assert_eq!(
        received.method("textDocument/definition")[0]["params"]["position"],
        json!({"line": 1, "character": 6})
    );
    let Ok(Outcome::Places { places, .. }) = run(cx, symbol(SymbolAsk::Implementations)) else {
        panic!("no places");
    };
    assert_eq!(places.len(), 1);
    assert_eq!(
        run(cx, symbol(SymbolAsk::Hover)),
        Ok(Outcome::Hover {
            hover: Some("fn helper()".into()),
            indexing: None,
        })
    );
    // Closed before the hover was asked: the fake has read it once it answered. The hover's
    // own close may not be read yet.
    assert!(!received.method("textDocument/didClose").is_empty());
    let diagnostics = Command::Diagnostics {
        repo: dir.path().to_path_buf(),
        path: Some("main.rs".into()),
    };
    assert_eq!(
        run(cx, diagnostics),
        Ok(Outcome::Diagnostics {
            diagnostics: vec![Diagnostic {
                place: SourcePlace {
                    path: "main.rs".into(),
                    line: 2,
                    column: 5
                },
                severity: "error".into(),
                message: "no `helper`".into(),
                source: None,
            }],
            indexing: None,
        })
    );
    let past = Command::Symbol {
        repo: dir.path().to_path_buf(),
        path: "main.rs".into(),
        line: 9,
        column: 1,
        ask: SymbolAsk::Hover,
    };
    assert_eq!(run(cx, past), Err("main.rs has no line 9".into()));

    // A view's unsaved edits are what the server is given, and the file stays open there.
    let open = Command::Open {
        repo: dir.path().to_path_buf(),
        path: "main.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.simulate_input("// edited\n");
    vcx.run_until_parked();
    let closed = received.method("textDocument/didClose").len();
    run(vcx, symbol(SymbolAsk::Definition)).unwrap();
    let synced = received.all();
    let last_text = synced
        .iter()
        .rev()
        .find_map(|m| {
            let params = &m["params"];
            (params["contentChanges"][0]["text"].as_str())
                .or(params["textDocument"]["text"].as_str())
        })
        .unwrap();
    assert!(last_text.starts_with("// edited\n"), "{last_text}");
    assert_eq!(received.method("textDocument/didClose").len(), closed);
}

#[gpui::test]
fn a_server_still_indexing_is_waited_for_and_its_answer_says_so(cx: &mut TestAppContext) {
    use detente_core::command::{SourcePlace, SymbolAsk};
    let (dir, repo) = repo();
    let knows = AtomicBool::new(false);
    let progress =
        |value: Value| json!({"method": "$/progress", "params": {"token": 1, "value": value}});
    let (servers, _) = fakes(move |root, method| match method {
        "textDocument/didOpen" => progress(json!({"kind": "begin", "title": "Indexing"})),
        "test/indexed" => {
            knows.store(true, Ordering::SeqCst);
            progress(json!({"kind": "end"}))
        }
        "textDocument/references" if knows.load(Ordering::SeqCst) => {
            json!([place(&root.join("main.rs"), 1, 4)])
        }
        _ => Value::Null,
    });
    cx.update(detente_gui::init);
    cx.update(|cx| cx.set_global(LanguageServers(servers.clone())));
    let wait = |cx: &mut TestAppContext, wait| {
        cx.update(|cx| cx.set_global(detente_gui::lsp::IndexWait(wait)));
    };
    wait(cx, Duration::from_millis(100));
    let symbol = |ask| Command::Symbol {
        repo: dir.path().to_path_buf(),
        path: "main.rs".into(),
        line: 2,
        column: 7,
        ask,
    };
    let found = |path: &str, line, column| SourcePlace {
        path: path.into(),
        line,
        column,
    };
    let indexing = Some("Indexing".to_owned());

    // It finds nothing yet: the name is searched for where a search can find it.
    assert_eq!(
        run(cx, symbol(SymbolAsk::References)),
        Ok(Outcome::Places {
            places: vec![found("lib.rs", 1, 8), found("main.rs", 2, 5)],
            indexing: indexing.clone(),
            by_name: true,
        })
    );
    assert_eq!(
        run(cx, symbol(SymbolAsk::Callers)),
        Ok(Outcome::Places {
            places: Vec::new(),
            indexing: indexing.clone(),
            by_name: false,
        })
    );
    let of = |path: Option<&str>| Command::Diagnostics {
        repo: dir.path().to_path_buf(),
        path: path.map(PathBuf::from),
    };
    let unfinished = Ok(Outcome::Diagnostics {
        diagnostics: Vec::new(),
        indexing,
    });
    assert_eq!(run(cx, of(None)), unfinished);

    // Once it finishes within the wait, its own answer is given.
    wait(cx, Duration::from_secs(20));
    let client = servers.running(repo.root(), Path::new("main.rs")).unwrap();
    let ends = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        client.notify("test/indexed", Value::Null).unwrap();
    });
    assert_eq!(
        run(cx, symbol(SymbolAsk::References)),
        Ok(Outcome::Places {
            places: vec![found("main.rs", 2, 5)],
            indexing: None,
            by_name: false,
        })
    );
    ends.join().unwrap();
}

#[gpui::test]
fn work_tree_diffs_ask_the_server_first(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let d = dir.path();
    std::fs::write(
        d.join("main.rs"),
        "fn main() {\n    helper();\n    helper();\n}\n",
    )
    .unwrap();
    let root: PathBuf = repo.root().to_owned();
    let (servers, started) = fakes(|root, method| match method {
        "textDocument/definition" => json!([place(&root.join("lib.rs"), 0, 4)]),
        "textDocument/references" => json!([place(&root.join("main.rs"), 2, 4)]),
        _ => Value::Null,
    });
    cx.update(detente_gui::init);
    let global = LanguageServers(servers.clone());
    cx.update(|cx| cx.set_global(global));
    let open = Command::OpenDiff {
        repo: d.to_path_buf(),
        path: Some("main.rs".into()),
        base: None,
        rev: None,
        pane: None,
        lines: None,
    };
    assert!(run(cx, open).is_ok());
    // Showing the work tree's file started its server.
    wait_running(&servers, &root, "main.rs");
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let rows = cx.update(|cx| view.read(cx).diff.rows.clone());
    let added = rows
        .iter()
        .position(|r| matches!(r, Row::Added { .. }))
        .unwrap();
    let status =
        |cx: &mut TestAppContext| cx.update(|cx| view.read(cx).status.clone().unwrap_or_default());

    cx.update(|cx| {
        view.update(cx, |v, cx| {
            v.open_definition(added, "helper".into(), Some(4), cx)
        })
    });
    cx.run_until_parked();
    assert_eq!(status(cx), "helper: lib.rs:1 in the work tree");
    let shown = cx.update(|cx| {
        let ws = w.workspace.read(cx);
        let code = ws.active_view().unwrap().code().unwrap().read(cx);
        code.location.clone()
    });
    assert_eq!(shown, at("lib.rs", 0, 4), "the server's answer");
    let received = started.lock().unwrap()[0].clone();
    let asked = &received.method("textDocument/definition")[0]["params"];
    assert_eq!(asked["position"], json!({"line": 2, "character": 4}));
    assert_eq!(
        asked["textDocument"]["uri"],
        json!(file_uri(&root.join("main.rs")))
    );

    // References at the caret.
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.set_caret(added, 6, window, cx);
            v.find_references(cx);
        })
    });
    vcx.run_until_parked();
    let status = vcx.update(|_, cx| view.read(cx).status.clone().unwrap_or_default());
    assert_eq!(status, "helper: 1 references in the work tree");

    // A name without a place, as from other revisions, is searched for.
    vcx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.open_definition(added, "helper".into(), None, cx)
        })
    });
    vcx.run_until_parked();
    assert_eq!(received.method("textDocument/definition").len(), 1);

    // What no search finds is asked of the server only.
    vcx.update(|_, cx| view.update(cx, |v, cx| v.find(detente_gui::lsp::Ask::Callers, cx)));
    vcx.run_until_parked();
    let status = vcx.update(|_, cx| view.read(cx).status.clone().unwrap_or_default());
    assert_eq!(status, "no callers of helper in the work tree");

    // The problems list, from a diff, says when the server published none.
    vcx.update(|window, cx| {
        w.workspace.update(cx, |ws, cx| {
            ws.focus_view(Some(1), None, window, cx).unwrap();
        })
    });
    vcx.simulate_keystrokes(&format!("{}-shift-m", detente_gui::SECONDARY));
    let status = vcx.update(|_, cx| view.read(cx).status.clone().unwrap_or_default());
    assert_eq!(status, "no problems");
}

#[gpui::test]
fn work_tree_diffs_show_diagnostics_on_their_rows(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let d = dir.path();
    std::fs::write(
        d.join("main.rs"),
        "fn main() {\n    helper();\n    hélper();\n}\n",
    )
    .unwrap();
    let root: PathBuf = repo.root().to_owned();
    // Opening main.rs reports an error at the added call (after a two-byte character), and a
    // warning on a line spanning to the next.
    let (servers, started) = fakes(|root, method| {
        if method != "textDocument/didOpen" {
            return Value::Null;
        }
        let mut spanning = diagnostic(1, 4, 0, 2, "spans");
        spanning["range"]["end"]["line"] = json!(2);
        json!({
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": file_uri(&root.join("main.rs")),
                "diagnostics": [diagnostic(2, 5, 10, 1, "no `hélper`"), spanning],
            },
        })
    });
    cx.update(detente_gui::init);
    let global = LanguageServers(servers.clone());
    cx.update(|cx| cx.set_global(global));
    let open = Command::OpenDiff {
        repo: d.to_path_buf(),
        path: Some("main.rs".into()),
        base: None,
        rev: None,
        pane: None,
        lines: None,
    };
    assert!(run(cx, open).is_ok());
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    poll(vcx, &client, 1);

    // The diff gave the server the file from disk.
    let received = started.lock().unwrap()[0].clone();
    let opened = &received.method("textDocument/didOpen")[0]["params"]["textDocument"];
    assert_eq!(
        opened["text"],
        "fn main() {\n    helper();\n    hélper();\n}\n"
    );
    let rows = vcx.update(|_, cx| view.read(cx).diff.rows.clone());
    let row = |new: usize| {
        rows.iter()
            .position(
                |r| matches!(r, Row::Same { new: n, .. } | Row::Added { new: n } if *n == new),
            )
            .unwrap()
    };
    let problems = vcx.update(|_, cx| view.read(cx).problems.clone());
    let at = |p: &RowProblem| (p.row, p.columns.clone(), p.message.clone());
    assert_eq!(
        problems.iter().map(at).collect::<Vec<_>>(),
        vec![
            (row(2), 4..13, "spans".to_owned()),
            (row(3), 5..11, "no `hélper`".to_owned()),
        ]
    );

    // The strip beside the rows marks them, and a click on a mark goes there.
    let marks = vcx.update(|_, cx| view.read(cx).problem_marks());
    let severe = [
        (row(2), Some(lsp_types::DiagnosticSeverity::WARNING)),
        (row(3), Some(lsp_types::DiagnosticSeverity::ERROR)),
    ];
    assert_eq!(marks, BTreeMap::from(severe));
    let marked: &str = format!("problem-mark-{}", row(3)).leak();
    let mark = vcx.debug_bounds(marked).unwrap();
    vcx.simulate_click(mark.center(), Modifiers::none());
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).cursor_row()),
        Some(rows[row(3)])
    );

    // Off any of them, a row names its most severe.
    vcx.update(|window, cx| view.update(cx, |v, cx| v.set_caret(row(2), 0, window, cx)));
    let problem = vcx.update(|_, cx| view.read(cx).problem().cloned());
    assert_eq!(problem.map(|p| p.message), Some("spans".to_owned()));

    // The cursor's row names its diagnostic.
    vcx.update(|window, cx| view.update(cx, |v, cx| v.set_caret(row(3), 6, window, cx)));
    let problem = vcx.update(|_, cx| view.read(cx).problem().cloned());
    assert_eq!(problem.map(|p| p.message), Some("no `hélper`".to_owned()));

    // Stepping goes from one to the next, and around at the ends.
    let steps = |vcx: &mut VisualTestContext, keys: &str| {
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
        vcx.update(|_, cx| view.read(cx).cursor_row())
    };
    vcx.update(|window, cx| view.update(cx, |v, cx| v.set_caret(0, 0, window, cx)));
    assert_eq!(steps(vcx, "alt-f8"), Some(rows[row(2)]));
    assert_eq!(steps(vcx, "alt-f8"), Some(rows[row(3)]));
    assert_eq!(steps(vcx, "alt-f8"), Some(rows[row(2)]));
    assert_eq!(steps(vcx, "alt-shift-f8"), Some(rows[row(3)]));

    // A server that exits is started again while the diff shows its file.
    client.notify("exit", Value::Null).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !client.stopped() {
        assert!(Instant::now() < deadline, "the server did not stop");
        std::thread::sleep(Duration::from_millis(10));
    }
    vcx.executor().advance_clock(Duration::from_millis(300));
    vcx.run_until_parked();
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).status.clone()).as_deref(),
        Some("restarting rust-analyzer, which stopped")
    );
    wait_running(&servers, &root, "main.rs");
    let again = servers.running(&root, Path::new("main.rs")).unwrap();
    poll(vcx, &again, 1);
    assert_eq!(started.lock().unwrap().len(), 2);
}

#[gpui::test]
fn a_diff_says_what_a_name_is_where_the_mouse_rests(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let d = dir.path();
    std::fs::write(d.join("main.rs"), "fn main() {\n    helper(1);\n}\n").unwrap();
    let root: PathBuf = repo.root().to_owned();
    let (servers, started) = fakes(|root, method| match method {
        "textDocument/hover" => json!({"contents": "fn helper()"}),
        "textDocument/didOpen" => json!({
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": file_uri(&root.join("main.rs")),
                "diagnostics": [diagnostic(1, 11, 12, 1, "takes no arguments")],
            },
        }),
        _ => Value::Null,
    });
    cx.update(detente_gui::init);
    let global = LanguageServers(servers.clone());
    cx.update(|cx| cx.set_global(global));
    let open = Command::OpenDiff {
        repo: d.to_path_buf(),
        path: Some("main.rs".into()),
        base: None,
        rev: None,
        pane: None,
        lines: None,
    };
    assert!(run(cx, open).is_ok());
    wait_running(&servers, &root, "main.rs");
    let client = servers.running(&root, Path::new("main.rs")).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    poll(vcx, &client, 1);
    let received = started.lock().unwrap()[0].clone();
    let hovers = || received.method("textDocument/hover");
    let said = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let (problems, says) = view.read(cx).hovered()?;
            let problems = problems.into_iter().map(str::to_owned).collect::<Vec<_>>();
            Some((problems, says.map(str::to_owned)))
        })
    };
    let helper = Some((Vec::new(), Some("fn helper()".to_owned())));
    let rest = |vcx: &mut VisualTestContext| {
        vcx.executor().advance_clock(Duration::from_millis(350));
    };

    // Rows: fn main() {, -helper();, +helper(1);, }. At the caret, by its keys.
    vcx.update(|window, cx| view.update(cx, |v, cx| v.set_caret(2, 6, window, cx)));
    vcx.run_until_parked();
    let keys = format!("{0}-k {0}-i", detente_gui::SECONDARY);
    vcx.simulate_keystrokes(&keys);
    assert_eq!(said(vcx), helper);
    let panel = vcx.debug_bounds("diff-hover").expect("shown");
    let row = vcx.debug_bounds("row-2").unwrap();
    assert!(
        panel.top() >= row.bottom() - gpui::px(2.),
        "below: no room above"
    );
    assert_eq!(
        hovers()[0]["params"]["position"],
        json!({"line": 1, "character": 4})
    );
    vcx.simulate_keystrokes("escape");
    assert_eq!(said(vcx), None);
    let caret = vcx.update(|_, cx| view.read(cx).caret().map(|(_, at)| at));
    assert_eq!(caret, Some(6), "escape only closed it");

    // Where the mouse rests, and once only.
    let at = gpui::point(panel.left() + gpui::px(4.), row.center().y);
    let none = gpui::Modifiers::none();
    vcx.simulate_mouse_move(at, None, none);
    assert_eq!(said(vcx), None, "not while it passes");
    assert_eq!(hovers().len(), 1);
    rest(vcx);
    assert_eq!(said(vcx), helper);
    vcx.simulate_mouse_move(at + gpui::point(gpui::px(3.), gpui::px(1.)), None, none);
    rest(vcx);
    assert_eq!((said(vcx), hovers().len()), (helper.clone(), 2));

    // It stays while the mouse is on it, and closes once the mouse is elsewhere.
    let panel = vcx.debug_bounds("diff-hover").unwrap();
    vcx.simulate_mouse_move(panel.center(), None, none);
    rest(vcx);
    assert_eq!(said(vcx), helper);
    let away = gpui::point(row.right() - gpui::px(20.), row.top() - gpui::px(8.));
    vcx.simulate_mouse_move(away, None, none);
    rest(vcx);
    assert_eq!(said(vcx), None);

    // A problem is said where it is underlined, whatever the server knows of it.
    vcx.update(|window, cx| view.update(cx, |v, cx| v.set_caret(2, 11, window, cx)));
    vcx.run_until_parked();
    vcx.simulate_keystrokes(&keys);
    let (problems, _) = said(vcx).expect("shown");
    assert_eq!(problems, ["takes no arguments"]);

    // The removed line is of a version no server reads.
    let asked = hovers().len();
    vcx.update(|window, cx| view.update(cx, |v, cx| v.set_caret(1, 6, window, cx)));
    vcx.run_until_parked();
    vcx.simulate_keystrokes(&keys);
    assert_eq!((said(vcx), hovers().len()), (None, asked));
    let status = vcx.update(|_, cx| view.read(cx).status.clone());
    let needs = "a hover needs the file's language server running";
    assert_eq!(status.as_deref(), Some(needs));
}

/// Servers whose command for rust is `program`, which is not installed, started by `start`.
fn not_installed(program: &str, start: Box<detente_core::lsp::Starter>) -> Arc<Servers> {
    let settings = Lsp {
        servers: [("rust".into(), vec![program.into()])].into(),
        ..Lsp::default()
    };
    Arc::new(Servers::with_starter(settings, start))
}

/// The missing server listed first: listed as its start begins.
fn missing(vcx: &mut VisualTestContext) -> Option<detente_gui::lsp::Missing> {
    vcx.run_until_parked();
    vcx.update(|_, cx| detente_gui::lsp::first_missing(cx))
}

#[gpui::test]
fn a_server_that_is_not_installed_is_offered_to_install(cx: &mut TestAppContext) {
    use detente_gui::lsp::{Install, MissingServers};
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let bin = tempfile::tempdir().unwrap();
    let program = bin.path().join("fake-server").display().to_string();
    let starts = Arc::new(Mutex::new(0));
    let counted = starts.clone();
    let servers = not_installed(
        &program,
        Box::new(move |command: &[String], root: &Path, _: &Value| {
            let mut starts = counted.lock().unwrap();
            *starts += 1;
            if *starts == 1 {
                return Err(format!("could not start {}", command[0]));
            }
            let (client, _) = fake::client(root, "utf-16", |_, _| Some(Value::Null))?;
            Ok(client)
        }),
    );
    let (_view, vcx) = open(cx, &servers, repo, None, at("main.rs", 1, 4));

    // A server from the settings is not installed for the user; they are told how.
    let found = missing(vcx).expect("listed as missing");
    assert_eq!(found.program(), program);
    assert_eq!(found.install, None);
    assert_eq!(found.state, Install::Asking);
    assert!(found.how.contains("lsp.servers.rust"), "{}", found.how);

    let command = found.command.clone();
    let install = |vcx: &mut VisualTestContext, with: &[&str]| {
        let with: Vec<String> = with.iter().map(|s| s.to_string()).collect();
        vcx.update(|_, cx| {
            cx.global_mut::<MissingServers>().missing[0].install = Some(with);
            detente_gui::lsp::install(&command, cx);
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            vcx.executor().advance_clock(Duration::from_millis(100));
            let state = missing(vcx).map(|m| m.state);
            if state != Some(Install::Installing) {
                return state;
            }
            assert!(Instant::now() < deadline, "the install did not finish");
            std::thread::sleep(Duration::from_millis(10));
        }
    };

    // An install that fails says why.
    let failed = install(vcx, &["sh", "-c", "echo nope >&2; exit 1"]);
    assert_eq!(failed, Some(Install::Failed("nope".into())));

    // One that succeeds without putting the program on PATH says so.
    let lost = install(vcx, &["true"]);
    assert_eq!(
        lost,
        Some(Install::Failed(format!(
            "it installed, but {program} is not on PATH"
        )))
    );

    // One that installs it starts the server again for the file.
    let script = format!("printf '' > '{program}'");
    assert_eq!(install(vcx, &["sh", "-c", &script]), None, "installed");
    wait_running(&servers, &root, "main.rs");
    assert_eq!(*starts.lock().unwrap(), 2);
}

#[gpui::test]
fn a_missing_server_the_user_dismissed_is_not_offered_again(cx: &mut TestAppContext) {
    use detente_gui::lsp::dismiss_missing;
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let servers = not_installed(
        "detente-no-such-server",
        Box::new(|command: &[String], _: &Path, _: &Value| {
            Err(format!("could not start {}", command[0]))
        }),
    );
    let (_view, vcx) = open(cx, &servers, repo, None, at("main.rs", 1, 4));
    let command = missing(vcx).expect("listed as missing").command;
    vcx.update(|_, cx| dismiss_missing(&command, cx));
    assert!(missing(vcx).is_none());

    // Starting it again does not offer it again.
    servers.forget_failed(&command);
    vcx.update(|_, cx| detente_gui::lsp::start(&root, Path::new("main.rs"), cx));
    assert!(missing(vcx).is_none());
}

#[gpui::test]
fn implementations_types_and_callers_are_listed_and_need_a_server(cx: &mut TestAppContext) {
    use detente_gui::lsp::Ask;
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let (servers, _) = fakes(|root, method| {
        let lib = place(&root.join("lib.rs"), 0, 7);
        let item = json!({
            "name": "main", "kind": 12, "uri": file_uri(&root.join("main.rs")),
            "range": lib["range"], "selectionRange": lib["range"],
        });
        match method {
            "textDocument/implementation" => json!([lib]),
            "textDocument/prepareCallHierarchy" => json!([item]),
            "callHierarchy/incomingCalls" => json!([
                {"from": item, "fromRanges": [place(&root.join("main.rs"), 1, 4)["range"]]},
            ]),
            _ => Value::Null,
        }
    });
    let (view, vcx) = open(cx, &servers, repo.clone(), None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");

    vcx.simulate_keystrokes("ctrl-f12");
    vcx.run_until_parked();
    view.read_with(vcx, |v, _| {
        assert_eq!(v.choices, [at("lib.rs", 0, 7)]);
        assert_eq!(v.status, "1 implementations of helper");
    });
    vcx.dispatch_action(detente_gui::Cancel);
    vcx.dispatch_action(detente_gui::ShowCallers);
    vcx.run_until_parked();
    view.read_with(vcx, |v, _| {
        assert_eq!(v.choices, [at("main.rs", 1, 4)]);
        assert_eq!(v.status, "1 callers of helper");
    });
    vcx.dispatch_action(detente_gui::Cancel);
    vcx.dispatch_action(detente_gui::GoToTypeDefinition);
    vcx.run_until_parked();
    view.read_with(vcx, |v, _| {
        assert_eq!(v.status, "no type definitions of helper")
    });

    // A revision has no server, and no search stands in for one.
    let (view, vcx) = open(cx, &servers, repo, Some("HEAD"), at("main.rs", 1, 6));
    view.update_in(vcx, |v, window, cx| v.find(Ask::Callers, window, cx));
    vcx.run_until_parked();
    view.read_with(vcx, |v, _| assert_eq!(v.status, "needs a language server"));
}

#[gpui::test]
fn a_server_not_to_be_asked_about_is_not_offered(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let servers = not_installed(
        "detente-no-such-server",
        Box::new(|command: &[String], _: &Path, _: &Value| {
            Err(format!("could not start {}", command[0]))
        }),
    );
    let config = tempfile::tempdir().unwrap();
    let path = config.path().join("config.toml");
    let (_view, vcx) = open(cx, &servers, repo, None, at("main.rs", 1, 4));
    vcx.update(|_, cx| detente_gui::settings::load(path.clone(), cx));
    // Loading put the file's servers in effect; the test's are put back.
    vcx.update(|_, cx| cx.set_global(LanguageServers(servers.clone())));
    let command = missing(vcx).expect("listed as missing").command;
    let choice = detente_core::settings::Choice::DontAsk(command[0].clone());
    vcx.update(|_, cx| detente_gui::settings::choose(&choice, cx))
        .unwrap();
    assert!(missing(vcx).is_none());
    let written = detente_core::settings::Settings::load(&path).unwrap();
    assert_eq!(written.lsp.dont_ask, command);
}

#[cfg(unix)]
#[gpui::test]
fn an_install_can_be_cancelled(cx: &mut TestAppContext) {
    use detente_gui::lsp::{Install, MissingServers, cancel_install, install};
    let (_dir, repo) = repo();
    let servers = not_installed(
        "detente-no-such-server",
        Box::new(|command: &[String], _: &Path, _: &Value| {
            Err(format!("could not start {}", command[0]))
        }),
    );
    let (_view, vcx) = open(cx, &servers, repo, None, at("main.rs", 1, 4));
    let command = missing(vcx).expect("listed as missing").command;
    let dir = tempfile::tempdir().unwrap();
    let began = dir.path().join("began");
    let finished = dir.path().join("finished");
    // What the shell starts must end with it.
    let script = format!(
        "(sleep 1; : > '{}') & : > '{}'; wait",
        finished.display(),
        began.display()
    );
    vcx.update(|_, cx| {
        cx.global_mut::<MissingServers>().missing[0].install =
            Some(vec!["sh".into(), "-c".into(), script]);
        install(&command, cx);
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !began.exists() {
        assert!(Instant::now() < deadline, "the install did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    vcx.update(|_, cx| cancel_install(&command, cx));
    assert_eq!(missing(vcx).map(|m| m.state), Some(Install::Asking));
    std::thread::sleep(Duration::from_millis(1500));
    vcx.executor().advance_clock(Duration::from_millis(500));
    vcx.run_until_parked();
    assert!(!finished.exists(), "what the install started still ran");
    assert_eq!(missing(vcx).map(|m| m.state), Some(Install::Asking));
}

#[gpui::test]
fn servers_are_told_of_files_changed_on_disk_before_they_are_asked(cx: &mut TestAppContext) {
    use detente_core::command::SymbolAsk;
    let (dir, _repo) = repo();
    let (servers, started) = fakes(|_, _| Value::Null);
    cx.update(detente_gui::init);
    cx.update(|cx| cx.set_global(LanguageServers(servers.clone())));
    let symbol = || Command::Symbol {
        repo: dir.path().to_path_buf(),
        path: "main.rs".into(),
        line: 2,
        column: 7,
        ask: SymbolAsk::Hover,
    };
    run(cx, symbol()).unwrap();
    let received = started.lock().unwrap()[0].clone();
    // Written by someone else, and never open here.
    std::fs::write(dir.path().join("made.rs"), "fn made() {}\n").unwrap();
    run(cx, symbol()).unwrap();
    let told = received.method("workspace/didChangeWatchedFiles");
    assert_eq!(told.len(), 1, "{told:?}");
    let changes = told[0]["params"]["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0]["type"], 1);
    assert!(changes[0]["uri"].as_str().unwrap().ends_with("/made.rs"));
}

/// A pull request at `head`, of someone else unless it is `mine`.
fn pull(base: &str, head: &str, mine: bool) -> PullRequest {
    serde_json::from_value(json!({
        "id": "PR_1", "repository": {"owner": "o", "name": "n"}, "number": 1, "title": "t",
        "body": "", "url": "u", "state": "open", "draft": false, "author": "ana",
        "base_ref": "main", "head_ref": "fix", "base_oid": base, "head_oid": head,
        "head_repository": "o/n", "additions": 1, "deletions": 0, "files": [], "threads": [],
        "pending_review": null, "reviewed_oid": null, "viewer_is_author": mine,
    }))
    .unwrap()
}

/// Waits for `done`, which another thread does.
fn wait_until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui::test]
fn a_pull_requests_code_has_a_server_of_its_own_when_asked(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let d = dir.path();
    let id = || repo.head_id().unwrap();
    let base = id();
    // The pull request's `lib.rs` has a line the work tree's does not.
    git(d, &["checkout", "-qb", "fix"]);
    std::fs::write(d.join("lib.rs"), "// More.\npub fn helper() {}\n").unwrap();
    let main = "fn main() {\n    helper();\n    helper();\n}\n";
    std::fs::write(d.join("main.rs"), main).unwrap();
    git(d, &["commit", "-qam", "two"]);
    let head = id();
    std::fs::write(d.join("main.rs"), main.replace("();", "(1);")).unwrap();
    git(d, &["commit", "-qam", "three"]);
    let newer = id();
    git(d, &["checkout", "-q", "main"]);

    let (servers, started) = fakes(|root, method| match method {
        "textDocument/definition" => json!([place(&root.join("lib.rs"), 1, 7)]),
        "textDocument/implementation" => json!([place(&root.join("lib.rs"), 1, 7)]),
        "textDocument/didOpen" => json!({
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": file_uri(&root.join("main.rs")),
                "diagnostics": [diagnostic(2, 4, 10, 1, "wrong")],
            },
        }),
        _ => Value::Null,
    });
    let trees = tempfile::tempdir().unwrap();
    cx.update(detente_gui::init);
    cx.update(|cx| {
        cx.set_global(LanguageServers(servers.clone()));
        cx.set_global(HiddenTrees::at(trees.path().join("trees")));
    });
    let open = |head: &str| Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull(&base, head, false)),
        base: base.clone(),
        pane: None,
    };
    run(cx, open(&head)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let view = cx.update(|cx| w.workspace.read(cx).diff(1).unwrap().clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            let main = v.files.iter().position(|f| f.path == Path::new("main.rs"));
            v.select(main.unwrap(), window, cx)
        })
    });
    vcx.run_until_parked();
    assert!(started.lock().unwrap().is_empty(), "none unasked");
    let status = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| view.read(cx).status.clone().unwrap_or_default())
    };
    let ask = |vcx: &mut VisualTestContext, ask: Ask| {
        vcx.update(|window, cx| {
            view.update(cx, |v, cx| {
                let added = |r: &Row| matches!(r, Row::Added { .. });
                let row = v.diff.rows.iter().position(added).unwrap();
                v.set_caret(row, 6, window, cx);
                v.find(ask, cx)
            })
        });
    };
    ask(vcx, Ask::Implementations);
    let needs = "implementations of a name need its language server (Actions)";
    assert_eq!(status(vcx), needs);

    // Someone else's code is asked about.
    vcx.update(|window, cx| {
        w.workspace
            .update(cx, |ws, cx| ws.focus_view(Some(1), None, window, cx))
    })
    .unwrap();
    vcx.dispatch_action(TogglePullServer);
    vcx.simulate_prompt_answer("Cancel");
    vcx.run_until_parked();
    assert!(!vcx.update(|_, cx| view.read(cx).pr.server.wanted()));
    vcx.dispatch_action(TogglePullServer);
    vcx.simulate_prompt_answer("Start");
    vcx.run_until_parked();

    let rev = Some(head.as_str());
    let hidden = vcx.update(|_, cx| hidden::root(&repo, rev, cx)).unwrap();
    assert!(hidden.starts_with(trees.path().canonicalize().unwrap()));
    wait_running(&servers, &hidden, "main.rs");
    assert!(
        servers.clients(repo.root()).is_empty(),
        "not on the work tree"
    );
    let client = servers.running(&hidden, Path::new("main.rs")).unwrap();
    poll(vcx, &client, 1);
    let ended = Arc::downgrade(&client);
    drop(client);
    let problems = |vcx: &mut VisualTestContext| {
        let problems = vcx.update(|_, cx| view.read(cx).problems.clone());
        problems.into_iter().map(|p| p.message).collect::<Vec<_>>()
    };
    assert_eq!(problems(vcx), ["wrong"]);
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| view.read(cx).pr.server.state().map(|(_, s)| s.clone()))
    };
    assert_eq!(state(vcx), Some(State::Ready));

    // Its answers open in the pull request's head, where the server answers too.
    ask(vcx, Ask::Implementations);
    let short = detente_gui::short_rev(&head);
    assert_eq!(status(vcx), format!("helper: 1 implementations in {short}"));
    ask(vcx, Ask::Definitions);
    assert_eq!(status(vcx), format!("helper: lib.rs:2 in {short}"));
    let code = vcx.update(|_, cx| {
        let ws = w.workspace.read(cx);
        ws.active_view().unwrap().code().unwrap().clone()
    });
    vcx.update(|_, cx| {
        let code = code.read(cx);
        assert_eq!(code.location, at("lib.rs", 1, 7));
        assert_eq!(code.rev.as_deref(), Some(head.as_str()));
    });
    vcx.update(|_, cx| code.update(cx, |code, cx| code.check_diagnostics(cx)));
    let there = vcx.update(|_, cx| code.read(cx).server_state().map(|(_, s)| s.clone()));
    assert_eq!(there, Some(State::Ready));

    // A new head is read by the same server, in the same place.
    run(vcx, open(&newer)).unwrap();
    vcx.run_until_parked();
    assert_eq!(vcx.update(|_, cx| hidden::root(&repo, rev, cx)), None);
    let rev = Some(newer.as_str());
    let again = vcx.update(|_, cx| hidden::root(&repo, rev, cx));
    assert_eq!(again.as_ref(), Some(&hidden));
    let text = std::fs::read_to_string(hidden.join("main.rs")).unwrap();
    assert!(text.contains("helper(1)"));
    assert_eq!(started.lock().unwrap().len(), 1);
    let received = started.lock().unwrap()[0].clone();
    wait_until("the old text is closed", || {
        !received.method("textDocument/didClose").is_empty()
    });

    // Stopped, it and its copy of the code are gone.
    vcx.update(|window, cx| {
        w.workspace
            .update(cx, |ws, cx| ws.focus_view(Some(1), None, window, cx))
    })
    .unwrap();
    vcx.dispatch_action(TogglePullServer);
    vcx.run_until_parked();
    assert!(!vcx.update(|_, cx| view.read(cx).pr.server.wanted()));
    assert_eq!(ended.strong_count(), 0, "the server is let go of");
    assert!(!hidden.exists());
    assert!(servers.roots().is_empty());
    assert_eq!((problems(vcx), state(vcx)), (Vec::new(), None));

    // The user's own starts at once, and ends with its tab.
    let mine = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull(&base, &newer, true)),
        base: base.clone(),
        pane: None,
    };
    run(vcx, mine).unwrap();
    vcx.dispatch_action(TogglePullServer);
    vcx.run_until_parked();
    assert!(hidden.exists());
    vcx.dispatch_action(detente_gui::CloseTab);
    vcx.run_until_parked();
    // The app sees that nothing holds the view as it next updates.
    drop(view);
    vcx.update(|_, _| ());
    vcx.run_until_parked();
    assert!(!hidden.exists());
}

#[gpui::test]
fn all_the_edits_of_a_file_named_twice_are_made(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let (servers, _) = fakes(|root, method| {
        let of = |file: &str, edit: Value| {
            let document = json!({"uri": file_uri(&root.join(file)), "version": null});
            json!({"textDocument": document, "edits": [edit]})
        };
        match method {
            "textDocument/rename" => json!({"documentChanges": [
                of("lib.rs", text_edit(0, 7, 13, "assist")),
                of("main.rs", text_edit(1, 4, 10, "assist")),
                of("lib.rs", text_edit(0, 0, 3, "pub(crate)")),
            ]}),
            _ => Value::Null,
        }
    });
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    rename_helper(&view, cx);
    assert_eq!(text_of(&view, cx), "fn main() {\n    assist();\n}\n");
    let lib = std::fs::read_to_string(root.join("lib.rs")).unwrap();
    assert_eq!(lib, "pub(crate) fn assist() {}\n");
}

#[gpui::test]
fn a_rename_leaves_a_file_that_changed_while_the_server_was_asked(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    const NOW: &str = "// Another program's line.\npub fn helper() {}\n";
    let (servers, _) = fakes(|root, method| match method {
        "textDocument/rename" => {
            std::fs::write(root.join("lib.rs"), NOW).unwrap();
            json!({"changes": {
                file_uri(&root.join("main.rs")): [text_edit(1, 4, 10, "assist")],
                file_uri(&root.join("lib.rs")): [text_edit(0, 7, 13, "assist")],
            }})
        }
        _ => Value::Null,
    });
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    rename_helper(&view, cx);
    let said = view.read_with(cx, |v, _| v.status.clone());
    assert!(
        said.contains("lib.rs changed meanwhile; try again"),
        "{said}"
    );
    assert_eq!(text_of(&view, cx), "fn main() {\n    helper();\n}\n");
    assert_eq!(std::fs::read_to_string(root.join("lib.rs")).unwrap(), NOW);
}

#[gpui::test]
fn code_actions_that_come_late_do_not_take_the_keys(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root: PathBuf = repo.root().to_owned();
    let servers = renaming();
    let (view, cx) = open(cx, &servers, repo, None, at("main.rs", 1, 6));
    wait_running(&servers, &root, "main.rs");
    // Gone on to something else before the answer.
    let other = view.update_in(cx, |v, window, cx| {
        v.code_actions_start(window, cx);
        let other = cx.focus_handle();
        window.focus(&other, cx);
        other
    });
    cx.run_until_parked();
    let said = "there are code actions: ask again to list them";
    view.update_in(cx, |v, window, _| {
        assert_eq!((v.status.as_str(), v.choices.len()), (said, 0));
        assert!(other.is_focused(window));
    });
}

#[gpui::test]
fn agents_are_answered_for_a_file_as_it_is_on_disk(cx: &mut TestAppContext) {
    use detente_core::command::SymbolAsk;
    let (dir, _repo) = repo();
    let (servers, started) = fakes(|_, method| match method {
        "textDocument/hover" => json!({"contents": "fn helper()"}),
        _ => Value::Null,
    });
    cx.update(detente_gui::init);
    cx.update(|cx| cx.set_global(LanguageServers(servers.clone())));
    let shows = Command::Open {
        repo: dir.path().to_path_buf(),
        path: "main.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, shows).unwrap();
    // The view has not looked at the file again yet.
    let now = "// new\nfn main() {\n    helper();\n}\n";
    std::fs::write(dir.path().join("main.rs"), now).unwrap();
    let hover = Command::Symbol {
        repo: dir.path().to_path_buf(),
        path: "main.rs".into(),
        line: 3,
        column: 7,
        ask: SymbolAsk::Hover,
    };
    run(cx, hover).unwrap();
    let received = started.lock().unwrap()[0].all();
    let hovered = (received.iter()).position(|m| m["method"] == "textDocument/hover");
    let given = (received[..hovered.unwrap()].iter().rev()).find_map(|m| {
        let params = &m["params"];
        (params["contentChanges"][0]["text"].as_str()).or(params["textDocument"]["text"].as_str())
    });
    assert_eq!(given, Some(now));
}
