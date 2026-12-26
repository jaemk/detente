//! `detente wait` (AGENT-4) against a stand-in app listening on a socket in a temporary
//! directory.

#![cfg(unix)]

use std::path::Path;
use std::sync::{Arc, Mutex};

use assert_cmd::Command;
use detente_core::command::{
    Answer, Command as Cmd, Outcome, ProposalStatus, Request, Response, Target, TourStatus,
};
use detente_core::ipc::{self, Bound};

/// A stand-in app that records requests, each an `await` it answers at once. Question 7 is
/// answered, tour 3 done, and two messages wait from the third time they are asked about;
/// proposal 4 stays pending; there is nothing else. Window 6 is closed, and window 8 after the
/// first request.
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
            let settled = seen.len() >= 3;
            let Cmd::Await { check, .. } = request.command else {
                return Err("not an await".into());
            };
            match request.target {
                Target::Window(6) => return Err("no window 6".into()),
                Target::Window(8) if seen.len() > 1 => return Err("no window 8".into()),
                _ => {}
            }
            match *check {
                Cmd::GetAnswer { question: 7 } => Ok(Outcome::Answer {
                    question: 7,
                    answer: match settled {
                        true => Answer::Answered {
                            chosen: vec![1],
                            labels: vec!["b".into()],
                            text: None,
                        },
                        false => Answer::Pending,
                    },
                }),
                Cmd::GetTour { tour: 3 } => Ok(Outcome::Tour {
                    tour: 3,
                    status: match settled {
                        true => TourStatus::Done,
                        false => TourStatus::Pending,
                    },
                    step: 0,
                    reactions: Vec::new(),
                }),
                Cmd::GetProposal { proposal: 4 } => Ok(Outcome::Proposal {
                    proposal: 4,
                    status: ProposalStatus::Pending,
                    error: None,
                    edited: None,
                    note: None,
                    files: None,
                }),
                Cmd::CountMessages => Ok(Outcome::MessageCount {
                    window: 5,
                    count: if settled { 2 } else { 0 },
                }),
                _ => Err("no question 9".into()),
            }
        })
    });
    seen
}

fn wait(socket: &Path, args: &[&str]) -> assert_cmd::assert::Assert {
    Command::cargo_bin("detente")
        .unwrap()
        .arg("wait")
        .args(args)
        .env(ipc::SOCKET_ENV, socket)
        .env("DETENTE_WAIT_POLL_MS", "1")
        .assert()
}

#[test]
fn waits_until_the_user_answers_and_prints_the_result() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let seen = app(&socket);

    wait(&socket, &["question", "7", "--window", "5"])
        .success()
        .stdout(
            "{\"outcome\":\"answer\",\"question\":7,\"status\":\"answered\",\"chosen\":[1],\"labels\":[\"b\"]}\n",
        );
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 3, "asked until it was answered");
    assert!(seen.iter().all(|r| r.target == Target::Window(5)));
    assert_eq!(
        seen[0].command,
        Cmd::Await {
            check: Box::new(Cmd::GetAnswer { question: 7 }),
            timeout_ms: 1,
        }
    );
}

#[test]
fn waits_for_tours_and_gives_up_on_patches_after_the_timeout() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    app(&socket);

    wait(&socket, &["tour", "3", "--window", "5"])
        .success()
        .stdout(
            "{\"outcome\":\"tour\",\"tour\":3,\"status\":\"done\",\"step\":0,\"reactions\":[]}\n",
        );
    wait(&socket, &["patch", "4", "--window", "5", "--timeout", "0"])
        .code(1)
        .stdout("{\"outcome\":\"proposal\",\"proposal\":4,\"status\":\"pending\"}\n");
    wait(&socket, &["question", "9", "--window", "5"])
        .code(2)
        .stderr("error: no question 9\n");
}

#[test]
fn waits_until_messages_wait_without_reading_them() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let seen = app(&socket);

    wait(&socket, &["message", "--window", "5", "--timeout", "0"])
        .code(1)
        .stdout("{\"outcome\":\"message_count\",\"window\":5,\"count\":0}\n");
    wait(&socket, &["message"])
        .success()
        .stdout("2 messages waiting; read them with get_messages\n");
    let seen = seen.lock().unwrap();
    assert!(seen.iter().all(|r| matches!(
        &r.command,
        Cmd::Await { check, .. } if **check == Cmd::CountMessages
    )));
    assert_eq!(
        seen.last().map(|r| r.target),
        Some(Target::Focused),
        "without a window"
    );

    wait(&socket, &["message", "7"])
        .code(2)
        .stderr("error: wait message takes no id\n");
    wait(&socket, &["question", "--window", "5"])
        .code(2)
        .stderr("error: wait question needs its id\n");
    wait(&socket, &["patch", "4"])
        .code(2)
        .stderr("error: wait patch needs --window\n");
}

/// What the command printed, as JSON.
fn printed(done: assert_cmd::assert::Assert) -> serde_json::Value {
    serde_json::from_slice(&done.get_output().stdout).unwrap()
}

#[test]
fn a_closed_window_cancels_what_was_asked_in_it() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    app(&socket);

    let closed = "window 6 is not open: the user closed it, the app quit since, or there never \
                  was one; what was asked in it has to be asked again";
    for (what, id, outcome) in [
        ("question", "1", "answer"),
        ("tour", "2", "tour"),
        ("patch", "3", "proposal"),
    ] {
        let ended = printed(wait(&socket, &[what, id, "--window", "6"]).success());
        assert_eq!(ended["outcome"], outcome);
        assert_eq!(ended["status"], "cancelled", "{what}");
        assert_eq!(ended["reason"], closed, "{what}");
    }
    wait(&socket, &["message", "--window", "6"])
        .code(2)
        .stderr(format!("error: {closed}\n"));
}

#[test]
fn a_window_that_goes_while_waiting_was_closed_by_the_user() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    app(&socket);
    let ended = printed(wait(&socket, &["question", "7", "--window", "8"]).success());
    assert_eq!(ended["status"], "cancelled");
    assert_eq!(ended["reason"], "window 8 is not open: the user closed it");
}

#[test]
fn an_app_that_quits_cancels_what_was_asked_in_it() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixListener;

    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            // Gone once it has the request.
            let _ = BufReader::new(stream.unwrap()).read_line(&mut String::new());
        }
    });
    let ended = printed(wait(&socket, &["question", "7", "--window", "5"]).success());
    assert_eq!(ended["status"], "cancelled");
    assert_eq!(
        ended["reason"],
        "the detente app quit, and its windows with it"
    );
}

#[test]
fn a_dropped_connection_is_not_the_end_of_the_app() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;

    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    std::thread::spawn(move || {
        for (i, stream) in listener.incoming().enumerate() {
            let mut stream = stream.unwrap();
            let mut line = String::new();
            let _ = BufReader::new(stream.try_clone().unwrap()).read_line(&mut line);
            // The first one is dropped.
            if i > 0 {
                let request: Request = serde_json::from_str(&line).unwrap();
                let outcome = Outcome::Answer {
                    question: 7,
                    answer: Answer::Dismissed,
                };
                let response = Response {
                    id: request.id,
                    result: Ok(outcome),
                };
                let _ = writeln!(stream, "{}", serde_json::to_string(&response).unwrap());
            }
        }
    });
    let answer = printed(wait(&socket, &["question", "7", "--window", "5"]).success());
    assert_eq!(answer["status"], "dismissed");
}

#[test]
fn an_app_sees_that_a_wait_was_killed() {
    use std::sync::mpsc;
    use std::time::Duration;

    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let Ok(Bound::Server(server)) = ipc::bind(&socket) else {
        panic!("bind {}", socket.display());
    };
    let (held, holds) = mpsc::channel();
    let held = Mutex::new(held);
    std::thread::spawn(move || {
        server.serve_connections(
            move |_, _, peer| {
                let held = held.lock().unwrap();
                held.send(peer.gone()).unwrap();
                while !peer.gone() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                held.send(true).unwrap();
                Err("nobody waits".into())
            },
            |_| {},
        )
    });
    let mut waiting = std::process::Command::new(assert_cmd::cargo::cargo_bin("detente"))
        .args(["wait", "message", "--window", "5"])
        .env(ipc::SOCKET_ENV, &socket)
        .spawn()
        .unwrap();
    let timeout = Duration::from_secs(20);
    assert_eq!(holds.recv_timeout(timeout), Ok(false));
    waiting.kill().unwrap();
    waiting.wait().unwrap();
    assert_eq!(holds.recv_timeout(timeout), Ok(true));
}

#[test]
fn does_not_start_an_app() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    wait(&socket, &["question", "7", "--window", "5"])
        .code(2)
        .stderr(predicates::str::starts_with(
            "error: could not reach the detente app",
        ));
    // A started app would listen there.
    assert!(!socket.exists());
}
