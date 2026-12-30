//! What is said on GitHub of a commit itself, apart from any pull request (REVIEW-18).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Client, Hiding, Repository, RestMethod, about::hiding, page_nodes};
use crate::git::Repo;

/// A comment on a commit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommitComment {
    pub author: Option<String>,
    /// When it was written, as GitHub says it.
    pub at: String,
    pub body: String,
    pub url: String,
    /// The file it is on; `None` when it is on the whole commit.
    pub path: Option<PathBuf>,
    /// How many lines below the first header of the file's patch it is.
    pub position: Option<usize>,
    pub hiding: Hiding,
}

/// The last comments on a commit, and how many it has.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommitComments {
    pub comments: Vec<CommitComment>,
    pub total: u64,
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

impl Client {
    /// The last 100 comments on commit `sha` (its whole hash) of `repository`, the oldest first.
    pub fn commit_comments(
        &mut self,
        repository: &Repository,
        sha: &str,
    ) -> Result<CommitComments, String> {
        self.owns(repository)?;
        let query = "query($owner: String!, $name: String!, $sha: String!) { \
             repository(owner: $owner, name: $name) { object(expression: $sha) { ... on Commit { \
             comments(last: 100) { totalCount nodes { url createdAt body path position \
             author { login } isMinimized minimizedReason viewerCanMinimize } } } } } }";
        let data = self.graphql(
            query,
            json!({ "owner": repository.owner, "name": repository.name, "sha": sha }),
        )?;
        let commit = &data["repository"]["object"];
        if commit.is_null() {
            let short = sha.get(..7).unwrap_or(sha);
            return Err(format!("{repository} has no commit {short} on GitHub"));
        }
        let nodes = page_nodes(&commit["comments"]);
        let comments = nodes.iter().map(|node| {
            let position = node["position"].as_u64();
            CommitComment {
                author: node["author"]["login"].as_str().map(str::to_owned),
                at: text(&node["createdAt"]),
                body: text(&node["body"]),
                url: text(&node["url"]),
                path: node["path"].as_str().map(PathBuf::from),
                position: position.and_then(|at| usize::try_from(at).ok()),
                hiding: hiding(node),
            }
        });
        let comments: Vec<_> = comments.collect();
        let total = commit["comments"]["totalCount"].as_u64();
        Ok(CommitComments {
            total: total.unwrap_or(comments.len() as u64),
            comments,
        })
    }

    /// Comments `body` on commit `sha` (its whole hash) of `repository`.
    pub fn comment_on_commit(
        &mut self,
        repository: &Repository,
        sha: &str,
        body: &str,
    ) -> Result<CommitComment, String> {
        self.owns(repository)?;
        let path = format!(
            "/repos/{}/{}/commits/{sha}/comments",
            repository.owner, repository.name
        );
        let answer = self.rest(RestMethod::Post(Some(json!({ "body": body }))), &path)?;
        let made: Value = serde_json::from_slice(&answer)
            .map_err(|e| format!("GitHub's answer to the comment could not be read: {e}"))?;
        Ok(CommitComment {
            author: made["user"]["login"].as_str().map(str::to_owned),
            at: text(&made["created_at"]),
            body: body.to_owned(),
            url: text(&made["html_url"]),
            ..CommitComment::default()
        })
    }
}

/// The line of the new version that is `position` lines below the first header of `patch`, or
/// for one that was removed the line after it.
fn line_at(patch: &str, position: usize) -> Option<usize> {
    let start = patch.lines().position(|line| line.starts_with("@@"))?;
    let mut next = 0;
    for (i, line) in patch.lines().skip(start).enumerate() {
        let here = match line.as_bytes().first() {
            Some(b'@') => {
                let new = line.split_whitespace().find(|part| part.starts_with('+'))?;
                next = new[1..].split(',').next()?.parse().ok()?;
                None
            }
            Some(b'+' | b' ') => {
                next += 1;
                Some(next - 1)
            }
            Some(b'-') => Some(next),
            _ => None,
        };
        if i == position {
            return here;
        }
    }
    None
}

impl Repo {
    /// The line of `path` in commit `rev` that a comment at `position` of its patch is on
    /// ([`CommitComment::position`]).
    pub fn line_of_comment(&self, rev: &str, path: &Path, position: usize) -> Option<usize> {
        let path = path.to_str()?;
        // GitHub's patches have three lines around each change, whatever git is configured to.
        let patch = self.git(&[
            "show",
            "--format=",
            "--first-parent",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--unified=3",
            "--inter-hunk-context=0",
            "--end-of-options",
            rev,
            "--",
            &format!(":(literal){path}"),
        ]);
        line_at(&String::from_utf8_lossy(&patch.ok()?), position)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[test]
    fn the_comments_of_a_commit_are_read() {
        let nodes = json!([
            {"url": "u1", "createdAt": "2026-12-01T00:00:00Z", "body": "why?",
             "author": {"login": "ann"}, "path": null, "position": null},
            {"url": "u2", "createdAt": "2026-12-02T00:00:00Z", "body": "here", "author": null,
             "path": "src/a.rs", "position": 4, "isMinimized": true, "minimizedReason": "spam"}]);
        let answers = Mutex::new(vec![
            json!({"repository": {"object": null}}),
            json!({"repository": {"object": {"comments": {"totalCount": 120, "nodes": nodes}}}}),
        ]);
        let mut client = Client::new(Box::new(move |_| {
            Ok(json!({ "data": answers.lock().unwrap().pop() }))
        }));
        let repository = Repository::new("o", "n");
        let read = client.commit_comments(&repository, "abc").unwrap();
        assert_eq!((read.total, read.comments.len()), (120, 2));
        let [whole, line] = &read.comments[..] else {
            panic!()
        };
        assert_eq!((whole.author.as_deref(), &whole.path), (Some("ann"), &None));
        assert_eq!(line.path.as_deref(), Some(Path::new("src/a.rs")));
        assert_eq!((&line.author, line.position), (&None, Some(4)));
        assert_eq!(line.hiding.hidden.as_deref(), Some("spam"));
        let none = client
            .commit_comments(&repository, "0123456789")
            .unwrap_err();
        assert_eq!(none, "o/n has no commit 0123456 on GitHub");
    }

    #[test]
    fn a_commit_is_commented_on() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let seen = sent.clone();
        let client = Client::new(Box::new(|_| Err("no GraphQL".into())));
        let mut client = client.with_rest(Box::new(move |method, path| {
            seen.lock().unwrap().push((method, path.to_owned()));
            let made = json!({"user": {"login": "me"}, "created_at": "2026-12-03T00:00:00Z",
                "html_url": "u3", "body": "why?"});
            Ok(made.to_string().into_bytes())
        }));
        let repository = Repository::new("o", "n");
        let made = client.comment_on_commit(&repository, "abc", "why?");
        let made = made.unwrap();
        assert_eq!((made.author.as_deref(), &*made.url), (Some("me"), "u3"));
        let post = RestMethod::Post(Some(json!({"body": "why?"})));
        let path = "/repos/o/n/commits/abc/comments".to_owned();
        assert_eq!(*sent.lock().unwrap(), [(post, path)]);
    }

    #[test]
    fn a_position_in_a_patch_is_a_line() {
        let patch = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,3 +1,3 @@ fn a\n one\n-two\n+2\n three\n\
                     @@ -20,2 +20,2 @@\n-x\n+y\n z\n\\ No newline at end of file\n";
        let at = |position| line_at(patch, position);
        assert_eq!(
            [at(1), at(2), at(3), at(4)],
            [Some(1), Some(2), Some(2), Some(3)]
        );
        assert_eq!(
            [at(0), at(5), at(6), at(7), at(8)],
            [None, None, Some(20), Some(20), Some(21)]
        );
        assert_eq!((at(9), at(40), line_at("", 1)), (None, None, None));
    }
}
