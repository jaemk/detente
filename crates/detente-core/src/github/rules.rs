//! What the rules of a pull request's base branch ask of it, and what of that is missing
//! (REVIEW-1): why GitHub says it is blocked.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Client, MergeState, PullRequest, page_nodes};

/// What a base branch asks of a pull request before it is merged, from its rulesets and its
/// protection.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    /// How many approving reviews.
    pub approvals: u64,
    /// The names of the checks that must pass.
    pub checks: Vec<String>,
    /// Whether every review thread must be resolved.
    pub resolved: bool,
    /// Whether an owner of the changed code must approve.
    pub owners: bool,
    /// Whether GitHub finds a review missing still, by who may give one.
    pub review_missing: bool,
}

/// The fields of a pull request [`rules`] reads.
pub(super) const FIELDS: &str = "reviewDecision baseRef {
        rules(first: 100) { nodes { type parameters {
          ... on PullRequestParameters {
            requiredApprovingReviewCount requiredReviewThreadResolution requireCodeOwnerReview }
          ... on RequiredStatusChecksParameters { requiredStatusChecks { context } } } } }
        refUpdateRule {
          requiredApprovingReviewCount requiredStatusCheckContexts requiresCodeOwnerReviews
          requiresConversationResolution } }";

/// The rules of `node`'s base branch, the strictest of each where several are.
pub(super) fn rules(node: &Value) -> Rules {
    let base = &node["baseRef"];
    let protection = &base["refUpdateRule"];
    let is = |value: &Value| value.as_bool() == Some(true);
    let names = |list: &Value, name: fn(&Value) -> &Value| -> Vec<String> {
        let names = list.as_array().into_iter().flatten();
        names
            .filter_map(|n| name(n).as_str().map(str::to_owned))
            .collect()
    };
    let mut rules = Rules {
        approvals: protection["requiredApprovingReviewCount"]
            .as_u64()
            .unwrap_or(0),
        checks: names(&protection["requiredStatusCheckContexts"], |name| name),
        resolved: is(&protection["requiresConversationResolution"]),
        owners: is(&protection["requiresCodeOwnerReviews"]),
        review_missing: node["reviewDecision"] == "REVIEW_REQUIRED",
    };
    for rule in page_nodes(&base["rules"]) {
        let asks = &rule["parameters"];
        let approvals = asks["requiredApprovingReviewCount"].as_u64().unwrap_or(0);
        rules.approvals = rules.approvals.max(approvals);
        rules.resolved |= is(&asks["requiredReviewThreadResolution"]);
        rules.owners |= is(&asks["requireCodeOwnerReview"]);
        let checks = names(&asks["requiredStatusChecks"], |check| &check["context"]);
        rules.checks.extend(checks);
    }
    rules.checks.sort_unstable();
    rules.checks.dedup();
    rules
}

/// `N thing`, or `N things`.
fn counted(n: usize, thing: &str) -> String {
    format!("{n} {thing}{}", if n == 1 { "" } else { "s" })
}

impl PullRequest {
    /// Whether the rules want the check named `name` to pass.
    pub fn requires_check(&self, name: &str) -> bool {
        self.rules.checks.iter().any(|check| check == name)
    }

    /// What the rules still want before this can be merged, each a clause of its own; empty
    /// when GitHub does not say it is blocked, or it is by something not known of.
    pub fn missing(&self) -> Vec<String> {
        if self.merge_state != Some(MergeState::Blocked) {
            return Vec::new();
        }
        let mut missing = Vec::new();
        let by = |state: &str| -> Vec<&str> {
            (self.reviewers.iter())
                .filter(|reviewer| reviewer.state.as_deref() == Some(state))
                .map(|reviewer| reviewer.name.as_str())
                .collect()
        };
        if self.rules.approvals > 0 || self.rules.owners {
            let (approved, against) = (by("approved").len(), by("changes_requested"));
            let wanted = self.rules.approvals as usize;
            if !against.is_empty() {
                missing.push(format!("{} requested changes", against.join(", ")));
            }
            if approved < wanted {
                let reviews = counted(wanted, "approving review");
                missing.push(format!("{reviews} needed, {approved} given"));
            } else if self.rules.review_missing {
                missing.push(match self.rules.owners {
                    true => "a code owner's approval is needed".into(),
                    false => "an approval is needed from someone who can merge it".into(),
                });
            }
        }
        let (mut failed, mut waiting) = (Vec::new(), Vec::new());
        for name in &self.rules.checks {
            // Several workflows may name a job the same: each must pass.
            let states: Vec<&str> = (self.checks.iter())
                .filter(|check| check.name == *name)
                .map(|check| check.state.as_str())
                .collect();
            let passed = |state: &&str| matches!(*state, "success" | "neutral" | "skipped");
            let runs = |state: &&str| matches!(*state, "pending" | "expected");
            if states.iter().any(|state| !passed(state) && !runs(state)) {
                failed.push(name.as_str());
            } else if states.is_empty() || states.iter().any(runs) {
                waiting.push(name.as_str());
            }
        }
        for (checks, how) in [(failed, "failed"), (waiting, "has not finished")] {
            missing.extend(match checks[..] {
                [] => None,
                [name] => Some(format!("required check {name} {how}")),
                _ => Some(format!(
                    "required checks {}: {}",
                    how.replace("has", "have"),
                    checks.join(", ")
                )),
            });
        }
        let open = self.threads.iter().filter(|t| !t.resolved).count();
        if self.rules.resolved && open > 0 {
            missing.push(format!("{} to resolve", counted(open, "thread")));
        }
        missing
    }
}

impl Client {
    /// Dismisses the review with node id `review`, which then neither approves nor blocks, with
    /// `why` for its author to read.
    pub fn dismiss_review(&mut self, review: &str, why: &str) -> Result<(), String> {
        let query = "mutation($review: ID!, $why: String!) { dismissPullRequestReview(input: \
             {pullRequestReviewId: $review, message: $why}) { clientMutationId } }";
        self.graphql(query, json!({ "review": review, "why": why }))
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::{Check, Repository, Reviewer};

    #[test]
    fn the_strictest_of_rulesets_and_protection_applies() {
        let node = json!({"reviewDecision": "REVIEW_REQUIRED", "baseRef": {
            "refUpdateRule": {"requiredApprovingReviewCount": 1,
                "requiredStatusCheckContexts": ["test", "lint"],
                "requiresCodeOwnerReviews": false, "requiresConversationResolution": true},
            "rules": {"nodes": [
                {"type": "PULL_REQUEST", "parameters": {"requiredApprovingReviewCount": 2,
                    "requiredReviewThreadResolution": false, "requireCodeOwnerReview": true}},
                {"type": "REQUIRED_STATUS_CHECKS", "parameters":
                    {"requiredStatusChecks": [{"context": "build"}, {"context": "lint"}]}},
                {"type": "DELETION", "parameters": null}]}}});
        assert_eq!(
            rules(&node),
            Rules {
                approvals: 2,
                checks: vec!["build".into(), "lint".into(), "test".into()],
                resolved: true,
                owners: true,
                review_missing: true,
            }
        );
        // Neither may be readable, and most branches have none.
        assert_eq!(rules(&json!({"baseRef": null})), Rules::default());
    }

    #[test]
    fn what_is_missing_is_said_by_name() {
        let mut pull = PullRequest::unread(Repository::new("o", "n"), 1);
        let reviewer = |name: &str, state: &str| Reviewer {
            name: name.into(),
            state: Some(state.into()),
            user_id: None,
        };
        let check = |name: &str, state: &str| Check {
            name: name.into(),
            state: state.into(),
            url: None,
            job: None,
            run: None,
        };
        pull.rules = Rules {
            approvals: 2,
            checks: ["build", "docs", "lint", "test"].map(String::from).into(),
            resolved: true,
            owners: false,
            review_missing: true,
        };
        pull.reviewers = vec![
            reviewer("ann", "approved"),
            reviewer("bo", "changes_requested"),
        ];
        pull.checks = vec![
            check("build", "success"),
            check("lint", "success"),
            check("lint", "failure"),
            check("test", "pending"),
        ];
        assert_eq!(pull.missing(), [""; 0], "not blocked");
        pull.merge_state = Some(MergeState::Blocked);
        assert_eq!(
            pull.missing(),
            [
                "bo requested changes",
                "2 approving reviews needed, 1 given",
                "required check lint failed",
                "required checks have not finished: docs, test",
            ]
        );
        assert!(pull.requires_check("lint") && !pull.requires_check("fmt"));

        pull.rules.checks.clear();
        pull.reviewers = vec![reviewer("ann", "approved"), reviewer("bo", "approved")];
        let said = "an approval is needed from someone who can merge it";
        assert_eq!(pull.missing(), [said]);
        pull.rules.owners = true;
        assert_eq!(pull.missing(), ["a code owner's approval is needed"]);
        pull.rules.review_missing = false;
        assert_eq!(pull.missing(), [""; 0], "by something else");
    }
}
