//! The replies the viewer saved on GitHub (REVIEW-5), to fill a comment in from.

use serde_json::json;

use super::{Client, NOT_IN_SCOPE, page_nodes, refuses_app};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedReply {
    pub title: String,
    /// In Markdown.
    pub body: String,
}

impl Client {
    /// The viewer's saved replies, the first 100.
    pub fn saved_replies(&mut self) -> Result<Vec<SavedReply>, String> {
        let query = "query { viewer { savedReplies(first: 100) { nodes { title body } } } }";
        let data = (self.graphql(query, json!({}))).map_err(|error| {
            if error.contains(NOT_IN_SCOPE) {
                let host = &self.host;
                format!(
                    "saved replies take the `read:user` scope, which the token lacks: with the \
                     GitHub CLI, run `gh auth refresh -h {host} -s read:user`"
                )
            } else if refuses_app(&error) {
                "a GitHub App may not read saved replies: they take a token with the \
                 `read:user` scope"
                    .into()
            } else {
                error
            }
        })?;
        let nodes = page_nodes(&data["viewer"]["savedReplies"]);
        let text = |value: &serde_json::Value| value.as_str().map(str::to_owned);
        Ok(nodes
            .iter()
            .filter_map(|node| {
                Some(SavedReply {
                    title: text(&node["title"])?,
                    body: text(&node["body"])?,
                })
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_replies_are_read_or_say_what_they_take() {
        let answering = |answer: serde_json::Value| {
            Client::new(Box::new(move |_| Ok(answer.clone()))).saved_replies()
        };
        let nodes = json!([{"title": "Thanks", "body": "Thank you."}, null]);
        let found = answering(json!({"data": {"viewer": {"savedReplies": {"nodes": nodes}}}}));
        let thanks = SavedReply {
            title: "Thanks".into(),
            body: "Thank you.".into(),
        };
        assert_eq!(found, Ok(vec![thanks]));
        let refused = |message: &str| {
            answering(json!({"data": null, "errors": [{"message": message}]})).unwrap_err()
        };
        let scope = refused(
            "Your token has not been granted the required scopes to execute this query. The \
             'savedReplies' field requires one of the following scopes: ['read:user'].",
        );
        assert!(scope.contains("gh auth refresh -h github.com -s read:user"));
        assert!(refused(super::super::NOT_INSTALLED).contains("a GitHub App may not"));
        assert_eq!(refused("down"), "down");
    }
}
