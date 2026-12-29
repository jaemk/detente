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
    /// What their review is requested by ([`Client::request_review`](super::Client::request_review)):
    /// a user's node id, a bot's login with `[bot]`, or a team's `ORG/SLUG`. `None` for a bot that
    /// reviewed and may not take requests.
    #[serde(default)]
    pub user_id: Option<String>,
    /// Whether their last review asked for changes and they were asked to review again since:
    /// it blocks until they do.
    #[serde(default)]
    pub still_against: bool,
}

impl Reviewer {
    /// Whether their review asks for changes, also once they were asked to review again.
    pub fn against(&self) -> bool {
        self.still_against || self.state.as_deref() == Some("changes_requested")
    }

    /// Whether their review approves.
    pub fn approves(&self) -> bool {
        self.state.as_deref() == Some("approved")
    }
}

/// A check or commit status on the head commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    /// The name with the workflow and event it is of, `CI / build (push)`, when another check has
    /// the same name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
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

impl Check {
    /// What it is shown as: its label, else its name.
    pub fn shown(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.name)
    }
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
        /// Whether the viewer may edit its body.
        #[serde(default)]
        can_edit: bool,
        #[serde(default)]
        hiding: Hiding,
        #[serde(default)]
        reactions: Vec<Reaction>,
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
        /// As [`Label::color`]; empty when it is not known.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        color: String,
    },
    Unlabeled {
        label: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        color: String,
    },
    Closed {
        /// Why an issue was: `completed`, `not planned`, or `duplicate`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        /// The pull request or commit that closed it, with its title, and its page.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
    },
    Reopened,
    /// An issue that says the same as another one, named with its title.
    Duplicate {
        of: String,
        url: String,
    },
    /// An issue moved here from another repository, `owner/name`.
    Transferred {
        from: Option<String>,
    },
    /// Only those who can write to the repository may comment since.
    Locked,
    Unlocked,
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
    Assigned {
        assignee: Option<String>,
    },
    Unassigned {
        assignee: Option<String>,
    },
    /// It is opened into another branch, by hand or as its base was merged and deleted.
    BaseChanged {
        from: String,
        to: String,
    },
    /// Put in stack number `stack` of the repository, or taken out of it.
    Stacked {
        stack: Option<u64>,
    },
    Unstacked {
        stack: Option<u64>,
    },
    AutoMergeEnabled,
    AutoMergeDisabled {
        reason: Option<String>,
    },
    Queued,
    /// Taken out of the merge queue without being merged, e.g. for `failed checks`.
    Dequeued {
        reason: Option<String>,
    },
    Milestoned {
        milestone: String,
    },
    Demilestoned {
        milestone: String,
    },
    BranchDeleted {
        branch: String,
    },
    BranchRestored,
    /// An issue or pull request names it.
    Mentioned {
        /// `owner/name`, where it is another repository than the pull request's.
        repository: Option<String>,
        number: u64,
        title: String,
        url: String,
    },
}

/// The first 7 characters of commit id `oid`.
fn short(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

/// The login in `name`, "login" or "login (Name)".
pub(super) fn login(name: &str) -> &str {
    name.split_once(" (").map_or(name, |(login, _)| login)
}

/// `timeline` in rows: labels one account added (or removed) one after the other are in one, and
/// so are the reviews it requested, the people it assigned, its force-pushes, and its reviews that
/// say nothing as a whole (GitHub makes one of each reply in a thread).
pub fn rows(timeline: &[TimelineItem]) -> impl Iterator<Item = &[TimelineItem]> {
    timeline.chunk_by(|a, b| {
        a.actor == b.actor
            && matches!(
                (&a.event, &b.event),
                (Event::Labeled { .. }, Event::Labeled { .. })
                    | (Event::Unlabeled { .. }, Event::Unlabeled { .. })
                    | (Event::ReviewRequested { .. }, Event::ReviewRequested { .. })
                    | (Event::Assigned { .. }, Event::Assigned { .. })
                    | (Event::ForcePushed { .. }, Event::ForcePushed { .. })
            )
            || a.actor == b.actor && is_silent_review(a) && is_silent_review(b)
    })
}

/// Whether `item` is a review that neither approves nor blocks and says nothing as a whole.
fn is_silent_review(item: &TimelineItem) -> bool {
    matches!(&item.event, Event::Review { state, .. } if state == "commented")
        && item.body().is_none()
}

/// The labels `row`, one of [`rows`], added (`true`) or removed, each once with its color
/// ([`Label::color`]); `None` when it is about something else.
pub fn row_labels(row: &[TimelineItem]) -> Option<(bool, Vec<(&str, &str)>)> {
    let added = matches!(row.first()?.event, Event::Labeled { .. });
    let mut labels = Vec::new();
    for item in row {
        let (Event::Labeled { label, color } | Event::Unlabeled { label, color }) = &item.event
        else {
            return None;
        };
        if !labels.iter().any(|(name, _)| name == label) {
            labels.push((label.as_str(), color.as_str()));
        }
    }
    Some((added, labels))
}

/// The commits before and after the force-pushes of `row`, one of [`rows`]; `None` when it is about
/// something else, or GitHub does not say.
pub fn row_pushed(row: &[TimelineItem]) -> Option<(&str, &str)> {
    let (Event::ForcePushed { before, .. }, Event::ForcePushed { after, .. }) =
        (&row.first()?.event, &row.last()?.event)
    else {
        return None;
    };
    before.as_deref().zip(after.as_deref())
}

/// A reviewer asked for whom GitHub does not name: it names a team only to its organization.
const UNNAMED_REVIEWER: &str = "a team";

/// What happened in `row`, one of [`rows`], in a line: as [`TimelineItem::summary`], or "ann
/// requested reviews from bob and cy", "ann assigned bob and cy", "ann added the labels bug and
/// ui", "ann force-pushed 3 times, 1234567..89abcde", or "ann reviewed 3 times". With `brief`,
/// people are named by their login alone.
pub fn row_summary(row: &[TimelineItem], brief: bool) -> String {
    let named_so = |name: &str| if brief { login(name) } else { name }.to_owned();
    let who = row.first().and_then(|first| first.actor.as_deref());
    let who = named_so(who.unwrap_or("ghost"));
    if row.len() > 1
        && let (Event::ForcePushed { before, .. }, Event::ForcePushed { after, .. }) =
            (&row[0].event, &row[row.len() - 1].event)
    {
        let oid = |oid: &Option<String>| oid.as_deref().map_or("?", short).to_owned();
        let count = row.len();
        return format!(
            "{who} force-pushed {count} times, {}..{}",
            oid(before),
            oid(after)
        );
    }
    if row.len() > 1 && is_silent_review(&row[0]) {
        return format!("{who} reviewed {} times", row.len());
    }
    let mut named: Vec<String> = Vec::new();
    let mut did = "";
    for item in row {
        let (does, name) = match &item.event {
            Event::ReviewRequested { reviewer } => ("requested reviews from", reviewer.as_deref()),
            Event::Assigned { assignee } => ("assigned", assignee.as_deref()),
            Event::Labeled { label, .. } => ("added the labels", Some(&**label)),
            Event::Unlabeled { label, .. } => ("removed the labels", Some(&**label)),
            _ => continue,
        };
        did = does;
        let unnamed = match item.event {
            Event::ReviewRequested { .. } => UNNAMED_REVIEWER,
            _ => "someone",
        };
        let name = name.map_or(unnamed.to_owned(), &named_so);
        if !named.contains(&name) {
            named.push(name);
        }
    }
    match &named[..] {
        [names @ .., last] if !names.is_empty() => {
            format!("{who} {did} {} and {last}", names.join(", "))
        }
        _ => (row.first()).map_or_else(String::new, |item| item.summary_with(&named_so)),
    }
}

impl TimelineItem {
    /// What happened, in a line, e.g. "ann requested changes" or "bob force-pushed
    /// 1234567..89abcde". Review and comment bodies are not included.
    pub fn summary(&self) -> String {
        self.summary_with(&str::to_owned)
    }

    /// [`Self::summary`], with each person called what `named` makes of their name.
    fn summary_with(&self, named: &dyn Fn(&str) -> String) -> String {
        let who = named(self.actor.as_deref().unwrap_or("ghost"));
        let someone = |r: &Option<String>| named(r.as_deref().unwrap_or("someone"));
        let reviewer = |r: &Option<String>| (r.as_deref()).map_or(UNNAMED_REVIEWER.into(), named);
        let oid = |o: &Option<String>| o.as_deref().map_or("?", short).to_owned();
        let stack = |n: &Option<u64>| n.map_or("a stack".to_owned(), |n| format!("stack {n}"));
        let because = |why: &Option<String>| {
            let why = why.as_deref().filter(|why| !why.is_empty());
            why.map_or(String::new(), |why| format!(": {why}"))
        };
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
            Event::ReviewRequested { reviewer: of } => {
                format!("{who} requested a review from {}", reviewer(of))
            }
            Event::ReviewRequestRemoved { reviewer: of } => {
                format!("{who} removed the review request for {}", reviewer(of))
            }
            Event::Labeled { label, .. } => format!("{who} added the label {label}"),
            Event::Unlabeled { label, .. } => format!("{who} removed the label {label}"),
            Event::Closed { reason, by, .. } => {
                let why = reason.as_ref().map(|reason| match reason.as_str() {
                    "duplicate" => " as a duplicate".to_owned(),
                    reason => format!(" as {reason}"),
                });
                let by = by.as_ref().map(|by| format!(" in {by}"));
                format!(
                    "{who} closed it{}{}",
                    why.unwrap_or_default(),
                    by.unwrap_or_default()
                )
            }
            Event::Duplicate { of, .. } => format!("{who} marked it as a duplicate of {of}"),
            Event::Transferred { from } => match from {
                Some(from) => format!("{who} moved it here from {from}"),
                None => format!("{who} moved it here"),
            },
            Event::Locked => format!("{who} locked the conversation"),
            Event::Unlocked => format!("{who} unlocked the conversation"),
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
            Event::Assigned { assignee } if *assignee == self.actor => {
                format!("{who} assigned themselves")
            }
            Event::Assigned { assignee } => format!("{who} assigned {}", someone(assignee)),
            Event::Unassigned { assignee } if *assignee == self.actor => {
                format!("{who} unassigned themselves")
            }
            Event::Unassigned { assignee } => format!("{who} unassigned {}", someone(assignee)),
            Event::BaseChanged { from, to } => {
                format!("{who} changed the base from {from} to {to}")
            }
            Event::Stacked { stack: n } => format!("{who} added it to {}", stack(n)),
            Event::Unstacked { stack: n } => format!("{who} took it out of {}", stack(n)),
            Event::AutoMergeEnabled => format!("{who} turned on auto-merge"),
            Event::AutoMergeDisabled { reason } => {
                format!("{who} turned off auto-merge{}", because(reason))
            }
            Event::Queued => format!("{who} added it to the merge queue"),
            Event::Dequeued { reason } => {
                format!("{who} took it out of the merge queue{}", because(reason))
            }
            Event::Milestoned { milestone } => format!("{who} added it to milestone {milestone}"),
            Event::Demilestoned { milestone } => {
                format!("{who} took it out of milestone {milestone}")
            }
            Event::BranchDeleted { branch } => format!("{who} deleted the branch {branch}"),
            Event::BranchRestored => format!("{who} restored the branch"),
            Event::Mentioned {
                repository,
                number,
                title,
                ..
            } => {
                let place = repository.as_deref().unwrap_or_default();
                format!("{who} mentioned it in {place}#{number} {title}")
            }
        }
    }

    /// The page of what it names: what mentions, closes, or says the same as it.
    pub fn leads_to(&self) -> Option<&str> {
        match &self.event {
            Event::Mentioned { url, .. } | Event::Duplicate { url, .. } => Some(url),
            Event::Closed { url, .. } => url.as_deref(),
            _ => None,
        }
    }

    /// The node id of a review or comment, and the address of its page.
    pub fn said(&self) -> Option<(&str, &str)> {
        match &self.event {
            Event::Review { id, url, .. } | Event::Comment { id, url, .. } => Some((id, url)),
            _ => None,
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
      reviewRequests(first: 100) { nodes { requestedReviewer { __typename ... on Actor { login } ... on User { id name } ... on Team { name combinedSlug } } } }
      latestReviews(first: 100) { nodes { author { __typename login ... on User { id name } } state } }
      latestOpinionatedReviews(first: 100) { nodes { author { login } state } }
      commits(last: 1) { totalCount nodes { commit { oid statusCheckRollup { state contexts(first: 100) {
        pageInfo { hasNextPage endCursor }
        nodes { __typename
          ... on CheckRun { databaseId name conclusion status detailsUrl
            checkSuite { workflowRun { databaseId event workflow { id name } } } }
          ... on StatusContext { context state targetUrl } } } } } } }";

/// The fields of a check, a node of a commit's `statusCheckRollup.contexts`.
pub(super) const CHECK_FIELDS: &str = "__typename
          ... on CheckRun { databaseId name conclusion status detailsUrl
            checkSuite { workflowRun { databaseId event workflow { id name } } } }
          ... on StatusContext { context state targetUrl }";

/// The events of being put in and taken out of a stack: their types, and their fields.
const STACK_EVENTS: [&str; 2] = [
    "ADDED_TO_STACK_EVENT, REMOVED_FROM_STACK_EVENT, ",
    "... on AddedToStackEvent { createdAt actor { login ... on User { name } } stackNumber }
          ... on RemovedFromStackEvent { createdAt actor { login ... on User { name } } stackNumber }",
];

/// A page of timeline items, after cursor `$after`, with the stack events where the host has
/// `stacks`.
pub(super) fn fields(stacks: bool) -> String {
    let [types, read] = if stacks { STACK_EVENTS } else { [""; 2] };
    let fields = TIMELINE_FIELDS.replacen("STACK_TYPES", types, 1);
    let fields = fields.replacen("STACK_FIELDS", read, 1);
    with_shared(&fields)
}

/// A page of what happened to an issue besides its comments, after cursor `$events`.
pub(super) fn issue_events() -> String {
    with_shared(ISSUE_EVENTS)
}

fn with_shared(fields: &str) -> String {
    let [types, read] = SHARED_EVENTS;
    let fields = fields.replacen("SHARED_TYPES", types, 1);
    fields.replacen("SHARED_FIELDS", read, 1)
}

/// The events both issues and pull requests have: their types, and their fields.
const SHARED_EVENTS: [&str; 2] = [
    "LABELED_EVENT, UNLABELED_EVENT, CLOSED_EVENT, REOPENED_EVENT, RENAMED_TITLE_EVENT,
        ASSIGNED_EVENT, UNASSIGNED_EVENT, MILESTONED_EVENT, DEMILESTONED_EVENT, LOCKED_EVENT,
        UNLOCKED_EVENT, CROSS_REFERENCED_EVENT",
    "... on LabeledEvent { createdAt actor { login ... on User { name } } label { name color } }
          ... on UnlabeledEvent { createdAt actor { login ... on User { name } } label { name color } }
          ... on ClosedEvent { createdAt actor { login ... on User { name } } resourcePath stateReason
            closer {
              ... on PullRequest { number title url repository { nameWithOwner } }
              ... on Commit { oid messageHeadline url repository { nameWithOwner } } } }
          ... on ReopenedEvent { createdAt actor { login ... on User { name } } }
          ... on RenamedTitleEvent { createdAt actor { login ... on User { name } } previousTitle currentTitle }
          ... on AssignedEvent { createdAt actor { login ... on User { name } }
            assignee { ... on Actor { login } ... on User { name } } }
          ... on UnassignedEvent { createdAt actor { login ... on User { name } }
            assignee { ... on Actor { login } ... on User { name } } }
          ... on MilestonedEvent { createdAt actor { login ... on User { name } } milestoneTitle }
          ... on DemilestonedEvent { createdAt actor { login ... on User { name } } milestoneTitle }
          ... on LockedEvent { createdAt actor { login ... on User { name } } }
          ... on UnlockedEvent { createdAt actor { login ... on User { name } } }
          ... on CrossReferencedEvent { createdAt actor { __typename login ... on User { name } }
            isCrossRepository source {
              ... on Issue { number title url repository { nameWithOwner } }
              ... on PullRequest { number title url repository { nameWithOwner } } } }",
];

const ISSUE_EVENTS: &str = "
      timelineItems(first: 100, after: $events, itemTypes: [SHARED_TYPES,
        MARKED_AS_DUPLICATE_EVENT, TRANSFERRED_EVENT]) @include(if: $moreEvents) {
        pageInfo { hasNextPage endCursor }
        nodes {
          __typename
          SHARED_FIELDS
          ... on MarkedAsDuplicateEvent { createdAt actor { login ... on User { name } }
            isCrossRepository canonical {
              ... on Issue { number title url repository { nameWithOwner } }
              ... on PullRequest { number title url repository { nameWithOwner } } } }
          ... on TransferredEvent { createdAt actor { login ... on User { name } }
            fromRepository { nameWithOwner } }
        }
      }";

const TIMELINE_FIELDS: &str = "
      timelineItems(first: 100, after: $after, itemTypes: [PULL_REQUEST_COMMIT,
        HEAD_REF_FORCE_PUSHED_EVENT, PULL_REQUEST_REVIEW, ISSUE_COMMENT, REVIEW_REQUESTED_EVENT,
        REVIEW_REQUEST_REMOVED_EVENT, MERGED_EVENT, READY_FOR_REVIEW_EVENT,
        CONVERT_TO_DRAFT_EVENT, REVIEW_DISMISSED_EVENT, BASE_REF_CHANGED_EVENT,
        AUTOMATIC_BASE_CHANGE_SUCCEEDED_EVENT, STACK_TYPES
        AUTO_MERGE_ENABLED_EVENT, AUTO_MERGE_DISABLED_EVENT, ADDED_TO_MERGE_QUEUE_EVENT,
        REMOVED_FROM_MERGE_QUEUE_EVENT, HEAD_REF_DELETED_EVENT, HEAD_REF_RESTORED_EVENT,
        SHARED_TYPES]) {
        pageInfo { hasNextPage endCursor }
        nodes {
          __typename
          ... on PullRequestCommit { commit { oid messageHeadline committedDate
            author { name user { login name } } } }
          ... on HeadRefForcePushedEvent { createdAt actor { login ... on User { name } }
            beforeCommit { oid } afterCommit { oid } }
          ... on PullRequestReview { id submittedAt createdAt author { login ... on User { name } } state body url
            viewerCanUpdate isMinimized minimizedReason viewerCanMinimize
            reactionGroups { content viewerHasReacted reactors { totalCount } } }
          ... on IssueComment { id createdAt author { login ... on User { name } } body url
            viewerCanUpdate viewerCanDelete isMinimized minimizedReason viewerCanMinimize
            reactionGroups { content viewerHasReacted reactors { totalCount } } }
          ... on ReviewRequestedEvent { createdAt actor { login ... on User { name } }
            requestedReviewer { ... on Actor { login } ... on User { name } ... on Team { name } } }
          ... on ReviewRequestRemovedEvent { createdAt actor { login ... on User { name } }
            requestedReviewer { ... on Actor { login } ... on User { name } ... on Team { name } } }
          SHARED_FIELDS
          ... on MergedEvent { createdAt actor { login ... on User { name } } commit { oid } }
          ... on ReadyForReviewEvent { createdAt actor { login ... on User { name } } }
          ... on ConvertToDraftEvent { createdAt actor { login ... on User { name } } }
          ... on ReviewDismissedEvent { createdAt actor { login ... on User { name } } dismissalMessage }
          ... on BaseRefChangedEvent { createdAt actor { login ... on User { name } } previousRefName currentRefName }
          ... on AutomaticBaseChangeSucceededEvent { createdAt actor { login ... on User { name } } oldBase newBase }
          STACK_FIELDS
          ... on AutoMergeEnabledEvent { createdAt actor { login ... on User { name } } }
          ... on AutoMergeDisabledEvent { createdAt actor { login ... on User { name } } reason }
          ... on AddedToMergeQueueEvent { createdAt actor { login ... on User { name } } }
          ... on RemovedFromMergeQueueEvent { createdAt actor { login ... on User { name } } reason }
          ... on HeadRefDeletedEvent { createdAt actor { login ... on User { name } } headRefName }
          ... on HeadRefRestoredEvent { createdAt actor { login ... on User { name } } }
        }
      }";

pub(super) fn nodes(value: &Value) -> impl Iterator<Item = &Value> {
    value["nodes"].as_array().into_iter().flatten()
}

fn lower(value: &Value) -> Option<String> {
    value.as_str().map(str::to_lowercase)
}

/// What GitHub shows for account `login`: the apps that write code and review with Copilot have a
/// shorter name.
fn shown(login: &str) -> &str {
    match login == COPILOT_CODER || COPILOT.strip_suffix("[bot]") == Some(login) {
        true => "Copilot",
        false => login,
    }
}

/// A user as `login (Display Name)`, or the login alone when the name is missing or the same.
pub(super) fn handle(user: &Value) -> Option<String> {
    let login = shown(user["login"].as_str()?);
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

/// Those of a reaction's `reactors` in words, `viewer` as "you": the ones GitHub names, then how
/// many more there are. It names no account that is gone.
pub(super) fn reactors(reactors: &Value, viewer: Option<&str>) -> String {
    let nodes = reactors["nodes"].as_array().into_iter().flatten();
    let mut all: Vec<String> = nodes
        .filter_map(|user| user["login"].as_str())
        .map(|login| match Some(login) == viewer {
            true => "you".to_owned(),
            false => shown(login).to_owned(),
        })
        .collect();
    let count = reactors["totalCount"].as_u64().unwrap_or(0);
    match (count.saturating_sub(all.len() as u64), all.is_empty()) {
        (0, _) => {}
        (more, false) => all.push(format!("{more} more")),
        (more, true) => all.push(format!("{more} whose accounts are gone")),
    }
    match all.as_slice() {
        [] => "nobody any more".to_owned(),
        [one] => one.clone(),
        [one, other] => format!("{one} and {other}"),
        [first @ .., last] => format!("{}, and {last}", first.join(", ")),
    }
}

fn reviewer_name(value: &Value) -> Option<String> {
    handle(value).or(value["name"].as_str().map(str::to_owned))
}

/// The bot that reviews with Copilot, by what its review is requested by.
const COPILOT: &str = "copilot-pull-request-reviewer[bot]";

/// The bot that writes pull requests with Copilot, once it is assigned an issue.
const COPILOT_CODER: &str = "copilot-swe-agent";

/// See [`Reviewer::user_id`].
fn requested_by(reviewer: &Value) -> Option<String> {
    let login = reviewer["login"].as_str();
    match reviewer["__typename"].as_str() {
        Some("Bot") => login.map(|login| format!("{login}[bot]")),
        Some("Team") => reviewer["combinedSlug"].as_str().map(str::to_owned),
        _ => login.and(reviewer["id"].as_str()).map(str::to_owned),
    }
}

/// Those GitHub suggests to review the pull request `node`.
pub(super) fn suggested(node: &Value) -> Vec<Person> {
    let people = nodes(&node["suggestedReviewerActors"]).filter_map(|suggested| {
        let reviewer = &suggested["reviewer"];
        Some(Person {
            id: requested_by(reviewer)?,
            login: shown(reviewer["login"].as_str()?).to_owned(),
        })
    });
    people.collect()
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
    nodes(list).filter_map(person).collect()
}

pub(super) fn person(node: &Value) -> Option<Person> {
    Some(Person {
        id: node["id"].as_str()?.to_owned(),
        login: shown(node["login"].as_str()?).to_owned(),
    })
}

/// Reviewers with a latest review, then those requested. An approval or a request for changes
/// stands when its reviewer only comments after it.
pub(super) fn reviewers(node: &Value) -> Vec<Reviewer> {
    let standing = |author: &Value| {
        nodes(&node["latestOpinionatedReviews"])
            .find(|r| author["login"].is_string() && r["author"]["login"] == author["login"])
            .and_then(|r| lower(&r["state"]))
            .filter(|state| state == "approved" || state == "changes_requested")
    };
    let reviewed = nodes(&node["latestReviews"]).filter_map(|r| {
        Some(Reviewer {
            name: handle(&r["author"])?,
            state: standing(&r["author"]).or(lower(&r["state"])),
            user_id: requested_by(&r["author"])
                .filter(|by| !by.ends_with("[bot]") || by == COPILOT),
            still_against: false,
        })
    });
    let requested = nodes(&node["reviewRequests"]).filter_map(|r| {
        let reviewer = &r["requestedReviewer"];
        Some(Reviewer {
            name: reviewer_name(reviewer)?,
            state: None,
            user_id: requested_by(reviewer),
            still_against: standing(reviewer).as_deref() == Some("changes_requested"),
        })
    });
    let mut all: Vec<Reviewer> = Vec::new();
    for reviewer in reviewed.chain(requested) {
        // One asked to review again shows as requested.
        all.retain(|r| r.name != reviewer.name);
        all.push(reviewer);
    }
    all
}

/// The head commit's combined check state, and its first page of checks as GitHub has them (see
/// [`latest_checks`]). GitHub's state counts the checks a later run has again, cancelled ones as
/// failed: with such ones, and all checks on the page, it is of the others.
pub(super) fn checks(node: &Value) -> (Option<String>, Vec<Value>) {
    let rollup = &node["commits"]["nodes"][0]["commit"]["statusCheckRollup"];
    let contexts: Vec<Value> = nodes(&rollup["contexts"]).cloned().collect();
    let whole = rollup["contexts"]["pageInfo"]["hasNextPage"].as_bool() == Some(false);
    let latest = latest(&contexts);
    let state = match whole && latest.len() < contexts.len() {
        true => {
            let checks: Vec<Check> = latest.into_iter().filter_map(check).collect();
            Some(combined(&checks).to_owned())
        }
        false => lower(&rollup["state"]),
    };
    (state, contexts)
}

/// What `checks` come to: `failure` when one failed, else `pending` while one runs.
fn combined(checks: &[Check]) -> &'static str {
    let worst = (checks.iter())
        .map(|check| match &*check.state {
            "success" | "neutral" | "skipped" => 0,
            "pending" | "expected" => 1,
            _ => 2,
        })
        .max();
    ["success", "pending", "failure"][worst.unwrap_or(0)]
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
/// Those with a name of their own have no label.
pub(super) fn latest_checks(contexts: &[Value]) -> Vec<Check> {
    let mut checks: Vec<Check> = latest(contexts).into_iter().filter_map(check).collect();
    let mut named = std::collections::HashMap::new();
    for check in &checks {
        *named.entry(check.name.clone()).or_insert(0) += 1;
    }
    for check in &mut checks {
        check.label = check.label.take().filter(|_| named[&check.name] > 1);
    }
    checks
}

/// Those of `contexts` that no later run of the same workflow has again (see [`latest_checks`]).
/// Another workflow with the same name replaces none.
fn latest(contexts: &[Value]) -> Vec<&Value> {
    let run = |c: &Value| {
        let run = &c["checkSuite"]["workflowRun"];
        let of = (
            c["name"].as_str()?.to_owned(),
            run["workflow"]["id"].as_str()?.to_owned(),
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
        .collect()
}

/// The check of a node of [`CHECK_FIELDS`], labeled when a workflow's.
fn check(c: &Value) -> Option<Check> {
    let label = || {
        let run = &c["checkSuite"]["workflowRun"];
        let (workflow, name) = (run["workflow"]["name"].as_str()?, c["name"].as_str()?);
        let event = run["event"].as_str().map(|event| format!(" ({event})"));
        Some(format!("{workflow} / {name}{}", event.unwrap_or_default()))
    };
    match c["__typename"].as_str()? {
        "CheckRun" => Some(Check {
            name: c["name"].as_str()?.to_owned(),
            label: label(),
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
            label: None,
            state: lower(&c["state"])?,
            url: c["targetUrl"].as_str().map(str::to_owned),
            job: None,
            run: None,
        }),
        _ => None,
    }
}

/// The timeline items of a page, skipping ones it does not know (and pending reviews).
pub(super) fn items(timeline: &Value) -> Result<Vec<TimelineItem>, String> {
    let mut items = Vec::new();
    for node in nodes(timeline) {
        if let Some(item) = item(node)? {
            items.push(item);
        }
    }
    // GitHub closes what it merges, which the merge says.
    let merged = |i: Option<usize>| {
        let item = i.and_then(|i| items.get(i));
        item.is_some_and(|item| matches!(item.event, Event::Merged { .. }))
    };
    let said: Vec<bool> = (items.iter().enumerate())
        .map(|(i, item)| {
            matches!(item.event, Event::Closed { .. })
                && (merged(i.checked_sub(1)) || merged(Some(i + 1)))
        })
        .collect();
    let mut said = said.into_iter();
    items.retain(|_| !said.next().unwrap_or(false));
    Ok(items)
}

/// Why an issue is closed, by its `stateReason`.
pub(super) fn closed_as(reason: &Value) -> Option<String> {
    // Closed before GitHub had reasons, or a pull request, it has none.
    let reason = lower(reason).filter(|reason| reason != "reopened")?;
    Some(reason.replace('_', " "))
}

/// An issue, a pull request, or a commit as an event names it, `#12 title` or `1234567 headline`,
/// and its page. One `elsewhere`, by its repository's `owner/name`, is named with that.
fn named(node: &Value, elsewhere: impl Fn(&str) -> bool) -> Option<(String, String)> {
    let url = node["url"].as_str()?.to_owned();
    let place = node["repository"]["nameWithOwner"].as_str();
    let place = place.filter(|place| elsewhere(place)).unwrap_or_default();
    let name = match (node["number"].as_u64(), node["oid"].as_str()) {
        (Some(number), _) => format!("{place}#{number}"),
        (_, Some(oid)) if place.is_empty() => short(oid).to_owned(),
        (_, Some(oid)) => format!("{place}@{}", short(oid)),
        _ => return None,
    };
    let title = node["title"].as_str().or(node["messageHeadline"].as_str());
    Some((
        format!("{name} {}", title.unwrap_or_default().trim())
            .trim_end()
            .to_owned(),
        url,
    ))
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
                can_edit: node["viewerCanUpdate"].as_bool().unwrap_or(false),
                hiding: hiding(node),
                reactions: reactions(node),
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
            let color = node["label"]["color"].as_str().unwrap_or_default();
            let color = color.to_owned();
            let event = if kind == "LabeledEvent" {
                Event::Labeled { label, color }
            } else {
                Event::Unlabeled { label, color }
            };
            (at()?, actor, event)
        }
        "ClosedEvent" => {
            let page = node["resourcePath"].as_str().unwrap_or_default();
            let closer = named(&node["closer"], |place| {
                !page.is_empty() && !page.starts_with(&format!("/{place}/"))
            });
            let (by, url) = closer.unzip();
            let event = Event::Closed {
                reason: closed_as(&node["stateReason"]),
                by,
                url,
            };
            (at()?, actor, event)
        }
        "MarkedAsDuplicateEvent" => {
            let elsewhere = node["isCrossRepository"] == true;
            // One the token may not read is null.
            let Some((of, url)) = named(&node["canonical"], |_| elsewhere) else {
                return Ok(None);
            };
            (at()?, actor, Event::Duplicate { of, url })
        }
        "TransferredEvent" => {
            let from = node["fromRepository"]["nameWithOwner"].as_str();
            let from = from.map(str::to_owned);
            (at()?, actor, Event::Transferred { from })
        }
        "LockedEvent" => (at()?, actor, Event::Locked),
        "UnlockedEvent" => (at()?, actor, Event::Unlocked),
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
        "AssignedEvent" | "UnassignedEvent" => {
            let assignee = handle(&node["assignee"]);
            let event = if kind == "AssignedEvent" {
                Event::Assigned { assignee }
            } else {
                Event::Unassigned { assignee }
            };
            (at()?, actor, event)
        }
        "BaseRefChangedEvent" => {
            let event = Event::BaseChanged {
                from: text(node, "previousRefName")?,
                to: text(node, "currentRefName")?,
            };
            (at()?, actor, event)
        }
        "AutomaticBaseChangeSucceededEvent" => {
            let event = Event::BaseChanged {
                from: text(node, "oldBase")?,
                to: text(node, "newBase")?,
            };
            (at()?, actor, event)
        }
        "AddedToStackEvent" | "RemovedFromStackEvent" => {
            let stack = node["stackNumber"].as_u64();
            let event = if kind == "AddedToStackEvent" {
                Event::Stacked { stack }
            } else {
                Event::Unstacked { stack }
            };
            (at()?, actor, event)
        }
        "AutoMergeEnabledEvent" => (at()?, actor, Event::AutoMergeEnabled),
        "AutoMergeDisabledEvent" => {
            let reason = node["reason"].as_str().map(str::to_owned);
            (at()?, actor, Event::AutoMergeDisabled { reason })
        }
        "AddedToMergeQueueEvent" => (at()?, actor, Event::Queued),
        "RemovedFromMergeQueueEvent" => {
            let reason = lower(&node["reason"]).map(|why| why.replace('_', " "));
            // The merge is an event of its own.
            if reason.as_deref() == Some("merged") {
                return Ok(None);
            }
            (at()?, actor, Event::Dequeued { reason })
        }
        "MilestonedEvent" | "DemilestonedEvent" => {
            let milestone = text(node, "milestoneTitle")?;
            let event = if kind == "MilestonedEvent" {
                Event::Milestoned { milestone }
            } else {
                Event::Demilestoned { milestone }
            };
            (at()?, actor, event)
        }
        "HeadRefDeletedEvent" => {
            let branch = text(node, "headRefName")?;
            (at()?, actor, Event::BranchDeleted { branch })
        }
        "HeadRefRestoredEvent" => (at()?, actor, Event::BranchRestored),
        "CrossReferencedEvent" => {
            let source = &node["source"];
            let elsewhere = node["isCrossRepository"] == true;
            // Bots that update dependencies name a release's pull requests in many repositories.
            let noise = elsewhere && node["actor"]["__typename"] == "Bot";
            // One the token may not read has no number.
            let Some(number) = source["number"].as_u64().filter(|_| !noise) else {
                return Ok(None);
            };
            let repository = source["repository"]["nameWithOwner"].as_str();
            let event = Event::Mentioned {
                repository: repository.filter(|_| elsewhere).map(str::to_owned),
                number,
                title: text(source, "title")?,
                url: text(source, "url")?,
            };
            (at()?, actor, event)
        }
        _ => return Ok(None),
    };
    Ok(Some(TimelineItem { at, actor, event }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Closed with no more said of it, as a pull request is.
    fn closed() -> Event {
        Event::Closed {
            reason: None,
            by: None,
            url: None,
        }
    }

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
                        can_edit: false,
                        hiding: Default::default(),
                        reactions: vec![],
                    },
                ),
                "ghost requested changes",
            ),
            (
                item(Some("ann"), Event::ReviewRequested { reviewer: None }),
                "ann requested a review from a team",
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
            (
                item(None, Event::Dequeued { reason: None }),
                "ghost took it out of the merge queue",
            ),
            (
                item(Some("ann"), Event::Stacked { stack: None }),
                "ann added it to a stack",
            ),
        ];
        for (item, summary) in &cases {
            assert_eq!(item.summary(), *summary);
        }
        assert_eq!(cases[2].0.body(), Some("no"));
        assert_eq!(cases[0].0.body(), None);
    }

    #[test]
    fn an_issues_events_say_what_closed_it_and_what_it_repeats() {
        let node = |kind: &str, mut fields: Value| {
            fields["__typename"] = json!(kind);
            fields["createdAt"] = json!("t");
            fields["actor"] = json!({"login": "ann"});
            item(&fields).unwrap()
        };
        let in_repository = |name: &str| json!({"nameWithOwner": name});
        let closed = |reason: &str, closer: Value| {
            let page = "/o/n/issues/7#event-1";
            let fields = json!({"resourcePath": page, "stateReason": reason, "closer": closer});
            node("ClosedEvent", fields).unwrap()
        };
        let pull = |name: &str| json!({"number": 12, "title": "Fix it", "url": "u12", "repository": in_repository(name)});
        let commit = |name: &str| {
            json!({"oid": "0123456789abcdef", "messageHeadline": "fix it", "url": "uc",
                "repository": in_repository(name)})
        };
        let cases = [
            (
                closed("COMPLETED", pull("o/n")),
                "ann closed it as completed in #12 Fix it",
                Some("u12"),
            ),
            (
                closed("COMPLETED", pull("o/m")),
                "ann closed it as completed in o/m#12 Fix it",
                Some("u12"),
            ),
            (
                closed("COMPLETED", commit("o/n")),
                "ann closed it as completed in 0123456 fix it",
                Some("uc"),
            ),
            (
                closed("COMPLETED", commit("o/m")),
                "ann closed it as completed in o/m@0123456 fix it",
                Some("uc"),
            ),
            (
                closed("NOT_PLANNED", json!(null)),
                "ann closed it as not planned",
                None,
            ),
            (
                closed("DUPLICATE", json!(null)),
                "ann closed it as a duplicate",
                None,
            ),
            (
                node(
                    "MarkedAsDuplicateEvent",
                    json!({"isCrossRepository": false, "canonical": pull("o/n")}),
                )
                .unwrap(),
                "ann marked it as a duplicate of #12 Fix it",
                Some("u12"),
            ),
            (
                node(
                    "TransferredEvent",
                    json!({"fromRepository": in_repository("o/old")}),
                )
                .unwrap(),
                "ann moved it here from o/old",
                None,
            ),
            (
                node("TransferredEvent", json!({"fromRepository": null})).unwrap(),
                "ann moved it here",
                None,
            ),
            (
                node("LockedEvent", json!({})).unwrap(),
                "ann locked the conversation",
                None,
            ),
            (
                node("UnlockedEvent", json!({})).unwrap(),
                "ann unlocked the conversation",
                None,
            ),
        ];
        for (item, says, to) in cases {
            assert_eq!((item.summary().as_str(), item.leads_to()), (says, to));
        }
        let hidden = json!({"isCrossRepository": true, "canonical": null});
        assert_eq!(node("MarkedAsDuplicateEvent", hidden), None);
        let query = issue_events();
        assert!(query.contains("MARKED_AS_DUPLICATE_EVENT") && query.contains("on ClosedEvent"));
        assert!(!query.contains("SHARED") && !fields(true).contains("SHARED"));
    }

    #[test]
    fn reviews_that_say_nothing_are_joined() {
        let review = |actor: &str, state: &str, body: &str| TimelineItem {
            at: "t".into(),
            actor: Some(actor.into()),
            event: Event::Review {
                id: "R".into(),
                state: state.into(),
                body: body.into(),
                url: String::new(),
                can_edit: false,
                hiding: Hiding::default(),
                reactions: Vec::new(),
            },
        };
        let timeline = [
            review("ann (Ann Lee)", "commented", ""),
            review("ann (Ann Lee)", "commented", " "),
            review("ann (Ann Lee)", "commented", "why?"),
            review("ann (Ann Lee)", "commented", ""),
            review("bob", "commented", ""),
            review("bob", "approved", ""),
            review("bob", "approved", ""),
        ];
        let said: Vec<_> = rows(&timeline).map(|row| row_summary(row, true)).collect();
        assert_eq!(
            said,
            [
                "ann reviewed 2 times",
                "ann reviewed",
                "ann reviewed",
                "bob reviewed",
                "bob approved",
                "bob approved",
            ]
        );
    }

    #[test]
    fn labels_and_review_requests_in_a_row_are_joined() {
        let item = |actor: &str, event: Event| TimelineItem {
            at: "t".into(),
            actor: Some(actor.into()),
            event,
        };
        let label = |actor, label: &str| {
            let (label, color) = (label.to_owned(), "d73a4a".to_owned());
            item(actor, Event::Labeled { label, color })
        };
        let ask = |reviewer: Option<&str>| {
            let reviewer = reviewer.map(str::to_owned);
            item("ann", Event::ReviewRequested { reviewer })
        };
        let assign = |assignee: &str| {
            let assignee = Some(assignee.to_owned());
            item("ann", Event::Assigned { assignee })
        };
        let unlabeled = Event::Unlabeled {
            label: "bug".into(),
            color: String::new(),
        };
        let push = |actor, before: &str, after: Option<&str>| {
            let (before, after) = (Some(before.to_owned()), after.map(str::to_owned));
            item(actor, Event::ForcePushed { before, after })
        };
        let timeline = [
            label("ann", "bug"),
            label("ann", "ui"),
            label("ann", "bug"),
            label("bob", "bug"),
            item("bob", unlabeled),
            ask(Some("bob")),
            ask(None),
            ask(Some("cy")),
            ask(Some("bob")),
            item("ann", closed()),
            item("ann", closed()),
            ask(Some("cy")),
            ask(Some("cy")),
            assign("bob (Bob B)"),
            assign("cy"),
            push("ann (Ann Lee)", "11111111", Some("22222222")),
            push("ann (Ann Lee)", "22222222", Some("33333333")),
            push("bob", "33333333", Some("44444444")),
            push("cy", "44444444", Some("55555555")),
            push("cy", "55555555", None),
        ];
        let rows: Vec<_> = rows(&timeline).collect();
        let labels: Vec<_> = rows.iter().map(|row| row_labels(row)).collect();
        let red = "d73a4a";
        assert_eq!(labels[0], Some((true, vec![("bug", red), ("ui", red)])));
        assert_eq!(labels[1], Some((true, vec![("bug", red)])));
        assert_eq!(labels[2], Some((false, vec![("bug", "")])));
        assert!(labels[3..].iter().all(Option::is_none));
        let said = |row: &[TimelineItem]| row_summary(row, false);
        assert_eq!(said(rows[0]), "ann added the labels bug and ui");
        assert_eq!(said(rows[1]), "bob added the label bug");
        let pushed: Vec<_> = rows[7..].iter().map(|row| row_pushed(row)).collect();
        let (first, second) = (("11111111", "33333333"), ("33333333", "44444444"));
        assert_eq!(pushed, [None, Some(first), Some(second), None]);
        assert_eq!(row_summary(rows[7], true), "ann assigned bob and cy");
        let brief = row_summary(rows[8], true);
        assert_eq!(brief, "ann force-pushed 2 times, 1111111..3333333");
        assert_eq!(
            rows[3..].iter().map(|row| said(row)).collect::<Vec<_>>(),
            [
                "ann requested reviews from bob, a team and cy",
                "ann closed it",
                "ann closed it",
                "ann requested a review from cy",
                "ann assigned bob (Bob B) and cy",
                "ann (Ann Lee) force-pushed 2 times, 1111111..3333333",
                "bob force-pushed 3333333..4444444",
                "cy force-pushed 2 times, 4444444..?",
            ]
        );
    }

    #[test]
    fn what_happens_around_a_pull_request_is_said() {
        let said = |kind: &str, fields: Value| {
            let mut node = json!({"__typename": kind, "createdAt": "2026-12-01T00:00:00Z",
                "actor": {"__typename": "User", "login": "ann", "name": null}});
            let fields = fields.as_object().unwrap().clone();
            node.as_object_mut().unwrap().extend(fields);
            item(&node).unwrap().map(|item| item.summary())
        };
        let source = json!({"number": 8, "title": "Next", "url": "u",
            "repository": {"nameWithOwner": "o/other"}});
        let bot = json!({"__typename": "Bot", "login": "updates"});
        let cases = [
            (
                "AssignedEvent",
                json!({"assignee": {"login": "ann", "name": null}}),
                Some("ann assigned themselves"),
            ),
            (
                "UnassignedEvent",
                json!({"assignee": {"login": "bob", "name": "Bob"}}),
                Some("ann unassigned bob (Bob)"),
            ),
            (
                "AssignedEvent",
                json!({"assignee": {"login": "copilot-swe-agent"}}),
                Some("ann assigned Copilot"),
            ),
            (
                "BaseRefChangedEvent",
                json!({"previousRefName": "a", "currentRefName": "main"}),
                Some("ann changed the base from a to main"),
            ),
            (
                "AutomaticBaseChangeSucceededEvent",
                json!({"oldBase": "b", "newBase": "main"}),
                Some("ann changed the base from b to main"),
            ),
            (
                "AddedToStackEvent",
                json!({"stackNumber": 9}),
                Some("ann added it to stack 9"),
            ),
            (
                "RemovedFromStackEvent",
                json!({"stackNumber": 9}),
                Some("ann took it out of stack 9"),
            ),
            (
                "AutoMergeEnabledEvent",
                json!({}),
                Some("ann turned on auto-merge"),
            ),
            (
                "AutoMergeDisabledEvent",
                json!({"reason": "Manually disabled by user"}),
                Some("ann turned off auto-merge: Manually disabled by user"),
            ),
            (
                "AddedToMergeQueueEvent",
                json!({}),
                Some("ann added it to the merge queue"),
            ),
            (
                "RemovedFromMergeQueueEvent",
                json!({"reason": "failed_checks"}),
                Some("ann took it out of the merge queue: failed checks"),
            ),
            (
                "RemovedFromMergeQueueEvent",
                json!({"reason": "merged"}),
                None,
            ),
            (
                "MilestonedEvent",
                json!({"milestoneTitle": "1.0"}),
                Some("ann added it to milestone 1.0"),
            ),
            (
                "DemilestonedEvent",
                json!({"milestoneTitle": "1.0"}),
                Some("ann took it out of milestone 1.0"),
            ),
            (
                "HeadRefDeletedEvent",
                json!({"headRefName": "fix"}),
                Some("ann deleted the branch fix"),
            ),
            (
                "HeadRefRestoredEvent",
                json!({}),
                Some("ann restored the branch"),
            ),
            (
                "CrossReferencedEvent",
                json!({"isCrossRepository": false, "source": source}),
                Some("ann mentioned it in #8 Next"),
            ),
            (
                "CrossReferencedEvent",
                json!({"isCrossRepository": true, "source": source}),
                Some("ann mentioned it in o/other#8 Next"),
            ),
            (
                "CrossReferencedEvent",
                json!({"isCrossRepository": false, "source": source, "actor": bot}),
                Some("updates mentioned it in #8 Next"),
            ),
            (
                "CrossReferencedEvent",
                json!({"isCrossRepository": true, "source": source, "actor": bot}),
                None,
            ),
            (
                "CrossReferencedEvent",
                json!({"isCrossRepository": true, "source": {}}),
                None,
            ),
        ];
        for (kind, fields, summary) in cases {
            assert_eq!(said(kind, fields).as_deref(), summary, "{kind}");
        }
    }

    #[test]
    fn closing_by_merging_is_said_once() {
        let node = |kind: &str| json!({"__typename": kind, "createdAt": "t", "actor": null});
        let kinds = [
            "ClosedEvent",
            "ReopenedEvent",
            "MergedEvent",
            "ClosedEvent",
            "HeadRefRestoredEvent",
        ];
        let nodes: Vec<Value> = kinds.into_iter().map(node).collect();
        let items = items(&json!({ "nodes": nodes })).unwrap();
        let events: Vec<Event> = items.into_iter().map(|item| item.event).collect();
        let merged = Event::Merged { commit: None };
        let left = [closed(), Event::Reopened, merged, Event::BranchRestored];
        assert_eq!(events, left);
    }

    #[test]
    fn stack_events_are_asked_for_where_the_host_has_stacks() {
        let (with, without) = (fields(true), fields(false));
        for query in [&with, &without] {
            assert!(query.contains("CROSS_REFERENCED_EVENT"));
            assert!(!query.contains("STACK_TYPES") && !query.contains("STACK_FIELDS"));
        }
        assert!(with.contains("ADDED_TO_STACK_EVENT") && with.contains("on AddedToStackEvent"));
        assert!(!without.contains("STACK") && !without.contains("Stack"));
    }
}
