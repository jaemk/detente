//! Comments, replies, and viewed marks made on a pull request without a connection, kept in
//! `outbox.json` beside `recent.json` until GitHub has them (REVIEW-13).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::github::{
    Client, Event, Failure, NewThread, PullRequest, Repository, ReviewComment, ReviewThread,
    TimelineItem, Viewed,
};

/// One write not sent yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    /// Its number, which no other in the file has.
    pub id: u64,
    pub repository: Repository,
    pub number: u64,
    /// The pull request's node id.
    pub pull: String,
    /// The head commit of the pull request read then, whose lines and files it is about.
    #[serde(default)]
    pub head: Option<String>,
    /// When it was written (RFC 3339).
    pub at: String,
    /// The login of who wrote it, when that was known: it is not sent as someone else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    pub write: Write,
    /// Whether it was sent and the answer lost, so that GitHub may have it.
    #[serde(default)]
    pub unanswered: bool,
    /// Why GitHub refused it, once it did: it is not sent again until asked for.
    #[serde(default)]
    pub refused: Option<String>,
}

/// What is to be written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Write {
    /// A comment that starts a thread: in the pending review, or posted at once.
    Thread { new: NewThread, in_review: bool },
    /// A reply to the thread with node id `thread`.
    Reply {
        thread: String,
        body: String,
        in_review: bool,
    },
    /// A comment on the whole pull request.
    Comment { body: String },
    /// Whether the file at `path` is viewed.
    Viewed { path: String, viewed: bool },
}

/// What GitHub answered a write with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Written {
    Thread(ReviewThread),
    Reply {
        thread: String,
        comment: ReviewComment,
    },
    Comment(TimelineItem),
    Viewed,
    /// GitHub had the comment already, with this node id, from when the answer was lost.
    Before(String),
}

/// Why a file is not marked viewed.
pub const CHANGED_SINCE: &str = "it changed since";

/// How much a comment GitHub has may be older than one written here, by GitHub's clock, and still
/// be that one.
const CLOCKS_APART: i64 = 10 * 60;

impl Waiting {
    /// Who wrote it, when `viewer`, who is signed in, is someone else.
    pub fn of_another(&self, viewer: &str) -> Option<&str> {
        (self.by.as_deref()).filter(|by| !by.eq_ignore_ascii_case(viewer))
    }

    /// Sends it, unless GitHub has it already.
    pub fn send(&self, client: &mut Client) -> Result<Written, String> {
        if self.unanswered
            && let Some(id) = self.write.there(client, &self.pull, &self.at)?
        {
            return Ok(Written::Before(id));
        }
        self.write.send(client, &self.pull, self.head.as_deref())
    }
}

impl Write {
    /// The comment's text; `None` for a viewed mark.
    pub fn body_mut(&mut self) -> Option<&mut String> {
        match self {
            Write::Thread { new, .. } => Some(&mut new.body),
            Write::Reply { body, .. } | Write::Comment { body } => Some(body),
            Write::Viewed { .. } => None,
        }
    }

    /// A reply as a comment on the pull request, for one whose thread is gone; `None` for the
    /// others.
    pub fn as_comment(&self) -> Option<Write> {
        match self {
            Write::Reply { body, .. } => Some(Write::Comment { body: body.clone() }),
            _ => None,
        }
    }

    /// Whether it is a comment for the pending review.
    pub fn in_review(&self) -> bool {
        matches!(
            self,
            Write::Thread {
                in_review: true,
                ..
            } | Write::Reply {
                in_review: true,
                ..
            }
        )
    }

    /// The node id of the comment when GitHub has it: one with its text that the user wrote since
    /// `at`, in the pull request or issue with node id `pull`. `None` for a viewed mark, which can
    /// be made again.
    fn there(&self, client: &mut Client, pull: &str, at: &str) -> Result<Option<String>, String> {
        const FIELDS: &str = "id body createdAt viewerDidAuthor";
        let (id, of, body) = match self {
            Write::Thread { new, .. } => (
                pull,
                format!(
                    "... on PullRequest {{ reviewThreads(last: 100) {{ nodes {{ path originalLine \
                     comments(first: 1) {{ nodes {{ {FIELDS} }} }} }} }} }}"
                ),
                &new.body,
            ),
            Write::Reply { thread, body, .. } => (
                thread.as_str(),
                format!(
                    "... on PullRequestReviewThread {{ comments(last: 50) {{ nodes {{ {FIELDS} }} }} }}"
                ),
                body,
            ),
            Write::Comment { body } => {
                let on = |kind: &str| {
                    format!("... on {kind} {{ comments(last: 50) {{ nodes {{ {FIELDS} }} }} }}")
                };
                (pull, on("PullRequest") + " " + &on("Issue"), body)
            }
            Write::Viewed { .. } => return Ok(None),
        };
        let query = format!("query($id: ID!) {{ node(id: $id) {{ {of} }} }}");
        let data = client.graphql(&query, serde_json::json!({ "id": id }))?;
        let nodes = |of: &serde_json::Value| of["nodes"].as_array().cloned().unwrap_or_default();
        let comments = match self {
            Write::Thread { new, .. } => (nodes(&data["node"]["reviewThreads"]).iter())
                .filter(|thread| {
                    let line = thread["originalLine"].as_u64();
                    thread["path"] == new.path.as_str() && (line.is_none() || line == new.line)
                })
                .flat_map(|thread| nodes(&thread["comments"]))
                .collect(),
            _ => nodes(&data["node"]["comments"]),
        };
        let there = comments.iter().find(|comment| is_ours(comment, body, at));
        Ok(there.and_then(|comment| Some(comment["id"].as_str()?.to_owned())))
    }

    /// Sends it, to the pull request with node id `pull`, as of its commit `head` (its latest when
    /// `None`). A comment for the pending review starts one when there is none. A file that
    /// changed since `head` is not marked viewed ([`CHANGED_SINCE`]).
    pub fn send(
        &self,
        client: &mut Client,
        pull: &str,
        head: Option<&str>,
    ) -> Result<Written, String> {
        let review = |client: &mut Client, wanted: bool| {
            if !wanted {
                return Ok(None);
            }
            match client.pending_review(pull)? {
                Some(review) => Ok(Some(review)),
                None => client.start_review(pull, head).map(Some),
            }
        };
        match self {
            Write::Thread { new, in_review } => match review(client, *in_review)? {
                Some(review) => client.add_thread(&review, new),
                None => client.comment(pull, head, new),
            }
            .map(Written::Thread),
            Write::Reply {
                thread,
                body,
                in_review,
            } => {
                let review = review(client, *in_review)?;
                let comment = client.reply(thread, body, review.as_deref())?;
                Ok(Written::Reply {
                    thread: thread.clone(),
                    comment,
                })
            }
            Write::Comment { body } => client.add_comment(pull, body).map(Written::Comment),
            Write::Viewed { path, viewed } => {
                if let Some(head) = head.filter(|_| *viewed)
                    && client.changed_since(pull, path, head)?
                {
                    return Err(CHANGED_SINCE.into());
                }
                client
                    .set_viewed(pull, path, *viewed, None)
                    .map(|()| Written::Viewed)
            }
        }
    }
}

/// A comment about to be sent, to be looked for when GitHub's answer to it is lost.
pub struct Sending {
    write: Write,
    pull: String,
    at: String,
}

impl Sending {
    /// Of `write`, to the pull request or issue with node id `pull`.
    pub fn new(write: Write, pull: &str) -> Self {
        Self {
            write,
            pull: pull.to_owned(),
            at: jiff::Timestamp::now().to_string(),
        }
    }

    /// What it made, when sending it gave `result`: `None` when only the answer was lost, and
    /// GitHub has it.
    pub fn made<T>(
        &self,
        result: Result<T, String>,
        client: &mut Client,
    ) -> Result<Option<T>, String> {
        let error = match result {
            Ok(made) => return Ok(Some(made)),
            Err(error) => error,
        };
        let lost = Failure::of(&error) == Failure::Unknown;
        match lost && matches!(self.write.there(client, &self.pull, &self.at), Ok(Some(_))) {
            true => Ok(None),
            false => Err(error),
        }
    }
}

/// Whether the user wrote `node`, a comment or issue GitHub has, with the text `body` since `at`.
pub(crate) fn is_ours(node: &serde_json::Value, body: &str, at: &str) -> bool {
    let plain = |text: &str| text.replace("\r\n", "\n").trim().to_owned();
    is_ours_since(node, at) && node["body"].as_str().map(plain) == Some(plain(body))
}

/// Whether the user wrote `node` since `at`, give or take the clocks being apart.
pub(crate) fn is_ours_since(node: &serde_json::Value, at: &str) -> bool {
    let seconds = |at: &str| at.parse::<jiff::Timestamp>().ok().map(|at| at.as_second());
    let since = seconds(at).unwrap_or(i64::MIN).saturating_sub(CLOCKS_APART);
    let created = node["createdAt"].as_str().and_then(seconds);
    node["viewerDidAuthor"] == true && created.is_none_or(|created| created >= since)
}

/// What to say when a write failed with `error` and GitHub's answer to it was lost, which `may`
/// ("the comment may have been posted") says; `None` when it was not done.
pub fn lost(may: &str, error: &str) -> Option<String> {
    (Failure::of(error) == Failure::Unknown)
        .then(|| format!("{may}, look before you send it again: {error}"))
}

/// How the node ids of comments and threads not sent yet start; GitHub's never do.
const NOT_SENT: &str = "not-sent-";

/// The node id the comment of the waiting write `id` has until GitHub gives it one.
pub fn node_id(id: u64) -> String {
    format!("{NOT_SENT}{id}")
}

/// The waiting write whose comment or thread has node id `node`.
pub fn waiting_id(node: &str) -> Option<u64> {
    node.strip_prefix(NOT_SENT)?.parse().ok()
}

/// Takes the comments that are not sent yet out of `pull`.
pub fn strip(pull: &mut PullRequest) {
    for thread in &mut pull.threads {
        thread.comments.retain(|c| waiting_id(&c.id).is_none());
    }
    pull.threads.retain(|t| waiting_id(&t.id).is_none());
    pull.timeline.retain(
        |item| !matches!(&item.event, Event::Comment { id, .. } if waiting_id(id).is_some()),
    );
}

/// Shows those of `waiting` that are for `pull` in it, in place of those it showed: comments
/// by who wrote them, else `author`, with the ids of [`node_id`], and viewed marks of files of the
/// same head. A reply whose thread is gone is shown as a comment on the pull request.
pub fn show(pull: &mut PullRequest, waiting: &[Waiting], author: Option<&str>) {
    strip(pull);
    let ours = (waiting.iter())
        .filter(|w| w.number == pull.number && w.repository.same(&pull.repository))
        .cloned()
        .collect::<Vec<_>>();
    for waiting in ours {
        let id = node_id(waiting.id);
        let author = waiting.by.clone().or(author.map(str::to_owned));
        let comment = |body: String, pending: bool| ReviewComment {
            id: id.clone(),
            author: author.clone(),
            body,
            created_at: waiting.at.clone(),
            url: String::new(),
            pending,
            can_edit: true,
            can_delete: true,
            hiding: Default::default(),
            reactions: Vec::new(),
        };
        match waiting.write {
            Write::Thread { new, in_review } => pull.threads.push(ReviewThread {
                id: id.clone(),
                path: new.path,
                side: new.side,
                line: new.line,
                start_line: new.start_line,
                start_side: new.start_side,
                original_line: new.line,
                resolved: false,
                outdated: false,
                file: new.line.is_none(),
                comments: vec![comment(new.body, in_review)],
            }),
            Write::Reply {
                thread,
                body,
                in_review,
            } => {
                match pull.threads.iter_mut().find(|t| t.id == thread) {
                    Some(thread) => thread.comments.push(comment(body, in_review)),
                    // The thread is gone: its text is shown among the comments on the pull
                    // request, to edit, delete, or post there ([`Write::as_comment`]).
                    None => pull.timeline.push(TimelineItem {
                        at: waiting.at.clone(),
                        actor: author.clone(),
                        event: Event::Comment {
                            id: id.clone(),
                            body,
                            url: String::new(),
                            can_edit: true,
                            can_delete: true,
                            hiding: Default::default(),
                            reactions: Vec::new(),
                        },
                    }),
                }
            }
            Write::Comment { body } => pull.timeline.push(TimelineItem {
                at: waiting.at.clone(),
                actor: author.clone(),
                event: Event::Comment {
                    id: id.clone(),
                    body,
                    url: String::new(),
                    can_edit: true,
                    can_delete: true,
                    hiding: Default::default(),
                    reactions: Vec::new(),
                },
            }),
            Write::Viewed { path, viewed } => {
                // Of a head pushed since, the file may have changed.
                let same = (waiting.head.as_ref()).is_none_or(|head| *head == pull.head_oid);
                if !same && viewed {
                    continue;
                }
                if let Some(file) = pull.files.iter_mut().find(|f| f.path == path) {
                    file.viewed = match viewed {
                        true => Viewed::Viewed,
                        false => Viewed::Unviewed,
                    };
                }
            }
        }
    }
}

/// What `waiting` is, in words: "2 comments and a viewed mark".
pub fn said<'a>(waiting: impl IntoIterator<Item = &'a Waiting>) -> String {
    let (mut comments, mut marks) = (0, 0);
    for one in waiting {
        match one.write {
            Write::Viewed { .. } => marks += 1,
            _ => comments += 1,
        }
    }
    let counted = |n: usize, what: &str| match n {
        0 => None,
        1 => Some(format!("1 {what}")),
        n => Some(format!("{n} {what}s")),
    };
    let parts = [counted(comments, "comment"), counted(marks, "viewed mark")];
    parts
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" and ")
}

/// The file.
pub fn path() -> Option<PathBuf> {
    crate::recent::path().map(|p| p.with_file_name("outbox.json"))
}

/// What is in the file at `path`; nothing when it is missing or not what [`save`] writes.
pub fn load(path: &Path) -> Vec<Waiting> {
    crate::saved::read_list(path)
}

/// Writes `waiting` to the file at `path`, for the user alone, or removes it when there is none.
pub fn save(path: &Path, waiting: &[Waiting]) -> Result<(), String> {
    crate::saved::write_list(path, waiting)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};

    use super::*;
    use crate::github::Side;

    fn repository() -> Repository {
        Repository::new("o", "n")
    }

    fn waiting(id: u64, write: Write) -> Waiting {
        Waiting {
            id,
            repository: repository(),
            number: 5,
            pull: "PR_5".into(),
            head: Some("abc".into()),
            at: "2026-12-22T00:00:00Z".into(),
            by: None,
            write,
            unanswered: false,
            refused: None,
        }
    }

    fn on_line(line: Option<u64>, in_review: bool) -> Write {
        Write::Thread {
            new: NewThread {
                path: "a.rs".into(),
                side: Side::Right,
                line,
                start_line: None,
                start_side: None,
                body: "why".into(),
            },
            in_review,
        }
    }

    fn reply(thread: &str) -> Write {
        Write::Reply {
            thread: thread.into(),
            body: "done".into(),
            in_review: false,
        }
    }

    fn viewed(path: &str) -> Write {
        Write::Viewed {
            path: path.into(),
            viewed: true,
        }
    }

    #[test]
    fn what_waits_is_kept_in_a_file_until_nothing_does() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state").join("outbox.json");
        let mut refused = waiting(2, viewed("a.rs"));
        refused.refused = Some("no".into());
        let all = [
            waiting(1, on_line(Some(3), true)),
            refused,
            waiting(3, reply("T_1")),
            waiting(4, Write::Comment { body: "ok".into() }),
        ];
        save(&path, &all).unwrap();
        assert_eq!(load(&path), all);
        save(&path, &[]).unwrap();
        assert!(!path.exists());
        assert_eq!(load(&path), []);
    }

    #[test]
    fn what_waits_shows_in_its_pull_request_once_however_often_it_is_shown() {
        let mut pull = PullRequest::unread(Repository::new("O", "n"), 5);
        pull.threads = vec![ReviewThread {
            id: "T_1".into(),
            path: "a.rs".into(),
            side: Side::Right,
            line: Some(1),
            start_line: None,
            start_side: None,
            original_line: Some(1),
            resolved: false,
            outdated: false,
            file: false,
            comments: Vec::new(),
        }];
        let read = pull.clone();
        let mut elsewhere = waiting(9, Write::Comment { body: "x".into() });
        elsewhere.number = 6;
        let all = [
            waiting(1, on_line(Some(3), true)),
            waiting(2, on_line(None, false)),
            waiting(3, reply("T_1")),
            waiting(4, reply("T_gone")),
            waiting(5, Write::Comment { body: "ok".into() }),
            elsewhere,
        ];
        show(&mut pull, &all, Some("me"));
        let once = pull.clone();
        show(&mut pull, &all, Some("me"));
        assert_eq!(pull, once);

        let ids: Vec<_> = pull.threads.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["T_1", "not-sent-1", "not-sent-2"]);
        assert_eq!(pull.threads[0].comments[0].id, "not-sent-3");
        assert!(pull.threads[1].comments[0].pending);
        assert!(!pull.threads[1].file && pull.threads[2].file);
        // The reply to a thread that is gone is among the comments, with its text.
        assert_eq!(pull.timeline.len(), 2);
        assert_eq!(pull.timeline[0].actor.as_deref(), Some("me"));
        let Event::Comment { id, body, .. } = &pull.timeline[0].event else {
            panic!("a comment");
        };
        assert_eq!((id.as_str(), body.as_str()), ("not-sent-4", "done"));
        assert_eq!(
            reply("T_gone").as_comment(),
            Some(Write::Comment {
                body: "done".into()
            })
        );
        assert_eq!(on_line(None, false).as_comment(), None);

        strip(&mut pull);
        assert_eq!(pull, read);
    }

    #[test]
    fn what_waits_is_by_who_wrote_it() {
        let mut hers = waiting(1, Write::Comment { body: "ok".into() });
        hers.by = Some("ann".into());
        assert_eq!(hers.of_another("me"), Some("ann"));
        assert_eq!(hers.of_another("Ann"), None);
        // One kept by a version that did not say by whom goes to who is signed in.
        assert_eq!(waiting(2, viewed("a.rs")).of_another("me"), None);
        let mut pull = PullRequest::unread(repository(), 5);
        show(&mut pull, &[hers], Some("me"));
        assert_eq!(pull.timeline[0].actor.as_deref(), Some("ann"));
    }

    #[test]
    fn a_comment_for_the_review_joins_the_pending_one_or_starts_one() {
        for (pending, queries) in [
            (
                json!([{"id": "R_1"}]),
                ["reviews(", "addPullRequestReviewThread("].to_vec(),
            ),
            (
                json!([]),
                [
                    "reviews(",
                    "addPullRequestReview(",
                    "addPullRequestReviewThread(",
                ]
                .to_vec(),
            ),
        ] {
            let sent = Arc::new(Mutex::new(Vec::new()));
            let record = sent.clone();
            let mut client = Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap().to_owned();
                record.lock().unwrap().push(body);
                Ok(if query.contains("reviews(") {
                    json!({"data": {"node": {"reviews": {"nodes": pending}}}})
                } else if query.contains("addPullRequestReview(") {
                    json!({"data": {"addPullRequestReview": {"pullRequestReview": {"id": "R_1"}}}})
                } else {
                    return Err("could not reach GitHub: no route".into());
                })
            }));
            let error = waiting(1, on_line(Some(3), true))
                .send(&mut client)
                .unwrap_err();
            assert!(crate::github::unreached(&error), "{error}");
            let sent = sent.lock().unwrap();
            assert_eq!(sent.len(), queries.len());
            for (body, query) in sent.iter().zip(queries) {
                assert!(body["query"].as_str().unwrap().contains(query), "{query}");
            }
            assert_eq!(sent.last().unwrap()["variables"]["review"], "R_1");
            if sent.len() == 3 {
                assert_eq!(sent[1]["variables"]["commit"], "abc", "what was read");
            }
        }
    }

    #[test]
    fn a_mark_is_of_the_version_that_was_read() {
        for (now, marked) in [("1", true), ("2", false)] {
            let sent = Arc::new(Mutex::new(0));
            let count = sent.clone();
            let mut client = Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap();
                if query.starts_with("mutation") {
                    *count.lock().unwrap() += 1;
                    return Ok(json!({"data": {}}));
                }
                assert_eq!(body["variables"]["was"], "abc");
                Ok(json!({"data": {"node": {
                    "commits": {"nodes": [{"commit": {"oid": "def", "file": {"oid": now}}}]},
                    "repository": {"was": {"oid": "abc", "file": {"oid": "1"}}}}}}))
            }));
            let answer = waiting(1, viewed("a.rs")).send(&mut client);
            let expected = match marked {
                true => Ok(Written::Viewed),
                false => Err(CHANGED_SINCE.to_owned()),
            };
            assert_eq!(answer, expected);
            assert_eq!(*sent.lock().unwrap(), usize::from(marked));
        }

        let mut pull = PullRequest::unread(repository(), 5);
        pull.files = vec![crate::github::PullFile {
            path: "a.rs".into(),
            additions: 1,
            deletions: 1,
            viewed: Viewed::Dismissed,
        }];
        let all = [waiting(1, viewed("a.rs"))];
        pull.head_oid = "def".into();
        show(&mut pull, &all, None);
        assert_eq!(pull.files[0].viewed, Viewed::Dismissed, "another version");
        pull.head_oid = "abc".into();
        show(&mut pull, &all, None);
        assert_eq!(pull.files[0].viewed, Viewed::Viewed);
    }

    #[test]
    fn a_comment_whose_answer_was_lost_is_looked_for_before_it_is_sent_again() {
        let comment = |body: &str, at: &str, mine: bool| json!({"id": "C_1", "body": body, "createdAt": at, "viewerDidAuthor": mine});
        let ours = comment("done\r\n", "2026-12-21T23:59:00Z", true);
        let others = [
            comment("done", "2026-12-22T00:01:00Z", false),
            comment("done", "2026-12-20T00:00:00Z", true),
            comment("also", "2026-12-22T00:01:00Z", true),
        ];
        let listed = |nodes: Vec<Value>| json!({"comments": {"nodes": nodes}});
        let thread = |path: &str, line: u64, first: &Value| json!({"path": path, "originalLine": line, "comments": {"nodes": [first]}});
        let mut on_line = on_line(Some(3), false);
        *on_line.body_mut().unwrap() = "done".into();
        let whole = Write::Comment {
            body: "done".into(),
        };
        for (write, node, there) in [
            (reply("T_1"), listed(vec![ours.clone()]), true),
            (reply("T_1"), listed(others.to_vec()), false),
            (whole.clone(), listed(vec![ours.clone()]), true),
            (whole, listed(Vec::new()), false),
            (
                on_line.clone(),
                json!({"reviewThreads": {"nodes": [thread("a.rs", 3, &ours)]}}),
                true,
            ),
            (
                on_line,
                json!({"reviewThreads": {"nodes": [thread("b.rs", 3, &ours),
                    thread("a.rs", 4, &ours)]}}),
                false,
            ),
        ] {
            let mut client = Client::new(Box::new(move |body: Value| {
                match body["query"].as_str().unwrap().starts_with("mutation") {
                    true => Err("sent again".into()),
                    false => Ok(json!({"data": {"node": node}})),
                }
            }));
            let mut waiting = waiting(1, write);
            waiting.unanswered = true;
            let expected = match there {
                true => Ok(Written::Before("C_1".into())),
                false => Err("sent again".into()),
            };
            assert_eq!(waiting.send(&mut client), expected);
        }
    }

    #[test]
    fn a_comment_sent_now_is_looked_for_when_its_answer_was_lost() {
        const LOST: &str = "GitHub answered 502 Bad Gateway: oops";
        let write = Write::Comment { body: "ok".into() };
        let ours = json!([{"id": "C_1", "body": "ok", "createdAt": "2100-01-01T00:00:00Z",
            "viewerDidAuthor": true}]);
        let has =
            |comments: Value| Ok(json!({"data": {"node": {"comments": {"nodes": comments}}}}));
        for (sent, answer, made) in [
            (Err(LOST), has(ours.clone()), Ok(None)),
            (Err(LOST), has(json!([])), Err(LOST)),
            (Err(LOST), Err("no route".to_owned()), Err(LOST)),
            (Err("it is locked"), has(ours.clone()), Err("it is locked")),
            (Ok(5), has(ours), Ok(Some(5))),
        ] {
            let mut client = Client::new(Box::new(move |_| answer.clone()));
            let sending = Sending::new(write.clone(), "PR_5");
            let result = sending.made(sent.map_err(str::to_owned), &mut client);
            assert_eq!(result, made.map_err(str::to_owned));
        }
        let said = format!("it may be there, look before you send it again: {LOST}");
        assert_eq!(lost("it may be there", LOST), Some(said));
        assert_eq!(lost("it may be there", "it is locked"), None);
    }

    #[test]
    fn what_waits_is_said_in_words() {
        let comment = waiting(1, reply("T"));
        let mark = waiting(2, viewed("a.rs"));
        assert_eq!(said([&comment]), "1 comment");
        assert_eq!(said([&mark, &mark]), "2 viewed marks");
        assert_eq!(
            said([&comment, &comment, &mark]),
            "2 comments and 1 viewed mark"
        );
    }
}
