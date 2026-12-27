//! The viewer's notifications on GitHub, of every repository.

use serde_json::{Value, json};

use super::{Client, Repository, RestMethod};

/// How many notifications are read (the most GitHub gives at a time).
const READ: usize = 50;

/// What is said in place of GitHub's refusal of a token that cannot read notifications.
const REFUSED: &str = "GitHub gives notifications only to gh's token or a classic one with the \
                       notifications scope, not to a GitHub App's or a fine-grained one";

/// What a notification is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subject {
    Pull,
    Issue,
    Commit,
    Release,
    /// GitHub Actions runs.
    Runs,
    Discussion,
    /// An alert of a repository's security page.
    Alert,
    Other,
}

/// An unread notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// The id of its thread, which [`Client::read_notice`] takes.
    pub id: String,
    pub repository: Repository,
    pub subject: Subject,
    /// The pull request's or issue's.
    pub number: Option<u64>,
    pub title: String,
    /// Why the viewer has it, in a few words.
    pub reason: String,
    pub updated_at: String,
    /// The page it leads to.
    pub url: String,
    /// `open`, `closed`, or `merged`, of a pull request or an issue; empty when it could not be
    /// read.
    pub state: String,
    /// As [`super::Issue::state_reason`].
    pub state_reason: Option<String>,
    pub draft: bool,
}

impl Client {
    /// The viewer's unread notifications, the latest first, up to [`READ`] of them, and whether
    /// GitHub has more.
    pub fn notices(&mut self) -> Result<(Vec<Notice>, bool), String> {
        let path = format!("/notifications?per_page={READ}");
        let answer = self.rest(RestMethod::Get, &path).map_err(refused)?;
        let rows: Vec<Value> = serde_json::from_slice(&answer)
            .map_err(|e| format!("GitHub's answer was not read: {e}"))?;
        let mut notices: Vec<Notice> = (rows.iter())
            .filter_map(|row| notice(row, &self.host))
            .collect();
        self.read_states(&mut notices);
        Ok((notices, rows.len() == READ))
    }

    /// Marks the notification `id` read.
    pub fn read_notice(&mut self, id: &str) -> Result<(), String> {
        self.rest(RestMethod::Patch, &thread(id)?)
            .map_err(refused)?;
        Ok(())
    }

    /// Takes the notification `id` out of the inbox.
    pub fn finish_notice(&mut self, id: &str) -> Result<(), String> {
        self.rest(RestMethod::Delete, &thread(id)?)
            .map_err(refused)?;
        Ok(())
    }

    /// Reads how the pull requests and issues among `notices` stand, all at once. They are listed
    /// without it when it cannot be read.
    fn read_states(&mut self, notices: &mut [Notice]) {
        let mut names = Vec::new();
        let mut query = String::new();
        for (i, notice) in notices.iter().enumerate() {
            let Some(number) = notice.number else {
                continue;
            };
            let (owner, name) = (&notice.repository.owner, &notice.repository.name);
            query.push_str(&format!(
                " n{i}: repository(owner: {}, name: {}) {{ it: issueOrPullRequest(number: {number}) \
                 {{ ... on PullRequest {{ state isDraft }} ... on Issue {{ state stateReason }} }} }}",
                json!(owner),
                json!(name)
            ));
            names.push(format!("n{i}"));
        }
        if names.is_empty() {
            return;
        }
        let skipped: Vec<&str> = names.iter().map(String::as_str).collect();
        let query = format!("{{{query} }}");
        let Ok(data) = self.graphql_skipping(&query, json!({}), &skipped) else {
            return;
        };
        for (i, notice) in notices.iter_mut().enumerate() {
            let it = &data[format!("n{i}")]["it"];
            notice.state = it["state"].as_str().unwrap_or("").to_ascii_lowercase();
            notice.state_reason = super::timeline::closed_as(&it["stateReason"]);
            notice.draft = it["isDraft"].as_bool() == Some(true);
        }
    }
}

/// The path of the thread `id`, which is a number.
fn thread(id: &str) -> Result<String, String> {
    match !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
        true => Ok(format!("/notifications/threads/{id}")),
        false => Err(format!("not a notification: {id}")),
    }
}

fn refused(error: String) -> String {
    let refused = super::refuses_app(&error) || error.contains("not accessible by");
    match refused || error.contains("scope") {
        true => REFUSED.into(),
        false => error,
    }
}

/// The notification `row` of GitHub's answer.
fn notice(row: &Value, host: &str) -> Option<Notice> {
    let repository = Repository {
        host: host.to_owned(),
        owner: row["repository"]["owner"]["login"].as_str()?.to_owned(),
        name: row["repository"]["name"].as_str()?.to_owned(),
    };
    let about = &row["subject"];
    // `https://api.github.com/repos/o/n/pulls/7`, `.../commits/SHA`.
    let which = (about["url"].as_str()).and_then(|url| url.rsplit('/').next());
    let number = which.and_then(|which| which.parse::<u64>().ok());
    let at = repository.url();
    let (subject, url) = match (about["type"].as_str()?, number, which) {
        ("PullRequest", Some(number), _) => (Subject::Pull, format!("{at}/pull/{number}")),
        ("Issue", Some(number), _) => (Subject::Issue, format!("{at}/issues/{number}")),
        ("Commit", _, Some(sha)) => (Subject::Commit, format!("{at}/commit/{sha}")),
        ("Release", ..) => (Subject::Release, format!("{at}/releases")),
        ("CheckSuite" | "WorkflowRun", ..) => (Subject::Runs, format!("{at}/actions")),
        ("Discussion", ..) => (Subject::Discussion, format!("{at}/discussions")),
        ("RepositoryInvitation", ..) => (Subject::Other, format!("{at}/invitations")),
        (kind, ..) if kind.contains("Dependabot") || kind.contains("Vulnerability") => {
            (Subject::Alert, format!("{at}/security/dependabot"))
        }
        _ => (Subject::Other, at),
    };
    // Who is asked for a review starts at its beginning.
    let last = match (subject, row["reason"].as_str()) {
        (_, Some("review_requested")) => None,
        (Subject::Pull | Subject::Issue, _) => about["latest_comment_url"].as_str(),
        _ => None,
    };
    let comment = last.and_then(comment_of).unwrap_or_default();
    let url = format!("{url}{comment}");
    Some(Notice {
        id: row["id"].as_str()?.to_owned(),
        number: number.filter(|_| matches!(subject, Subject::Pull | Subject::Issue)),
        repository,
        subject,
        title: about["title"].as_str().unwrap_or_default().to_owned(),
        reason: reason(row["reason"].as_str().unwrap_or_default()),
        updated_at: row["updated_at"].as_str().unwrap_or_default().to_owned(),
        url,
        state: String::new(),
        state_reason: None,
        draft: false,
    })
}

/// The place in its page of the comment at `url` of the REST API
/// (`.../issues/comments/1`). `None` for another address, as that of an issue without comments.
fn comment_of(url: &str) -> Option<String> {
    let (rest, id) = url.rsplit_once('/')?;
    let id: u64 = id.parse().ok()?;
    match rest {
        _ if rest.ends_with("/issues/comments") => Some(format!("#issuecomment-{id}")),
        _ if rest.ends_with("/pulls/comments") => Some(format!("#discussion_r{id}")),
        _ => None,
    }
}

/// GitHub's name of a reason, in words.
fn reason(name: &str) -> String {
    match name {
        "approval_requested" => "waits for your approval",
        "assign" => "assigned to you",
        "author" => "yours",
        "ci_activity" => "Actions",
        "comment" => "you commented",
        "invitation" => "invited you",
        "manual" | "subscribed" => "subscribed",
        "mention" => "mentions you",
        "review_requested" => "asks for your review",
        "security_alert" => "security alert",
        "state_change" => "you opened or closed it",
        "team_mention" => "mentions your team",
        other => return other.replace('_', " "),
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    fn row(id: &str, kind: &str, url: Value) -> Value {
        json!({"id": id, "reason": "review_requested", "updated_at": "t", "unread": true,
            "subject": {"title": "Fix", "type": kind, "url": url},
            "repository": {"name": "n", "owner": {"login": "o"}}})
    }

    fn api(rest: &str) -> Value {
        json!(format!("https://api.github.com/repos/o/n/{rest}"))
    }

    type Sent = Arc<Mutex<Vec<(RestMethod, String)>>>;

    /// A client whose REST API answers `answer`, and what it is asked.
    fn client(answer: Result<Value, String>, states: Value) -> (Client, Sent) {
        let sent = Sent::default();
        let record = sent.clone();
        let client = Client::new(Box::new(move |_| Ok(states.clone()))).with_rest(Box::new(
            move |method, path| {
                record.lock().unwrap().push((method, path.to_owned()));
                answer.clone().map(|answer| answer.to_string().into_bytes())
            },
        ));
        (client, sent)
    }

    #[test]
    fn notifications_say_what_they_are_about_and_how_it_stands() {
        let rows = json!([
            row("1", "PullRequest", api("pulls/7")),
            row("2", "Issue", api("issues/8")),
            row("3", "Commit", api("commits/abc")),
            row("4", "Release", api("releases/5")),
            row("5", "CheckSuite", Value::Null),
            row("6", "RepositoryDependabotAlertsThread", Value::Null),
            row("7", "Issue", Value::Null),
        ]);
        let states = json!({"data": {
            "n0": {"it": {"state": "MERGED", "isDraft": false}}, "n1": null},
            "errors": [{"path": ["n1"], "message": "not found"}]});
        let (mut client, sent) = client(Ok(rows), states);
        let (notices, more) = client.notices().unwrap();
        assert!(!more);
        let told: Vec<_> = (notices.iter())
            .map(|n| (n.subject, n.number, n.url.as_str(), n.state.as_str()))
            .collect();
        let at = "https://github.com/o/n";
        let page = |rest: &str| format!("{at}{rest}");
        assert_eq!(
            told,
            [
                (Subject::Pull, Some(7), &*page("/pull/7"), "merged"),
                (Subject::Issue, Some(8), &*page("/issues/8"), ""),
                (Subject::Commit, None, &*page("/commit/abc"), ""),
                (Subject::Release, None, &*page("/releases"), ""),
                (Subject::Runs, None, &*page("/actions"), ""),
                (Subject::Alert, None, &*page("/security/dependabot"), ""),
                (Subject::Other, None, at, ""),
            ]
        );
        assert_eq!(notices[0].reason, "asks for your review");
        let path = "/notifications?per_page=50".to_owned();
        assert_eq!(*sent.lock().unwrap(), [(RestMethod::Get, path)]);
    }

    #[test]
    fn one_leads_to_its_latest_comment() {
        let url = |kind: &str, on: &str, last: Value, reason: &str| {
            let mut row = row("1", kind, api(on));
            row["subject"]["latest_comment_url"] = last;
            row["reason"] = json!(reason);
            notice(&row, "github.com").unwrap().url
        };
        let at = |rest: &str| format!("https://github.com/o/n{rest}");
        let comment = || api("issues/comments/5");
        for (kind, on, last, reason, to) in [
            (
                "PullRequest",
                "pulls/7",
                comment(),
                "author",
                "/pull/7#issuecomment-5",
            ),
            (
                "Issue",
                "issues/8",
                comment(),
                "mention",
                "/issues/8#issuecomment-5",
            ),
            (
                "PullRequest",
                "pulls/7",
                api("pulls/comments/6"),
                "comment",
                "/pull/7#discussion_r6",
            ),
            (
                "PullRequest",
                "pulls/7",
                comment(),
                "review_requested",
                "/pull/7",
            ),
            ("Issue", "issues/8", api("issues/8"), "mention", "/issues/8"),
            (
                "Release",
                "releases/5",
                api("releases/5"),
                "subscribed",
                "/releases",
            ),
        ] {
            assert_eq!(url(kind, on, last, reason), at(to));
        }
    }

    #[test]
    fn one_is_read_or_taken_out() {
        let (mut client, sent) = client(Ok(Value::Null), Value::Null);
        client.read_notice("12").unwrap();
        client.finish_notice("12").unwrap();
        assert!(client.read_notice("12/subscription").is_err());
        let path = "/notifications/threads/12".to_owned();
        assert_eq!(
            *sent.lock().unwrap(),
            [
                (RestMethod::Patch, path.clone()),
                (RestMethod::Delete, path)
            ]
        );
    }

    #[test]
    fn a_token_that_may_not_read_them_is_told_what_may() {
        let said = |error: &str| {
            let (mut client, _) = client(Err(error.into()), Value::Null);
            client.notices().unwrap_err()
        };
        let app = "403 Forbidden: Resource not accessible by integration";
        assert_eq!(said(app), REFUSED);
        assert_eq!(said(&super::super::explained(app, "github.com")), REFUSED);
        assert_eq!(said("no connection"), "no connection");
    }
}
