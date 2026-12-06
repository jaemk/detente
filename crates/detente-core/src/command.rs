//! Commands a window executes (ARCH-6): requests and results as JSON-serializable types, shared
//! by the GUI, the CLI (CLI-5), and the agent API (AGENT-*).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// A line range, 1-based and inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lines {
    pub start: usize,
    pub end: usize,
}

/// The window a command applies to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    /// The most recently focused window, or a new one when there is none.
    #[default]
    Focused,
    /// A new window.
    New,
    /// The window with this id.
    Window(u64),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    /// Checks that the app answers.
    Ping,
    /// Opens `path` of the repository at `repo` in revision `rev` (the work tree when `None`),
    /// scrolled to `lines`.
    Open {
        repo: PathBuf,
        path: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<Lines>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    Pong {
        version: String,
    },
    /// The view opened, and the window it is in.
    Opened {
        window: u64,
        view: u64,
    },
}

/// One line a client sends: a command for a window. `id` is echoed in the response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    #[serde(default)]
    pub target: Target,
    #[serde(flatten)]
    pub command: Command,
}

/// One line the app sends back: the outcome of request `id`, or why it failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    pub result: Result<Outcome, String>,
}

/// Splits `PATH[:LINE[-END]]` into a path and lines. A suffix that is not a line or line
/// range stays part of the path.
pub fn parse_location(arg: &str) -> (PathBuf, Option<Lines>) {
    let lines = |spec: &str| -> Option<Lines> {
        let (start, end) = match spec.split_once('-') {
            Some((start, end)) => (start.parse().ok()?, end.parse().ok()?),
            None => {
                let line = spec.parse().ok()?;
                (line, line)
            }
        };
        (start >= 1 && end >= start).then_some(Lines { start, end })
    };
    match arg.rsplit_once(':') {
        Some((path, spec)) if !path.is_empty() => match lines(spec) {
            Some(lines) => (PathBuf::from(path), Some(lines)),
            None => (PathBuf::from(arg), None),
        },
        _ => (PathBuf::from(arg), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locations_take_lines_and_ranges() {
        let at = |start, end| Some(Lines { start, end });
        assert_eq!(parse_location("src/lib.rs"), ("src/lib.rs".into(), None));
        assert_eq!(
            parse_location("src/lib.rs:12"),
            ("src/lib.rs".into(), at(12, 12))
        );
        assert_eq!(
            parse_location("src/lib.rs:12-40"),
            ("src/lib.rs".into(), at(12, 40))
        );
        assert_eq!(parse_location("a:b"), ("a:b".into(), None), "not a line");
        assert_eq!(
            parse_location("f:0"),
            ("f:0".into(), None),
            "lines start at 1"
        );
        assert_eq!(parse_location("f:9-3"), ("f:9-3".into(), None), "backwards");
        assert_eq!(parse_location(":3"), (":3".into(), None), "no path");
    }

    #[test]
    fn commands_are_tagged_json() {
        let open = Command::Open {
            repo: "/r".into(),
            path: "src/lib.rs".into(),
            rev: None,
            lines: Some(Lines { start: 3, end: 4 }),
        };
        let json = serde_json::to_string(&open).unwrap();
        assert_eq!(
            json,
            r#"{"command":"open","repo":"/r","path":"src/lib.rs","lines":{"start":3,"end":4}}"#
        );
        assert_eq!(serde_json::from_str::<Command>(&json).unwrap(), open);
        assert_eq!(
            serde_json::to_string(&Target::Window(7)).unwrap(),
            r#"{"window":7}"#
        );
        assert_eq!(serde_json::to_string(&Target::New).unwrap(), r#""new""#);
    }
}
