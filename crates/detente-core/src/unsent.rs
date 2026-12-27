//! Text written and not sent yet, and edits of files not saved, kept in `unsent.json` beside
//! `recent.json` while they are typed, so a crash does not take them: the app gives them back where
//! they were written (ARCH-5).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::command::Message;
use crate::github::{Repository, Side, Texts, same_text};

/// What was written at one place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum Unsent {
    Pull(PullText),
    /// The boxes of issue `number` of the repository of the work tree `root`: the comment, the
    /// title and description, and the comment being edited.
    Issue {
        root: PathBuf,
        number: u64,
        text: String,
        #[serde(default)]
        texts: Option<TextsEdit>,
        #[serde(default)]
        edit: Option<CommentEdit>,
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
    /// The text of `path` in the work tree `root`, and what it was when it was read, which says
    /// whether the file changed since.
    File {
        root: PathBuf,
        path: PathBuf,
        read: String,
        text: String,
    },
}

/// The longest text of a file that is kept, in bytes: it is written whole each time.
const LARGEST: usize = 1024 * 1024;

impl Unsent {
    /// The edits of `path` in the work tree `root` from `read` to `text`; `None` when either is too
    /// large to be kept.
    pub fn file(root: &Path, path: &Path, read: &str, text: &str) -> Option<Self> {
        (read.len().max(text.len()) <= LARGEST).then(|| Unsent::File {
            root: root.to_path_buf(),
            path: path.to_path_buf(),
            read: read.to_owned(),
            text: text.to_owned(),
        })
    }

    /// Whether it is the edits of a file that has them by now.
    pub fn is_saved(&self) -> bool {
        matches!(self, Unsent::File { root, path, text, .. }
            if std::fs::read(root.join(path)).is_ok_and(|disk| disk == text.as_bytes()))
    }
}

/// A title and description edited and not saved, and what the edit was made to, as GitHub may
/// have others by then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextsEdit {
    pub from: Texts,
    pub written: Texts,
}

impl TextsEdit {
    /// Which are edited, in words.
    fn said(&self) -> &'static str {
        let title = !same_text(&self.from.title, &self.written.title);
        let body = !same_text(&self.from.body, &self.written.body);
        match (title, body) {
            (true, false) => "an edit of the title",
            (true, true) => "an edit of the title and description",
            (false, _) => "an edit of the description",
        }
    }
}

/// The text of comment `id` edited and not saved, and what the edit was made to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentEdit {
    pub id: String,
    pub from: String,
    pub text: String,
    /// Whether its box is in the conversation, where a comment on lines is too.
    #[serde(default)]
    pub panel: bool,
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
    /// Those lines, to open its box on them again.
    #[serde(default)]
    pub comment_on: Option<CommentOn>,
    /// The replies, by their thread's node id.
    #[serde(default)]
    pub replies: BTreeMap<String, String>,
    #[serde(default)]
    pub texts: Option<TextsEdit>,
    #[serde(default)]
    pub edit: Option<CommentEdit>,
}

/// What a new comment is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentOn {
    pub path: String,
    /// The first and the last line, each of the old or the new version; none for the whole file.
    pub lines: Option<[(Side, usize); 2]>,
    /// What the lines say, as others may be there later.
    pub text: String,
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
            comment_on: None,
            replies: BTreeMap::new(),
            texts: None,
            edit: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.summary.trim().is_empty()
            && self.comment.trim().is_empty()
            && self.on_lines.is_none()
            && self.replies.is_empty()
            && self.texts.is_none()
            && self.edit.is_none()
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
            .chain(self.texts.as_ref().map(|edit| edit.said().to_owned()))
            .chain((self.edit.is_some()).then(|| "an edit of a comment".to_owned()))
            .collect();
        listed(&parts)
    }
}

/// `parts` in a sentence: "a, b, and c".
pub fn listed(parts: &[String]) -> String {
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
            Unsent::File { root, path, .. } => format!("{} of {}", path.display(), name(root)),
        })
        .collect();
    listed(&parts)
}

/// What was not done with `unsent`, in words.
pub fn undone(unsent: &[Unsent]) -> &'static str {
    let files = (unsent.iter()).filter(|unsent| matches!(unsent, Unsent::File { .. }));
    match files.count() {
        0 => "sent",
        n if n == unsent.len() => "saved",
        _ => "sent or saved",
    }
}

/// The file.
pub fn path() -> Option<PathBuf> {
    crate::recent::path().map(|p| p.with_file_name("unsent.json"))
}

/// What is in the file at `path`; nothing when it is missing or not what [`save`] writes.
pub fn load(path: &Path) -> Vec<Unsent> {
    crate::saved::read_list(path)
}

/// Writes `unsent` to the file at `path`, for the user alone, or removes it when there is none.
pub fn save(path: &Path, unsent: &[Unsent]) -> Result<(), String> {
    crate::saved::write_list(path, unsent)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull() -> PullText {
        PullText::new(Repository::new("o", "n"), 5)
    }

    /// Edits of a title and description that were "Fix" and "Why", and of a comment.
    fn edits(title: &str, body: &str) -> (Option<TextsEdit>, Option<CommentEdit>) {
        let texts = TextsEdit {
            from: Texts::new("Fix", "Why"),
            written: Texts::new(title, body),
        };
        let edit = CommentEdit {
            id: "C_1".into(),
            from: "hm".into(),
            text: "hmm".into(),
            panel: true,
        };
        (Some(texts), Some(edit))
    }

    #[test]
    fn what_is_written_is_read_back_and_nothing_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state").join("unsent.json");
        assert_eq!(load(&path), []);
        save(&path, &[]).unwrap();
        let mut text = pull();
        text.on_lines = Some(("a.rs:3".into(), "why?".into()));
        text.comment_on = Some(CommentOn {
            path: "a.rs".into(),
            lines: Some([(Side::Left, 3), (Side::Right, 3)]),
            text: "old\nnew\n".into(),
        });
        text.replies.insert("T1".into(), "done".into());
        (text.texts, text.edit) = edits("Fix it", "Why");
        let message = |note: &str| Message {
            note: note.into(),
            selection: None,
        };
        let unsent = [
            Unsent::Pull(text.clone()),
            Unsent::Issue {
                root: "/r".into(),
                number: 2,
                text: "me too".into(),
                texts: text.texts,
                edit: text.edit,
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
            Unsent::file("/r".as_ref(), "src/a.rs".as_ref(), "a\n", "b\n").unwrap(),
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
            "o/n#5, issue #2 of r, a new pull request of r, a new issue of r, the agent, and \
             src/a.rs of r"
        );
        let undone = [&unsent[..], &unsent[..5], &unsent[5..]].map(undone);
        assert_eq!(undone, ["sent or saved", "sent", "saved"]);
        save(&path, &[]).unwrap();
        assert!(!path.exists());
        std::fs::write(&path, "[{}]").unwrap();
        assert_eq!(load(&path), [], "another version's");
        save(&path, &unsent[1..2]).unwrap();
        assert_eq!(load(&path), unsent[1..2]);
        let aside = path.with_extension("json.broken");
        assert_eq!(std::fs::read(aside).unwrap(), b"[{}]", "its text is kept");
    }

    #[test]
    fn edits_of_a_file_are_kept_until_it_has_them_and_not_when_large() {
        let dir = tempfile::tempdir().unwrap();
        let file = |read: &str, text: &str| Unsent::file(dir.path(), "a".as_ref(), read, text);
        let edits = file("one\n", "two\n").unwrap();
        assert!(!edits.is_saved(), "there is no file");
        std::fs::write(dir.path().join("a"), "one\n").unwrap();
        assert!(!edits.is_saved());
        std::fs::write(dir.path().join("a"), "two\n").unwrap();
        assert!(edits.is_saved());
        let long = "x".repeat(LARGEST);
        assert!(file("", &long).is_some());
        assert_eq!(file("", &format!("{long}x")), None);
        assert_eq!(file(&format!("{long}x"), ""), None);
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
        for (title, body, said) in [
            ("Fix it", "Why", "an edit of the title"),
            ("Fix", "Why not", "an edit of the description"),
            ("Fix it", "Why not", "an edit of the title and description"),
        ] {
            let mut text = pull();
            text.texts = edits(title, body).0;
            assert!(!text.is_empty());
            assert_eq!(text.said(), said);
        }
        let mut text = pull();
        text.edit = edits("", "").1;
        assert_eq!(text.said(), "an edit of a comment");
        assert!(!text.is_empty());
    }
}
