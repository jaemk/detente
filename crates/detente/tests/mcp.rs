//! `detente mcp` (CLI-6, AGENT-1) over stdio against a stand-in app on a temporary socket.

#![cfg(unix)]

use std::path::Path;
use std::sync::{Arc, Mutex};

use assert_cmd::Command;
use detente_core::command::{Command as Cmd, Outcome, Request, Target};
use detente_core::ipc::{self, Bound};
use serde_json::{Value, json};

/// A stand-in app that records requests and opens everything in window 4.
fn app(socket: &Path) -> Arc<Mutex<Vec<Request>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = seen.clone();
    let Ok(Bound::Server(server)) = ipc::bind(socket) else {
        panic!("bind {}", socket.display());
    };
    std::thread::spawn(move || {
        server.serve(move |request| {
            record.lock().unwrap().push(request.clone());
            match request.command {
                Cmd::Open { .. } => Ok(Outcome::Opened {
                    window: 4,
                    view: 1,
                    highlight: None,
                    held: false,
                    edits: Default::default(),
                }),
                Cmd::Highlight { .. } => Ok(Outcome::Highlighted {
                    highlight: 8,
                    path: None,
                }),
                Cmd::Ask { .. } => Ok(Outcome::Asked {
                    window: 4,
                    question: 7,
                }),
                Cmd::Await { .. } => Ok(Outcome::Answer {
                    question: 7,
                    answer: detente_core::command::Answer::Pending,
                }),
                Cmd::GetLayout => Ok(Outcome::Layout {
                    window: 4,
                    layout: detente_core::command::Layout::Pane(detente_core::command::Pane {
                        pane: Some(1),
                        views: vec![1],
                        active: Some(1),
                    }),
                    views: Vec::new(),
                    focused: 1,
                    side: None,
                    held: false,
                }),
                Cmd::SessionWindow { name } => Ok(Outcome::Session {
                    window: (name == "review 2").then_some(4),
                }),
                Cmd::EndSession { .. } | Cmd::DescribeSession { .. } => {
                    Ok(Outcome::Session { window: Some(4) })
                }
                Cmd::LeftWindow { .. } => Ok(Outcome::Session { window: None }),
                _ => Err("unsupported".into()),
            }
        })
    });
    seen
}

fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let ok = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir.path())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap()
        .success();
    assert!(ok);
    dir
}

#[test]
fn tools_drive_the_app() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let seen = app(&socket);
    let repo = repo();

    let input = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "open", "arguments": {"path": "a.rs:2"}}}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "highlight", "arguments": {"view": 1, "start_line": 5}}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "set_label", "arguments": {"label": "fixing a.rs"}}}),
    ]
    .map(|m| m.to_string() + "\n")
    .concat();
    let out = Command::cargo_bin("detente")
        .unwrap()
        .arg("mcp")
        .current_dir(repo.path())
        .env(ipc::SOCKET_ENV, &socket)
        .write_stdin(input)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let replies: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(replies.len(), 4);
    assert_eq!(replies[1]["result"]["structuredContent"]["view"], 1);
    assert_eq!(replies[2]["result"]["structuredContent"]["highlight"], 8);
    assert_eq!(
        replies[3]["result"]["structuredContent"]["label"],
        "fixing a.rs"
    );

    let dir = std::fs::canonicalize(repo.path()).unwrap();
    let describe = |label: Option<&str>| Cmd::DescribeSession {
        label: label.map(String::from),
        dir: dir.clone(),
    };
    let seen = seen.lock().unwrap();
    let asks = |command: &Cmd| matches!(command, Cmd::LeftWindow { dir: of, .. } if *of == dir);
    assert!(asks(&seen[0].command), "{:?}", seen[0].command);
    let targets: Vec<Target> = seen.iter().map(|r| r.target).collect();
    let own = Target::Window(4);
    assert_eq!(targets, [Target::Focused, Target::New, own, own, own]);
    assert_eq!(seen[2].command, describe(None));
    assert_eq!(seen[4].command, describe(Some("fixing a.rs")));
    let name = dir.file_name().unwrap().to_str();
    assert!(
        seen.iter().all(|r| r.session.as_deref() == name),
        "the session keeps its repository's name when it sets a label"
    );
}

#[test]
fn results_name_a_program_that_is_there_after_an_upgrade() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;

    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    app(&socket);
    let repo = repo();
    let installed = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let program = std::fs::canonicalize(installed.path())
        .unwrap()
        .join("detente");
    std::fs::hard_link(assert_cmd::cargo::cargo_bin("detente"), &program).unwrap();
    let mut mcp = std::process::Command::new(&program)
        .arg("mcp")
        .current_dir(repo.path())
        .env(ipc::SOCKET_ENV, &socket)
        .env_remove("DETENTE_SESSION")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = mcp.stdin.take().unwrap();
    let mut replies = BufReader::new(mcp.stdout.take().unwrap()).lines();
    let mut waits_with = || {
        let ask = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "ask", "arguments": {"question": "Why?", "free_text": true}}});
        writeln!(input, "{ask}").unwrap();
        let reply: Value = serde_json::from_str(&replies.next().unwrap().unwrap()).unwrap();
        let wait = reply["result"]["structuredContent"]["wait"].as_str();
        let (program, _) = (wait.and_then(|wait| wait.split_once(" wait question")))
            .unwrap_or_else(|| panic!("{reply}"));
        program.to_owned()
    };
    let named = program.to_str().unwrap();
    assert_eq!(waits_with(), named);
    // Replaced in place, as `cargo install` does.
    std::fs::remove_file(&program).unwrap();
    std::fs::write(&program, "newer").unwrap();
    assert_eq!(waits_with(), named);
    // Gone, as after Homebrew upgrades: the new one is on `PATH`.
    std::fs::remove_file(&program).unwrap();
    assert_eq!(waits_with(), "detente");
    drop(input);
    assert!(mcp.wait().unwrap().success());
}

/// The commands sent by `detente mcp` with `DETENTE_SESSION` as `name`, opening a file: each
/// with its target, session, and whether that is a named one.
fn started_as(name: &str) -> Vec<(&'static str, Target, String, bool)> {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let seen = app(&socket);
    let dir = repo();
    let open = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "open", "arguments": {"path": "a.rs"}}});
    Command::cargo_bin("detente")
        .unwrap()
        .arg("mcp")
        .current_dir(dir.path())
        .env(ipc::SOCKET_ENV, &socket)
        .env("DETENTE_SESSION", name)
        .write_stdin(open.to_string() + "\n")
        .assert()
        .success();
    let seen = seen.lock().unwrap();
    (seen.iter())
        .map(|r| {
            let command = match r.command {
                Cmd::SessionWindow { .. } => "find",
                Cmd::Open { .. } => "open",
                Cmd::EndSession { .. } => "end",
                _ => "other",
            };
            let session = r.session.clone().unwrap_or_default();
            (command, r.target, session, r.named)
        })
        .collect()
}

#[test]
fn a_named_session_uses_the_window_it_holds_and_ends_with_the_server() {
    let sent = |command, target, session: &str| (command, target, session.to_string(), true);
    let name = "review 2";
    assert_eq!(
        started_as(name),
        [
            sent("find", Target::Focused, name),
            sent("open", Target::Window(4), name),
            sent("end", Target::Focused, name),
        ]
    );
    // With none held, its first command makes one.
    assert_eq!(started_as("other")[1], sent("open", Target::New, "other"));
    let unnamed = started_as(" ");
    assert_eq!((unnamed[1].0, unnamed[1].1), ("open", Target::New));
    assert!(unnamed.iter().all(|sent| !sent.3));
}
