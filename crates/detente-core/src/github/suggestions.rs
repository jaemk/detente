//! Suggested changes, committed to a pull request's branch (REVIEW-4).

use serde_json::json;

use super::{Client, apply_suggestion, base64};

/// A commit to be made on GitHub ([`Client::commit_files`]).
#[derive(Debug, Clone, Copy)]
pub struct NewCommit<'a> {
    /// `OWNER/NAME`.
    pub repository: &'a str,
    pub branch: &'a str,
    /// The commit the branch has to be at still.
    pub expected_head: &'a str,
    /// The files it changes and their new text.
    pub files: &'a [(String, String)],
    pub headline: &'a str,
    /// The rest of its message, empty for none.
    pub body: &'a str,
}

/// Lines `start` to `end` (1-based, inclusive) of a file, and those they are to be replaced
/// with, each ending in a line break.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replaced {
    pub start: u64,
    pub end: u64,
    pub with: String,
}

/// `text` with the lines of each of `suggestions` replaced ([`apply_suggestion`]), whose numbers
/// are those `text` has. Refused when two of them are on the same line.
pub fn apply_suggestions(text: &str, suggestions: &[Replaced]) -> Result<String, String> {
    let mut last_first: Vec<&Replaced> = suggestions.iter().collect();
    last_first.sort_by_key(|one| std::cmp::Reverse(one.start));
    let both = (last_first.windows(2)).find(|two| two[1].end >= two[0].start);
    if let Some(both) = both {
        return Err(format!("two suggestions change line {}", both[0].start));
    }
    // From the last on, so that the lines of those left keep their numbers.
    (last_first.into_iter()).try_fold(text.to_owned(), |text, one| {
        apply_suggestion(&text, one.start, one.end, &one.with)
    })
}

impl Client {
    /// Makes `commit` on its branch, when that is still at the head expected. Returns its oid.
    pub fn commit_files(&mut self, commit: &NewCommit<'_>) -> Result<String, String> {
        let query = "mutation($input: CreateCommitOnBranchInput!) { \
             createCommitOnBranch(input: $input) { commit { oid } } }";
        let additions: Vec<_> = (commit.files.iter())
            .map(|(path, text)| json!({ "path": path, "contents": base64(text.as_bytes()) }))
            .collect();
        let mut message = json!({ "headline": commit.headline });
        if !commit.body.is_empty() {
            message["body"] = json!(commit.body);
        }
        let input = json!({
            "branch": {
                "repositoryNameWithOwner": commit.repository,
                "branchName": commit.branch,
            },
            "expectedHeadOid": commit.expected_head,
            "message": message,
            "fileChanges": { "additions": additions },
        });
        let data = self.graphql(query, json!({ "input": input }))?;
        data["createCommitOnBranch"]["commit"]["oid"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| "GitHub sent no commit".to_owned())
    }

    /// The line of a commit's message that says user `login` wrote it too, with the address
    /// GitHub gives them for that. `None` for one GitHub has no user of, as an app.
    pub fn credit(&mut self, login: &str) -> Option<String> {
        let query = "query($login: String!) { user(login: $login) { databaseId login name } }";
        let data = self.graphql(query, json!({ "login": login })).ok()?;
        let user = &data["user"];
        let (id, login) = (user["databaseId"].as_u64()?, user["login"].as_str()?);
        let name = user["name"].as_str().unwrap_or_default();
        // It ends where the address begins, and is on one line.
        let name = name.replace(|c: char| c.is_control() || matches!(c, '<' | '>'), " ");
        let name = match name.trim() {
            "" => login,
            name => name,
        };
        let host = &self.host;
        Some(format!(
            "Co-authored-by: {name} <{id}+{login}@users.noreply.{host}>"
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::Value;

    use super::*;

    /// A client answering `answers` in turn, and what it was sent.
    fn client(answers: Vec<Value>) -> (Client, Arc<Mutex<Vec<Value>>>) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let (seen, answers) = (sent.clone(), Mutex::new(answers.into_iter()));
        let client = Client::new(Box::new(move |body| {
            seen.lock().unwrap().push(body);
            Ok(answers.lock().unwrap().next().unwrap())
        }));
        (client, sent)
    }

    #[test]
    fn suggestions_on_one_file_are_applied_together() {
        let on = |start, end, with: &str| Replaced {
            start,
            end,
            with: with.into(),
        };
        let text = "1\n2\n3\n4\n5\n";
        // The first grows, and the numbers of the others stay those of the file.
        let three = [on(1, 1, "one\nmore\n"), on(5, 5, "five\n"), on(2, 3, "")];
        let changed = apply_suggestions(text, &three).unwrap();
        assert_eq!(changed, "one\nmore\n4\nfive\n");
        for twice in [
            [on(2, 4, "x\n"), on(4, 5, "y\n")],
            [on(3, 3, ""), on(3, 3, "")],
        ] {
            let refused = apply_suggestions(text, &twice).unwrap_err();
            let line = twice[1].start;
            assert_eq!(refused, format!("two suggestions change line {line}"));
        }
        assert!(apply_suggestions(text, &[on(6, 6, "x\n")]).is_err());
    }

    #[test]
    fn files_are_committed_to_the_head_branch() {
        let (mut client, sent) = client(vec![
            json!({"data": {"createCommitOnBranch": {"commit": {"oid": "c1"}}}}),
            json!({"errors": [{"message": "Expected branch to point to \"h0\""}]}),
        ]);
        let files = [
            ("src/a.rs".to_owned(), "foo".to_owned()),
            ("b.rs".to_owned(), String::new()),
        ];
        let mut commit = NewCommit {
            repository: "o/n",
            branch: "fix",
            expected_head: "h0",
            files: &files,
            headline: "Apply suggestions",
            body: "",
        };
        assert_eq!(client.commit_files(&commit).unwrap(), "c1");
        commit.body = "Co-authored-by: Ann <1+ann@users.noreply.github.com>";
        let refused = client.commit_files(&commit).unwrap_err();
        assert!(refused.contains("Expected branch"));
        let sent = sent.lock().unwrap();
        assert_eq!(
            sent[0]["variables"]["input"],
            json!({
                "branch": {"repositoryNameWithOwner": "o/n", "branchName": "fix"},
                "expectedHeadOid": "h0",
                "message": {"headline": "Apply suggestions"},
                "fileChanges": {"additions": [
                    {"path": "src/a.rs", "contents": "Zm9v"}, {"path": "b.rs", "contents": ""}]},
            })
        );
        let message = &sent[1]["variables"]["input"]["message"];
        assert_eq!(message["body"], commit.body);
    }

    #[test]
    fn who_suggested_is_credited_with_githubs_address() {
        let user =
            |name| json!({"data": {"user": {"databaseId": 7, "login": "ann", "name": name}}});
        let (mut client, _) = client(vec![
            user(json!("Ann <x>\nLee")),
            user(json!(null)),
            json!({"data": {"user": null}, "errors": [{"message": "Could not resolve to a User"}]}),
        ]);
        let mut credit = || client.credit("ann");
        let address = "7+ann@users.noreply.github.com";
        let named = format!("Co-authored-by: Ann  x  Lee <{address}>");
        assert_eq!(credit(), Some(named));
        assert_eq!(credit(), Some(format!("Co-authored-by: ann <{address}>")));
        assert_eq!(credit(), None, "an app");
    }
}
