use std::sync::atomic::AtomicUsize;

use super::fake::Received;
use super::*;
use crate::navigate;

/// A client of a fake server: see [`fake::client`].
fn fake(
    root: &Path,
    encoding: &'static str,
    answer: impl Fn(&str, &Value) -> Option<Value> + Send + 'static,
) -> (Client, Received) {
    fake::client(root, encoding, answer).unwrap()
}

/// The messages the fake received with `method`.
fn received(log: &Received, method: &str) -> Vec<Value> {
    log.method(method)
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
fn definitions_say_when_one_was_outside_the_work_tree() {
    let dir = work_tree();
    let root = dir.path().to_owned();
    let elsewhere = tempfile::tempdir().unwrap();
    let outside = elsewhere.path().join("lib.rs");
    let shape = Arc::new(AtomicUsize::new(0));
    let asked = shape.clone();
    let b = root.join("b.rs");
    let theirs = outside.clone();
    let (client, _) = fake(&root, "utf-16", move |_, _| {
        Some(match asked.load(Ordering::SeqCst) {
            0 => place(&theirs, 0, 0),
            1 => json!([place(&b, 0, 3), place(&theirs, 0, 0)]),
            _ => Value::Null,
        })
    });
    let answer = |n| {
        shape.store(n, Ordering::SeqCst);
        let (found, outside) =
            (client.definitions_and_outside(Path::new("a.rs"), A, 0, WAIT)).unwrap();
        (found.len(), outside)
    };
    let library = Some(vec![Location {
        path: outside.clone(),
        line: 0,
        column: 0,
    }]);
    assert_eq!(answer(0), (0, library.clone()), "only a library's");
    assert_eq!(answer(1), (1, library));
    assert_eq!(answer(2), (0, None), "none");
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
    assert!(client.holds(a, A));
    client.hover(a, &edited, 0, WAIT).unwrap();
    assert!(!client.holds(a, A), "another text now");
    assert!(client.holds(a, &edited));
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

    // Closed once, then opened again by the next sync.
    client.close(a).unwrap();
    client.close(a).unwrap();
    assert!(!client.is_open(a));
    assert!(!client.holds(a, &edited), "not open");
    client.sync(a, A).unwrap();
    // A request after the notifications: the fake has read them once it answers.
    client.hover(a, A, 0, WAIT).unwrap();
    let closed = received(&log, "textDocument/didClose");
    assert_eq!(closed.len(), 1);
    assert_eq!(
        closed[0]["params"]["textDocument"]["uri"],
        json!(file_uri(&dir.path().join("a.rs")))
    );
    assert_eq!(received(&log, "textDocument/didOpen").len(), 2);

    client.close_all().unwrap();
    assert!(!client.is_open(a));
}

#[test]
fn references_are_sorted_and_hover_ranges_count_characters() {
    let dir = work_tree();
    let root = dir.path().to_owned();
    let (a, b) = (root.join("a.rs"), root.join("b.rs"));
    let (client, log) = fake(&root, "utf-16", move |method, _| {
        Some(match method {
            "textDocument/references" => {
                json!([place(&b, 1, 13), place(&a, 1, 13), place(&b, 1, 13)])
            }
            "textDocument/hover" => {
                json!({
                    "contents": {"kind": "markdown", "value": "`fn target()`"},
                    "range": {"start": {"line": 1, "character": 13},
                              "end": {"line": 1, "character": 19}},
                })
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
    let hover = hover.unwrap();
    let range = hover.range.unwrap();
    assert_eq!((range.start.line, range.start.character), (1, 12));
    assert_eq!((range.end.line, range.end.character), (1, 18));
    let lsp_types::HoverContents::Markup(markup) = hover.contents else {
        panic!("not markup");
    };
    assert_eq!(markup.value, "`fn target()`");
}

#[test]
fn workspace_symbols_take_both_answer_shapes_in_the_work_tree() {
    let dir = work_tree();
    let root = dir.path().to_owned();
    let elsewhere = tempfile::tempdir().unwrap();
    let outside = elsewhere.path().join("lib.rs");
    let shape = Arc::new(AtomicUsize::new(0));
    let asked = shape.clone();
    let b = root.join("b.rs");
    let (client, log) = fake(&root, "utf-16", move |_, _| {
        Some(match asked.load(Ordering::SeqCst) {
            0 => json!([
                {"name": "target", "kind": 12, "location": place(&b, 1, 13)},
                {"name": "Vec", "kind": 23, "location": place(&outside, 0, 0)},
            ]),
            _ => json!([
                {"name": "target", "kind": 6, "location": {"uri": file_uri(&b)}},
            ]),
        })
    });
    let found = client.workspace_symbols("tar", WAIT).unwrap();
    let target = crate::navigate::Declared {
        at: Location {
            path: "b.rs".into(),
            line: 1,
            column: 12,
        },
        kind: "function".into(),
        name: "target".into(),
    };
    assert_eq!(found, vec![target], "the library's left out");
    let asked = &received(&log, "workspace/symbol")[0]["params"];
    assert_eq!(*asked, json!({"query": "tar"}));

    shape.store(1, Ordering::SeqCst);
    let found = client.workspace_symbols("tar", WAIT).unwrap();
    assert_eq!(
        (found[0].at.line, found[0].kind.as_str()),
        (0, "method"),
        "a place without a range is the file's start"
    );
}

#[test]
fn servers_are_asked_for_symbols_at_once_and_exact_names_come_first() {
    let dir = work_tree();
    let asked = Arc::new(AtomicUsize::new(0));
    let server = |names: &'static [&'static str]| {
        let (asked, b) = (asked.clone(), dir.path().join("b.rs"));
        let (client, _) = fake(dir.path(), "utf-16", move |method, _| {
            if method != "workspace/symbol" {
                return Some(Value::Null);
            }
            // Each answers once both were asked.
            asked.fetch_add(1, Ordering::SeqCst);
            let deadline = Instant::now() + WAIT;
            while asked.load(Ordering::SeqCst) < 2 && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            let symbol = |name| json!({"name": name, "kind": 12, "location": place(&b, 0, 0)});
            Some(names.iter().map(symbol).collect())
        });
        Arc::new(client)
    };
    let clients = [
        server(&["t_a_r", "restart", "Target", "tar_all"]),
        server(&["start", "tar", "archive.Tar"]),
    ];
    let named = |limit| -> Vec<String> {
        let answers = workspace_symbols(&clients, "tar", WAIT / 2).into_iter();
        let found = answers.flat_map(Result::unwrap).collect();
        let found = navigate::ranked(found, "tar", limit).into_iter();
        found.map(|d| d.name).collect()
    };
    let all = [
        "tar",
        "archive.Tar",
        "Target",
        "tar_all",
        "start",
        "restart",
        "t_a_r",
    ];
    assert_eq!(named(10), all);
    assert_eq!(named(2), all[..2], "cut");

    for client in &clients {
        client.notify("exit", Value::Null).unwrap();
        while !client.stopped() {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let found = workspace_symbols(&clients, "tar", WAIT);
    assert!(found.iter().all(Result::is_err), "none answered");
}

#[test]
fn rust_analyzer_lists_every_symbol_unless_the_settings_say_otherwise() {
    let configured = |settings: Option<Value>| {
        let mut lsp = settings::Lsp::default();
        lsp.settings
            .extend(settings.map(|settings| ("rust".to_owned(), settings)));
        Servers::new(lsp).configured(Path::new("a.rs"))
    };
    let search = |kind: &str| json!({"symbol": {"search": {"kind": kind, "limit": 500}}});
    assert_eq!(
        configured(None),
        json!({"rust-analyzer": {"workspace": search("all_symbols")}})
    );
    let own = json!({"rust-analyzer": {
        "check": {"command": "clippy"},
        "workspace": {"symbol": {"search": {"kind": "only_types"}}},
    }});
    assert_eq!(
        configured(Some(own)),
        json!({"rust-analyzer": {
            "check": {"command": "clippy"},
            "workspace": search("only_types"),
        }})
    );
    // Without the section, as they are read at the start.
    assert_eq!(
        configured(Some(json!({"check": {"command": "clippy"}}))),
        json!({"check": {"command": "clippy"}, "workspace": search("all_symbols")})
    );
    let go = Servers::new(settings::Lsp::default()).configured(Path::new("main.go"));
    assert_eq!(go, Value::Null);
}

/// A protocol text edit replacing `line`'s characters `from` to `to` with `text`.
fn edit(line: u32, from: u32, to: u32, text: &str) -> Value {
    json!({"range": {"start": {"line": line, "character": from},
                     "end": {"line": line, "character": to}},
           "newText": text})
}

#[test]
fn renames_are_edits_by_file_in_the_work_tree() {
    let dir = work_tree();
    let root = dir.path().to_owned();
    let elsewhere = tempfile::tempdir().unwrap();
    let outside = elsewhere.path().join("lib.rs");
    let shape = Arc::new(AtomicUsize::new(0));
    let asked = shape.clone();
    let (a, b) = (root.join("a.rs"), root.join("b.rs"));
    let (client, log) = fake(&root, "utf-16", move |_, _| {
        Some(match asked.load(Ordering::SeqCst) {
            0 => json!({"changes": {
                file_uri(&b): [edit(1, 13, 19, "aim")],
                file_uri(&a): [edit(1, 13, 19, "aim")],
            }}),
            1 => json!({"documentChanges": [
                {"textDocument": {"uri": file_uri(&a), "version": 1},
                 "edits": [edit(1, 13, 19, "aim")]},
            ]}),
            2 => json!({"changes": {file_uri(&outside): [edit(0, 0, 0, "x")]}}),
            3 => json!({"documentChanges": [{"kind": "create", "uri": file_uri(&a)}]}),
            _ => Value::Null,
        })
    });
    let rename = |n| {
        shape.store(n, Ordering::SeqCst);
        client.rename(Path::new("a.rs"), A, at_target(), "aim", WAIT)
    };
    let found = rename(0).unwrap();
    assert_eq!(
        found.iter().map(|f| f.path.clone()).collect::<Vec<_>>(),
        [PathBuf::from("a.rs"), PathBuf::from("b.rs")]
    );
    let asked = &received(&log, "textDocument/rename")[0]["params"];
    assert_eq!(asked["newName"], "aim");
    assert_eq!(asked["position"], json!({"line": 1, "character": 13}));
    // Positions in UTF-16 units, after a character of two.
    assert_eq!(
        client.apply(A, &found[0].edits).unwrap(),
        "fn main() {\n    let 𝄞 = aim();\n}\n"
    );
    assert_eq!(rename(1).unwrap()[0].path, PathBuf::from("a.rs"));
    assert!(rename(2).unwrap_err().contains("outside the work tree"));
    assert!(rename(3).unwrap_err().contains("not supported"));
    assert_eq!(rename(4).unwrap(), vec![], "nothing to rename");
}

#[test]
fn edits_apply_in_either_encoding_and_refuse_overlaps() {
    let dir = work_tree();
    let text = "a𝄞b\nlast";
    for (encoding, after) in [("utf-16", 3), ("utf-8", 5)] {
        let (client, _) = fake(dir.path(), encoding, |_, _| Some(Value::Null));
        let edits: Vec<lsp_types::TextEdit> = serde_json::from_value(json!([
            edit(0, after, after + 1, "B"),
            edit(1, 0, 0, "the "),
            edit(9, 0, 0, "!"),
        ]))
        .unwrap();
        assert_eq!(
            client.apply(text, &edits).unwrap(),
            "a𝄞B\nthe last!",
            "{encoding}: past the end is the end"
        );
        let overlapping: Vec<lsp_types::TextEdit> =
            serde_json::from_value(json!([edit(0, 0, 2, "x"), edit(0, 1, 2, "y")])).unwrap();
        assert!(client.apply(text, &overlapping).is_err());
    }
}

#[test]
fn code_actions_are_the_edits_offered_with_the_diagnostics_there() {
    let dir = work_tree();
    let root = dir.path().to_owned();
    let a = root.join("a.rs");
    let uri = file_uri(&a);
    let (client, log) = fake(&root, "utf-16", move |method, _| {
        Some(match method {
            "textDocument/didOpen" => json!({
                "method": "textDocument/publishDiagnostics",
                "params": {"uri": uri, "diagnostics": [
                    {"range": {"start": {"line": 1, "character": 13},
                               "end": {"line": 1, "character": 19}},
                     "message": "unknown"},
                    {"range": {"start": {"line": 0, "character": 0},
                               "end": {"line": 0, "character": 2}},
                     "message": "elsewhere"},
                ]},
            }),
            "textDocument/codeAction" => json!([
                {"title": "Run a command", "command": {"title": "x", "command": "x"}},
                {"title": "Import target",
                 "edit": {"changes": {file_uri(&a): [edit(0, 0, 0, "use b::target;\n")]}}},
                {"title": "Disabled", "disabled": {"reason": "no"},
                 "edit": {"changes": {}}},
                {"title": "Create target", "isPreferred": true,
                 "edit": {"changes": {file_uri(&a): [edit(3, 0, 0, "fn target() {}\n")]}}},
                {"title": "Only a command", "command": "x"},
            ]),
            _ => Value::Null,
        })
    });
    let a_rs = Path::new("a.rs");
    client.sync(a_rs, A).unwrap();
    wait_published(&client, 1);
    let at = at_target();
    let actions = client.code_actions(a_rs, A, at..at, WAIT).unwrap();
    assert_eq!(
        actions.iter().map(|a| a.title.as_str()).collect::<Vec<_>>(),
        ["Create target", "Import target"],
        "preferred first; commands and disabled ones left out"
    );
    assert_eq!(actions[1].edits[0].path, PathBuf::from("a.rs"));
    let asked = &received(&log, "textDocument/codeAction")[0]["params"];
    let messages: Vec<&Value> = (asked["context"]["diagnostics"].as_array().unwrap().iter())
        .map(|d| &d["message"])
        .collect();
    assert_eq!(messages, [&json!("unknown")], "those at the range");
}

#[test]
fn implementations_type_definitions_and_callers_are_asked() {
    let dir = work_tree();
    let root = dir.path().to_owned();
    let b = root.join("b.rs");
    let (client, log) = fake(&root, "utf-16", move |method, _| {
        let item = json!({
            "name": "caller", "kind": 12, "uri": file_uri(&b),
            "range": place(&b, 0, 0)["range"], "selectionRange": place(&b, 0, 0)["range"],
        });
        match method {
            "textDocument/implementation" => Some(json!([place(&b, 1, 13)])),
            "textDocument/typeDefinition" => Some(place(&b, 0, 0)),
            "textDocument/prepareCallHierarchy" => Some(json!([item])),
            "callHierarchy/incomingCalls" => Some(json!([
                {"from": item, "fromRanges": [place(&b, 1, 13)["range"]]},
                {"from": item, "fromRanges": []},
            ])),
            _ => None,
        }
    });
    let at = at_target();
    let a_rs = Path::new("a.rs");
    let in_b = |line, column| Location {
        path: "b.rs".into(),
        line,
        column,
    };
    let (found, outside) = client.implementations(a_rs, A, at, WAIT).unwrap();
    assert_eq!((found, outside), (vec![in_b(1, 12)], None));
    let (found, _) = client.type_definitions(a_rs, A, at, WAIT).unwrap();
    assert_eq!(found, [in_b(0, 0)]);
    // A caller's first call of it, else where the caller is.
    let callers = client.callers(a_rs, A, at, WAIT).unwrap();
    assert_eq!(callers, [in_b(0, 0), in_b(1, 12)]);
    let asked = &received(&log, "callHierarchy/incomingCalls")[0]["params"];
    assert_eq!(asked["item"]["name"], "caller");
}

#[test]
fn a_server_that_does_not_support_a_question_is_not_asked_it() {
    let dir = work_tree();
    let (client, log) = fake(dir.path(), "utf-16", |method, _| {
        (method == "initialize").then(|| json!({"capabilities": {"implementationProvider": false}}))
    });
    let a_rs = Path::new("a.rs");
    let unsupported = "the language server does not support this";
    let error = client.implementations(a_rs, A, 0, WAIT).unwrap_err();
    assert_eq!(error, unsupported);
    let error = client.type_definitions(a_rs, A, 0, WAIT).unwrap_err();
    assert_eq!(error, unsupported);
    assert_eq!(client.callers(a_rs, A, 0, WAIT).unwrap_err(), unsupported);
    assert!(received(&log, "textDocument/implementation").is_empty());
    assert!(received(&log, "textDocument/prepareCallHierarchy").is_empty());
}

#[test]
fn a_server_is_given_its_settings_and_asks_for_them_by_section() {
    let dir = work_tree();
    let settings = json!({"a": {"check": {"command": "clippy"}}});
    let (client, log) =
        fake::configured(dir.path(), "utf-16", &settings, |_, _| Some(Value::Null)).unwrap();
    client.hover(Path::new("a.rs"), A, 0, WAIT).unwrap();
    let answered = || log.all().into_iter().find(|m| m["id"] == "config");
    let deadline = std::time::Instant::now() + WAIT;
    while answered().is_none() {
        assert!(std::time::Instant::now() < deadline, "not answered");
        std::thread::sleep(Duration::from_millis(10));
    }
    // The fake asks for the sections `a` and `b`; the second is not set.
    let answer = answered().unwrap();
    assert_eq!(answer["result"], json!([settings["a"], null]));
    assert_eq!(at_section(&settings, "a.check.command"), json!("clippy"));
    assert_eq!(at_section(&settings, "a.check.args"), Value::Null);
    let initialize = &received(&log, "initialize")[0]["params"];
    assert_eq!(initialize["initializationOptions"], settings);
    let changed = &received(&log, "workspace/didChangeConfiguration")[0]["params"];
    assert_eq!(changed["settings"], settings);
}

#[test]
fn requests_from_the_server_are_answered() {
    let dir = work_tree();
    let (client, log) = fake(dir.path(), "utf-16", |_, _| Some(Value::Null));
    // The fake asks for the configuration once initialized; the reader thread answers it, so
    // the answer may arrive after the client's own requests.
    client.hover(Path::new("a.rs"), A, 0, WAIT).unwrap();
    let answered = || -> Vec<Value> {
        log.all()
            .into_iter()
            .filter(|m| m["id"] == "config")
            .collect()
    };
    let deadline = std::time::Instant::now() + WAIT;
    while answered().is_empty() {
        assert!(std::time::Instant::now() < deadline, "not answered");
        std::thread::sleep(Duration::from_millis(10));
    }
    let answers = answered();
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
    assert_eq!(error, STOPPED);
}

/// The command of a server that answers `initialize`, reading no more than its first line, then runs
/// `then`.
fn deaf(then: &str) -> Vec<String> {
    let body = r#"{"jsonrpc":"2.0","id":1,"result":{"capabilities":{}}}"#;
    let length = body.len();
    let script =
        format!("read -r _; printf 'Content-Length: {length}\\r\\n\\r\\n%s' '{body}'; {then}");
    ["sh", "-c", &script].map(str::to_owned).into()
}

#[test]
fn a_server_that_does_not_read_holds_nothing_up_and_is_killed() {
    let dir = work_tree();
    let client = Client::spawn(&deaf("exec sleep 600"), dir.path(), &Value::Null).unwrap();
    let process = client.child.lock().unwrap().as_ref().unwrap().id();
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || {
        let a = Path::new("a.rs");
        // Each more than a pipe takes.
        let text = |n: usize| n.to_string().repeat(200_000);
        for n in 1..=6 {
            client.sync(a, &text(n)).unwrap();
        }
        let held = client.is_open(a) && client.holds(a, &text(6));
        let waiting = client.shared.outbox.lock().unwrap().messages.len();
        drop(client);
        done.send((held, waiting)).unwrap();
    });
    let (held, waiting) = finished.recv_timeout(WAIT).expect("it blocks");
    assert!(held);
    assert!(waiting <= 3, "only the last text waits: {waiting}");
    let runs = || {
        let asked = Command::new("sh")
            .args(["-c", &format!("kill -0 {process}")])
            .stderr(Stdio::null())
            .status();
        asked.unwrap().success()
    };
    let deadline = Instant::now() + WAIT;
    while runs() {
        assert!(Instant::now() < deadline, "not killed");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_server_that_stops_too_often_is_not_started_again_until_it_is_removed() {
    let dir = work_tree();
    let (root, a) = (dir.path(), Path::new("a.rs"));
    let mut settings = settings::Lsp::default();
    let command = deaf("echo boom >&2; exec sleep 600");
    settings.servers.insert("rust".into(), command);
    let servers = Arc::new(Servers::new(settings));
    let wait = |what: &str, done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + WAIT;
        while !done() {
            assert!(Instant::now() < deadline, "not {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let stop = || {
        let client = servers.get(root, a).unwrap().unwrap();
        wait("logged", &|| client.logged() == "boom");
        client.kill();
        wait("stopped", &|| client.stopped());
        assert_eq!(servers.state(root, a), State::Stopped("boom".into()));
    };
    for _ in 0..=RESTARTS.0 {
        stop();
    }
    let error = servers.get(root, a).unwrap_err();
    assert_eq!(error, format!("sh: {STOPPED}: boom"));
    assert!(!servers.start(root, a, |_| {}));

    assert!(servers.remove(root, a).is_some());
    assert_eq!(servers.state(root, a), State::None);
    stop();
    assert!(servers.start(root, a, |_| {}), "counted anew");
    wait("started", &|| servers.running(root, a).is_some());
    servers.kill_all();
}

#[test]
fn only_the_restarts_of_the_last_minutes_count() {
    let first = Instant::now();
    let after = |seconds| first + Duration::from_secs(seconds);
    let mut times = vec![first, after(10), after(20)];
    assert!(!may_restart(&mut times, after(299)));
    assert!(may_restart(&mut times, after(300)));
    assert_eq!(times, [after(10), after(20)]);
}

/// Waits until `client` has had `count` publications of diagnostics.
fn wait_published(client: &Client, count: u64) {
    let deadline = std::time::Instant::now() + WAIT;
    while client.published() < count {
        assert!(std::time::Instant::now() < deadline, "not published");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn published_diagnostics_are_kept_in_characters() {
    let dir = work_tree();
    let root = dir.path().to_owned();
    let (client, log) = fake(&root, "utf-16", move |method, params| {
        // An error at `target` when the file is opened, none once it changes.
        let diagnostics = match method {
            // A later line's first, as servers may publish them.
            "textDocument/didOpen" => json!([{
                "range": {"start": {"line": 1, "character": 13},
                          "end": {"line": 1, "character": 19}},
                "severity": 1, "source": "fake", "message": "no `target`",
            }, {
                "range": {"start": {"line": 0, "character": 0},
                          "end": {"line": 0, "character": 2}},
                "severity": 2, "message": "first",
            }]),
            "textDocument/didChange" => json!([]),
            _ => return Some(Value::Null),
        };
        let uri = params["textDocument"]["uri"].clone();
        Some(json!({
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": uri, "diagnostics": diagnostics},
        }))
    });
    let path = Path::new("a.rs");
    assert!(client.diagnostics(path, A).is_empty());
    assert_eq!(client.published(), 0);

    client.sync(path, A).unwrap();
    wait_published(&client, 1);
    let mut found = client.diagnostics(path, A);
    // In order of place, as the editor looks them up.
    let first = found.remove(0);
    assert_eq!(first.message, "first");
    assert_eq!(found.len(), 1);
    let range = found[0].range;
    assert_eq!((range.start.line, range.start.character), (1, 12));
    assert_eq!((range.end.line, range.end.character), (1, 18));
    assert_eq!(found[0].message, "no `target`");
    assert_eq!(
        found[0].severity,
        Some(lsp_types::DiagnosticSeverity::ERROR)
    );
    assert!(client.diagnostics(Path::new("b.rs"), A).is_empty());
    assert_eq!(
        received(&log, "initialize")[0]["params"]["capabilities"]["textDocument"]["publishDiagnostics"]
            ["tagSupport"],
        json!({"valueSet": [1, 2]})
    );

    client.sync(path, "fn main() {}\n").unwrap();
    wait_published(&client, 2);
    assert!(client.diagnostics(path, "fn main() {}\n").is_empty());
}

#[test]
fn problems_list_the_work_tree_after_a_save() {
    let dir = work_tree();
    let root = dir.path().to_owned();
    let elsewhere = tempfile::tempdir().unwrap();
    let outside = elsewhere.path().join("lib.rs");
    let b = root.join("b.rs");
    // Opening a file reports an error outside the work tree; saving it, a warning in b.rs
    // (after a character of two UTF-16 units).
    let (client, log) = fake(&root, "utf-16", move |method, _| {
        let (file, severity, message) = match method {
            "textDocument/didOpen" => (&outside, 1, "elsewhere"),
            "textDocument/didSave" => (&b, 2, "unused"),
            _ => return Some(Value::Null),
        };
        let at = |line: u32, character: u32| json!({"line": line, "character": character});
        let diagnostic = json!({
            "range": {"start": at(1, 13), "end": at(1, 19)},
            "severity": severity, "source": "check", "message": message,
        });
        Some(json!({
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": file_uri(file), "diagnostics": [diagnostic]},
        }))
    });
    let path = Path::new("a.rs");
    // A file not opened is not saved.
    client.saved(path).unwrap();
    assert!(!client.is_open(path));
    client.sync(path, A).unwrap();
    assert!(client.is_open(path));
    client.saved(path).unwrap();
    wait_published(&client, 2);
    assert_eq!(received(&log, "textDocument/didSave").len(), 1);
    assert_eq!(
        received(&log, "textDocument/didSave")[0]["params"]["textDocument"]["uri"],
        json!(file_uri(&root.join("a.rs")))
    );
    let problems = client.problems();
    assert_eq!(
        problems,
        vec![Problem {
            location: Location {
                path: "b.rs".into(),
                line: 1,
                column: 12,
            },
            severity: Some(lsp_types::DiagnosticSeverity::WARNING),
            message: "unused".into(),
            source: Some("check".into()),
        }]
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
        Box::new(move |command: &[String], root: &Path, _: &Value| {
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
    assert_eq!(servers.clients(&root).len(), 2, "rust's and typescript's");
    assert!(servers.clients(Path::new("/elsewhere")).is_empty());
    let read = |root: &Path| -> Vec<Vec<&str>> {
        let readers = servers.readers(root).into_iter();
        readers
            .map(|reader| reader.languages.iter().map(|l| l.name).collect())
            .collect()
    };
    let languages = [vec!["rust"], vec!["typescript", "javascript"]];
    assert_eq!(read(&root), languages);
    assert!(read(Path::new("/elsewhere")).is_empty());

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
    // Until the failure is forgotten (the server was installed).
    servers.forget_failed(&["missing".to_owned()]);
    assert!(servers.get(&root, go).is_err());
    assert_eq!(started.lock().unwrap().len(), 4, "tried again");

    servers.set_settings(settings::Lsp {
        enabled: false,
        ..settings::Lsp::default()
    });
    assert!(servers.get(&root, a).unwrap().is_none());
}

#[test]
fn a_server_says_what_it_is_busy_with_and_can_be_removed() {
    let dir = work_tree();
    let root = dir.path().to_owned();
    let progress = |token: &str, value: Value| json!({"method": "$/progress", "params": {"token": token, "value": value}});
    let servers = Servers::with_starter(
        settings::Lsp::default(),
        Box::new(move |command: &[String], root: &Path, _: &Value| {
            if command[0] == "gopls" {
                return Err("could not start gopls".into());
            }
            let (client, _) = fake(root, "utf-16", move |method, _| {
                Some(match method {
                    "a/index" => progress("i", json!({"kind": "begin", "title": "Indexing"})),
                    "a/check" => progress(
                        "c",
                        json!({"kind": "begin", "title": "cargo check", "message": "a"}),
                    ),
                    "a/report" => progress("i", json!({"kind": "report", "message": "3/10"})),
                    "a/more" => progress("i", json!({"kind": "report", "percentage": 40})),
                    "a/done" => progress("i", json!({"kind": "end"})),
                    "a/checked" => progress("c", json!({"kind": "end"})),
                    _ => Value::Null,
                })
            });
            Ok(client)
        }),
    );
    let a = Path::new("a.rs");
    assert_eq!(servers.state(&root, a), State::None);
    assert_eq!(servers.state(&root, Path::new("n.txt")), State::None);
    assert!(servers.remove(&root, a).is_none(), "nothing to remove");

    let client = servers.get(&root, a).unwrap().unwrap();
    assert_eq!(servers.state(&root, a), State::Ready);
    let said = |method: &str, expected: State| {
        client.notify(method, Value::Null).unwrap();
        let deadline = std::time::Instant::now() + WAIT;
        while servers.state(&root, a) != expected {
            assert!(
                std::time::Instant::now() < deadline,
                "{method}: {:?}",
                servers.state(&root, a)
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let busy = |text: &str| State::Busy(text.to_owned());
    said("a/index", busy("Indexing"));
    said("a/check", busy("Indexing"));
    said("a/report", busy("Indexing: 3/10"));
    said("a/more", busy("Indexing: 3/10"));
    assert_eq!(client.indexing().as_deref(), Some("Indexing: 3/10"));
    said("a/done", busy("cargo check: a"));
    assert_eq!(client.indexing(), None, "a check is not of the symbols");
    said("a/checked", State::Ready);

    let removed = servers.remove(&root, a).expect("the running one");
    assert!(Arc::ptr_eq(&removed, &client));
    assert_eq!(servers.state(&root, a), State::None);

    let go = Path::new("main.go");
    assert!(servers.get(&root, go).is_err());
    assert_eq!(
        servers.state(&root, go),
        State::Failed("could not start gopls".into())
    );
    assert!(servers.remove(&root, go).is_none());
    assert_eq!(servers.state(&root, go), State::None, "to be tried again");

    // A work tree that goes away takes its servers with it, and what failed there.
    let client = servers.get(&root, a).unwrap().unwrap();
    assert!(servers.get(&root, go).is_err());
    assert!(servers.remove_root(Path::new("/other")).is_empty());
    let removed = servers.remove_root(&root);
    assert!(removed.len() == 1 && Arc::ptr_eq(&removed[0], &client));
    assert_eq!(servers.state(&root, a), State::None);
    assert_eq!(servers.state(&root, go), State::None);
}

/// Waits until `there`, as `what` says.
fn wait_for(what: &str, there: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + WAIT;
    while !there() {
        assert!(std::time::Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_server_says_what_is_wrong_with_it() {
    let dir = work_tree();
    let root = dir.path().to_owned();
    let says = |params: Value| json!({"method": "experimental/serverStatus", "params": params});
    let servers = Servers::with_starter(
        settings::Lsp::default(),
        Box::new(move |_: &[String], root: &Path, _: &Value| {
            let (client, log) = fake(root, "utf-16", move |method, _| {
                Some(match method {
                    "a/load" => says(json!({"health": "ok", "quiescent": false})),
                    "a/fail" => says(json!({"health": "error", "message": "Failed to load.\n"})),
                    "a/warn" => says(json!({"health": "warning", "message": "no sysroot\nat all"})),
                    "a/mute" => says(json!({"health": "warning"})),
                    "a/well" => says(json!({"health": "ok", "quiescent": true})),
                    _ => Value::Null,
                })
            });
            let asked = &received(&log, "initialize")[0]["params"]["capabilities"];
            assert_eq!(asked["experimental"]["serverStatusNotification"], true);
            Ok(client)
        }),
    );
    let a = Path::new("a.rs");
    let client = servers.get(&root, a).unwrap().unwrap();
    let said = |method: &str, expected: State| {
        client.notify(method, Value::Null).unwrap();
        wait_for(method, || servers.state(&root, a) == expected);
    };
    let trouble = |error, message: &str| Trouble {
        error,
        message: message.into(),
    };
    said("a/load", State::Busy("loading".into()));
    assert_eq!(client.indexing().as_deref(), Some("loading"));
    said("a/fail", State::Troubled(trouble(true, "Failed to load.")));
    said("a/load", State::Busy("loading".into()));
    let warning = trouble(false, "no sysroot\nat all");
    assert_eq!(warning.line(), "no sysroot");
    said("a/warn", State::Troubled(warning));
    let mute = "something is wrong, it does not say what";
    said("a/mute", State::Troubled(trouble(false, mute)));
    said("a/well", State::Ready);
    assert_eq!(client.trouble(), None);
}

#[test]
fn an_error_of_a_server_has_the_one_in_its_log() {
    let dir = work_tree();
    let status = |health: &str| {
        let body = json!({"jsonrpc": "2.0", "method": "experimental/serverStatus",
            "params": {"health": health, "quiescent": true, "message": "Failed to load."}});
        let body = body.to_string();
        let length = body.len();
        format!("printf 'Content-Length: {length}\\r\\n\\r\\n%s' '{body}'")
    };
    let logged = "echo starting >&2; echo 'error: it is not a member' >&2; echo more >&2";
    for (health, message) in [
        ("error", "Failed to load.\nerror: it is not a member"),
        ("warning", "Failed to load."),
    ] {
        let then = format!("{logged}; {}; exec sleep 600", status(health));
        let client = Client::spawn(&deaf(&then), dir.path(), &Value::Null).unwrap();
        wait_for(health, || {
            client.trouble().is_some_and(|t| t.message == message)
        });
    }
}

#[test]
fn a_request_a_file_changed_under_is_made_again() {
    let dir = work_tree();
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let error = |code: i64, message: &str| json!({"error": {"code": code, "message": message}});
    let (client, _) = fake(dir.path(), "utf-16", move |method, _| {
        if !method.starts_with("textDocument/") || method == "textDocument/didOpen" {
            return Some(Value::Null);
        }
        let before = count.fetch_add(1, Ordering::SeqCst);
        Some(match method {
            "textDocument/hover" if before == 2 => json!({"contents": "here"}),
            "textDocument/references" => error(-32603, "it broke"),
            _ => error(-32801, "content modified"),
        })
    });
    let a_rs = Path::new("a.rs");
    let hover = client.hover(a_rs, A, at_target(), WAIT).unwrap();
    assert!(hover.is_some());
    assert_eq!(asked.swap(0, Ordering::SeqCst), 3);

    let error = client.definitions(a_rs, A, at_target(), WAIT).unwrap_err();
    assert_eq!(error, "content modified");
    assert_eq!(asked.swap(0, Ordering::SeqCst), 3, "not for ever");

    let error = client.references(a_rs, A, at_target(), WAIT).unwrap_err();
    assert_eq!(error, "it broke");
    assert_eq!(asked.load(Ordering::SeqCst), 1, "another error stays one");
}

#[test]
fn servers_start_in_the_background_once() {
    let dir = work_tree();
    let root = dir.path().to_owned();
    let (release, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let starts = Arc::new(AtomicUsize::new(0));
    let counted = starts.clone();
    let servers = Arc::new(Servers::with_starter(
        settings::Lsp::default(),
        Box::new(move |command: &[String], root: &Path, _: &Value| {
            counted.fetch_add(1, Ordering::SeqCst);
            // Each start waits to be let go.
            wait.lock().unwrap().recv().unwrap();
            if command[0] == "gopls" {
                return Err("could not start gopls".into());
            }
            let (client, _) = fake(root, "utf-16", |_, _| Some(Value::Null));
            Ok(client)
        }),
    ));
    let (done, finished) = mpsc::channel();
    let report = move || {
        let done = done.clone();
        move |started: Result<Option<Arc<Client>>, String>| {
            done.send(started.map(|c| c.is_some())).unwrap();
        }
    };
    let a = Path::new("a.rs");
    assert!(servers.start(&root, a, report()));
    assert!(
        !servers.start(&root, Path::new("b.rs"), report()),
        "starting"
    );
    assert!(servers.running(&root, a).is_none());
    release.send(()).unwrap();
    assert_eq!(finished.recv_timeout(WAIT).unwrap(), Ok(true));
    assert!(servers.running(&root, a).is_some());
    assert!(!servers.start(&root, a, report()), "running");
    assert!(!servers.start(&root, Path::new("notes.txt"), report()));

    let go = Path::new("main.go");
    assert!(servers.start(&root, go, report()));
    release.send(()).unwrap();
    let failed = finished.recv_timeout(WAIT).unwrap();
    assert!(failed.unwrap_err().contains("could not start gopls"));
    assert!(!servers.start(&root, go, report()), "failed");
    assert_eq!(starts.load(Ordering::SeqCst), 2);
}

#[test]
fn every_language_says_how_its_server_is_installed() {
    for language in LANGUAGES {
        assert!(language.how.starts_with("Install it "), "{}", language.name);
        if !language.install.is_empty() {
            let install = language.install.join(" ");
            assert!(
                language.how.contains(&format!("`{install}`")),
                "{}",
                language.name
            );
        }
    }
    assert!(on_path("sh"), "found on PATH");
    assert!(on_path("/bin/sh"), "a path to a file");
    assert!(!on_path("detente-no-such-server"));
    assert!(!on_path("/bin/detente-no-such-server"));
}

#[test]
fn changes_on_disk_are_told_from_one_read_to_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "init.defaultBranch=main"])
            .args(args)
            .current_dir(d)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    let write = |name: &str, text: &str| std::fs::write(d.join(name), text).unwrap();
    git(&["init", "-q"]);
    write("a.rs", "a\n");
    write("b.rs", "b\n");
    git(&["add", "."]);
    git(&["commit", "-qm", "one"]);
    let repo = Repo::discover(d).unwrap();
    let mut last = DiskState::read(&repo).unwrap();
    let mut since = |repo: &Repo| {
        let now = DiskState::read(repo).unwrap();
        let changes = changes_since(repo, &last, &now);
        last = now;
        changes
    };
    let change = |name: &str, change| (PathBuf::from(name), change);
    assert_eq!(since(&repo), []);

    write("new.rs", "n\n");
    write("a.rs", "edited\n");
    assert_eq!(
        since(&repo),
        [
            change("a.rs", FileChange::Changed),
            change("new.rs", FileChange::Created)
        ]
    );
    write("a.rs", "edited again\n");
    assert_eq!(since(&repo), [change("a.rs", FileChange::Changed)]);

    std::fs::remove_file(d.join("b.rs")).unwrap();
    std::fs::remove_file(d.join("new.rs")).unwrap();
    assert_eq!(
        since(&repo),
        [
            change("b.rs", FileChange::Deleted),
            change("new.rs", FileChange::Deleted)
        ]
    );

    // A commit leaves nothing for `git status`, and moves the commit.
    git(&["commit", "-qam", "two"]);
    assert_eq!(
        since(&repo),
        [
            change("a.rs", FileChange::Changed),
            change("b.rs", FileChange::Deleted)
        ]
    );
    // Another branch's files.
    git(&["checkout", "-qb", "other", "HEAD~1"]);
    assert_eq!(
        since(&repo),
        [
            change("a.rs", FileChange::Changed),
            change("b.rs", FileChange::Changed)
        ]
    );
}
