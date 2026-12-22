//! The open pull requests a pull request is stacked with (REVIEW-1): those whose branch it is
//! opened into, and those opened into its branch.

use std::collections::HashSet;

use serde_json::{Map, Value, json};

use super::{Client, PullRequest};

/// An open pull request of a stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stacked {
    pub number: u64,
    pub title: String,
    pub author: Option<String>,
    pub draft: bool,
    /// The branch it is opened into, and the one it is from.
    pub base_ref: String,
    pub head_ref: String,
}

/// The open pull requests around one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stack {
    /// Those it stands on, the lowest first.
    pub below: Vec<Stacked>,
    /// Those standing on it, the nearest first. Several may be opened into one branch.
    pub above: Vec<Stacked>,
}

impl Stack {
    pub fn is_empty(&self) -> bool {
        self.below.is_empty() && self.above.is_empty()
    }
}

/// The most steps followed each way.
const STEPS: usize = 20;

/// The most branches followed in one step up.
const BRANCHES: usize = 10;

impl Client {
    /// The open pull requests `pull` is stacked with, a step each way for each request. One
    /// opened into the default branch is the lowest.
    pub fn stack(&mut self, pull: &PullRequest) -> Result<Stack, String> {
        self.owns(&pull.repository)?;
        let mut stack = Stack::default();
        let mut seen = HashSet::from([pull.number]);
        let own = |head: &str| head.eq_ignore_ascii_case(&pull.repository.to_string());
        let mut down = Some(pull.base_ref.clone()).filter(|name| !name.is_empty());
        // A fork's branch is none others can be opened into.
        let mut up = Vec::new();
        if pull.head_repository.as_deref().is_some_and(own) {
            up.push(pull.head_ref.clone());
        }
        for _ in 0..STEPS {
            if down.is_none() && up.is_empty() {
                break;
            }
            let data = self.stack_step(pull, down.as_deref(), &up)?;
            let default = data["defaultBranchRef"]["name"].as_str();
            let read = |name: &str| -> Vec<(Stacked, bool)> {
                (data[name]["nodes"].as_array().into_iter().flatten())
                    .filter_map(stacked)
                    .collect()
            };
            let base = down.take().filter(|base| default != Some(base));
            let under = read("down").into_iter().find(|(_, fork)| !fork);
            if let (Some(_), Some((under, _))) = (base, under)
                && seen.insert(under.number)
            {
                down = Some(under.base_ref.clone());
                stack.below.insert(0, under);
            }
            let mut next = Vec::new();
            for (i, head) in std::mem::take(&mut up).iter().enumerate() {
                // All pull requests are opened into the default branch.
                if default == Some(head) {
                    continue;
                }
                for (over, fork) in read(&format!("up{i}")) {
                    if seen.insert(over.number) {
                        if !fork {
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

    /// The open pull requests from the branch `down`, and those into each of `up`.
    fn stack_step(
        &mut self,
        pull: &PullRequest,
        down: Option<&str>,
        up: &[String],
    ) -> Result<Value, String> {
        const FIELDS: &str = "{ nodes { number title isDraft isCrossRepository baseRefName \
             headRefName author { login ... on User { name } } } }";
        let mut variables = Map::new();
        variables.insert("owner".into(), json!(pull.repository.owner));
        variables.insert("name".into(), json!(pull.repository.name));
        let (mut declared, mut asked) = (String::new(), String::new());
        if let Some(down) = down {
            variables.insert("down".into(), json!(down));
            declared.push_str(", $down: String!");
            asked.push_str(&format!(
                " down: pullRequests(states: OPEN, headRefName: $down, first: 10) {FIELDS}"
            ));
        }
        for (i, up) in up.iter().enumerate() {
            variables.insert(format!("up{i}"), json!(up));
            declared.push_str(&format!(", $up{i}: String!"));
            asked.push_str(&format!(
                " up{i}: pullRequests(states: OPEN, baseRefName: $up{i}, first: 10, \
                 orderBy: {{field: CREATED_AT, direction: ASC}}) {FIELDS}"
            ));
        }
        let query = format!(
            "query($owner: String!, $name: String!{declared}) {{ \
             repository(owner: $owner, name: $name) {{ defaultBranchRef {{ name }}{asked} }} }}"
        );
        let mut data = self.graphql(&query, Value::Object(variables))?;
        Ok(data["repository"].take())
    }
}

/// A pull request read, and whether it is from a fork.
fn stacked(node: &Value) -> Option<(Stacked, bool)> {
    let text = |name: &str| node[name].as_str().map(str::to_owned);
    let stacked = Stacked {
        number: node["number"].as_u64()?,
        title: text("title")?,
        author: super::timeline::handle(&node["author"]),
        draft: node["isDraft"].as_bool() == Some(true),
        base_ref: text("baseRefName")?,
        head_ref: text("headRefName")?,
    };
    Some((stacked, node["isCrossRepository"].as_bool() == Some(true)))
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
                if name == "owner" || name == "name" {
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
}
