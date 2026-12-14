use std::io::BufReader;
use std::sync::atomic::AtomicUsize;

use super::*;

/// The messages a fake server received, in order.
type Log = Arc<Mutex<Vec<Value>>>;

/// Connects a client to a fake server on pipes, its positions in `encoding`. The fake answers
/// `initialize`, asks the client for its configuration once initialized, and answers other
/// requests with `answer`, or not at all when it gives `None`; `exit` or a closed pipe ends
/// it. Returns the client and what the fake received.
fn fake(
    root: &Path,
    encoding: &'static str,
    answer: impl Fn(&str, &Value) -> Option<Value> + Send + 'static,
) -> (Client, Log) {
    let (client_reads, server_writes) = std::io::pipe().unwrap();
    let (server_reads, client_writes) = std::io::pipe().unwrap();
    let log = Log::default();
    let logged = log.clone();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(server_reads);
        let mut writer = server_writes;
        let mut send = |message: Value| {
            let body = message.to_string();
            let _ = write!(writer, "Content-Length: {}\r\n\r\n{body}", body.len());
            let _ = writer.flush();
        };
        while let Some(message) = read_message(&mut reader) {
            logged.lock().unwrap().push(message.clone());
            let method = message.get("method").and_then(Value::as_str).unwrap_or("");
            let params = message.get("params").cloned().unwrap_or(Value::Null);
            match (method, message.get("id").cloned()) {
                ("exit", _) => break,
                ("initialize", Some(id)) => send(json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {"capabilities": {"positionEncoding": encoding}},
                })),
                ("initialized", None) => send(json!({
                    "jsonrpc": "2.0", "id": "config", "method": "workspace/configuration",
                    "params": {"items": [{"section": "a"}, {"section": "b"}]},
                })),
                ("shutdown", Some(id)) => {
                    send(json!({"jsonrpc": "2.0", "id": id, "result": null}));
                }
                (method, Some(id)) if !method.is_empty() => {
                    if let Some(result) = answer(method, &params) {
                        send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
                    }
                }
                _ => {}
            }
        }
    });
    let client = Client::connect(client_reads, client_writes, root, None, WAIT).unwrap();
    (client, log)
}

/// The messages the fake received with `method`.
fn received(log: &Log, method: &str) -> Vec<Value> {
    log.lock()
        .unwrap()
        .iter()
        .filter(|m| m.get("method").and_then(Value::as_str) == Some(method))
        .cloned()
        .collect()
}

const WAIT: Duration = Duration::from_secs(5);

/// A work tree with `b.rs`, whose `target` comes after a character of two UTF-16 units: the
/// 13th character, 14th UTF-16 unit, and 17th byte of its second line.
fn work_tree() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("b.rs"), "// x\n/* ü𝄞 */ fn target() {}\n").unwrap();
    dir
}

/// `a.rs`, calling `target` after the same kind of character.
const A: &str = "fn main() {\n    let 𝄞 = target();\n}\n";

/// The byte `target` starts at in [`A`].
fn at_target() -> usize {
    A.find("target").unwrap()
}

/// A protocol location in `file` at `line` and `character`.
fn place(file: &Path, line: u32, character: u32) -> Value {
    let at = json!({"line": line, "character": character});
    json!({"uri": file_uri(file), "range": {"start": at, "end": at}})
}

#[test]
fn positions_are_counted_in_the_encoding_the_server_chose() {
    let dir = work_tree();
    let root = dir.path();
    let b = root.join("b.rs");
    // `target` in b.rs, and its place in a.rs's line: `    let 𝄞 = ` is 12 characters, 13
    // UTF-16 units, and 15 bytes.
    for (encoding, in_b, in_a) in [("utf-16", 13, 13), ("utf-8", 16, 15)] {
        let b = b.clone();
        let (client, log) = fake(root, encoding, move |method, _| {
            (method == "textDocument/definition").then(|| json!([place(&b, 1, in_b)]))
        });
        let found = client
            .definitions(Path::new("a.rs"), A, at_target(), WAIT)
            .unwrap();
        let target = Location {
            path: "b.rs".into(),
            line: 1,
            column: 12,
        };
        assert_eq!(found, vec![target], "{encoding}");
        let asked = &received(&log, "textDocument/definition")[0]["params"]["position"];
        assert_eq!(*asked, json!({"line": 1, "character": in_a}), "{encoding}");
    }
}

#[test]
fn definitions_take_every_answer_shape_and_leave_out_other_trees() {
    let dir = work_tree();
    let root = dir.path().to_owned();
    let elsewhere = tempfile::tempdir().unwrap();
    let outside = elsewhere.path().join("lib.rs");
    let shape = Arc::new(AtomicUsize::new(0));
    let asked = shape.clone();
    let b = root.join("b.rs");
    let (client, _) = fake(&root, "utf-16", move |_, _| {
        let target = place(&b, 0, 3);
        Some(match asked.load(Ordering::SeqCst) {
            0 => target,
            1 => json!([target, place(&outside, 0, 0)]),
            2 => json!([{
                "targetUri": target["uri"],
                "targetRange": {"start": {"line": 0, "character": 0},
                                "end": {"line": 1, "character": 0}},
                "targetSelectionRange": target["range"],
            }]),
            _ => Value::Null,
        })
    });
    let in_b = Location {
        path: "b.rs".into(),
        line: 0,
        column: 3,
    };
    for (i, expected) in [vec![in_b.clone()], vec![in_b.clone()], vec![in_b], vec![]]
        .into_iter()
        .enumerate()
    {
        shape.store(i, Ordering::SeqCst);
        let found = client.definitions(Path::new("a.rs"), A, 0, WAIT).unwrap();
        assert_eq!(found, expected, "answer shape {i}");
    }
}

#[test]
fn a_file_is_opened_once_and_sent_again_only_when_changed() {
    let dir = work_tree();
    let (client, log) = fake(dir.path(), "utf-16", |_, _| Some(Value::Null));
    let a = Path::new("a.rs");
    client.hover(a, A, 0, WAIT).unwrap();
    client.hover(a, A, 0, WAIT).unwrap();
    let edited = format!("{A}// more\n");
    client.hover(a, &edited, 0, WAIT).unwrap();
    // A file of no known language is not sent.
    client.sync(Path::new("notes.txt"), "text").unwrap();

    let opened = received(&log, "textDocument/didOpen");
    assert_eq!(opened.len(), 1);
    let document = &opened[0]["params"]["textDocument"];
    assert_eq!(document["uri"], json!(file_uri(&dir.path().join("a.rs"))));
    assert_eq!(document["languageId"], "rust");
    assert_eq!(document["version"], 1);
    assert_eq!(document["text"], A);
    let changed = received(&log, "textDocument/didChange");
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0]["params"]["textDocument"]["version"], 2);
    assert_eq!(
        changed[0]["params"]["contentChanges"],
        json!([{"text": edited}])
    );
}

#[test]
fn references_are_sorted_and_hover_is_passed_on() {
    let dir = work_tree();
    let root = dir.path().to_owned();
    let (a, b) = (root.join("a.rs"), root.join("b.rs"));
    let (client, log) = fake(&root, "utf-16", move |method, _| {
        Some(match method {
            "textDocument/references" => {
                json!([place(&b, 1, 13), place(&a, 1, 13), place(&b, 1, 13)])
            }
            "textDocument/hover" => {
                json!({"contents": {"kind": "markdown", "value": "`fn target()`"}})
            }
            _ => Value::Null,
        })
    });
    let found = client
        .references(Path::new("a.rs"), A, at_target(), WAIT)
        .unwrap();
    let at = |path: &str| Location {
        path: path.into(),
        line: 1,
        column: 12,
    };
    assert_eq!(found, vec![at("a.rs"), at("b.rs")]);
    let asked = &received(&log, "textDocument/references")[0]["params"];
    assert_eq!(asked["context"], json!({"includeDeclaration": true}));

    let hover = client
        .hover(Path::new("a.rs"), A, at_target(), WAIT)
        .unwrap();
    let lsp_types::HoverContents::Markup(markup) = hover.unwrap().contents else {
        panic!("not markup");
    };
    assert_eq!(markup.value, "`fn target()`");
}

#[test]
fn requests_from_the_server_are_answered() {
    let dir = work_tree();
    let (client, log) = fake(dir.path(), "utf-16", |_, _| Some(Value::Null));
    // A request after `initialized` is answered after the configuration request.
    client.hover(Path::new("a.rs"), A, 0, WAIT).unwrap();
    let answers: Vec<Value> = log
        .lock()
        .unwrap()
        .iter()
        .filter(|m| m["id"] == "config")
        .cloned()
        .collect();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["result"], json!([null, null]));
    let initialize = &received(&log, "initialize")[0]["params"];
    assert_eq!(
        initialize["capabilities"]["general"]["positionEncodings"],
        json!(["utf-8", "utf-16"])
    );
    assert_eq!(initialize["rootUri"], json!(file_uri(dir.path())));
}

#[test]
fn a_request_not_answered_in_time_is_cancelled() {
    let dir = work_tree();
    let (client, log) = fake(dir.path(), "utf-16", |method, _| {
        (method != "textDocument/hover").then_some(Value::Null)
    });
    let error = client
        .hover(Path::new("a.rs"), A, 0, Duration::from_millis(50))
        .unwrap_err();
    assert!(
        error.contains("did not answer textDocument/hover"),
        "{error}"
    );
    // The cancel arrives after the request.
    let deadline = std::time::Instant::now() + WAIT;
    while received(&log, "$/cancelRequest").is_empty() {
        assert!(std::time::Instant::now() < deadline, "no cancel");
        std::thread::sleep(Duration::from_millis(10));
    }
    let hover = &received(&log, "textDocument/hover")[0];
    assert_eq!(
        received(&log, "$/cancelRequest")[0]["params"]["id"],
        hover["id"]
    );
    // The client still works.
    client.definitions(Path::new("a.rs"), A, 0, WAIT).unwrap();
}

#[test]
fn a_stopped_server_fails_its_requests() {
    let dir = work_tree();
    // The fake stops when told to exit.
    let (client, _) = fake(dir.path(), "utf-16", |_, _| None);
    client.notify("exit", Value::Null).unwrap();
    let deadline = std::time::Instant::now() + WAIT;
    while !client.stopped() {
        assert!(std::time::Instant::now() < deadline, "not stopped");
        std::thread::sleep(Duration::from_millis(10));
    }
    let error = client.hover(Path::new("a.rs"), A, 0, WAIT).unwrap_err();
    assert!(
        error.contains("stopped") || error.contains("could not write"),
        "{error}"
    );
}

#[test]
fn uris_escape_and_read_back_paths() {
    for path in ["/w/a b/ü.rs", "/w/100%/x#y?.rs", "/w/plain.rs"] {
        let uri = file_uri(Path::new(path));
        assert!(uri.starts_with("file:///w/"), "{uri}");
        assert!(
            !uri.contains(' ') && !uri.contains('#') && !uri.contains('?'),
            "{uri}"
        );
        assert_eq!(path_of(&uri), Some(PathBuf::from(path)));
        // A URI the protocol's types accept.
        uri.parse::<Uri>().unwrap();
    }
    assert_eq!(
        path_of("file:///w/a%20b.rs"),
        Some(PathBuf::from("/w/a b.rs"))
    );
    assert_eq!(
        path_of("file://localhost/w/a.rs"),
        Some(PathBuf::from("/w/a.rs"))
    );
    assert_eq!(path_of("untitled:a.rs"), None);
}

#[test]
fn languages_are_found_by_extension() {
    let of = |path: &str| language_of(Path::new(path)).map(|(l, id)| (l.name, id));
    assert_eq!(of("src/a.rs"), Some(("rust", "rust")));
    assert_eq!(of("A.TSX"), Some(("typescript", "typescriptreact")));
    assert_eq!(of("x.mjs"), Some(("javascript", "javascript")));
    assert_eq!(of("x.hpp"), Some(("cpp", "cpp")));
    assert_eq!(of("Makefile"), None);
    assert_eq!(of("notes.txt"), None);
}

#[test]
fn servers_start_once_from_the_settings_and_remember_failures() {
    let dir = work_tree();
    let root = dir.path().to_owned();
    let started: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
    let starts = started.clone();
    let servers = Servers::with_starter(
        settings::Lsp::default(),
        Box::new(move |command: &[String], root: &Path| {
            starts.lock().unwrap().push(command.to_vec());
            if command[0] == "missing" {
                return Err("could not start missing".into());
            }
            let (client, _) = fake(root, "utf-16", |_, _| Some(Value::Null));
            Ok(client)
        }),
    );
    let (a, b, notes) = (Path::new("a.rs"), Path::new("src/b.rs"), Path::new("n.txt"));
    assert_eq!(servers.command(a), Some(vec!["rust-analyzer".to_owned()]));
    assert!(
        servers.running(&root, a).is_none(),
        "nothing runs before it is asked for"
    );
    let first = servers.get(&root, a).unwrap().unwrap();
    let again = servers.get(&root, b).unwrap().unwrap();
    assert!(
        Arc::ptr_eq(&first, &again),
        "one server for the work tree and language"
    );
    assert!(servers.running(&root, a).is_some());
    assert!(servers.get(&root, notes).unwrap().is_none());
    // TypeScript and JavaScript share their default server.
    let ts = servers.get(&root, Path::new("x.ts")).unwrap().unwrap();
    let js = servers.get(&root, Path::new("x.js")).unwrap().unwrap();
    assert!(Arc::ptr_eq(&ts, &js));

    // Settings name other commands, or none.
    let mut settings = settings::Lsp::default();
    settings.servers.insert("go".into(), vec!["missing".into()]);
    settings.servers.insert("python".into(), Vec::new());
    servers.set_settings(settings);
    let go = Path::new("main.go");
    assert!(
        servers
            .get(&root, go)
            .unwrap_err()
            .contains("could not start")
    );
    assert!(servers.get(&root, go).is_err());
    assert!(servers.get(&root, Path::new("a.py")).unwrap().is_none());
    assert_eq!(
        *started.lock().unwrap(),
        [
            vec!["rust-analyzer".to_owned()],
            vec![
                "typescript-language-server".to_owned(),
                "--stdio".to_owned()
            ],
            vec!["missing".to_owned()],
        ],
        "each started once, a failure not tried again"
    );

    servers.set_settings(settings::Lsp {
        enabled: false,
        ..settings::Lsp::default()
    });
    assert!(servers.get(&root, a).unwrap().is_none());
}
