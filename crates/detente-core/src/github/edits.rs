//! A title, a description, or a comment written again, over the text the edit was made to and no
//! other: GitHub takes whatever text comes last, someone else's edit made meanwhile or not
//! (REVIEW-5).

use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Client, CommentKind};
use crate::merge::Merge;

/// The title and text of a pull request or an issue, or the text of a comment, whose title is
/// empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Texts {
    pub title: String,
    pub body: String,
}

impl Texts {
    pub fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Texts {
            title: title.into(),
            body: body.into(),
        }
    }
}

/// What texts are of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edited {
    Pull,
    Issue,
    Comment(CommentKind),
}

/// What became of an edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    /// GitHub has it.
    Done,
    /// Nothing was sent: what it changes was changed on GitHub too, to this.
    Meanwhile(Texts),
}

/// Whether `a` and `b` are the same text but for blanks around it and how their lines end, which
/// GitHub's page writes as `\r\n`.
pub fn same_text(a: &str, b: &str) -> bool {
    (a.trim().lines()).eq(b.trim().lines())
}

/// Descriptions are written one at a time: each write is of the whole text, and would undo what
/// another wrote since it was read.
pub(super) static ONE: Mutex<()> = Mutex::new(());

const YOURS: &str = "yours";
const ON_GITHUB: &str = "on GitHub";

/// `mine`, an edit of `from`, with what `now` changed of `from` in it too, and whether both
/// changed the same words: both are in the text then, between marks ([`has_marks`]).
pub fn join(from: &str, mine: &str, now: &str) -> (String, bool) {
    let lines = |text: &str| {
        (text.trim().lines())
            .flat_map(|line| [line, "\n"])
            .collect::<String>()
    };
    let merge = Merge::lines(&lines(from), &lines(mine), &lines(now)).magic_wand();
    let overlaps = merge.conflicts().next().is_some();
    let text = merge.text_with_markers(YOURS, ON_GITHUB);
    (text.trim_end().to_owned(), overlaps)
}

/// Whether `text` still has the marks [`join`] puts around what two edits changed differently.
pub fn has_marks(text: &str) -> bool {
    let marks = [format!("<<<<<<< {YOURS}"), format!(">>>>>>> {ON_GITHUB}")];
    text.lines().any(|line| marks.iter().any(|m| line == m))
}

impl Client {
    /// Writes what `written` changed of `from` to the pull request, issue, or comment with node id
    /// `id`, unless that was changed there since `from` was read.
    pub fn save_texts(
        &mut self,
        of: Edited,
        id: &str,
        from: &Texts,
        written: &Texts,
    ) -> Result<Saved, String> {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let now = self.texts(id)?;
        let to_send = |from: &str, written: &str, now: &str| {
            let changed = !same_text(written, from) && !same_text(written, now);
            match changed && !same_text(now, from) {
                true => Err(()),
                false => Ok(changed.then(|| written.to_owned())),
            }
        };
        let title = to_send(&from.title, &written.title, &now.title);
        let body = to_send(&from.body, &written.body, &now.body);
        let (Ok(title), Ok(body)) = (title, body) else {
            return Ok(Saved::Meanwhile(now));
        };
        let (title, body) = (title.as_deref(), body.as_deref());
        match (of, body) {
            _ if title.is_none() && body.is_none() => {}
            (Edited::Pull, _) => self.update_pull(id, title, body, None)?,
            (Edited::Issue, _) => self.update_issue(id, title, body)?,
            (Edited::Comment(kind), body) => {
                self.edit_comment(kind, id, body.unwrap_or_default())?;
            }
        }
        Ok(Saved::Done)
    }

    /// Whether each review comment of `said`, by its node id, still says the text beside it: one
    /// edited or deleted since it was read does not.
    pub fn still_say(&mut self, said: &[(String, String)]) -> Result<bool, String> {
        let query = "query($ids: [ID!]!) { nodes(ids: $ids) { \
             ... on PullRequestReviewComment { id body } } }";
        let ids: Vec<&str> = said.iter().map(|(id, _)| id.as_str()).collect();
        let gone = |error: &serde_json::Value| error["type"] == "NOT_FOUND";
        let read = self.graphql_where(query, json!({ "ids": ids }), gone)?;
        let now = read["nodes"].as_array().map_or(&[][..], Vec::as_slice);
        Ok(said.iter().all(|(id, was)| {
            let node = now.iter().find(|node| node["id"] == *id);
            let body = node.and_then(|node| node["body"].as_str());
            body.is_some_and(|body| same_text(body, was))
        }))
    }

    /// The texts of the pull request, issue, or comment with node id `id` as they are now.
    fn texts(&mut self, id: &str) -> Result<Texts, String> {
        let query = "query($id: ID!) { node(id: $id) { \
             ... on PullRequest { title body } ... on Issue { title body } \
             ... on PullRequestReviewComment { body } ... on IssueComment { body } \
             ... on PullRequestReview { body } } }";
        let gone = |error: &serde_json::Value| error["type"] == "NOT_FOUND";
        let read = self.graphql_where(query, json!({ "id": id }), gone)?;
        let node = &read["node"];
        let body = node["body"].as_str().ok_or("it was deleted on GitHub")?;
        let title = node["title"].as_str().unwrap_or_default();
        Ok(Texts::new(title, body))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::Value;

    use super::*;

    /// Saves `written` over `from`, with GitHub having `now` or answering with `now` as it is.
    /// Returns what came of it and what was sent.
    fn save(
        of: Edited,
        from: &Texts,
        written: &Texts,
        now: Value,
    ) -> (Result<Saved, String>, Vec<Value>) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let log = sent.clone();
        let mut client = Client::new(Box::new(move |body: Value| {
            if body["query"].as_str().unwrap().starts_with("query") {
                assert_eq!(body["variables"], json!({"id": "N1"}));
                return Ok(match now.is_object() && now.get("errors").is_some() {
                    true => now.clone(),
                    false => json!({"data": {"node": now}}),
                });
            }
            log.lock().unwrap().push(body["variables"].clone());
            Ok(json!({"data": {}}))
        }));
        let saved = client.save_texts(of, "N1", from, written);
        let sent = sent.lock().unwrap().clone();
        (saved, sent)
    }

    #[test]
    fn comments_edited_or_deleted_since_no_longer_say_what_they_did() {
        let said = [("A", "one\ntwo"), ("B", "b")].map(|(id, body)| (id.into(), body.into()));
        let still = |nodes: Value, errors: Value| {
            let mut client = Client::new(Box::new(move |body: Value| {
                assert_eq!(body["variables"], json!({"ids": ["A", "B"]}));
                let mut answer = json!({"data": {"nodes": nodes}});
                if !errors.is_null() {
                    answer["errors"] = errors.clone();
                }
                Ok(answer)
            }));
            client.still_say(&said)
        };
        let of = |a: &str, b: &str| json!([{"id": "A", "body": a}, {"id": "B", "body": b}]);
        assert_eq!(still(of("one\r\ntwo\r\n", "b"), Value::Null), Ok(true));
        assert_eq!(still(of("one\ntwo", "c"), Value::Null), Ok(false));
        let gone = json!([{"type": "NOT_FOUND", "path": ["nodes", 1], "message": "no"}]);
        let left = json!([{"id": "A", "body": "one\ntwo"}, null]);
        assert_eq!(still(left, gone), Ok(false));
        let refused = json!([{"message": "no"}]);
        assert!(still(json!([null, null]), refused).is_err());
    }

    #[test]
    fn an_edit_is_written_only_over_the_text_it_was_made_to() {
        let texts = |title: &str, body: &str| Texts::new(title, body);
        let on = |title: &str, body: &str| json!({"title": title, "body": body});
        let from = texts("Fix", "One.\n\nTwo.");
        let pull = |written: &Texts, now: Value| save(Edited::Pull, &from, written, now);
        let done = Ok(Saved::Done);

        // How GitHub's page ends lines is no change.
        let same = on("Fix", "One.\r\n\r\nTwo.\r\n");
        assert_eq!(
            pull(&texts("Mend", "One.\n\n2."), same.clone()),
            (
                done.clone(),
                vec![json!({"pull": "N1", "title": "Mend", "body": "One.\n\n2."})]
            )
        );
        // Only what was changed is written, whatever became of the other.
        let theirs = on("Fix", "Theirs.");
        assert_eq!(
            pull(&texts("Mend", &from.body), theirs.clone()),
            (done.clone(), vec![json!({"pull": "N1", "title": "Mend"})])
        );
        // What both changed is given back, and nothing is written.
        assert_eq!(
            pull(&texts("Mend", "Mine."), theirs.clone()),
            (Ok(Saved::Meanwhile(texts("Fix", "Theirs."))), vec![])
        );
        // An edit that is there already, as after an answer that did not come, is not sent.
        assert_eq!(
            pull(&texts("Fix", "Theirs."), theirs),
            (done.clone(), vec![])
        );
        assert_eq!(pull(&from, same), (done.clone(), vec![]));

        let issue = save(
            Edited::Issue,
            &from,
            &texts("Fix", ""),
            on("Fix", &from.body),
        );
        assert_eq!(
            issue,
            (done.clone(), vec![json!({"issue": "N1", "body": ""})])
        );
        let (from, written) = (texts("", "old"), texts("", "new"));
        let comment = |now: Value| {
            let of = Edited::Comment(CommentKind::Review);
            save(of, &from, &written, now)
        };
        assert_eq!(
            comment(json!({"body": "old"})),
            (done, vec![json!({"id": "N1", "body": "new"})])
        );
        assert_eq!(
            comment(json!({"body": "other"})),
            (Ok(Saved::Meanwhile(texts("", "other"))), vec![])
        );
        // A comment that was deleted.
        let gone = json!({"data": {"node": null}, "errors": [{"type": "NOT_FOUND",
            "path": ["node"], "message": "Could not resolve to a node with the global id of 'N1'"}]});
        assert_eq!(
            comment(gone),
            (Err("it was deleted on GitHub".into()), vec![])
        );
        let refused = json!({"data": {"node": null}, "errors": [{"message": "no"}]});
        assert_eq!(comment(refused), (Err("no".into()), vec![]));
    }

    #[test]
    fn two_edits_are_joined_and_marked_where_they_differ() {
        let from = "Fixes the cart.\r\n\r\n- one\r\n- two\r\n";
        // Apart, in other lines and in other words of one line.
        assert_eq!(
            join(
                from,
                "Fixes the cart.\n\n- one\n- two\n- three",
                "Mends the cart.\r\n\r\n- one\r\n- two"
            ),
            ("Mends the cart.\n\n- one\n- two\n- three".into(), false)
        );
        assert_eq!(
            join(
                "Fixes the old cart",
                "Fixes the old carts",
                "Mends the old cart"
            ),
            ("Mends the old carts".into(), false)
        );
        // One that was not changed here is the other.
        assert_eq!(join(from, from, "All new"), ("All new".into(), false));

        let (both, overlaps) = join("Why: speed", "Why: size", "Why: safety");
        assert!(overlaps);
        assert_eq!(
            both,
            "<<<<<<< yours\nWhy: size\n||||||| base\nWhy: speed\n=======\nWhy: safety\n\
             >>>>>>> on GitHub"
        );
        assert!(has_marks(&both));
        assert!(has_marks("Why: size\n>>>>>>> on GitHub"));
        assert!(!has_marks("Why: size"));
        assert!(
            !has_marks("```\n<<<<<<< HEAD\na\n=======\nb\n>>>>>>> topic\n```"),
            "a conflict that is what the text is about"
        );
    }
}
