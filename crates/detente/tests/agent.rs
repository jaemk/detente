//! `detente agent` (CLI-12, AGENT-10) against a stand-in app on a temporary socket.

#![cfg(unix)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use assert_cmd::Command;
use detente_core::command::{Command as Cmd, Outcome, Request, Target};
use detente_core::ipc::{self, Bound};
use serde_json::Value;

/// A stand-in app that records requests and keeps named sessions' windows as the app does:
/// a new window is 5, and a named session's request gives it the window it ran in.
fn app(socket: &Path) -> Arc<Mutex<Vec<Request>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = seen.clone();
    let named: Mutex<HashMap<String, u64>> = Mutex::default();
    let Ok(Bound::Server(server)) = ipc::bind(socket) else {
        panic!("bind {}", socket.display());
    };
    std::thread::spawn(move || {
        server.serve(move |request| {
            record.lock().unwrap().push(request.clone());
            let mut named = named.lock().unwrap();
            let window = match request.target {
                Target::Window(id) => id,
                _ => 5,
            };
            let outcome = match request.command {
                Cmd::SessionWindow { name } => {
                    return Ok(Outcome::Session {
                        window: named.get(&name).copied(),
                    });
                }
                Cmd::EndSession { name } => {
                    return Ok(Outcome::Session {
                        window: named.get(&name).copied(),
                    });
                }
                Cmd::SessionsIn { .. } => {
                    let mut names: Vec<_> = named.keys().cloned().collect();
                    names.sort();
                    return Ok(Outcome::Sessions { names });
                }
                Cmd::Open { .. } => Outcome::Opened {
                    window,
                    view: 1,
                    highlight: None,
                    held: false,
                    edits: Default::default(),
                },
                Cmd::DescribeSession { .. } => Outcome::Session {
                    window: Some(window),
                },
                Cmd::Highlight { view: 9, .. } => return Err("no view 9".into()),
                Cmd::Highlight { .. } => Outcome::Highlighted {
                    highlight: 8,
                    path: None,
                },
                _ => return Err("unsupported".into()),
            };
            if let (true, Some(name)) = (request.named, request.session) {
                named.insert(name, window);
            }
            Ok(outcome)
        })
    });
    seen
}

fn repo() -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    let ok = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(repo.path())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap()
        .success();
    assert!(ok);
    repo
}

fn agent(socket: &Path, dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::cargo_bin("detente").unwrap();
    command
        .arg("agent")
        .args(args)
        .current_dir(dir)
        .env(ipc::SOCKET_ENV, socket)
        .env_remove("DETENTE_SESSION");
    command
}

fn json(out: &[u8]) -> Value {
    serde_json::from_slice(out).unwrap()
}

#[test]
fn calls_share_the_named_sessions_window() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let seen = app(&socket);
    let repo = repo();
    let dir = repo.path();

    let out = agent(
        &socket,
        dir,
        &["--session", "review", "open", r#"{"path":"a.rs:2"}"#],
    )
    .assert()
    .success()
    .get_output()
    .stdout
    .clone();
    assert_eq!(json(&out)["view"], 1);
    assert_eq!(json(&out)["window"], 5);
    // The arguments may come on standard input.
    let out = agent(&socket, dir, &["--session", "review", "highlight", "-"])
        .write_stdin(r#"{"view": 1, "start_line": 5}"#)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_eq!(json(&out)["highlight"], 8);
    let out = agent(&socket, dir, &["end", "--session", "review"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_eq!(
        json(&out),
        serde_json::json!({"outcome": "session", "window": 5})
    );

    let seen = seen.lock().unwrap();
    let sent: Vec<(Target, &str)> = seen
        .iter()
        .map(|r| {
            let command = match r.command {
                Cmd::SessionWindow { .. } => "session_window",
                Cmd::Open { .. } => "open",
                Cmd::DescribeSession { .. } => "describe_session",
                Cmd::Highlight { .. } => "highlight",
                Cmd::EndSession { .. } => "end_session",
                _ => "other",
            };
            (r.target, command)
        })
        .collect();
    assert_eq!(
        sent,
        [
            (Target::Focused, "session_window"),
            (Target::New, "open"),
            (Target::Window(5), "describe_session"),
            (Target::Focused, "session_window"),
            (Target::Window(5), "highlight"),
            (Target::Focused, "end_session"),
        ],
        "each call finds the session's window first, and the second uses it"
    );
    let describes = Cmd::DescribeSession {
        label: None,
        dir: std::fs::canonicalize(dir).unwrap(),
    };
    assert_eq!(
        seen[2].command, describes,
        "the window made is told where the agent works"
    );
    assert!(
        seen.iter()
            .all(|r| r.named && r.session.as_deref() == Some("review")),
        "every request is the named session's"
    );
}

#[test]
fn the_session_is_named_by_the_environment_else_the_repository() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let seen = app(&socket);
    let repo = repo();
    let dir = repo.path();

    agent(&socket, dir, &["open", r#"{"path":"a.rs"}"#])
        .env("DETENTE_SESSION", "from-env")
        .assert()
        .success();
    agent(&socket, dir, &["open", r#"{"path":"a.rs"}"#])
        .assert()
        .success();
    let label = std::fs::canonicalize(dir)
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let sessions: Vec<Option<String>> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|r| !matches!(r.command, Cmd::DescribeSession { .. }))
        .map(|r| r.session.clone())
        .collect();
    assert_eq!(
        sessions,
        [
            Some("from-env".to_string()),
            Some("from-env".to_string()),
            Some(label.clone()),
            Some(label),
        ]
    );
}

#[test]
fn the_help_names_the_skill_and_the_wait_command() {
    let help = Command::cargo_bin("detente")
        .unwrap()
        .args(["agent", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("skills/detente"), "{help}");
    assert!(help.contains("`detente wait`"), "{help}");
}

#[test]
fn refusals_exit_1_and_bad_calls_exit_2() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let seen = app(&socket);
    let repo = repo();
    let dir = repo.path();

    agent(&socket, dir, &["highlight", r#"{"view":1,"start_line":1}"#])
        .assert()
        .code(1)
        .stderr(predicates::str::starts_with(
            "error: the session has no window; call open first",
        ));
    agent(&socket, dir, &["open", r#"{"path":"a.rs"}"#])
        .assert()
        .success();
    // An agent that lost its session's name is told those there are.
    let elsewhere = ["--session", "other", "list_findings"];
    let name = dir.file_name().unwrap().to_str().unwrap();
    agent(&socket, dir, &elsewhere)
        .assert()
        .code(1)
        .stderr(predicates::str::ends_with(format!(
            ". Sessions with a window here: {name}. If one is yours, pass its name with --session\n"
        )));
    agent(&socket, dir, &["highlight", r#"{"view":9,"start_line":1}"#])
        .assert()
        .code(1)
        .stderr("error: no view 9\n");
    agent(&socket, dir, &["highlight", r#"{"start_line":1}"#])
        .assert()
        .code(1)
        .stderr("error: highlight needs a view, or the path of a file one shows\n");
    agent(&socket, dir, &["nope"])
        .assert()
        .code(2)
        .stderr("error: no tool nope; `detente agent tools` lists them\n");
    agent(&socket, dir, &["set_label", r#"{"label":"x"}"#])
        .assert()
        .code(2);
    agent(&socket, dir, &["open", "{not json"]).assert().code(2);
    agent(&socket, dir, &["open", "[1]"]).assert().code(2);
    let tools: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|r| {
            !matches!(
                r.command,
                Cmd::SessionWindow { .. } | Cmd::SessionsIn { .. } | Cmd::DescribeSession { .. }
            )
        })
        .map(|r| format!("{:?}", r.target))
        .collect();
    assert_eq!(
        tools,
        ["New", "Window(5)"],
        "only the open and the highlight the app refused were sent"
    );
}

/// Every name a JSON schema in `value` gives a property.
fn properties(value: &Value, names: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if let Some(Value::Object(props)) = map.get("properties") {
                names.extend(props.keys().cloned());
            }
            map.values().for_each(|v| properties(v, names));
        }
        Value::Array(items) => items.iter().for_each(|v| properties(v, names)),
        _ => {}
    }
}

#[test]
fn the_skill_names_only_tools_and_arguments_that_exist() {
    let skill = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills/detente/SKILL.md");
    let skill = std::fs::read_to_string(skill).unwrap();
    assert!(
        skill.starts_with("---\nname: detente\ndescription: "),
        "the skill starts with its frontmatter"
    );
    let tools = detente_core::mcp::tools();
    let names: Vec<&str> = tools
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    let mut arguments = Vec::new();
    properties(&tools, &mut arguments);

    // Each call the skill shows names a tool.
    let called: Vec<&str> = skill
        .split("detente agent --session S ")
        .skip(1)
        .filter_map(|rest| rest.split_whitespace().next())
        .collect();
    assert!(called.len() >= 4, "{called:?}");
    for tool in &called {
        assert!(
            names.contains(tool) || *tool == "end",
            "the skill calls {tool}, which is not a tool"
        );
    }
    // Each tool is named in backticks somewhere, but the one `detente agent` does not call.
    for tool in names.iter().filter(|tool| **tool != "set_label") {
        assert!(
            skill.contains(&format!("`{tool}`")),
            "the skill does not name the tool {tool}"
        );
    }
    // Each `snake_case` word in backticks is a tool or an argument.
    let quoted = skill.split('`').skip(1).step_by(2);
    for word in
        quoted.filter(|w| w.contains('_') && w.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
    {
        assert!(
            names.contains(&word) || arguments.iter().any(|a| a == word),
            "the skill names {word}, which is neither a tool nor an argument"
        );
    }
}

#[test]
fn ending_with_no_app_running_starts_none() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("none.sock");
    agent(&socket, dir.path(), &["end", "--session", "review"])
        .assert()
        .success()
        .stdout("{\"outcome\":\"session\"}\n");
    assert!(!socket.exists(), "no app was started");
}

#[test]
fn an_older_running_app_is_named_as_the_problem() {
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("detente.sock");
    let Ok(Bound::Server(server)) = ipc::bind(&socket) else {
        panic!("bind {}", socket.display());
    };
    // An app from before named sessions: it knows ping, and not `session_window`.
    std::thread::spawn(move || {
        server.serve(|request| match request.command {
            Cmd::Ping => Ok(Outcome::Pong {
                version: "0.1.0".into(),
            }),
            _ => Err("not a request: unknown variant `session_window`".into()),
        })
    });
    let repo = repo();
    let out = agent(&socket, repo.path(), &["open", r#"{"path":"a.rs"}"#])
        .assert()
        .code(1)
        .get_output()
        .stderr
        .clone();
    let out = String::from_utf8(out).unwrap();
    assert!(
        out.starts_with("error: the running detente app is version 0.1.0, older than this command"),
        "{out}"
    );
}

/// Why `value` does not fit JSON schema `schema` (the parts the tools' schemas use), if it
/// does not.
fn misfit(value: &Value, schema: &Value, at: &str) -> Option<String> {
    let fits = match schema["type"].as_str() {
        Some("object") => value.is_object(),
        Some("array") => value.is_array(),
        Some("string") => value.is_string(),
        Some("integer") => value.is_i64() || value.is_u64(),
        Some("number") => value.is_number(),
        Some("boolean") => value.is_boolean(),
        _ => true,
    };
    if !fits {
        return Some(format!("{at} is not a {}", schema["type"]));
    }
    if let Some(allowed) = schema["enum"].as_array()
        && !allowed.contains(value)
    {
        return Some(format!("{at} is not one of {allowed:?}"));
    }
    if let (Value::Object(fields), Some(properties)) = (value, schema["properties"].as_object()) {
        for (key, field) in fields {
            let Some(property) = properties.get(key) else {
                return Some(format!("{at}.{key} is not an argument"));
            };
            if let Some(problem) = misfit(field, property, &format!("{at}.{key}")) {
                return Some(problem);
            }
        }
        for key in schema["required"].as_array().into_iter().flatten() {
            let key = key.as_str().unwrap_or_default();
            if !fields.contains_key(key) {
                return Some(format!("{at} lacks {key}"));
            }
        }
    }
    if let (Value::Array(items), Some(item)) = (value, schema.get("items")) {
        for (i, value) in items.iter().enumerate() {
            if let Some(problem) = misfit(value, item, &format!("{at}[{i}]")) {
                return Some(problem);
            }
        }
    }
    None
}

#[test]
fn the_skills_examples_fit_their_tools_arguments() {
    let skill = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills/detente/SKILL.md");
    let skill = std::fs::read_to_string(skill).unwrap();
    let tools = detente_core::mcp::tools();
    let schema = |tool: &str| {
        tools
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == tool)
            .map(|t| t["inputSchema"].clone())
    };
    // (tool, arguments) for each call in a code block, and each JSON object quoted in a bullet
    // about a tool.
    let mut examples: Vec<(String, String)> = Vec::new();
    for call in skill.split("detente agent --session S ").skip(1) {
        let (tool, rest) = call.split_once(char::is_whitespace).unwrap_or((call, ""));
        if let Some(args) = rest.strip_prefix('\'').and_then(|r| r.split_once('\'')) {
            examples.push((tool.to_string(), args.0.to_string()));
        }
    }
    let mut bullets: Vec<String> = Vec::new();
    for line in skill.lines() {
        match (line.strip_prefix("- "), bullets.last_mut()) {
            (Some(start), _) => bullets.push(start.to_string()),
            (None, Some(bullet)) if line.starts_with("  ") => {
                bullet.push(' ');
                bullet.push_str(line.trim());
            }
            _ => bullets.push(String::new()),
        }
    }
    for bullet in bullets {
        let Some(tool) = bullet.strip_prefix('`').and_then(|b| b.split_once('`')) else {
            continue;
        };
        let quoted = bullet.split('`').skip(1).step_by(2);
        for args in quoted.filter(|q| q.starts_with('{')) {
            examples.push((tool.0.to_string(), args.to_string()));
        }
    }
    assert!(examples.len() >= 10, "found {examples:?}");
    for (tool, args) in &examples {
        let schema = schema(tool).unwrap_or_else(|| panic!("{tool} is not a tool"));
        let args: Value = serde_json::from_str(args)
            .unwrap_or_else(|e| panic!("the {tool} example {args} is not JSON: {e}"));
        if let Some(problem) = misfit(&args, &schema, tool) {
            panic!("the {tool} example {args}: {problem}");
        }
    }
}

#[test]
fn the_skill_says_to_wait_for_the_user_in_the_background() {
    let skill = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills/detente/SKILL.md");
    let skill = std::fs::read_to_string(skill).unwrap();
    for needed in [
        "Never wait for the user in the foreground",
        "background command",
        "run_in_background",
        "do not poll",
        "Do not pass `timeout_seconds`",
        "`await_answer`, `await_tour`, or\n   `await_patch`",
    ] {
        assert!(skill.contains(needed), "the skill says {needed:?}");
    }
}

#[test]
fn tools_lists_and_describes_the_tools_without_the_app() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("none.sock");
    let out = agent(&socket, dir.path(), &["tools"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let out = String::from_utf8(out).unwrap();
    let names: Vec<&str> = out
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    for name in [
        "open",
        "ask",
        "tour",
        "add_findings",
        "propose_patch",
        "end",
    ] {
        assert!(names.contains(&name), "{name} in {names:?}");
    }
    assert!(!names.contains(&"set_label"));

    let out = agent(&socket, dir.path(), &["tools", "open"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("Arguments (JSON schema):"), "{out}");
    assert!(out.contains("\"start_line\""), "{out}");
    agent(&socket, dir.path(), &["tools", "end"])
        .assert()
        .success();
    agent(&socket, dir.path(), &["tools", "nope"])
        .assert()
        .code(2);
}
