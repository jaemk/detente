//! What an issue or pull request has besides what is said on it (REVIEW-15): its milestone, the
//! issues and pull requests it is linked to, whether the viewer is told of it, whether it is
//! locked, its place in a merge queue, and what can be done once it is merged.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Client, Repository, page_nodes};

/// A milestone of a repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Milestone {
    /// The node id, which an issue is put in it by.
    pub id: String,
    pub number: u64,
    pub title: String,
}

/// An issue or pull request another one names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Linked {
    pub repository: Repository,
    pub number: u64,
    pub title: String,
    pub pull: bool,
    /// `open`, `closed`, `merged`, `draft`, or `not_planned`.
    pub state: String,
}

/// Whether the viewer is told of what happens on an issue or pull request.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Subscription {
    /// When they take part or are mentioned.
    #[default]
    Participating,
    Subscribed,
    /// Never.
    Ignored,
}

impl Subscription {
    fn graphql(self) -> &'static str {
        match self {
            Subscription::Participating => "UNSUBSCRIBED",
            Subscription::Subscribed => "SUBSCRIBED",
            Subscription::Ignored => "IGNORED",
        }
    }
}

/// A branch deleted after its pull request, as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deleted {
    /// The node id of the repository it was in.
    pub repository: String,
    pub branch: String,
    pub oid: String,
}

/// What the last commit of a pull request was deployed to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deployment {
    pub environment: String,
    /// `success`, `failure`, `in_progress`, ...
    pub state: String,
    /// Where it is to be seen, when it is deployed and says.
    pub url: Option<String>,
}

/// A branch made for an issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedBranch {
    pub repository: Repository,
    pub name: String,
}

/// A name for a branch of issue `number`, as GitHub gives it one: the number and the words of
/// `title`.
pub fn branch_for_issue(number: u64, title: &str) -> String {
    const LONGEST: usize = 60;
    let title = title.replace(['\'', '\u{2019}'], "").to_lowercase();
    let words = title.split(|c: char| !c.is_alphanumeric());
    let mut name = number.to_string();
    for word in words.filter(|word| !word.is_empty()) {
        if name.chars().count() + 1 + word.chars().count() > LONGEST {
            break;
        }
        name = format!("{name}-{word}");
    }
    name
}

/// What [`Client::about`] reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct About {
    /// The node id.
    pub id: String,
    pub pull: bool,
    pub milestone: Option<Milestone>,
    pub subscription: Subscription,
    pub can_subscribe: bool,
    /// Whether only those who can write to the repository may comment.
    pub locked: bool,
    /// Whether the viewer can lock it.
    pub can_lock: bool,
    /// Whether the viewer can put it in a milestone.
    pub can_plan: bool,
    /// The issues a pull request closes, or the pull requests that close an issue.
    pub linked: Vec<Linked>,
    /// The issue an issue is a part of.
    pub parent: Option<Linked>,
    /// The type of an issue, e.g. `Bug`, where its organization has them.
    pub kind: Option<String>,
    /// The issue an issue was closed as a duplicate of.
    pub duplicate_of: Option<Linked>,
    /// The issues an issue waits for, and those that wait for it.
    pub blocked_by: Vec<Linked>,
    pub blocking: Vec<Linked>,
    /// The parts of an issue, the first 50 of `sub_issue_count`.
    pub sub_issues: Vec<Linked>,
    pub sub_issue_count: u64,
    pub title: String,
    /// The branches made for an issue.
    pub branches: Vec<LinkedBranch>,
    /// Whether the viewer can make one.
    pub can_branch: bool,
    /// Whether the pull request's base branch is merged into through a queue.
    pub has_queue: bool,
    /// The place of the pull request in the queue, from 1; 0 while GitHub does not say.
    pub queued: Option<u64>,
    /// Whether the viewer can open a pull request taking back a merged one.
    pub can_revert: bool,
    /// The deleted head branch of a pull request, when the viewer can make it again.
    pub deleted: Option<Deleted>,
    /// The latest deployment of a pull request's last commit to each environment.
    pub deployments: Vec<Deployment>,
}

/// Why a comment is hidden: GitHub's name, and how it reads.
pub const HIDE_REASONS: &[(&str, &str)] = &[
    ("OUTDATED", "Outdated"),
    ("RESOLVED", "Resolved"),
    ("DUPLICATE", "Duplicate"),
    ("OFF_TOPIC", "Off topic"),
    ("LOW_QUALITY", "Low quality"),
    ("SPAM", "Spam"),
    ("ABUSE", "Abuse"),
];

/// Whether a comment is hidden, and may be.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hiding {
    /// Why it is hidden (`outdated`, `off-topic`, ...); `None` when it is not.
    pub hidden: Option<String>,
    /// Whether the viewer may hide it, and show it again.
    pub allowed: bool,
}

/// Whether a comment is hidden, from its `isMinimized minimizedReason viewerCanMinimize`.
pub(super) fn hiding(node: &Value) -> Hiding {
    let why = node["minimizedReason"].as_str().unwrap_or("hidden");
    Hiding {
        hidden: (node["isMinimized"] == true).then(|| why.to_lowercase()),
        allowed: node["viewerCanMinimize"] == true,
    }
}

/// The fields of an issue or pull request that both have.
const SHARED: &str =
    "id title locked viewerSubscription viewerCanSubscribe milestone { id number title }";
const ISSUE: &str = "number title state stateReason repository { nameWithOwner }";
const PULL: &str = "number title state isDraft repository { nameWithOwner }";

fn linked(node: &Value, host: &str) -> Option<Linked> {
    let (owner, name) = node["repository"]["nameWithOwner"]
        .as_str()?
        .split_once('/')?;
    let state = node["state"].as_str()?.to_lowercase();
    Some(Linked {
        repository: Repository {
            host: host.to_owned(),
            ..Repository::new(owner, name)
        },
        number: node["number"].as_u64()?,
        title: node["title"].as_str()?.to_owned(),
        // Only a pull request can be a draft, so only its fields say.
        pull: node["isDraft"].is_boolean(),
        state: match state.as_str() {
            "open" if node["isDraft"] == true => "draft".into(),
            "closed" if node["stateReason"] == "NOT_PLANNED" => "not_planned".into(),
            _ => state,
        },
    })
}

fn milestone(node: &Value) -> Option<Milestone> {
    Some(Milestone {
        id: node["id"].as_str()?.to_owned(),
        number: node["number"].as_u64()?,
        title: node["title"].as_str()?.to_owned(),
    })
}

/// The latest of `nodes`, the oldest first, to each environment, without those another one took
/// the place of.
fn deployments(nodes: &[Value]) -> Vec<Deployment> {
    let mut found: Vec<Deployment> = Vec::new();
    for node in nodes {
        let status = &node["latestStatus"];
        let state = status["state"].as_str().unwrap_or("PENDING").to_lowercase();
        let web = |url: &&str| url.starts_with("https://") || url.starts_with("http://");
        let url = status["environmentUrl"].as_str().filter(web);
        let environment = node["environment"].as_str().unwrap_or("deployment");
        let latest = Deployment {
            environment: environment.to_owned(),
            url: url.filter(|_| state == "success").map(str::to_owned),
            state,
        };
        match found.iter_mut().find(|d| d.environment == environment) {
            Some(before) => *before = latest,
            None => found.push(latest),
        }
    }
    found.retain(|deployment| deployment.state != "inactive");
    found
}

fn about(repository: &Value, host: &str) -> Option<About> {
    let node = &repository["issueOrPullRequest"];
    let is = |field: &str| node[field] == true;
    let all = |list: &Value| -> Vec<Linked> {
        let nodes = page_nodes(list);
        nodes.iter().filter_map(|node| linked(node, host)).collect()
    };
    let permission = repository["viewerPermission"].as_str().unwrap_or_default();
    let writes = matches!(permission, "WRITE" | "MAINTAIN" | "ADMIN");
    let pull = node["__typename"] == "PullRequest";
    let state = node["pullState"].as_str().unwrap_or_default();
    let gone = pull && state != "OPEN" && node["headRef"].is_null() && !is("isCrossRepository");
    let text = |value: &Value| value.as_str().map(str::to_owned);
    Some(About {
        id: text(&node["id"])?,
        pull,
        milestone: milestone(&node["milestone"]),
        subscription: match node["viewerSubscription"].as_str() {
            Some("SUBSCRIBED") => Subscription::Subscribed,
            Some("IGNORED") => Subscription::Ignored,
            _ => Subscription::Participating,
        },
        can_subscribe: is("viewerCanSubscribe"),
        locked: is("locked"),
        can_lock: writes,
        can_plan: writes || permission == "TRIAGE",
        linked: match pull {
            true => all(&node["closes"]),
            false => all(&node["closedBy"]),
        },
        parent: linked(&node["parent"], host),
        kind: text(&node["issueType"]["name"]),
        duplicate_of: linked(&node["duplicateOf"], host),
        blocked_by: all(&node["blockedBy"]),
        blocking: all(&node["blocking"]),
        sub_issues: all(&node["subIssues"]),
        sub_issue_count: node["subIssues"]["totalCount"].as_u64().unwrap_or(0),
        title: text(&node["title"]).unwrap_or_default(),
        branches: (page_nodes(&node["linkedBranches"]).iter())
            // One that was deleted since has no ref.
            .filter_map(|branch| {
                let of = branch["ref"]["repository"]["nameWithOwner"].as_str()?;
                let (owner, name) = of.split_once('/')?;
                Some(LinkedBranch {
                    repository: Repository {
                        host: host.to_owned(),
                        ..Repository::new(owner, name)
                    },
                    name: text(&branch["ref"]["name"])?,
                })
            })
            .collect(),
        can_branch: writes && node["linkedBranches"].is_object(),
        has_queue: is("isMergeQueueEnabled"),
        queued: is("isInMergeQueue")
            .then(|| node["mergeQueueEntry"]["position"].as_u64().unwrap_or(0)),
        can_revert: writes && state == "MERGED",
        deleted: (gone && writes)
            .then(|| {
                Some(Deleted {
                    repository: text(&repository["id"])?,
                    branch: text(&node["headRefName"])?,
                    oid: text(&node["headRefOid"])?,
                })
            })
            .flatten(),
        deployments: {
            let last = &node["last"]["nodes"][0]["commit"];
            deployments(&page_nodes(&last["deployments"]))
        },
    })
}

impl Client {
    /// What issue or pull request `number` of `repository` has besides what is said on it.
    pub fn about(&mut self, repository: &Repository, number: u64) -> Result<About, String> {
        self.owns(repository)?;
        // A GitHub Enterprise Server may be from before these, and refuses to be asked for them.
        let newer = match self.is_cloud() {
            true => format!(
                "issueType {{ name }} duplicateOf {{ {ISSUE} }}
        blockedBy(first: 20) {{ nodes {{ {ISSUE} }} }}
        blocking(first: 20) {{ nodes {{ {ISSUE} }} }}
        linkedBranches(first: 10) {{ nodes {{ ref {{ name repository {{ nameWithOwner }} }} }} }}"
            ),
            false => String::new(),
        };
        let query = format!(
            "query($owner: String!, $name: String!, $number: Int!) {{
  repository(owner: $owner, name: $name) {{
    id viewerPermission
    issueOrPullRequest(number: $number) {{
      __typename
      ... on Issue {{ {SHARED}
        parent {{ {ISSUE} }} {newer}
        subIssues(first: 50) {{ totalCount nodes {{ {ISSUE} }} }}
        closedBy: closedByPullRequestsReferences(first: 20, includeClosedPrs: true) {{
          nodes {{ {PULL} }} }} }}
      ... on PullRequest {{ {SHARED}
        pullState: state isCrossRepository headRefName headRefOid headRef {{ id }}
        isMergeQueueEnabled isInMergeQueue mergeQueueEntry {{ position }}
        closes: closingIssuesReferences(first: 20) {{ nodes {{ {ISSUE} }} }}
        last: commits(last: 1) {{ nodes {{ commit {{ deployments(last: 20) {{
          nodes {{ environment latestStatus {{ state environmentUrl }} }} }} }} }} }} }}
    }}
  }}
}}"
        );
        let variables =
            json!({ "owner": repository.owner, "name": repository.name, "number": number });
        // What is linked may be of a repository the token may not read, and deployments take a
        // permission of their own.
        let others = [
            "parent",
            "subIssues",
            "closedBy",
            "closes",
            "duplicateOf",
            "blockedBy",
            "blocking",
            "linkedBranches",
            "deployments",
        ];
        let data = self.graphql_skipping(&query, variables, &others)?;
        about(&data["repository"], &repository.host)
            .ok_or_else(|| format!("no issue or pull request {repository}#{number}"))
    }

    /// Whether `number` of `repository` is a pull request, not an issue: a link to either can
    /// say it is an issue, which GitHub's own pages redirect.
    pub fn is_pull(&mut self, repository: &Repository, number: u64) -> Result<bool, String> {
        self.owns(repository)?;
        let query = "query($owner: String!, $name: String!, $number: Int!) { \
             repository(owner: $owner, name: $name) { \
             issueOrPullRequest(number: $number) { __typename } } }";
        let data = self.graphql(
            query,
            json!({ "owner": repository.owner, "name": repository.name, "number": number }),
        )?;
        match data["repository"]["issueOrPullRequest"]["__typename"].as_str() {
            Some(kind) => Ok(kind == "PullRequest"),
            None => Err(format!("no issue or pull request {repository}#{number}")),
        }
    }

    /// The number of the pull request of `repository` that commit `sha` came from, if any: the
    /// one merged as it, else one merged with it, else an open one that has it.
    pub fn pull_of_commit(
        &mut self,
        repository: &Repository,
        sha: &str,
    ) -> Result<Option<u64>, String> {
        self.owns(repository)?;
        let query = "query($owner: String!, $name: String!, $sha: String!) { \
             repository(owner: $owner, name: $name) { object(expression: $sha) { \
             ... on Commit { associatedPullRequests(first: 20) { nodes { number state \
             mergeCommit { oid } repository { nameWithOwner } } } } } } }";
        let data = self.graphql(
            query,
            json!({ "owner": repository.owner, "name": repository.name, "sha": sha }),
        )?;
        let commit = &data["repository"]["object"];
        if commit.is_null() {
            let short = sha.get(..7).unwrap_or(sha);
            return Err(format!("{repository} has no commit {short} on GitHub"));
        }
        let full = repository.full_name();
        let rank = |pull: &Value| match pull["state"].as_str() {
            _ if pull["mergeCommit"]["oid"] == sha => 0,
            Some("MERGED") => 1,
            Some("OPEN") => 2,
            _ => 3,
        };
        Ok(page_nodes(&commit["associatedPullRequests"])
            .iter()
            .filter(|pull| {
                (pull["repository"]["nameWithOwner"].as_str())
                    .is_some_and(|name| name.eq_ignore_ascii_case(&full))
            })
            .min_by_key(|pull| rank(pull))
            .and_then(|pull| pull["number"].as_u64()))
    }

    /// The open milestones of `repository`, the one due first at the top.
    pub fn milestones(&mut self, repository: &Repository) -> Result<Vec<Milestone>, String> {
        self.owns(repository)?;
        let query = "query($owner: String!, $name: String!) { \
             repository(owner: $owner, name: $name) { milestones(first: 100, states: [OPEN], \
             orderBy: {field: DUE_DATE, direction: ASC}) { nodes { id number title } } } }";
        let data = self.graphql(
            query,
            json!({ "owner": repository.owner, "name": repository.name }),
        )?;
        let nodes = page_nodes(&data["repository"]["milestones"]);
        Ok(nodes.iter().filter_map(milestone).collect())
    }

    /// Puts `of` in the milestone with node id `milestone`, or in none.
    pub fn set_milestone(&mut self, of: &About, milestone: Option<&str>) -> Result<(), String> {
        let (mutation, id) = match of.pull {
            true => ("updatePullRequest", "pullRequestId"),
            false => ("updateIssue", "id"),
        };
        let query = format!(
            "mutation($id: ID!, $milestone: ID) {{ {mutation}(input: \
             {{{id}: $id, milestoneId: $milestone}}) {{ clientMutationId }} }}"
        );
        // Null takes it out; leaving the variable out would change nothing.
        self.graphql(&query, json!({ "id": of.id, "milestone": milestone }))
            .map(drop)
    }

    /// Has GitHub tell the viewer of what happens on the issue or pull request with node id
    /// `id`, as `to` says.
    pub fn subscribe(&mut self, id: &str, to: Subscription) -> Result<(), String> {
        let query = "mutation($id: ID!, $state: SubscriptionState!) { \
             updateSubscription(input: {subscribableId: $id, state: $state}) \
             { clientMutationId } }";
        self.graphql(query, json!({ "id": id, "state": to.graphql() }))
            .map(drop)
    }

    /// Lets only those who can write to the repository comment on the issue or pull request
    /// with node id `id`, or everyone again.
    pub fn set_locked(&mut self, id: &str, locked: bool) -> Result<(), String> {
        let mutation = if locked {
            "lockLockable"
        } else {
            "unlockLockable"
        };
        let query = format!(
            "mutation($id: ID!) {{ {mutation}(input: {{lockableId: $id}}) {{ clientMutationId }} }}"
        );
        self.graphql(&query, json!({ "id": id })).map(drop)
    }

    /// Folds the comment with node id `id` for everyone, for `reason` (one of
    /// [`HIDE_REASONS`]' names), or shows it again.
    pub fn hide_comment(&mut self, id: &str, reason: Option<&str>) -> Result<(), String> {
        let Some(reason) = reason else {
            let query = "mutation($id: ID!) { \
                 unminimizeComment(input: {subjectId: $id}) { clientMutationId } }";
            return self.graphql(query, json!({ "id": id })).map(drop);
        };
        if !HIDE_REASONS.iter().any(|(name, _)| *name == reason) {
            return Err(format!("no reason {reason} to hide a comment"));
        }
        let query = "mutation($id: ID!, $why: ReportedContentClassifiers!) { \
             minimizeComment(input: {subjectId: $id, classifier: $why}) { clientMutationId } }";
        self.graphql(query, json!({ "id": id, "why": reason }))
            .map(drop)
    }

    /// Opens a pull request taking back what the merged one with node id `pull` changed.
    /// Returns its number, also when GitHub's answer was lost and it has the pull request all the
    /// same.
    pub fn revert(&mut self, pull: &str) -> Result<u64, String> {
        let at = jiff::Timestamp::now().to_string();
        let query = "mutation($pull: ID!) { revertPullRequest(input: {pullRequestId: $pull}) \
             { revertPullRequest { number } } }";
        let data = match self.graphql(query, json!({ "pull": pull })) {
            Err(error) if super::Failure::of(&error) == super::Failure::Unknown => {
                let found = self.reverted_since(pull, &at);
                return found.ok().flatten().ok_or(error);
            }
            data => data?,
        };
        data["revertPullRequest"]["revertPullRequest"]["number"]
            .as_u64()
            .ok_or_else(|| "GitHub named no pull request that reverts it".to_owned())
    }

    /// The number of the pull request the viewer opened since `at` (RFC 3339) to revert the one
    /// with node id `pull`, if they did.
    fn reverted_since(&mut self, pull: &str, at: &str) -> Result<Option<u64>, String> {
        let query = "query($id: ID!) { node(id: $id) { ... on PullRequest { title repository { \
             pullRequests(first: 20, orderBy: {field: CREATED_AT, direction: DESC}) { \
             nodes { number title createdAt viewerDidAuthor } } } } } }";
        let data = self.graphql(query, json!({ "id": pull }))?;
        let title = format!(
            "Revert \"{}\"",
            data["node"]["title"].as_str().unwrap_or("")
        );
        let nodes = &data["node"]["repository"]["pullRequests"];
        let found = super::timeline::nodes(nodes)
            .find(|node| node["title"] == title.as_str() && crate::outbox::is_ours_since(node, at));
        Ok(found.and_then(|node| node["number"].as_u64()))
    }

    /// Makes a deleted branch again, where it was.
    pub fn restore_branch(&mut self, deleted: &Deleted) -> Result<(), String> {
        let query = "mutation($repository: ID!, $name: String!, $oid: GitObjectID!) { \
             createRef(input: {repositoryId: $repository, name: $name, oid: $oid}) \
             { clientMutationId } }";
        let variables = json!({ "repository": deleted.repository, "oid": deleted.oid,
            "name": format!("refs/heads/{}", deleted.branch) });
        self.graphql(query, variables).map(drop)
    }

    /// Makes branch `name` for the issue with node id `issue` of `repository`, at the last commit
    /// of its default branch.
    pub fn branch_from_issue(
        &mut self,
        repository: &Repository,
        issue: &str,
        name: &str,
    ) -> Result<(), String> {
        self.owns(repository)?;
        let query = "query($owner: String!, $name: String!) { \
             repository(owner: $owner, name: $name) { defaultBranchRef { target { oid } } } }";
        let of = json!({ "owner": repository.owner, "name": repository.name });
        let read = self.graphql(query, of)?;
        let from = &read["repository"]["defaultBranchRef"]["target"]["oid"];
        if from.is_null() {
            return Err(format!("{repository} has no commit to make a branch at"));
        }
        let query = "mutation($issue: ID!, $name: String!, $oid: GitObjectID!) { \
             createLinkedBranch(input: {issueId: $issue, name: $name, oid: $oid}) \
             { linkedBranch { id } } }";
        let made = self.graphql(query, json!({ "issue": issue, "name": name, "oid": from }))?;
        match made["createLinkedBranch"]["linkedBranch"].is_null() {
            true => Err(format!(
                "GitHub made no branch {name}: there may be one of that name"
            )),
            false => Ok(()),
        }
    }

    /// Puts the pull request with node id `pull` in its base branch's merge queue, when its
    /// head is still `head`.
    pub fn enqueue(&mut self, pull: &str, head: &str) -> Result<(), String> {
        let query = "mutation($pull: ID!, $head: GitObjectID!) { enqueuePullRequest(input: \
             {pullRequestId: $pull, expectedHeadOid: $head}) { clientMutationId } }";
        self.graphql(query, json!({ "pull": pull, "head": head }))
            .map(drop)
    }

    /// Takes the pull request with node id `pull` out of its merge queue.
    pub fn dequeue(&mut self, pull: &str) -> Result<(), String> {
        let query = "mutation($pull: ID!) { \
             dequeuePullRequest(input: {id: $pull}) { clientMutationId } }";
        self.graphql(query, json!({ "pull": pull })).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    /// A client answering `answers` in turn, and what it was sent.
    fn client(answers: Vec<Value>) -> (Client, Arc<Mutex<Vec<Value>>>) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let (seen, answers) = (sent.clone(), Mutex::new(answers.into_iter()));
        let client = Client::new(Box::new(move |body| {
            seen.lock().unwrap().push(body);
            Ok(json!({ "data": answers.lock().unwrap().next().unwrap_or(json!({})) }))
        }));
        (client, sent)
    }

    fn repository() -> Repository {
        Repository::new("o", "n")
    }

    #[test]
    fn a_merged_pull_request_can_be_reverted_and_its_branch_restored() {
        let node = json!({"__typename": "PullRequest", "id": "PR_1", "locked": false,
            "viewerSubscription": "IGNORED", "viewerCanSubscribe": true,
            "milestone": {"id": "MI_1", "number": 3, "title": "1.0"},
            "pullState": "MERGED", "isCrossRepository": false, "headRefName": "fix",
            "headRefOid": "abc", "headRef": null, "isMergeQueueEnabled": false,
            "isInMergeQueue": false, "mergeQueueEntry": null,
            "last": {"nodes": [{"commit": {"deployments": {"nodes": [
                {"environment": "preview", "latestStatus": {"state": "FAILURE"}},
                {"environment": "docs", "latestStatus": {"state": "INACTIVE"}},
                {"environment": "preview", "latestStatus": {"state": "SUCCESS",
                 "environmentUrl": "https://preview.example.com"}},
                {"environment": "live", "latestStatus": null},
                {"environment": "odd", "latestStatus": {"state": "SUCCESS",
                 "environmentUrl": "javascript:alert(1)"}}]}}}]},
            "closes": {"nodes": [
                {"number": 4, "title": "a bug", "state": "CLOSED", "stateReason": "COMPLETED",
                 "repository": {"nameWithOwner": "o/n"}},
                {"number": 5, "title": "never", "state": "CLOSED", "stateReason": "NOT_PLANNED",
                 "repository": {"nameWithOwner": "o/other"}}]}});
        let answer = |permission: &str, node: &Value| {
            json!({"repository": {"id": "R_1", "viewerPermission": permission,
                "issueOrPullRequest": node}})
        };
        let mut fork = node.clone();
        fork["isCrossRepository"] = json!(true);
        let mut open = node.clone();
        open["pullState"] = json!("OPEN");
        open["isInMergeQueue"] = json!(true);
        open["mergeQueueEntry"] = json!({"position": 2});
        let (mut client, sent) = client(vec![
            answer("WRITE", &node),
            answer("READ", &node),
            answer("ADMIN", &fork),
            answer("TRIAGE", &open),
            json!({"repository": {"issueOrPullRequest": null}}),
        ]);
        let about = client.about(&repository(), 7).unwrap();
        assert!(about.pull && about.can_revert && about.can_lock && about.can_plan);
        assert_eq!(about.subscription, Subscription::Ignored);
        assert_eq!(about.milestone.unwrap().title, "1.0");
        let states: Vec<_> = (about.linked.iter())
            .map(|l| {
                (
                    l.repository.name.as_str(),
                    l.number,
                    l.state.as_str(),
                    l.pull,
                )
            })
            .collect();
        assert_eq!(
            states,
            [
                ("n", 4, "closed", false),
                ("other", 5, "not_planned", false)
            ]
        );
        let branch = Deleted {
            repository: "R_1".into(),
            branch: "fix".into(),
            oid: "abc".into(),
        };
        assert_eq!(about.deleted, Some(branch));
        let to = |environment: &str, state: &str, url: Option<&str>| Deployment {
            environment: environment.into(),
            state: state.into(),
            url: url.map(Into::into),
        };
        let deployed = [
            to("preview", "success", Some("https://preview.example.com")),
            to("live", "pending", None),
            to("odd", "success", None),
        ];
        assert_eq!(about.deployments, deployed);
        assert_eq!(sent.lock().unwrap()[0]["variables"]["number"], 7);

        let reader = client.about(&repository(), 7).unwrap();
        assert!(!reader.can_revert && !reader.can_lock && !reader.can_plan);
        assert_eq!(reader.deleted, None);
        // A fork's branch is not this repository's to make.
        assert_eq!(client.about(&repository(), 7).unwrap().deleted, None);
        let open = client.about(&repository(), 7).unwrap();
        assert!(open.can_plan && !open.can_lock && !open.can_revert);
        assert_eq!((open.queued, open.deleted), (Some(2), None));
        let none = client.about(&repository(), 7).unwrap_err();
        assert_eq!(none, "no issue or pull request o/n#7");
    }

    #[test]
    fn a_branch_is_named_after_its_issue() {
        assert_eq!(branch_for_issue(7, "It breaks"), "7-it-breaks");
        assert_eq!(
            branch_for_issue(7, "Can't `parse()` caf\u{e9}s"),
            "7-cant-parse-caf\u{e9}s"
        );
        assert_eq!(branch_for_issue(7, "?!"), "7");
        let long = branch_for_issue(12, &"long words ".repeat(20));
        assert_eq!(long, format!("12{}", "-long-words".repeat(5)));
    }

    #[test]
    fn a_branch_is_made_for_an_issue() {
        let node = json!({"__typename": "Issue", "id": "I_7", "title": "It breaks",
            "linkedBranches": {"nodes": [{"ref": null},
                {"ref": {"name": "7-it-breaks", "repository": {"nameWithOwner": "o/n"}}}]}});
        let of = |permission: &str| json!({"repository": {"viewerPermission": permission, "issueOrPullRequest": node}});
        let at = |oid: Value| json!({"repository": {"defaultBranchRef": oid}});
        let made = |branch: Value| json!({"createLinkedBranch": {"linkedBranch": branch}});
        let main = json!({"target": {"oid": "abc"}});
        let (mut client, sent) = client(vec![
            of("WRITE"),
            of("TRIAGE"),
            at(main.clone()),
            made(json!({"id": "LB_1"})),
            at(main),
            made(Value::Null),
            at(Value::Null),
        ]);
        let about = client.about(&repository(), 7).unwrap();
        let branch = LinkedBranch {
            repository: repository(),
            name: "7-it-breaks".into(),
        };
        assert_eq!((about.can_branch, about.branches), (true, vec![branch]));
        assert!(!client.about(&repository(), 7).unwrap().can_branch);
        let mut make = |name: &str| client.branch_from_issue(&repository(), "I_7", name);
        assert_eq!(make("7-x"), Ok(()));
        assert!(make("7-x").unwrap_err().contains("made no branch 7-x"));
        assert!(make("7-x").unwrap_err().contains("no commit"));
        let sent = sent.lock().unwrap();
        let with = json!({"issue": "I_7", "name": "7-x", "oid": "abc"});
        assert_eq!(sent[3]["variables"], with);
        assert_eq!(sent.len(), 7);
    }

    #[test]
    fn a_commit_is_of_the_pull_request_merged_as_it() {
        let pull = |number: u64, state: &str, merged: Value, of: &str| {
            json!({"number": number, "state": state, "mergeCommit": merged,
                "repository": {"nameWithOwner": of}})
        };
        let commit = |pulls: Vec<Value>| json!({"repository": {"object": {"associatedPullRequests": {"nodes": pulls}}}});
        let (closed, open) = (
            pull(1, "CLOSED", Value::Null, "o/n"),
            pull(2, "OPEN", Value::Null, "o/n"),
        );
        let with = pull(3, "MERGED", json!({"oid": "other"}), "O/N");
        let by = pull(4, "MERGED", json!({"oid": "abc"}), "o/n");
        let fork = pull(5, "MERGED", json!({"oid": "abc"}), "me/n");
        let (mut client, sent) = client(vec![
            commit(vec![
                closed.clone(),
                open.clone(),
                with.clone(),
                fork.clone(),
                by,
            ]),
            commit(vec![closed.clone(), open.clone(), with]),
            commit(vec![closed.clone(), open]),
            commit(vec![fork]),
            json!({"repository": {"object": null}}),
        ]);
        let mut of = || client.pull_of_commit(&repository(), "abc");
        assert_eq!(of(), Ok(Some(4)));
        assert_eq!(of(), Ok(Some(3)));
        assert_eq!(of(), Ok(Some(2)));
        assert_eq!(of(), Ok(None));
        assert_eq!(of(), Err("o/n has no commit abc on GitHub".into()));
        assert_eq!(sent.lock().unwrap()[0]["variables"]["sha"], "abc");
    }

    #[test]
    fn an_issue_has_its_parent_its_parts_and_what_closes_it() {
        let part = |number: u64, state: &str| {
            json!({"number": number, "title": "part", "state": state,
                "repository": {"nameWithOwner": "o/n"}})
        };
        let mut draft = part(9, "OPEN");
        draft["isDraft"] = json!(true);
        let mut merged = part(10, "MERGED");
        merged["isDraft"] = json!(false);
        let (mut client, sent) = client(vec![json!({"repository": {"viewerPermission": "READ",
            "issueOrPullRequest": {"__typename": "Issue", "id": "I_1", "locked": true,
                "issueType": {"name": "Bug"}, "duplicateOf": part(4, "OPEN"),
                "blockedBy": {"nodes": [part(6, "OPEN")]}, "blocking": {"nodes": [part(7, "CLOSED")]},
                "viewerSubscription": "SUBSCRIBED", "viewerCanSubscribe": true,
                "milestone": null, "parent": part(1, "OPEN"),
                "subIssues": {"totalCount": 60, "nodes": [part(2, "OPEN"), part(3, "CLOSED")]},
                "closedBy": {"nodes": [draft, merged]}}}})]);
        let about = client.about(&repository(), 5).unwrap();
        assert!(!about.pull && about.locked && about.deleted.is_none() && !about.can_revert);
        assert_eq!(about.subscription, Subscription::Subscribed);
        assert_eq!(about.parent.unwrap().number, 1);
        assert_eq!(about.kind.as_deref(), Some("Bug"));
        assert_eq!(about.duplicate_of.unwrap().number, 4);
        let numbers = |list: &[Linked]| list.iter().map(|l| l.number).collect::<Vec<_>>();
        assert_eq!(
            (numbers(&about.blocked_by), numbers(&about.blocking)),
            (vec![6], vec![7])
        );
        let asks = |sent: &Value| sent["query"].as_str().unwrap().contains("blockedBy");
        assert!(asks(&sent.lock().unwrap()[0]));
        assert_eq!((about.sub_issues.len(), about.sub_issue_count), (2, 60));
        let states: Vec<_> = (about.linked.iter())
            .map(|l| (l.number, l.state.as_str(), l.pull))
            .collect();
        assert_eq!(states, [(9, "draft", true), (10, "merged", true)]);

        // A server of one's own may not have them.
        let mut server = Repository::new("o", "n");
        server.host = "ghe.example.com".into();
        let old = Client::new(Box::new(move |body| {
            assert!(!asks(&body));
            Ok(json!({"data": {"repository": {"issueOrPullRequest": null}}}))
        }));
        let gone = old.with_host("ghe.example.com").about(&server, 5);
        assert_eq!(
            gone,
            Err("no issue or pull request ghe.example.com/o/n#5".into())
        );
    }

    #[test]
    fn what_is_done_is_sent_as_github_names_it() {
        let (mut client, sent) = client(vec![
            json!({"repository": {"milestones": {"nodes":
                [{"id": "MI_1", "number": 1, "title": "next"}]}}}),
            json!({}),
            json!({}),
            json!({}),
            json!({}),
            json!({}),
            json!({}),
            json!({}),
            json!({"revertPullRequest": {"revertPullRequest": {"number": 12}}}),
        ]);
        let next = client.milestones(&repository()).unwrap();
        assert_eq!(next[0].title, "next");
        let pull = About {
            id: "PR_1".into(),
            pull: true,
            ..About::default()
        };
        let issue = About {
            id: "I_1".into(),
            ..About::default()
        };
        client.set_milestone(&pull, Some("MI_1")).unwrap();
        client.set_milestone(&issue, None).unwrap();
        client
            .subscribe("PR_1", Subscription::Participating)
            .unwrap();
        client.set_locked("PR_1", true).unwrap();
        client.set_locked("PR_1", false).unwrap();
        client.hide_comment("C_1", Some("OFF_TOPIC")).unwrap();
        client.hide_comment("C_1", None).unwrap();
        assert_eq!(client.revert("PR_1"), Ok(12));
        let deleted = Deleted {
            repository: "R_1".into(),
            branch: "a/fix".into(),
            oid: "abc".into(),
        };
        client.restore_branch(&deleted).unwrap();
        client.enqueue("PR_1", "abc").unwrap();
        client.dequeue("PR_1").unwrap();
        let odd = client.hide_comment("C_1", Some("BORING")).unwrap_err();
        assert_eq!(odd, "no reason BORING to hide a comment");
        assert!(client.revert("PR_1").is_err(), "no number in the answer");

        let sent = sent.lock().unwrap();
        let expected = [
            (
                "updatePullRequest(",
                json!({"id": "PR_1", "milestone": "MI_1"}),
            ),
            ("updateIssue(", json!({"id": "I_1", "milestone": null})),
            (
                "updateSubscription(",
                json!({"id": "PR_1", "state": "UNSUBSCRIBED"}),
            ),
            ("lockLockable(", json!({"id": "PR_1"})),
            ("unlockLockable(", json!({"id": "PR_1"})),
            ("minimizeComment(", json!({"id": "C_1", "why": "OFF_TOPIC"})),
            ("unminimizeComment(", json!({"id": "C_1"})),
            ("revertPullRequest(", json!({"pull": "PR_1"})),
            (
                "createRef(",
                json!({"repository": "R_1", "oid": "abc", "name": "refs/heads/a/fix"}),
            ),
            (
                "enqueuePullRequest(",
                json!({"pull": "PR_1", "head": "abc"}),
            ),
            ("dequeuePullRequest(", json!({"pull": "PR_1"})),
        ];
        for (body, (mutation, variables)) in sent[1..].iter().zip(&expected) {
            let query = body["query"].as_str().unwrap();
            assert!(
                query.contains(&format!(" {mutation}")),
                "{mutation} {query}"
            );
            assert_eq!(&body["variables"], variables, "{mutation}");
        }
    }

    #[test]
    fn a_hidden_comment_says_why() {
        let read = |node: Value| hiding(&node);
        assert_eq!(read(json!({})), Hiding::default());
        let hidden = json!({"isMinimized": true, "minimizedReason": "off-topic",
            "viewerCanMinimize": true});
        assert_eq!(read(hidden).hidden.as_deref(), Some("off-topic"));
        let unsaid = json!({"isMinimized": true, "minimizedReason": null});
        assert_eq!(read(unsaid).hidden.as_deref(), Some("hidden"));
    }

    /// A client whose first answer is lost, then answers `then`, and what it was sent.
    fn losing(then: Value) -> (Client, Arc<Mutex<Vec<Value>>>) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let seen = sent.clone();
        let client = Client::new(Box::new(move |body| {
            let mut seen = seen.lock().unwrap();
            seen.push(body);
            match seen.len() {
                1 => Err("GitHub did not answer: timeout".into()),
                _ => Ok(json!({ "data": then })),
            }
        }));
        (client, sent)
    }

    #[test]
    fn a_revert_whose_answer_was_lost_is_looked_for() {
        let nodes = |title: &str, mine: bool, at: &str| {
            json!({"node": {"title": "Fix", "repository": {"pullRequests": {"nodes": [
                {"number": 20, "title": title, "createdAt": at, "viewerDidAuthor": mine}]}}}})
        };
        let now = jiff::Timestamp::now().to_string();
        let (mut client, sent) = losing(nodes("Revert \"Fix\"", true, &now));
        assert_eq!(client.revert("PR_1"), Ok(20));
        assert!(
            sent.lock().unwrap()[1]["query"]
                .as_str()
                .unwrap()
                .contains("pullRequests(")
        );
        // Another's, an older one, and one of another title are not it.
        let old = "2020-01-01T00:00:00Z";
        for (title, mine, at) in [
            ("Revert \"Fix\"", false, now.as_str()),
            ("Revert \"Fix\"", true, old),
            ("Revert \"Other\"", true, now.as_str()),
        ] {
            let (mut client, _) = losing(nodes(title, mine, at));
            let error = client.revert("PR_1").unwrap_err();
            assert!(error.contains("did not answer"), "{error}");
        }
    }
}
