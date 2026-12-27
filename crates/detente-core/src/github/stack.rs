//! The pull requests a pull request is stacked with (REVIEW-1): those of its stack on GitHub, or
//! where it is in none, the open ones whose branch it is opened into and those opened into its
//! branch. Linking them as a stack, and merging one with those below it.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{
    CHECKS_STATE_FIELDS, Client, GITHUB, MERGE_FIELDS, MergeMethod, MergeState, PullRequest,
    PullState, PullSummary, Repository, RestMethod, Reviews, UNLISTED, merge_state, timeline,
};

/// A pull request's place in a stack on GitHub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackPlace {
    /// The stack's number in the repository.
    pub stack: u64,
    /// From 1, the one opened into the stack's base branch.
    pub position: u64,
    pub size: u64,
}

impl StackPlace {
    /// The fields of a pull request [`StackPlace::read`] reads.
    const FIELDS: &str = "stackEntry { position stack { number size } }";

    /// `2 of 3 in stack 9`, or nothing for one in none.
    pub(super) fn text(place: Option<StackPlace>) -> String {
        place.map_or(String::new(), |place| {
            let (at, size, stack) = (place.position, place.size, place.stack);
            format!("{at} of {size} in stack {stack}")
        })
    }

    pub(super) fn read(node: &Value) -> Option<StackPlace> {
        let entry = &node["stackEntry"];
        Some(StackPlace {
            stack: entry["stack"]["number"].as_u64()?,
            position: entry["position"].as_u64()?,
            size: entry["stack"]["size"].as_u64()?,
        })
    }
}

/// The branches of a listed pull request, by which one is stacked on another.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Branches {
    /// The one it is opened into, and the one it is from.
    pub base: String,
    pub head: String,
    /// Whether none is stacked on it: its branch is a fork's, or the default one, which a
    /// release may be from.
    #[serde(skip)]
    pub apart: bool,
}

impl Branches {
    /// The fields of a pull request [`Branches::read`] reads.
    pub(super) const FIELDS: &str = "baseRefName headRefName isCrossRepository \
         baseRepository { defaultBranchRef { name } }";

    pub(super) fn read(node: &Value) -> Option<Branches> {
        let base = node["baseRefName"].as_str()?.to_owned();
        let head = node["headRefName"].as_str()?.to_owned();
        let default = node["baseRepository"]["defaultBranchRef"]["name"].as_str();
        let fork = node["isCrossRepository"].as_bool() == Some(true);
        Some(Branches {
            apart: fork || default == Some(&head),
            base,
            head,
        })
    }

    /// Whether the pull request of these is stacked on the one of `other`, of the same repository.
    pub fn on(&self, other: &Branches) -> bool {
        !other.apart && self.base == other.head && self != other
    }
}

/// The order that lists stacked pull requests together, where the first of each stack was: of
/// `count`, each `on` another or none. The lowest of a stack is first, then what is on it; with
/// `highest_first` they are the other way around.
pub fn stack_order(
    count: usize,
    on: impl Fn(usize) -> Option<usize>,
    highest_first: bool,
) -> Vec<usize> {
    let below: Vec<Option<usize>> = (0..count).map(on).collect();
    let mut order = Vec::with_capacity(count);
    let mut placed = vec![false; count];
    for first in 0..count {
        // Down to the lowest of its stack. One that goes in a circle ends anywhere in it.
        let lowest = (0..count).fold(first, |at, _| below[at].unwrap_or(at));
        // Then what is on it, on that, and so on.
        let start = order.len();
        let mut left = vec![lowest];
        while let Some(at) = left.pop() {
            if !std::mem::replace(&mut placed[at], true) {
                order.push(at);
                let above = (0..count).filter(|&p| below[p] == Some(at));
                match highest_first {
                    true => left.extend(above),
                    false => left.extend(above.rev()),
                }
            }
        }
        if highest_first {
            order[start..].reverse();
        }
    }
    order
}

/// `pulls`, open ones of a repository, with those of a stack together, the highest first.
pub(super) fn by_stack(pulls: Vec<PullSummary>) -> Vec<PullSummary> {
    let on = |at: usize| {
        let branches = pulls[at].branches.as_ref()?;
        (pulls.iter()).position(|p| p.branches.as_ref().is_some_and(|b| branches.on(b)))
    };
    let order = stack_order(pulls.len(), on, true);
    let mut pulls: Vec<Option<PullSummary>> = pulls.into_iter().map(Some).collect();
    order
        .into_iter()
        .filter_map(|at| pulls[at].take())
        .collect()
}

/// A pull request of a stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stacked {
    pub number: u64,
    pub title: String,
    pub author: Option<String>,
    pub state: PullState,
    pub draft: bool,
    /// The branch it is opened into, and the one it is from.
    pub base_ref: String,
    pub head_ref: String,
    pub additions: u64,
    pub deletions: u64,
    /// As [`PullRequest::checks_state`] and [`PullRequest::merge_state`].
    pub checks_state: Option<String>,
    pub merge_state: Option<MergeState>,
    pub reviews: Reviews,
    /// Its own place in a stack on GitHub.
    pub place: Option<StackPlace>,
    /// Whether it is from a fork, which no stack on GitHub takes.
    pub fork: bool,
}

impl Stacked {
    /// What GitHub holds against merging it, for those above it, which merge with it.
    pub fn blocked(&self) -> Option<&'static str> {
        if self.state != PullState::Open {
            return None;
        }
        Some(match self.merge_state {
            _ if self.draft => "a draft",
            Some(MergeState::Conflicts) => "conflicts",
            _ if self.reviews.changes_requested > 0 => "changes requested",
            Some(MergeState::Blocked) => "blocked",
            Some(MergeState::Behind) => "behind the branch below",
            _ => return None,
        })
    }
}

/// The pull request that was merged from the branch another is opened into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landed {
    pub number: u64,
    /// The branch it was merged into.
    pub base_ref: String,
}

/// The pull requests around one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stack {
    /// Those it stands on, the lowest first.
    pub below: Vec<Stacked>,
    /// Those standing on it, the nearest first. Outside a stack on GitHub several may be opened
    /// into one branch.
    pub above: Vec<Stacked>,
    /// Its place in a stack on GitHub; `None` where they only follow from their branches.
    pub place: Option<StackPlace>,
    /// Whether the host has stacks to link them in.
    pub linkable: bool,
    /// The one that was merged from the branch it is opened into, which has nothing new since:
    /// what is merged there now goes no further.
    pub landed: Option<Landed>,
}

/// How the pull requests of a [`Stack`] that GitHub has in none are linked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Joining {
    /// A stack of these, the lowest first.
    New(Vec<u64>),
    /// These added on top of a stack, the lowest first.
    Add { stack: u64, pulls: Vec<u64> },
}

impl Stack {
    pub fn is_empty(&self) -> bool {
        self.below.is_empty() && self.above.is_empty() && self.place.is_none()
    }

    /// Which one of them all it is, from 1 for the lowest, and how many there are.
    pub fn at(&self) -> (usize, usize) {
        let at = self.below.len() + 1;
        (at, at + self.above.len())
    }

    /// The open ones below, which merge with it when they are in one stack on GitHub.
    pub fn merges_with(&self) -> impl Iterator<Item = &Stacked> {
        let linked = self.place.is_some();
        (self.below.iter()).filter(move |p| linked && p.state == PullState::Open)
    }

    /// The open ones opened into its own branch.
    pub fn standing(&self) -> impl Iterator<Item = &Stacked> {
        let own = self.above.first().map(|p| p.base_ref.as_str());
        (self.above.iter()).filter(move |p| p.state == PullState::Open && own == Some(&p.base_ref))
    }

    /// Whether its branch has to stay once it is merged: GitHub opens those above it in a stack
    /// there into its base by itself. Those not linked are opened into it as the branch goes
    /// ([`Client::delete_merged_branch`]).
    pub fn keeps_branch(&self) -> bool {
        self.standing().any(|p| p.place.is_some())
    }

    /// How to link the ones not linked, with `pull` the one they are around: none when all are,
    /// or when they are no single line of open pull requests of the repository.
    pub fn joining(&self, pull: &PullRequest) -> Option<Joining> {
        if !self.linkable || pull.state != PullState::Open {
            return None;
        }
        let own = pull.own_branch();
        let around = |p: &Stacked| (p.number, p.base_ref.clone(), p.head_ref.clone(), p.place);
        let line: Vec<_> = (self.below.iter().map(around))
            .chain([(
                pull.number,
                pull.base_ref.clone(),
                pull.head_ref.clone(),
                self.place,
            )])
            .chain(self.above.iter().map(around))
            .collect();
        // The linked ones, if any, are the lowest, up to the top of their stack.
        let linked = line.iter().take_while(|p| p.3.is_some()).count();
        let (stack, free) = line.split_at(linked);
        let top = stack.last();
        let topped = top.and_then(|p| p.3).is_none_or(|p| p.position == p.size);
        // A stack done merging takes no more: a merged one is followed by a new stack.
        let from = linked.saturating_sub(1);
        let straight = line[from..].windows(2).all(|two| two[1].1 == two[0].2);
        let open = (self.below.iter().chain(&self.above))
            .filter(|p| p.place.is_none())
            .all(|p| p.state == PullState::Open && !p.fork);
        let fresh = free.iter().all(|p| p.3.is_none());
        if free.is_empty() || !own || !topped || !straight || !open || !fresh {
            return None;
        }
        let pulls: Vec<u64> = free.iter().map(|p| p.0).collect();
        match top.and_then(|p| p.3) {
            Some(place) => Some(Joining::Add {
                stack: place.stack,
                pulls,
            }),
            None if pulls.len() > 1 => Some(Joining::New(pulls)),
            None => None,
        }
    }
}

/// What came of asking GitHub to merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Merging {
    Merged,
    /// Put in the merge queue.
    Queued,
    /// Still being merged: ask of it again ([`Client::merging`]).
    Pending(String),
}

/// The most steps followed each way.
const STEPS: usize = 20;

/// The most branches followed in one step up.
const BRANCHES: usize = 10;

impl Client {
    /// Whether the host has stacks of pull requests: github.com, and the tenants on ghe.com. A
    /// GitHub Enterprise Server without them refuses a query that names one.
    pub(super) fn has_stacks(&self) -> bool {
        self.is_cloud()
    }

    /// Whether the host is one GitHub runs, which has what GitHub added last.
    pub(super) fn is_cloud(&self) -> bool {
        self.host == GITHUB || self.host.ends_with(".ghe.com")
    }

    /// The fields [`StackPlace::read`] reads, where the host has them.
    pub(super) fn place_fields(&self) -> &'static str {
        match self.has_stacks() {
            true => StackPlace::FIELDS,
            false => "",
        }
    }

    /// The pull requests `pull` is stacked with: its stack on GitHub and the open ones opened
    /// into its top, else the open ones by their branches, a step each way for each request.
    /// One opened into the default branch is the lowest.
    pub fn stack(&mut self, pull: &PullRequest) -> Result<Stack, String> {
        self.owns(&pull.repository)?;
        let mut stack = Stack {
            linkable: self.has_stacks(),
            ..Stack::default()
        };
        let mut seen = HashSet::from([pull.number]);
        let mut down = Some(pull.base_ref.clone()).filter(|name| !name.is_empty());
        // A fork's branch is none others can be opened into.
        let mut up = Vec::new();
        if pull.own_branch() {
            up.push(pull.head_ref.clone());
        }
        let mut linked = self.has_stacks();
        for _ in 0..STEPS {
            if down.is_none() && up.is_empty() && !linked {
                break;
            }
            let data = self.stack_step(pull, down.as_deref(), &up, linked)?;
            if std::mem::take(&mut linked) && stack.take_linked(&data["pullRequest"]) {
                down = None;
                seen.extend((stack.below.iter().chain(&stack.above)).map(|p| p.number));
                // What was read above is of its own branch: those on the top are read next.
                if let Some(top) = stack.above.last() {
                    let open = top.state == PullState::Open;
                    up = open.then(|| top.head_ref.clone()).into_iter().collect();
                    continue;
                }
            }
            let default = data["defaultBranchRef"]["name"].as_str();
            if default != Some(&pull.base_ref) && stack.landed.is_none() {
                stack.landed = landed(&data);
            }
            let read = |name: &str| -> Vec<Stacked> {
                (data[name]["nodes"].as_array().into_iter().flatten())
                    .filter_map(stacked)
                    .collect()
            };
            let base = down.take().filter(|base| default != Some(base));
            let under = read("down").into_iter().find(|p| !p.fork);
            if let (Some(_), Some(under)) = (base, under)
                && seen.insert(under.number)
            {
                stack.landed = None;
                down = Some(under.base_ref.clone());
                stack.below.insert(0, under);
            }
            let mut next = Vec::new();
            for (i, head) in std::mem::take(&mut up).iter().enumerate() {
                // All pull requests are opened into the default branch.
                if default == Some(head) {
                    continue;
                }
                for over in read(&format!("up{i}")) {
                    if seen.insert(over.number) {
                        if !over.fork {
                            next.push(over.head_ref.clone());
                        }
                        stack.above.push(over);
                    }
                }
            }
            next.truncate(BRANCHES);
            up = next;
        }
        Ok(stack)
    }

    /// The open pull requests from the branch `down`, those into each of `up`, and the stack
    /// `pull` is in when `linked`.
    fn stack_step(
        &mut self,
        pull: &PullRequest,
        down: Option<&str>,
        up: &[String],
        linked: bool,
    ) -> Result<Value, String> {
        let fields = format!(
            "number title isDraft isCrossRepository baseRefName headRefName additions deletions \
             author {{ login ... on User {{ name }} }} {MERGE_FIELDS} {} {CHECKS_STATE_FIELDS} {}",
            Reviews::FIELDS,
            self.place_fields()
        );
        let mut variables = Map::new();
        variables.insert("owner".into(), json!(pull.repository.owner));
        variables.insert("name".into(), json!(pull.repository.name));
        let (mut declared, mut asked) = (String::new(), String::new());
        if linked {
            variables.insert("number".into(), json!(pull.number));
            declared.push_str(", $number: Int!");
            asked.push_str(
                " pullRequest(number: $number) { stackEntry { position stack { number size \
                 entries(first: 100) { nodes { position pullRequest { ...stacked } } } } } }",
            );
        }
        if let Some(down) = down {
            variables.insert("down".into(), json!(down));
            declared.push_str(", $down: String!");
            asked.push_str(
                " down: pullRequests(states: OPEN, headRefName: $down, first: 10) \
                 { nodes { ...stacked } }",
            );
            if down == pull.base_ref {
                variables.insert("at".into(), json!(format!("refs/heads/{down}")));
                declared.push_str(", $at: String!");
                asked.push_str(
                    " landed: pullRequests(states: MERGED, headRefName: $down, first: 10) \
                     { nodes { number baseRefName headRefOid isCrossRepository } } \
                     base: ref(qualifiedName: $at) { target { oid } }",
                );
            }
        }
        for (i, up) in up.iter().enumerate() {
            variables.insert(format!("up{i}"), json!(up));
            declared.push_str(&format!(", $up{i}: String!"));
            asked.push_str(&format!(
                " up{i}: pullRequests(states: OPEN, baseRefName: $up{i}, first: 10, \
                 orderBy: {{field: CREATED_AT, direction: ASC}}) {{ nodes {{ ...stacked }} }}"
            ));
        }
        let query = format!(
            "query($owner: String!, $name: String!{declared}) {{ \
             repository(owner: $owner, name: $name) {{ defaultBranchRef {{ name }}{asked} }} }} \
             fragment stacked on PullRequest {{ {fields} }}"
        );
        // A token that may not read the checks sees the stack without them.
        let mut data = self.graphql_skipping(&query, Value::Object(variables), UNLISTED)?;
        Ok(data["repository"].take())
    }

    /// Links `joining`'s pull requests of `repository` on GitHub.
    pub fn link_stack(&mut self, repository: &Repository, joining: &Joining) -> Result<(), String> {
        let (path, pulls) = match joining {
            Joining::New(pulls) => ("stacks".to_owned(), pulls),
            Joining::Add { stack, pulls } => (format!("stacks/{stack}/add"), pulls),
        };
        let body = Some(json!({ "pull_requests": pulls }));
        self.ask_repository(repository, RestMethod::Post(body), &path)
            .map(drop)
    }

    /// Takes the pull requests of stack `number` that are not merged or queued out of it.
    pub fn unstack(&mut self, repository: &Repository, number: u64) -> Result<(), String> {
        let path = format!("stacks/{number}/unstack");
        self.ask_repository(repository, RestMethod::Post(None), &path)
            .map(drop)
    }

    /// Deletes the branch `name` with node id `branch` of `repository`, whose pull request, with
    /// node id `pull`, was merged into `base`. Refused when it has commits pushed since, which the
    /// merge does not have. The open ones opened into the branch are opened into `base` first, as
    /// on GitHub's own page: without the branch they would be closed. Returns their numbers.
    pub fn delete_merged_branch(
        &mut self,
        repository: &Repository,
        pull: &str,
        branch: &str,
        name: &str,
        base: &str,
    ) -> Result<Vec<u64>, String> {
        self.owns(repository)?;
        let query = "query($owner: String!, $name: String!, $branch: String!, $pull: ID!) { \
             node(id: $pull) { ... on PullRequest { headRefOid headRef { target { oid } } } } \
             repository(owner: $owner, name: $name) { \
             pullRequests(states: OPEN, baseRefName: $branch, first: 100) { \
             nodes { id number } } } }";
        let Repository {
            owner, name: of, ..
        } = repository;
        let variables = json!({ "owner": owner, "name": of, "branch": name, "pull": pull });
        // Nothing is deleted yet when one of these fails.
        let data = (self.graphql(query, variables))
            .map_err(|e| format!("what is opened into it could not be read: {e}"))?;
        // What was merged stays the pull request's head, whatever is pushed after.
        let merged = data["node"]["headRefOid"].as_str();
        let now = data["node"]["headRef"]["target"]["oid"].as_str();
        if merged.is_some() && now.is_some() && merged != now {
            return Err(
                "it has commits pushed since the merge: delete it on GitHub if they can go".into(),
            );
        }
        let nodes = data["repository"]["pullRequests"]["nodes"].as_array();
        let mut moved = Vec::new();
        // Those moved by then are said with what failed.
        let failed = |error: String, moved: &[u64]| match moved {
            [] => error,
            moved => {
                let moved: Vec<String> = moved.iter().map(|n| format!("#{n}")).collect();
                format!("{error}; now opened into {base}: {}", moved.join(", "))
            }
        };
        for node in nodes.into_iter().flatten() {
            let (Some(id), Some(number)) = (node["id"].as_str(), node["number"].as_u64()) else {
                continue;
            };
            self.update_pull(id, None, None, Some(base)).map_err(|e| {
                let error = format!("#{number} could not be opened into {base} instead: {e}");
                failed(error, &moved)
            })?;
            moved.push(number);
        }
        self.delete_ref(branch).map_err(|e| failed(e, &moved))?;
        Ok(moved)
    }

    /// Merges pull request `number`, of a stack, and the open ones below it when its head is
    /// still `head`: by `method`, the commit titled and worded as `message` when given, or
    /// through the merge queue without one. The other ways to merge refuse one of a stack.
    pub fn merge_stacked(
        &mut self,
        repository: &Repository,
        number: u64,
        head: &str,
        method: Option<MergeMethod>,
        message: Option<(&str, &str)>,
    ) -> Result<Merging, String> {
        let mut body = json!({ "sha": head });
        match method {
            Some(method) => {
                body["merge_action"] = json!("direct_merge");
                body["merge_method"] = json!(method.graphql().to_lowercase());
            }
            None => body["merge_action"] = json!("merge_queue"),
        }
        if let (Some(_), Some((title, text))) = (method, message) {
            body["commit_title"] = json!(title);
            body["commit_message"] = json!(text);
        }
        let path = format!("pulls/{number}/merge-async");
        let answer = self.ask_repository(repository, RestMethod::Put(body), &path)?;
        merging(&answer)
    }

    /// What came of the merge of pull request `number` that was [`Merging::Pending`] as `id`.
    pub fn merging(
        &mut self,
        repository: &Repository,
        number: u64,
        id: &str,
    ) -> Result<Merging, String> {
        let path = format!("pulls/{number}/merge-async/{id}");
        let answer = self.ask_repository(repository, RestMethod::Get, &path)?;
        merging(&answer)
    }

    fn ask_repository(
        &mut self,
        repository: &Repository,
        method: RestMethod,
        path: &str,
    ) -> Result<Vec<u8>, String> {
        self.owns(repository)?;
        let Repository { owner, name, .. } = repository;
        self.rest(method, &format!("/repos/{owner}/{name}/{path}"))
    }
}

/// What GitHub's `answer` says of a merge asked for.
fn merging(answer: &[u8]) -> Result<Merging, String> {
    let answer: Value =
        serde_json::from_slice(answer).map_err(|e| format!("GitHub's answer was not read: {e}"))?;
    let details = &answer["details"];
    let said = details["message"].as_str();
    match answer["status"].as_str() {
        Some("merged") => Ok(Merging::Merged),
        Some("enqueued") => Ok(Merging::Queued),
        Some("pending") => match details["uuid"].as_str() {
            Some(id) => Ok(Merging::Pending(id.to_owned())),
            None => Err("GitHub is merging it, and did not say as what".into()),
        },
        _ => Err(said.unwrap_or("GitHub did not merge it").to_owned()),
    }
}

impl Stack {
    /// Takes the stack on GitHub the pull request `node` is in. Returns whether it is in one.
    fn take_linked(&mut self, node: &Value) -> bool {
        self.place = StackPlace::read(node);
        let Some(place) = self.place else {
            return false;
        };
        let entries = node["stackEntry"]["stack"]["entries"]["nodes"].as_array();
        let mut entries: Vec<(u64, Stacked)> = (entries.into_iter().flatten())
            .filter_map(|e| Some((e["position"].as_u64()?, stacked(&e["pullRequest"])?)))
            .collect();
        entries.sort_by_key(|(position, _)| *position);
        for (position, pull) in entries {
            match position.cmp(&place.position) {
                std::cmp::Ordering::Less => self.below.push(pull),
                std::cmp::Ordering::Equal => {}
                std::cmp::Ordering::Greater => self.above.push(pull),
            }
        }
        true
    }
}

/// The merged pull request from the branch `data` was asked about, when it is the only one and
/// nothing came to the branch since: one that is merged again and again goes on.
fn landed(data: &Value) -> Option<Landed> {
    let ours: Vec<&Value> = (data["landed"]["nodes"].as_array().into_iter().flatten())
        .filter(|p| p["isCrossRepository"].as_bool() != Some(true))
        .collect();
    let [merged] = ours[..] else {
        return None;
    };
    let at = data["base"]["target"]["oid"].as_str()?;
    (merged["headRefOid"].as_str() == Some(at)).then_some(())?;
    Some(Landed {
        number: merged["number"].as_u64()?,
        base_ref: merged["baseRefName"].as_str()?.to_owned(),
    })
}

/// A pull request read.
fn stacked(node: &Value) -> Option<Stacked> {
    let text = |name: &str| node[name].as_str().map(str::to_owned);
    Some(Stacked {
        number: node["number"].as_u64()?,
        title: text("title")?,
        author: timeline::handle(&node["author"]),
        state: match node["state"].as_str() {
            Some("MERGED") => PullState::Merged,
            Some("CLOSED") => PullState::Closed,
            _ => PullState::Open,
        },
        draft: node["isDraft"].as_bool() == Some(true),
        base_ref: text("baseRefName")?,
        head_ref: text("headRefName")?,
        additions: node["additions"].as_u64().unwrap_or(0),
        deletions: node["deletions"].as_u64().unwrap_or(0),
        checks_state: timeline::checks(node).0,
        merge_state: merge_state(node),
        reviews: Reviews::read(node),
        place: StackPlace::read(node),
        fork: node["isCrossRepository"].as_bool() == Some(true),
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::github::Repository;

    /// Open pull requests as (number, branch, base, from a fork).
    type Open = &'static [(u64, &'static str, &'static str, bool)];

    /// The stack of the first of `open`, and how many requests it took.
    fn stack_of(open: Open) -> (Vec<u64>, Vec<u64>, usize) {
        let sent = Arc::new(Mutex::new(0));
        let count = sent.clone();
        let mut client = Client::new(Box::new(move |body: Value| {
            *count.lock().unwrap() += 1;
            let asked = body["variables"].as_object().unwrap();
            let mut data = json!({ "defaultBranchRef": { "name": "main" } });
            for (name, branch) in asked {
                if ["owner", "name", "number", "at"].contains(&name.as_str()) {
                    continue;
                }
                let of = |pull: &&(u64, &str, &str, bool)| match name.as_str() {
                    "down" => pull.1 == branch,
                    _ => pull.2 == branch,
                };
                let nodes: Vec<Value> = (open.iter().filter(of))
                    .map(|(number, head, base, fork)| {
                        json!({ "number": number, "title": "T", "author": null, "isDraft": false,
                            "isCrossRepository": fork, "baseRefName": base, "headRefName": head })
                    })
                    .collect();
                data[name] = json!({ "nodes": nodes });
            }
            Ok(json!({ "data": { "repository": data } }))
        }));
        let (number, head, base, fork) = open[0];
        let mut pull = PullRequest::unread(Repository::new("o", "n"), number);
        (pull.head_ref, pull.base_ref) = (head.into(), base.into());
        pull.head_repository = Some(if fork { "me/n" } else { "o/n" }.into());
        let stack = client.stack(&pull).unwrap();
        let numbers = |of: Vec<Stacked>| of.into_iter().map(|p| p.number).collect();
        let sent = *sent.lock().unwrap();
        (numbers(stack.below), numbers(stack.above), sent)
    }

    #[test]
    fn a_stack_is_followed_down_to_the_default_branch_and_up_each_branch() {
        // main <- a (1) <- b (2) <- c (3) <- d (4) and e (5) <- f (6)
        let open: Open = &[
            (3, "c", "b", false),
            (1, "a", "main", false),
            (2, "b", "a", false),
            (4, "d", "c", false),
            (5, "e", "c", false),
            (6, "f", "e", false),
            // Not of the stack: a fork's branch of the same name, and another into main.
            (7, "b", "main", true),
            (8, "x", "main", false),
        ];
        assert_eq!(stack_of(open), (vec![1, 2], vec![4, 5, 6], 3));
    }

    #[test]
    fn one_alone_takes_one_request() {
        let none = (vec![], vec![], 1);
        // `main` is also what a release is from.
        let open: Open = &[
            (1, "a", "main", false),
            (2, "main", "release", false),
            (3, "b", "main", false),
        ];
        assert_eq!(stack_of(open), none);
        // A fork's branch is not the one others are opened into.
        assert_eq!(
            stack_of(&[(1, "a", "main", true), (2, "b", "a", false)]),
            none
        );
    }

    #[test]
    fn a_circle_ends() {
        let open: Open = &[(1, "a", "b", false), (2, "b", "a", false)];
        assert_eq!(stack_of(open), (vec![2], vec![], 2));
    }

    /// `pulls` as (number, branch, base, apart), in the order [`by_stack`] gives them.
    fn ordered(pulls: Open) -> Vec<u64> {
        let pulls = pulls
            .iter()
            .map(|&(number, head, base, apart)| PullSummary {
                number,
                branches: Some(Branches {
                    base: base.into(),
                    head: head.into(),
                    apart,
                }),
                ..PullSummary::default()
            });
        by_stack(pulls.collect()).iter().map(|p| p.number).collect()
    }

    #[test]
    fn listed_stacks_are_kept_together_the_highest_first() {
        // The stack 3 on 2 on 1 is where 2 was; 9 is alone.
        let open: Open = &[
            (9, "x", "main", false),
            (2, "b", "a", false),
            (8, "y", "main", false),
            (1, "a", "main", false),
            (3, "c", "b", false),
        ];
        assert_eq!(ordered(open), [9, 3, 2, 1, 8]);
        // Two on one: each with what is on it, then the one.
        let open: Open = &[
            (1, "a", "main", false),
            (2, "b", "a", false),
            (4, "d", "a", false),
            (5, "e", "d", false),
        ];
        assert_eq!(ordered(open), [2, 5, 4, 1]);
        // Not on a fork's branch of the name, nor on the merge of `main` into a release.
        let open: Open = &[
            (1, "a", "main", true),
            (2, "b", "a", false),
            (3, "main", "release", true),
        ];
        assert_eq!(ordered(open), [1, 2, 3]);
        // To review them, the lowest first.
        let below = [None, Some(0), Some(0), Some(2)];
        assert_eq!(stack_order(4, |at| below[at], false), [0, 1, 2, 3]);
        assert_eq!(stack_order(4, |at| below[at], true), [1, 3, 2, 0]);
        let below = [Some(2), None, None, Some(0)];
        assert_eq!(stack_order(4, |at| below[at], false), [2, 0, 3, 1]);
        // In a circle each is listed once.
        let mut circle = ordered(&[(1, "a", "b", false), (2, "b", "a", false)]);
        circle.sort_unstable();
        assert_eq!(circle, [1, 2]);
        // Without their branches they stay as they were.
        let plain = |number| PullSummary {
            number,
            ..PullSummary::default()
        };
        let pulls = vec![plain(2), plain(1)];
        assert_eq!(by_stack(pulls.clone()), pulls);
    }

    #[test]
    fn a_listed_pull_request_has_its_branches() {
        let node = |fork: bool, head: &str| {
            json!({ "baseRefName": "main", "headRefName": head, "isCrossRepository": fork,
                "baseRepository": { "defaultBranchRef": { "name": "main" } } })
        };
        let apart = |fork, head| Branches::read(&node(fork, head)).unwrap().apart;
        assert!(!apart(false, "fix"));
        assert!(apart(true, "fix"));
        assert!(apart(false, "main"));
        assert_eq!(Branches::read(&json!({})), None);
    }

    /// A pull request of the tests: number, branch, base.
    fn node(number: u64, head: &str, base: &str) -> Value {
        json!({ "number": number, "title": format!("T{number}"), "author": { "login": "a" },
            "isDraft": false, "isCrossRepository": false, "baseRefName": base,
            "headRefName": head, "state": "OPEN", "additions": 3, "deletions": 1,
            "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN",
            "latestOpinionatedReviews": { "nodes": [{ "state": "APPROVED" }] },
            "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "SUCCESS" }}}]}})
    }

    fn placed(mut node: Value, position: u64, size: u64) -> Value {
        node["stackEntry"] =
            json!({ "position": position, "stack": { "number": 9, "size": size } });
        node
    }

    fn shown(number: u64, head: &str, base: &str) -> PullRequest {
        let mut pull = PullRequest::unread(Repository::new("o", "n"), number);
        (pull.head_ref, pull.base_ref) = (head.into(), base.into());
        pull.head_repository = Some("o/n".into());
        pull
    }

    #[test]
    fn a_stack_on_github_is_taken_as_it_is_with_what_is_opened_into_its_top() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let asked = sent.clone();
        // On GitHub: main <- a (1, merged) <- b (2) <- c (3). Then d (4) is opened into c.
        let mut merged = placed(node(1, "a", "main"), 1, 3);
        merged["state"] = json!("MERGED");
        let entries: Vec<Value> = [
            placed(node(3, "c", "b"), 3, 3),
            placed(node(2, "b", "main"), 2, 3),
            merged,
        ]
        .into_iter()
        .map(|p| json!({ "position": p["stackEntry"]["position"], "pullRequest": p }))
        .collect();
        let mut client = Client::new(Box::new(move |body: Value| {
            let variables = &body["variables"];
            asked.lock().unwrap().push(variables.clone());
            let up = &variables["up0"];
            let mut data = json!({ "defaultBranchRef": { "name": "main" }, "down": {"nodes": []} });
            if variables["number"] == 2 {
                data["pullRequest"] = json!({ "stackEntry": { "position": 2, "stack":
                    { "number": 9, "size": 3, "entries": { "nodes": entries } } } });
            }
            data["up0"] = match up.as_str() {
                Some("b") => json!({ "nodes": [node(3, "c", "b")] }),
                Some("c") => json!({ "nodes": [node(4, "d", "c")] }),
                _ => json!({ "nodes": [] }),
            };
            Ok(json!({ "data": { "repository": data } }))
        }));
        let pull = shown(2, "b", "main");
        let stack = client.stack(&pull).unwrap();
        let numbers = |of: &[Stacked]| of.iter().map(|p| p.number).collect::<Vec<_>>();
        assert_eq!(
            (numbers(&stack.below), numbers(&stack.above)),
            (vec![1], vec![3, 4])
        );
        assert_eq!(
            stack.place.map(|p| (p.stack, p.position, p.size)),
            Some((9, 2, 3))
        );
        let over = &stack.above[0];
        assert_eq!((over.additions, over.deletions), (3, 1));
        assert_eq!(over.checks_state.as_deref(), Some("success"));
        assert_eq!(
            (over.reviews.approved, over.merge_state),
            (1, Some(MergeState::Clean))
        );
        assert_eq!(stack.below[0].state, PullState::Merged);
        assert_eq!(stack.merges_with().count(), 0, "it is merged already");
        // Asked for the stack, then for what is on its top, and on that.
        let ups: Vec<Value> = (sent.lock().unwrap().iter())
            .map(|v| v["up0"].clone())
            .collect();
        assert_eq!(ups, ["b", "c", "d"]);
        let add = Joining::Add {
            stack: 9,
            pulls: vec![4],
        };
        assert_eq!(stack.joining(&pull), Some(add));
    }

    #[test]
    fn the_merged_one_whose_branch_it_is_opened_into_is_found() {
        // Of 2, from b into a: what was merged from a, and where a is now.
        let of = |default: &'static str, merged: Value, at: &'static str| {
            let mut client = Client::new(Box::new(move |body: Value| {
                assert_eq!(body["variables"]["at"], "refs/heads/a");
                Ok(json!({ "data": { "repository": {
                    "defaultBranchRef": { "name": default },
                    "down": { "nodes": [] }, "up0": { "nodes": [] },
                    "landed": { "nodes": merged }, "base": { "target": { "oid": at } } } } }))
            }));
            client.stack(&shown(2, "b", "a")).unwrap().landed
        };
        let one = |number: u64, fork: bool| {
            json!({ "number": number, "baseRefName": "main", "headRefOid": "tip",
                "isCrossRepository": fork })
        };
        let landed = Some(Landed {
            number: 1,
            base_ref: "main".into(),
        });
        assert_eq!(of("main", json!([one(1, false)]), "tip"), landed);
        // A fork's branch of the same name is another.
        let with_fork = json!([one(4, true), one(1, false)]);
        assert_eq!(of("main", with_fork, "tip"), landed);
        // One that goes on: merged more than once, pushed to since, or the default one.
        let twice = json!([one(3, false), one(1, false)]);
        assert_eq!(of("main", twice, "tip"), None);
        assert_eq!(of("main", json!([one(1, false)]), "later"), None);
        assert_eq!(of("a", json!([one(1, false)]), "tip"), None);
        assert_eq!(of("main", json!([]), "tip"), None);
    }

    #[test]
    fn a_merged_branch_is_deleted_once_what_is_opened_into_it_is_moved() {
        let deleted_at = |refuse: &'static str, now: &'static str| {
            let sent = Arc::new(Mutex::new(Vec::new()));
            let asked = sent.clone();
            let mut client = Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap();
                let named = ["deleteRef", "updatePullRequest", "pullRequests"];
                let what = named.into_iter().find(|name| query.contains(name)).unwrap();
                asked
                    .lock()
                    .unwrap()
                    .push((what, body["variables"].clone()));
                if what == refuse {
                    return Ok(json!({ "errors": [{ "message": "no" }] }));
                }
                let nodes = json!([{ "id": "PR_6", "number": 6 }, { "id": "PR_7", "number": 7 }]);
                let head = match now {
                    "" => Value::Null,
                    now => json!({ "target": { "oid": now } }),
                };
                Ok(
                    json!({ "data": { "node": { "headRefOid": "tip", "headRef": head },
                    "repository": { "pullRequests": { "nodes": nodes } } } }),
                )
            }));
            let repository = Repository::new("o", "n");
            let done = client.delete_merged_branch(&repository, "PR_5", "REF", "a", "main");
            let sent = std::mem::take(&mut *sent.lock().unwrap());
            (done, sent)
        };
        let deleted = |refuse| deleted_at(refuse, "tip");
        let (done, sent) = deleted("");
        assert_eq!(done, Ok(vec![6, 7]));
        let moved = |id: &str| ("updatePullRequest", json!({ "pull": id, "base": "main" }));
        let asked = json!({ "owner": "o", "name": "n", "branch": "a", "pull": "PR_5" });
        let gone = ("deleteRef", json!({ "branch": "REF" }));
        assert_eq!(
            sent,
            [("pullRequests", asked), moved("PR_6"), moved("PR_7"), gone]
        );
        // With one that can not be moved, or that is not known, the branch stays.
        let (done, sent) = deleted("updatePullRequest");
        let why = done.unwrap_err();
        assert!(
            why.starts_with("#6 could not be opened into main instead: "),
            "{why}"
        );
        assert_eq!(sent.len(), 2);
        assert_eq!(deleted("pullRequests").1.len(), 1);
        // Those moved are said when the branch is not deleted then.
        let why = deleted("deleteRef").0.unwrap_err();
        assert!(why.ends_with("; now opened into main: #6, #7"), "{why}");
        // Nor is one with commits the merge does not have.
        let (done, sent) = deleted_at("", "later");
        let why = "it has commits pushed since the merge: delete it on GitHub if they can go";
        assert_eq!((done, sent.len()), (Err(why.into()), 1));
        assert_eq!(deleted_at("", "").0, Ok(vec![6, 7]), "not known");
    }

    #[test]
    fn one_line_of_open_pull_requests_can_be_linked() {
        let of = |n: u64, head: &str, base: &str| stacked(&node(n, head, base)).unwrap();
        let stack = Stack {
            below: vec![of(1, "a", "main")],
            above: vec![of(3, "c", "b")],
            place: None,
            linkable: true,
            landed: None,
        };
        let pull = shown(2, "b", "a");
        assert_eq!(stack.joining(&pull), Some(Joining::New(vec![1, 2, 3])));
        assert_eq!(stack.merges_with().count(), 0, "they are not linked");
        let not = |change: fn(&mut Stack)| {
            let mut stack = stack.clone();
            change(&mut stack);
            assert_eq!(stack.joining(&pull), None);
        };
        // The host has none.
        not(|s| s.linkable = false);
        // Two on one branch.
        not(|s| s.above.push(stacked(&node(4, "d", "b")).unwrap()));
        not(|s| s.above[0].fork = true);
        not(|s| s.below[0].state = PullState::Closed);
        // Linked below the top of another stack.
        let place = |position| StackPlace {
            stack: 9,
            position,
            size: 2,
        };
        let mut lower = stack.clone();
        lower.below[0].place = Some(place(1));
        assert_eq!(lower.joining(&pull), None);
        lower.below[0].place = Some(place(2));
        let add = Joining::Add {
            stack: 9,
            pulls: vec![2, 3],
        };
        assert_eq!(lower.joining(&pull), Some(add));
        let mut fork = pull.clone();
        fork.head_repository = Some("me/n".into());
        assert_eq!(stack.joining(&fork), None);
        assert_eq!(
            Stack {
                linkable: true,
                ..Stack::default()
            }
            .joining(&pull),
            None
        );
    }

    #[test]
    fn a_host_without_stacks_is_not_asked_of_them() {
        let queries = Arc::new(Mutex::new(Vec::new()));
        let sent = queries.clone();
        let mut client = Client::new(Box::new(move |body: Value| {
            sent.lock()
                .unwrap()
                .push(body["query"].as_str().unwrap().to_owned());
            Ok(json!({ "data": { "repository": { "defaultBranchRef": { "name": "main" } } } }))
        }))
        .with_host("github.example.com");
        let mut pull = shown(2, "b", "a");
        pull.repository.host = "github.example.com".into();
        let stack = client.stack(&pull).unwrap();
        assert!(stack.is_empty() && !stack.linkable);
        assert!(
            queries
                .lock()
                .unwrap()
                .iter()
                .all(|q| !q.contains("stackEntry"))
        );
    }

    #[test]
    fn what_holds_one_back_is_named() {
        let blocked = |change: fn(&mut Value)| {
            let mut node = node(1, "a", "main");
            change(&mut node);
            stacked(&node).unwrap().blocked()
        };
        assert_eq!(blocked(|_| {}), None);
        assert_eq!(blocked(|n| n["isDraft"] = json!(true)), Some("a draft"));
        assert_eq!(
            blocked(|n| n["mergeable"] = json!("CONFLICTING")),
            Some("conflicts")
        );
        let asked = json!({ "nodes": [{ "state": "CHANGES_REQUESTED" }] });
        assert_eq!(
            stacked(&{
                let mut node = node(1, "a", "main");
                node["latestOpinionatedReviews"] = asked;
                node
            })
            .unwrap()
            .blocked(),
            Some("changes requested")
        );
        assert_eq!(
            blocked(|n| n["mergeStateStatus"] = json!("BLOCKED")),
            Some("blocked")
        );
        assert_eq!(
            blocked(|n| n["mergeStateStatus"] = json!("BEHIND")),
            Some("behind the branch below")
        );
        // One merged holds nothing back.
        assert_eq!(
            blocked(|n| (n["state"], n["isDraft"]) = (json!("MERGED"), json!(true))),
            None
        );
    }

    #[test]
    fn a_stack_is_linked_merged_and_taken_apart_by_rest() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let asked = sent.clone();
        let mut client = Client::new(Box::new(|_| Err("no GraphQL".into()))).with_rest(Box::new(
            move |method, path: &str| {
                let answer = match (&method, path.rsplit('/').next().unwrap()) {
                    (RestMethod::Put(_), _) => {
                        json!({ "status": "pending", "details": { "message": "m", "uuid": "u1" } })
                    }
                    (_, "u1") => json!({ "status": "merged", "details": { "sha": "c" } }),
                    (_, "u2") => json!({ "status": "enqueued", "details": { "message": "m" } }),
                    (_, "u3") => {
                        json!({ "status": "failed", "details": { "message": "not linear" } })
                    }
                    _ => Value::Null,
                };
                asked.lock().unwrap().push((method, path.to_owned()));
                Ok(answer.to_string().into_bytes())
            },
        ));
        let repository = Repository::new("o", "n");
        client
            .link_stack(&repository, &Joining::New(vec![1, 2]))
            .unwrap();
        let add = Joining::Add {
            stack: 9,
            pulls: vec![3],
        };
        client.link_stack(&repository, &add).unwrap();
        client.unstack(&repository, 9).unwrap();
        let message = Some(("Title", "Body"));
        let squash = Some(MergeMethod::Squash);
        let pending = client.merge_stacked(&repository, 2, "abc", squash, message);
        assert_eq!(pending, Ok(Merging::Pending("u1".into())));
        client
            .merge_stacked(&repository, 2, "abc", None, message)
            .unwrap();
        assert_eq!(client.merging(&repository, 2, "u1"), Ok(Merging::Merged));
        assert_eq!(client.merging(&repository, 2, "u2"), Ok(Merging::Queued));
        assert_eq!(
            client.merging(&repository, 2, "u3"),
            Err("not linear".into())
        );
        let sent = sent.lock().unwrap();
        let post =
            |body: Value, path: &str| (RestMethod::Post(Some(body)), format!("/repos/o/n/{path}"));
        assert_eq!(sent[0], post(json!({ "pull_requests": [1, 2] }), "stacks"));
        assert_eq!(
            sent[1],
            post(json!({ "pull_requests": [3] }), "stacks/9/add")
        );
        assert_eq!(
            sent[2],
            (RestMethod::Post(None), "/repos/o/n/stacks/9/unstack".into())
        );
        let put = |body: Value| {
            (
                RestMethod::Put(body),
                "/repos/o/n/pulls/2/merge-async".into(),
            )
        };
        assert_eq!(
            sent[3],
            put(
                json!({ "sha": "abc", "merge_action": "direct_merge", "merge_method": "squash",
                "commit_title": "Title", "commit_message": "Body" })
            )
        );
        assert_eq!(
            sent[4],
            put(json!({ "sha": "abc", "merge_action": "merge_queue" }))
        );
        assert_eq!(sent[5].1, "/repos/o/n/pulls/2/merge-async/u1");
    }
}
