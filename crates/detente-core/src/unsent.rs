//! Text written and not sent yet, kept in `unsent.json` beside `recent.json` while it is typed, so
//! a crash does not take it: the app gives it back where it was written (ARCH-5).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::command::Message;
use crate::github::Repository;

/// What was written at one place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum Unsent {
    Pull(PullText),
    /// The comment box of issue `number` of the repository of the work tree `root`.
    Issue {
        root: PathBuf,
        number: u64,
        text: String,
    },
    /// The form for a pull request from the work tree `root`.
    NewPull {
        root: PathBuf,
        title: String,
        body: String,
    },
    /// The form for an issue of the repository of the work tree `root`.
    NewIssue {
        root: PathBuf,
        title: String,
        body: String,
    },
    /// The messages the agent has not read, in a window on `root` (or on no repository), and the
    /// one being written.
    Agent {
        root: Option<PathBuf>,
        messages: Vec<Message>,
        writing: Option<Message>,
    },
}

/// The boxes of a pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullText {
    pub repository: Repository,
    pub number: u64,
    /// The review's summary.
    #[serde(default)]
    pub summary: String,
    /// The comment on the whole pull request.
    #[serde(default)]
    pub comment: String,
    /// The new comment on lines, and the lines (`src/a.rs:12`).
    #[serde(default)]
    pub on_lines: Option<(String, String)>,
    /// The replies, by their thread's node id.
    #[serde(default)]
    pub replies: BTreeMap<String, String>,
}

impl PullText {
    /// Of pull request `number` of `repository`, with nothing written.
    pub fn new(repository: Repository, number: u64) -> Self {
        PullText {
            repository,
            number,
            summary: String::new(),
            comment: String::new(),
            on_lines: None,
            replies: BTreeMap::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.summary.trim().is_empty()
            && self.comment.trim().is_empty()
            && self.on_lines.is_none()
            && self.replies.is_empty()
    }

    /// What is written, in words: "a review summary and 2 replies".
    pub fn said(&self) -> String {
        let written = |text: &str| !text.trim().is_empty();
        let replies = match self.replies.len() {
            0 => None,
            1 => Some("a reply".to_owned()),
            n => Some(format!("{n} replies")),
        };
        let on_lines = (self.on_lines.as_ref()).map(|(lines, _)| match lines.is_empty() {
            true => "a new comment".to_owned(),
            false => format!("a new comment on {lines}"),
        });
        let parts: Vec<String> = (written(&self.summary).then(|| "a review summary".to_owned()))
            .into_iter()
            .chain(written(&self.comment).then(|| "a comment".to_owned()))
            .chain(on_lines)
            .chain(replies)
            .collect();
        listed(&parts)
    }
}

/// `parts` in a sentence: "a, b, and c".
fn listed(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [first @ .., last] => format!("{}, and {last}", first.join(", ")),
    }
}

/// Where the texts of `unsent` were written, in words.
pub fn places(unsent: &[Unsent]) -> String {
    let name = |root: &Path| {
        root.file_name()
            .unwrap_or(root.as_os_str())
            .to_string_lossy()
            .into_owned()
    };
    let parts: Vec<String> = (unsent.iter())
        .map(|unsent| match unsent {
            Unsent::Pull(pull) => format!("{}#{}", pull.repository, pull.number),
            Unsent::Issue { root, number, .. } => format!("issue #{number} of {}", name(root)),
            Unsent::NewPull { root, .. } => format!("a new pull request of {}", name(root)),
            Unsent::NewIssue { root, .. } => format!("a new issue of {}", name(root)),
            Unsent::Agent { root: None, .. } => "the agent".to_owned(),
            Unsent::Agent { root: Some(r), .. } => format!("the agent in {}", name(r)),
        })
        .collect();
    listed(&parts)
}

/// The file.
pub fn path() -> Option<PathBuf> {
    crate::recent::path().map(|p| p.with_file_name("unsent.json"))
}

/// What is in the file at `path`; nothing when it is missing or not what [`save`] writes.
pub fn load(path: &Path) -> Vec<Unsent> {
    (std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Writes `unsent` to the file at `path`, for the user alone, or removes it when there is none.
pub fn save(path: &Path, unsent: &[Unsent]) -> Result<(), String> {
    let written = match unsent {
        [] => match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
        _ => {
            let text = serde_json::to_vec(unsent).map_err(|e| e.to_string())?;
            crate::saved::write(path, &text)
        }
    };
    written.map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull() -> PullText {
        PullText::new(Repository::new("o", "n"), 5)
    }

    #[test]
    fn what_is_written_is_read_back_and_nothing_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state").join("unsent.json");
        assert_eq!(load(&path), []);
        save(&path, &[]).unwrap();
        let mut text = pull();
        text.on_lines = Some(("a.rs:3".into(), "why?".into()));
        text.replies.insert("T1".into(), "done".into());
        let message = |note: &str| Message {
            note: note.into(),
            selection: None,
        };
        let unsent = [
            Unsent::Pull(text),
            Unsent::Issue {
                root: "/r".into(),
                number: 2,
                text: "me too".into(),
            },
            Unsent::NewPull {
                root: "/r".into(),
                title: "t".into(),
                body: "b".into(),
            },
            Unsent::NewIssue {
                root: "/r".into(),
                title: "t".into(),
                body: String::new(),
            },
            Unsent::Agent {
                root: None,
                messages: vec![message("one")],
                writing: Some(message("two")),
            },
        ];
        save(&path, &unsent).unwrap();
        assert_eq!(load(&path), unsent);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = path.metadata().unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert_eq!(
            places(&unsent),
            "o/n#5, issue #2 of r, a new pull request of r, a new issue of r, and the agent"
        );
        save(&path, &[]).unwrap();
        assert!(!path.exists());
        std::fs::write(&path, "[{}]").unwrap();
        assert_eq!(load(&path), [], "another version's");
    }

    #[test]
    fn a_pull_requests_texts_are_named() {
        let mut text = pull();
        assert!(text.is_empty());
        assert_eq!(text.said(), "");
        text.summary = "fine".into();
        assert_eq!(text.said(), "a review summary");
        text.replies.insert("T1".into(), "done".into());
        assert_eq!(text.said(), "a review summary and a reply");
        text.replies.insert("T2".into(), "no".into());
        text.on_lines = Some(("a.rs:3".into(), "why?".into()));
        text.comment = "hm".into();
        assert_eq!(
            text.said(),
            "a review summary, a comment, a new comment on a.rs:3, and 2 replies"
        );
        assert!(!text.is_empty());
    }
}
