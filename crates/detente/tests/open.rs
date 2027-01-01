//! `detente open` (CLI-5) and `detente diff` (CLI-13) against a stand-in app listening on a socket in a temporary directory.

#![cfg(unix)]

use std::path::Path;
use std::sync::{Arc, Mutex};

use assert_cmd::Command;
use detente_core::command::{Command as Cmd, Lines, Outcome, Request, Target};
use detente_core::git::Repo;
use detente_core::ipc::{self, Bound};

/// A stand-in app that records requests and opens everything in window 7, failing paths
/// ending in `missing`.
fn app(socket: &Path) -> Arc<Mutex<Vec<Request>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = seen.clone();
    let Ok(Bound::Server(server)) = ipc::bind(socket) else {
        panic!("bind {}", socket.display());
    };
    std::thread::spawn(move || {
        server.serve(move |request| {
            let mut seen = record.lock().unwrap();
            seen.push(request.clone());
            match request.command {
                Cmd::Open { path, .. } if path.ends_with("missing") => Err("no such file".into()),
                Cmd::Open { lines, .. } => Ok(Outcome::Opened {
                    window: 7,
                    view: seen.len() as u64,
                    highlight: lines.map(|_| 1),
                    held: false,
                    edits: Default::default(),
                }),
                Cmd::Follow { link, .. } if link.ends_with("/8") => {
                    Err("o/n is in no folder opened here".into())
                }
                Cmd::OpenDiff { base, .. } if base.as_deref() == Some("missing") => {
                    Err("nothing changed".into())
                }
                Cmd::OpenDiff { .. } | Cmd::Follow { .. } => Ok(Outcome::Opened {
                    window: 7,
                    view: seen.len() as u64,
                    highlight: None,
                    held: false,
                    edits: Default::default(),
                }),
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
    std::fs::create_dir(dir.path().join("src")).unwrap();
    dir
}

#[test]
fn opens_links_too() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let seen = app(&socket);
    let repo = repo();
    let issue = |number: u64| format!("https://github.com/o/n/issues/{number}");
    let (shown, lost, other) = (issue(7), issue(8), "https://example.com/x");
    Command::cargo_bin("detente")
        .unwrap()
        .args(["open", &shown, &lost, other])
        .current_dir(repo.path())
        .env(ipc::SOCKET_ENV, &socket)
        .assert()
        .code(2)
        .stdout(format!("{shown}: window 7, view 1\n"))
        .stderr(predicates::str::contains(format!(
            "detente does not show {other}"
        )));
    let links: Vec<_> = (seen.lock().unwrap().iter())
        .filter_map(|request| match &request.command {
            Cmd::Follow { link, .. } => Some(link.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(links, [shown, lost]);
}

#[test]
fn opens_each_path_in_one_window() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let seen = app(&socket);
    let repo = repo();
    // The working directory as the process sees it, symlinks resolved (/var on macOS).
    let src = std::fs::canonicalize(repo.path()).unwrap().join("src");

    Command::cargo_bin("detente")
        .unwrap()
        .args(["open", "--rev", "HEAD~1", "lib.rs:3-5", "../README.md"])
        .current_dir(&src)
        .env(ipc::SOCKET_ENV, &socket)
        .assert()
        .success()
        .stdout("lib.rs:3-5: window 7, view 1, highlight 1\n../README.md: window 7, view 2\n");

    let seen = seen.lock().unwrap();
    let root = Repo::discover(repo.path()).unwrap().root().to_path_buf();
    let expect = |target, path: &Path, lines| Request {
        id: 0,
        target,
        session: None,
        named: false,
        command: Cmd::Open {
            repo: root.clone(),
            path: path.to_path_buf(),
            rev: Some("HEAD~1".into()),
            lines,
            pane: None,
        },
    };
    let ids: Vec<u64> = seen.iter().map(|r| r.id).collect();
    assert_eq!(ids, [1, 2]);
    let without_ids: Vec<Request> = seen
        .iter()
        .cloned()
        .map(|r| Request { id: 0, ..r })
        .collect();
    assert_eq!(
        without_ids,
        [
            expect(
                Target::Focused,
                &src.join("lib.rs"),
                Some(Lines { start: 3, end: 5 })
            ),
            expect(Target::Window(7), &src.join("../README.md"), None),
        ]
    );
}

#[test]
fn diff_ranges_name_both_revisions() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let seen = app(&socket);
    let repo = repo();
    let dir = std::fs::canonicalize(repo.path()).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(&dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&["checkout", "-qb", "main"]);
    git(&["commit", "-qm", "base", "--allow-empty"]);
    git(&["checkout", "-qb", "topic"]);
    git(&["commit", "-qm", "topic", "--allow-empty"]);
    git(&["checkout", "-q", "main"]);
    git(&["commit", "-qm", "main", "--allow-empty"]);

    let diff = |args: &[&str]| {
        Command::cargo_bin("detente")
            .unwrap()
            .arg("diff")
            .args(args)
            .current_dir(&dir)
            .env(ipc::SOCKET_ENV, &socket)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .assert()
    };
    diff(&["main..topic"]).success();
    diff(&["main...topic"]).success();
    diff(&["..topic"]).success();
    diff(&["topic.."]).success();
    diff(&["main..topic", "main"])
        .code(2)
        .stderr("error: give either A..B or two revisions\n");

    let sent: Vec<(Option<String>, Option<String>)> = (seen.lock().unwrap().iter())
        .map(|r| match &r.command {
            Cmd::OpenDiff { base, rev, .. } => (base.clone(), rev.clone()),
            other => panic!("{other:?}"),
        })
        .collect();
    let both = |a: &str, b: &str| (Some(a.to_owned()), Some(b.to_owned()));
    assert_eq!(
        sent,
        [
            both("main", "topic"),
            // The app finds where topic left it, and follows that.
            both("main...", "topic"),
            both("HEAD", "topic"),
            both("topic", "HEAD"),
        ]
    );
}

#[test]
fn diffs_revisions_or_the_work_tree() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let seen = app(&socket);
    let repo = repo();
    let src = std::fs::canonicalize(repo.path()).unwrap().join("src");
    let diff = |args: &[&str]| {
        Command::cargo_bin("detente")
            .unwrap()
            .arg("diff")
            .args(args)
            .current_dir(&src)
            .env(ipc::SOCKET_ENV, &socket)
            .assert()
    };

    diff(&[]).success().stdout("window 7, view 1\n");
    diff(&["--new-window", "main", "topic", "--", "lib.rs"])
        .success()
        .stdout("window 7, view 2\n");
    diff(&["missing"])
        .code(2)
        .stderr("error: nothing changed\n");

    let seen = seen.lock().unwrap();
    let sent: Vec<(Target, Cmd)> = seen.iter().map(|r| (r.target, r.command.clone())).collect();
    let open_diff = |path: Option<&str>, base: Option<&str>, rev: Option<&str>| Cmd::OpenDiff {
        repo: src.clone(),
        path: path.map(|p| src.join(p)),
        base: base.map(Into::into),
        rev: rev.map(Into::into),
        pane: None,
        lines: None,
    };
    assert_eq!(
        sent,
        [
            (Target::Focused, open_diff(None, None, None)),
            (
                Target::New,
                open_diff(Some("lib.rs"), Some("main"), Some("topic"))
            ),
            (Target::Focused, open_diff(None, Some("missing"), None)),
        ]
    );
}

#[test]
fn targets_a_window_or_a_new_one() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let seen = app(&socket);
    let repo = repo();

    let open = |args: &[&str]| {
        Command::cargo_bin("detente")
            .unwrap()
            .arg("open")
            .args(args)
            .current_dir(repo.path())
            .env(ipc::SOCKET_ENV, &socket)
            .assert()
            .success();
    };
    open(&["--window", "3", "a"]);
    open(&["--new-window", "b"]);
    let targets: Vec<Target> = seen.lock().unwrap().iter().map(|r| r.target).collect();
    assert_eq!(targets, [Target::Window(3), Target::New]);
}

#[test]
fn refused_paths_fail_and_the_rest_open() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    app(&socket);
    let repo = repo();

    Command::cargo_bin("detente")
        .unwrap()
        .args(["open", "missing", "here"])
        .current_dir(repo.path())
        .env(ipc::SOCKET_ENV, &socket)
        .assert()
        .code(2)
        .stdout("here: window 7, view 2\n")
        .stderr("error: missing: no such file\n");
}

#[test]
fn review_refuses_what_is_not_a_pull_request_of_a_github_repository() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let seen = app(&socket);
    let repo = repo();
    let review = |arg: &str| {
        Command::cargo_bin("detente")
            .unwrap()
            .args(["review", arg])
            .current_dir(repo.path())
            .env(ipc::SOCKET_ENV, &socket)
            .env("DETENTE_CONFIG", sockets.path().join("none.toml"))
            .env("GITHUB_TOKEN", "unused")
            .assert()
            .code(2)
    };
    let forms = "N, #N, OWNER/NAME#N, HOST/OWNER/NAME#N, or a URL";
    review("nope").stderr(format!("error: nope: not a pull request ({forms})\n"));
    let out = review("12").get_output().stderr.clone();
    let out = String::from_utf8(out).unwrap();
    assert!(
        out.starts_with("error: 12: ") && out.ends_with("has no github.com remote\n"),
        "{out}"
    );
    assert!(seen.lock().unwrap().is_empty());

    // Without a pull request, it lists them, which needs the remote too.
    let out = Command::cargo_bin("detente")
        .unwrap()
        .arg("review")
        .current_dir(repo.path())
        .env(ipc::SOCKET_ENV, &socket)
        .env("DETENTE_CONFIG", sockets.path().join("none.toml"))
        .env("GITHUB_TOKEN", "unused")
        .assert()
        .code(2)
        .get_output()
        .stderr
        .clone();
    let out = String::from_utf8(out).unwrap();
    assert!(
        out.starts_with("error: ") && out.ends_with("has no github.com remote\n"),
        "{out}"
    );
    // The list has no window: the flags need a pull request.
    for flag in [&["--window", "1"][..], &["--new-window"]] {
        Command::cargo_bin("detente")
            .unwrap()
            .arg("review")
            .args(flag)
            .current_dir(repo.path())
            .env(ipc::SOCKET_ENV, &socket)
            .assert()
            .code(2)
            .stderr(predicates::str::contains(
                "required arguments were not provided",
            ));
    }
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn send_prints_the_outcome_as_json() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let seen = app(&socket);
    let send = |args: &[&str]| {
        Command::cargo_bin("detente")
            .unwrap()
            .arg("send")
            .args(args)
            .env(ipc::SOCKET_ENV, &socket)
            .assert()
    };
    send(&[
        "--window",
        "3",
        r#"{"command":"open","repo":"/r","path":"a.rs","lines":{"start":2,"end":2}}"#,
    ])
    .success()
    .stdout("{\"outcome\":\"opened\",\"window\":7,\"view\":1,\"highlight\":1}\n");
    send(&[r#"{"command":"open","repo":"/r","path":"missing"}"#])
        .code(2)
        .stderr("error: no such file\n");
    send(&[r#"{"command":"nope"}"#]).code(2);
    let targets: Vec<Target> = seen.lock().unwrap().iter().map(|r| r.target).collect();
    assert_eq!(targets, [Target::Window(3), Target::Focused]);
}

#[test]
fn paths_outside_a_repository_fail() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let seen = app(&socket);
    let outside = tempfile::tempdir().unwrap();

    Command::cargo_bin("detente")
        .unwrap()
        .args(["open", "file"])
        .current_dir(outside.path())
        .env(ipc::SOCKET_ENV, &socket)
        .env("GIT_CEILING_DIRECTORIES", outside.path().parent().unwrap())
        .assert()
        .code(2);
    assert!(seen.lock().unwrap().is_empty());
}
