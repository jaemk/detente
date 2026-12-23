//! A pull request's overview beyond its header (checks, reviewers, labels) and its timeline of
//! events (REVIEW-2).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Hiding, Reaction, about::hiding, text};

/// A label on a pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    /// Its node id, to remove it by.
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// Hex RGB, without `#`.
    pub color: String,
}

/// A user of GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub id: String,
    pub login: String,
}

/// A reviewer of a pull request: requested, or with their latest review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reviewer {
    /// A login, or a team's name.
    pub name: String,
    /// The state of their latest review that approves or asks for changes, else of their latest
    /// (`approved`, `changes_requested`, `commented`, `dismissed`), or `None` while their review
    /// is requested.
    pub state: Option<String>,
    /// A user's node id, to request their review again; `None` for a team.
    #[serde(default)]
    pub user_id: Option<String>,
}

/// A check or commit status on the head commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    /// `success`, `failure`, `pending`, `neutral`, `skipped`, `cancelled`, ...
    pub state: String,
    pub url: Option<String>,
    /// The id of a GitHub Actions job, whose log [`Client::check_log`] reads; `None` for
    /// another service's check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<u64>,
    /// The id of the workflow run the job is of, which [`Client::rerun_failed_jobs`] takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<u64>,
}

/// An event on a pull request's timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineItem {
    /// When it happened (RFC 3339).
    pub at: String,
    /// Who did it: a login, or a commit author's name.
    pub actor: Option<String>,
    #[serde(flatten)]
    pub event: Event,
}

/// What happened on a pull request's timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    Commit {
        oid: String,
        headline: String,
    },
    ForcePushed {
        before: Option<String>,
        after: Option<String>,
    },
    Review {
        id: String,
        /// `approved`, `changes_requested`, `commented`, or `dismissed`.
        state: String,
        body: String,
        url: String,
    },
    Comment {
        id: String,
        body: String,
        url: String,
        /// Whether the viewer may edit it.
        #[serde(default)]
        can_edit: bool,
        /// Whether the viewer may delete it.
        #[serde(default)]
        can_delete: bool,
        #[serde(default)]
        hiding: Hiding,
        #[serde(default)]
        reactions: Vec<Reaction>,
    },
    ReviewRequested {
        reviewer: Option<String>,
    },
    ReviewRequestRemoved {
        reviewer: Option<String>,
    },
    Labeled {
        label: String,
    },
    Unlabeled {
        label: String,
    },
    Closed,
    Reopened,
    Merged {
        commit: Option<String>,
    },
    ReadyForReview,
    ConvertedToDraft,
    Renamed {
        from: String,
        to: String,
    },
    ReviewDismissed {
        message: Option<String>,
    },
}

/// The first 7 characters of commit id `oid`.
fn short(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

/// `timeline` in rows: labels one account added (or removed) one after the other are in one, and
/// so are the reviews it requested.
pub fn rows(timeline: &[TimelineItem]) -> impl Iterator<Item = &[TimelineItem]> {
    timeline.chunk_by(|a, b| {
        a.actor == b.actor
            && matches!(
                (&a.event, &b.event),
                (Event::Labeled { .. }, Event::Labeled { .. })
                    | (Event::Unlabeled { .. }, Event::Unlabeled { .. })
                    | (Event::ReviewRequested { .. }, Event::ReviewRequested { .. })
            )
    })
}

/// The labels `row`, one of [`rows`], added (`true`) or removed, each once; `None` when it is about
/// something else.
pub fn row_labels(row: &[TimelineItem]) -> Option<(bool, Vec<&str>)> {
    let added = matches!(row.first()?.event, Event::Labeled { .. });
    let mut labels = Vec::new();
    for item in row {
        let (Event::Labeled { label } | Event::Unlabeled { label }) = &item.event else {
            return None;
        };
        if !labels.contains(&label.as_str()) {
            labels.push(label);
        }
    }
    Some((added, labels))
}

/// What happened in `row`, one of [`rows`], in a line: as [`TimelineItem::summary`], or "ann
/// requested reviews from bob and cy".
pub fn row_summary(row: &[TimelineItem]) -> String {
    let mut asked: Vec<&str> = Vec::new();
    for item in row {
        if let Event::ReviewRequested { reviewer } = &item.event {
            let name = reviewer.as_deref().unwrap_or("someone");
            if !asked.contains(&name) {
                asked.push(name);
            }
        }
    }
    match (row, &asked[..]) {
        ([first, ..], [names @ .., last]) if !names.is_empty() => {
            let who = first.actor.as_deref().unwrap_or("ghost");
            format!(
                "{who} requested reviews from {} and {last}",
                names.join(", ")
            )
        }
        _ => row.first().map_or_else(String::new, TimelineItem::summary),
    }
}

impl TimelineItem {
    /// What happened, in a line, e.g. "ann requested changes" or "bob force-pushed
    /// 1234567..89abcde". Review and comment bodies are not included.
    pub fn summary(&self) -> String {
        let who = self.actor.as_deref().unwrap_or("ghost");
        let someone = |r: &Option<String>| r.clone().unwrap_or("someone".into());
        let oid = |o: &Option<String>| o.as_deref().map_or("?", short).to_owned();
        match &self.event {
            Event::Commit { oid, headline } => format!("{who} committed {} {headline}", short(oid)),
            Event::ForcePushed { before, after } => {
                format!("{who} force-pushed {}..{}", oid(before), oid(after))
            }
            Event::Review { state, .. } => match state.as_str() {
                "approved" => format!("{who} approved"),
                "changes_requested" => format!("{who} requested changes"),
                "dismissed" => format!("{who} reviewed (dismissed)"),
                _ => format!("{who} reviewed"),
            },
            Event::Comment { .. } => format!("{who} commented"),
            Event::ReviewRequested { reviewer } => {
                format!("{who} requested a review from {}", someone(reviewer))
            }
            Event::ReviewRequestRemoved { reviewer } => {
                format!("{who} removed the review request for {}", someone(reviewer))
            }
            Event::Labeled { label } => format!("{who} added the label {label}"),
            Event::Unlabeled { label } => format!("{who} removed the label {label}"),
            Event::Closed => format!("{who} closed it"),
            Event::Reopened => format!("{who} reopened it"),
            Event::Merged { commit } => format!("{who} merged it as {}", oid(commit)),
            Event::ReadyForReview => format!("{who} marked it ready for review"),
            Event::ConvertedToDraft => format!("{who} converted it to a draft"),
            Event::Renamed { from, to } => format!("{who} renamed it from \"{from}\" to \"{to}\""),
            Event::ReviewDismissed { message } => match message {
                Some(message) if !message.is_empty() => {
                    format!("{who} dismissed a review: {message}")
                }
                _ => format!("{who} dismissed a review"),
            },
        }
    }

    /// The Markdown body of a review or comment, when it has one.
    pub fn body(&self) -> Option<&str> {
        match &self.event {
            Event::Review { body, .. } | Event::Comment { body, .. } if !body.trim().is_empty() => {
                Some(body)
            }
            _ => None,
        }
    }
}

/// The overview fields read with the first page (labels, reviewers, the first page of checks).
pub(super) const OVERVIEW_FIELDS: &str = "
      labels(first: 100) { nodes { id name color } }
      assignees(first: 100) { nodes { id login } }
      reviewRequests(first: 100) { nodes { requestedReviewer { ... on Actor { login } ... on User { id name } ... on Team { name } } } }
      latestReviews(first: 100) { nodes { author { login ... on User { id name } } state } }
      latestOpinionatedReviews(first: 100) { nodes { author { login } state } }
      commits(last: 1) { nodes { commit { oid statusCheckRollup { state contexts(first: 100) {
        pageInfo { hasNextPage endCursor }
        nodes { __typename
          ... on CheckRun { databaseId name conclusion status detailsUrl
            checkSuite { workflowRun { databaseId event workflow { name } } } }
          ... on StatusContext { context state targetUrl } } } } } } }";

/// The fields of a check, a node of a commit's `statusCheckRollup.contexts`.
pub(super) const CHECK_FIELDS: &str = "__typename
          ... on CheckRun { databaseId name conclusion status detailsUrl
            checkSuite { workflowRun { databaseId event workflow { name } } } }
          ... on StatusContext { context state targetUrl }";

/// A page of timeline items, after cursor `$after`.
pub(super) const TIMELINE_FIELDS: &str = "
      timelineItems(first: 100, after: $after, itemTypes: [PULL_REQUEST_COMMIT,
        HEAD_REF_FORCE_PUSHED_EVENT, PULL_REQUEST_REVIEW, ISSUE_COMMENT, REVIEW_REQUESTED_EVENT,
        REVIEW_REQUEST_REMOVED_EVENT, LABELED_EVENT, UNLABELED_EVENT, CLOSED_EVENT,
        REOPENED_EVENT, MERGED_EVENT, READY_FOR_REVIEW_EVENT, CONVERT_TO_DRAFT_EVENT,
        RENAMED_TITLE_EVENT, REVIEW_DISMISSED_EVENT]) {
        pageInfo { hasNextPage endCursor }
        nodes {
          __typename
          ... on PullRequestCommit { commit { oid messageHeadline committedDate
            author { name user { login name } } } }
          ... on HeadRefForcePushedEvent { createdAt actor { login ... on User { name } }
            beforeCommit { oid } afterCommit { oid } }
          ... on PullRequestReview { id submittedAt createdAt author { login ... on User { name } } state body url }
          ... on IssueComment { id createdAt author { login ... on User { name } } body url
            viewerCanUpdate viewerCanDelete isMinimized minimizedReason viewerCanMinimize
            reactionGroups { content viewerHasReacted reactors { totalCount } } }
          ... on ReviewRequestedEvent { createdAt actor { login ... on User { name } }
            requestedReviewer { ... on Actor { login } ... on User { name } ... on Team { name } } }
          ... on ReviewRequestRemovedEvent { createdAt actor { login ... on User { name } }
            requestedReviewer { ... on Actor { login } ... on User { name } ... on Team { name } } }
          ... on LabeledEvent { createdAt actor { login ... on User { name } } label { name } }
          ... on UnlabeledEvent { createdAt actor { login ... on User { name } } label { name } }
          ... on ClosedEvent { createdAt actor { login ... on User { name } } }
          ... on ReopenedEvent { createdAt actor { login ... on User { name } } }
          ... on MergedEvent { createdAt actor { login ... on User { name } } commit { oid } }
          ... on ReadyForReviewEvent { createdAt actor { login ... on User { name } } }
          ... on ConvertToDraftEvent { createdAt actor { login ... on User { name } } }
          ... on RenamedTitleEvent { createdAt actor { login ... on User { name } } previousTitle currentTitle }
          ... on ReviewDismissedEvent { createdAt actor { login ... on User { name } } dismissalMessage }
        }
      }";

fn nodes(value: &Value) -> impl Iterator<Item = &Value> {
    value["nodes"].as_array().into_iter().flatten()
}

fn lower(value: &Value) -> Option<String> {
    value.as_str().map(str::to_lowercase)
}

/// A user as `login (Display Name)`, or the login alone when the name is missing or the same.
pub(super) fn handle(user: &Value) -> Option<String> {
    let login = user["login"].as_str()?;
    match user["name"].as_str().map(str::trim) {
        Some(name) if !name.is_empty() && name != login => Some(format!("{login} ({name})")),
        _ => Some(login.to_owned()),
    }
}

/// The reactions of a comment's `reactionGroups`, leaving out kinds no one has.
pub(super) fn reactions(node: &Value) -> Vec<Reaction> {
    node["reactionGroups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|group| {
            let reaction = Reaction {
                content: lower(&group["content"])?,
                count: group["reactors"]["totalCount"].as_u64().unwrap_or(0),
                viewer: group["viewerHasReacted"].as_bool().unwrap_or(false),
            };
            (reaction.count > 0).then_some(reaction)
        })
        .collect()
}

fn reviewer_name(value: &Value) -> Option<String> {
    handle(value).or(value["name"].as_str().map(str::to_owned))
}

pub(super) fn labels(node: &Value) -> Vec<Label> {
    nodes(&node["labels"])
        .filter_map(|l| {
            Some(Label {
                id: l["id"].as_str().unwrap_or_default().to_owned(),
                name: l["name"].as_str()?.to_owned(),
                color: l["color"].as_str().unwrap_or_default().to_owned(),
            })
        })
        .collect()
}

pub(super) fn people(list: &Value) -> Vec<Person> {
    nodes(list)
        .filter_map(|n| {
            Some(Person {
                id: n["id"].as_str()?.to_owned(),
                login: n["login"].as_str()?.to_owned(),
            })
        })
        .collect()
}

/// Reviewers with a latest review, then those requested. An approval or a request for changes
/// stands when its reviewer only comments after it.
pub(super) fn reviewers(node: &Value) -> Vec<Reviewer> {
    let standing = |author: &Value| {
        nodes(&node["latestOpinionatedReviews"])
            .find(|r| r["author"]["login"] == author["login"])
            .and_then(|r| lower(&r["state"]))
            .filter(|state| state == "approved" || state == "changes_requested")
    };
    let reviewed = nodes(&node["latestReviews"]).filter_map(|r| {
        Some(Reviewer {
            name: handle(&r["author"])?,
            state: standing(&r["author"]).or(lower(&r["state"])),
            user_id: r["author"]["id"].as_str().map(str::to_owned),
        })
    });
    let requested = nodes(&node["reviewRequests"]).filter_map(|r| {
        let reviewer = &r["requestedReviewer"];
        Some(Reviewer {
            name: reviewer_name(reviewer)?,
            state: None,
            // A team has no login.
            user_id: reviewer["login"]
                .as_str()
                .and(reviewer["id"].as_str())
                .map(str::to_owned),
        })
    });
    let mut all: Vec<Reviewer> = Vec::new();
    for reviewer in reviewed.chain(requested) {
        // A re-requested reviewer shows as requested.
        all.retain(|r| r.name != reviewer.name);
        all.push(reviewer);
    }
    all
}

/// The head commit's combined check state and its first page of checks, as GitHub has them (see
/// [`latest_checks`]).
pub(super) fn checks(node: &Value) -> (Option<String>, Vec<Value>) {
    let rollup = &node["commits"]["nodes"][0]["commit"]["statusCheckRollup"];
    let contexts = nodes(&rollup["contexts"]).cloned().collect();
    (lower(&rollup["state"]), contexts)
}

/// The head commit's oid and the cursor after the first page of its checks, when it has more.
pub(super) fn more_checks(node: &Value) -> Option<(&Value, &Value)> {
    let commit = &node["commits"]["nodes"][0]["commit"];
    let info = &commit["statusCheckRollup"]["contexts"]["pageInfo"];
    (info["hasNextPage"].as_bool() == Some(true)).then_some((&commit["oid"], &info["endCursor"]))
}

/// The checks of a commit's `statusCheckRollup.contexts`, from every page. A check a later run of
/// the same workflow has again, for the same event, is left out, as on GitHub: a push cancels the
/// runs of the last one, which stay on the commit when it did not change (a new base, say).
pub(super) fn latest_checks(contexts: &[Value]) -> Vec<Check> {
    let run = |c: &Value| {
        let run = &c["checkSuite"]["workflowRun"];
        let of = (
            c["name"].as_str()?.to_owned(),
            run["workflow"]["name"].as_str()?.to_owned(),
            run["event"].as_str()?.to_owned(),
        );
        Some((of, run["databaseId"].as_u64()?))
    };
    let mut latest = std::collections::HashMap::new();
    for (of, id) in contexts.iter().filter_map(run) {
        let last = latest.entry(of).or_insert(id);
        *last = id.max(*last);
    }
    (contexts.iter())
        .filter(|c| run(c).is_none_or(|(of, id)| latest.get(&of) == Some(&id)))
        .filter_map(|c| match c["__typename"].as_str()? {
            "CheckRun" => Some(Check {
                name: c["name"].as_str()?.to_owned(),
                // A run without a conclusion has not finished.
                state: lower(&c["conclusion"]).unwrap_or("pending".into()),
                url: c["detailsUrl"].as_str().map(str::to_owned),
                // Only Actions' checks are of a workflow's run.
                job: (c["checkSuite"]["workflowRun"].is_object())
                    .then(|| c["databaseId"].as_u64())
                    .flatten(),
                run: c["checkSuite"]["workflowRun"]["databaseId"].as_u64(),
            }),
            "StatusContext" => Some(Check {
                name: c["context"].as_str()?.to_owned(),
                state: lower(&c["state"])?,
                url: c["targetUrl"].as_str().map(str::to_owned),
                job: None,
                run: None,
            }),
            _ => None,
        })
        .collect()
}

/// The timeline items of a page, skipping ones it does not know (and pending reviews).
pub(super) fn items(timeline: &Value) -> Result<Vec<TimelineItem>, String> {
    let mut items = Vec::new();
    for node in nodes(timeline) {
        if let Some(item) = item(node)? {
            items.push(item);
        }
    }
    Ok(items)
}

pub(super) fn item(node: &Value) -> Result<Option<TimelineItem>, String> {
    let kind = node["__typename"].as_str().unwrap_or_default();
    let actor = handle(&node["actor"]);
    let at = || text(node, "createdAt");
    let (at, actor, event) = match kind {
        "PullRequestCommit" => {
            let commit = &node["commit"];
            let author = &commit["author"];
            let actor = handle(&author["user"]).or(author["name"].as_str().map(str::to_owned));
            let event = Event::Commit {
                oid: text(commit, "oid")?,
                headline: text(commit, "messageHeadline").unwrap_or_default(),
            };
            (text(commit, "committedDate")?, actor, event)
        }
        "HeadRefForcePushedEvent" => {
            let oid = |key: &str| node[key]["oid"].as_str().map(str::to_owned);
            let event = Event::ForcePushed {
                before: oid("beforeCommit"),
                after: oid("afterCommit"),
            };
            (at()?, actor, event)
        }
        "PullRequestReview" => {
            if node["state"] == "PENDING" {
                return Ok(None);
            }
            let event = Event::Review {
                id: text(node, "id")?,
                state: lower(&node["state"]).unwrap_or_default(),
                body: text(node, "body").unwrap_or_default(),
                url: text(node, "url").unwrap_or_default(),
            };
            let at = text(node, "submittedAt").or_else(|_| at())?;
            (at, handle(&node["author"]), event)
        }
        "IssueComment" => {
            let event = Event::Comment {
                id: text(node, "id")?,
                body: text(node, "body").unwrap_or_default(),
                url: text(node, "url").unwrap_or_default(),
                can_edit: node["viewerCanUpdate"].as_bool().unwrap_or(false),
                can_delete: node["viewerCanDelete"].as_bool().unwrap_or(false),
                hiding: hiding(node),
                reactions: reactions(node),
            };
            (at()?, handle(&node["author"]), event)
        }
        "ReviewRequestedEvent" | "ReviewRequestRemovedEvent" => {
            let reviewer = reviewer_name(&node["requestedReviewer"]);
            let event = if kind == "ReviewRequestedEvent" {
                Event::ReviewRequested { reviewer }
            } else {
                Event::ReviewRequestRemoved { reviewer }
            };
            (at()?, actor, event)
        }
        "LabeledEvent" | "UnlabeledEvent" => {
            let label = text(&node["label"], "name")?;
            let event = if kind == "LabeledEvent" {
                Event::Labeled { label }
            } else {
                Event::Unlabeled { label }
            };
            (at()?, actor, event)
        }
        "ClosedEvent" => (at()?, actor, Event::Closed),
        "ReopenedEvent" => (at()?, actor, Event::Reopened),
        "MergedEvent" => {
            let commit = node["commit"]["oid"].as_str().map(str::to_owned);
            (at()?, actor, Event::Merged { commit })
        }
        "ReadyForReviewEvent" => (at()?, actor, Event::ReadyForReview),
        "ConvertToDraftEvent" => (at()?, actor, Event::ConvertedToDraft),
        "RenamedTitleEvent" => {
            let event = Event::Renamed {
                from: text(node, "previousTitle").unwrap_or_default(),
                to: text(node, "currentTitle").unwrap_or_default(),
            };
            (at()?, actor, event)
        }
        "ReviewDismissedEvent" => {
            let message = node["dismissalMessage"].as_str().map(str::to_owned);
            (at()?, actor, Event::ReviewDismissed { message })
        }
        _ => return Ok(None),
    };
    Ok(Some(TimelineItem { at, actor, event }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_user_shows_as_the_login_and_the_display_name() {
        let shown = |user: Value| handle(&user);
        assert_eq!(
            shown(json!({"login": "ann", "name": "Ann Lee"})),
            Some("ann (Ann Lee)".into())
        );
        assert_eq!(
            shown(json!({"login": "ann", "name": null})),
            Some("ann".into())
        );
        assert_eq!(
            shown(json!({"login": "ann", "name": " "})),
            Some("ann".into())
        );
        assert_eq!(
            shown(json!({"login": "ann", "name": "ann"})),
            Some("ann".into())
        );
        assert_eq!(shown(json!({"login": "bot"})), Some("bot".into()));
        assert_eq!(shown(json!(null)), None);
        // A team has a name and no login.
        assert_eq!(reviewer_name(&json!({"name": "core"})), Some("core".into()));
        assert_eq!(
            reviewer_name(&json!({"login": "bob", "name": "Bob"})),
            Some("bob (Bob)".into())
        );
    }

    #[test]
    fn items_are_summarized_in_a_line() {
        let item = |actor: Option<&str>, event| TimelineItem {
            at: "2026-12-01T00:00:00Z".into(),
            actor: actor.map(Into::into),
            event,
        };
        let oid = "0123456789abcdef";
        let cases = [
            (
                item(
                    Some("ann"),
                    Event::Commit {
                        oid: oid.into(),
                        headline: "fix".into(),
                    },
                ),
                "ann committed 0123456 fix",
            ),
            (
                item(
                    Some("ann"),
                    Event::ForcePushed {
                        before: Some(oid.into()),
                        after: None,
                    },
                ),
                "ann force-pushed 0123456..?",
            ),
            (
                item(
                    None,
                    Event::Review {
                        id: "R".into(),
                        state: "changes_requested".into(),
                        body: "no".into(),
                        url: "u".into(),
                    },
                ),
                "ghost requested changes",
            ),
            (
                item(Some("ann"), Event::ReviewRequested { reviewer: None }),
                "ann requested a review from someone",
            ),
            (
                item(
                    Some("ann"),
                    Event::Renamed {
                        from: "a".into(),
                        to: "b".into(),
                    },
                ),
                "ann renamed it from \"a\" to \"b\"",
            ),
            (
                item(
                    Some("ann"),
                    Event::ReviewDismissed {
                        message: Some(String::new()),
                    },
                ),
                "ann dismissed a review",
            ),
        ];
        for (item, summary) in &cases {
            assert_eq!(item.summary(), *summary);
        }
        assert_eq!(cases[2].0.body(), Some("no"));
        assert_eq!(cases[0].0.body(), None);
    }

    #[test]
    fn labels_and_review_requests_in_a_row_are_joined() {
        let item = |actor: &str, event: Event| TimelineItem {
            at: "t".into(),
            actor: Some(actor.into()),
            event,
        };
        let label = |actor, label: &str| {
            let label = label.to_owned();
            item(actor, Event::Labeled { label })
        };
        let ask = |reviewer: Option<&str>| {
            let reviewer = reviewer.map(str::to_owned);
            item("ann", Event::ReviewRequested { reviewer })
        };
        let bug = || "bug".to_owned();
        let timeline = [
            label("ann", "bug"),
            label("ann", "ui"),
            label("ann", "bug"),
            label("bob", "bug"),
            item("bob", Event::Unlabeled { label: bug() }),
            ask(Some("bob")),
            ask(None),
            ask(Some("cy")),
            ask(Some("bob")),
            item("ann", Event::Closed),
            item("ann", Event::Closed),
            ask(Some("cy")),
            ask(Some("cy")),
        ];
        let rows: Vec<_> = rows(&timeline).collect();
        let labels: Vec<_> = rows.iter().map(|row| row_labels(row)).collect();
        assert_eq!(labels[0], Some((true, vec!["bug", "ui"])));
        assert_eq!(labels[1], Some((true, vec!["bug"])));
        assert_eq!(labels[2], Some((false, vec!["bug"])));
        assert_eq!(labels[3..], [None, None, None, None]);
        let said: Vec<_> = rows[3..].iter().map(|row| row_summary(row)).collect();
        assert_eq!(
            said,
            [
                "ann requested reviews from bob, someone and cy",
                "ann closed it",
                "ann closed it",
                "ann requested a review from cy",
            ]
        );
    }
}
