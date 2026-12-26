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
    /// Whether the viewer can write to its repository, which dismissing a review takes.
    pub fn can_write(&self) -> bool {
        matches!(&*self.permission, "write" | "maintain" | "admin")
    }

    /// Whether the viewer may merge it. Yes when what they may do is not known: GitHub refuses
    /// those who may not.
    pub fn may_merge(&self) -> bool {
        self.permission.is_empty() || self.can_write()
    }

    /// Whether the viewer may make it a draft or ready for review: its author, and those who can
    /// write.
    pub fn may_edit(&self) -> bool {
        self.can_edit || self.may_merge()
    }

    /// Whether the viewer may label and assign it, and ask for reviews. Those who may edit it, when
    /// what they may do is not known.
    pub fn may_triage(&self) -> bool {
        match self.permission.as_str() {
            "" => self.can_edit,
            permission => super::triages(permission),
        }
    }

    /// Whether the viewer may close it or open it again.
    pub fn may_close(&self) -> bool {
        self.may_edit() || self.may_triage()
    }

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
        if self.rules.approvals > 0 || self.rules.owners {
            let approved = self.reviewers.iter().filter(|r| r.approves()).count();
            let against: Vec<&str> = (self.reviewers.iter())
                .filter(|r| r.against())
                .map(|r| r.name.as_str())
                .collect();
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
        let (mut failed, mut waiting, mut unread) = (Vec::new(), Vec::new(), Vec::new());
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
            } else if states.is_empty() && self.checks_unread {
                unread.push(name.as_str());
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
        if !unread.is_empty() {
            let checks = unread.join(", ");
            missing.push(format!(
                "the token may not read the required checks: {checks}"
            ));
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
    fn what_a_permission_lets_the_viewer_do() {
        let mut pull = PullRequest::unread(Repository::new("o", "n"), 1);
        let may = |pull: &PullRequest| {
            let merge = (pull.can_write(), pull.may_merge());
            (merge, pull.may_edit(), pull.may_close())
        };
        assert_eq!(may(&pull), ((false, true), true, true), "not known");
        for (permission, expected) in [
            ("read", ((false, false), false, false)),
            ("triage", ((false, false), false, true)),
            ("write", ((true, true), true, true)),
            ("admin", ((true, true), true, true)),
        ] {
            pull.permission = permission.into();
            assert_eq!(may(&pull), expected, "{permission}");
        }
        // Its author.
        (pull.permission, pull.can_edit) = ("read".into(), true);
        assert_eq!(may(&pull), ((false, false), true, true));
    }

    #[test]
    fn what_is_missing_is_said_by_name() {
        let mut pull = PullRequest::unread(Repository::new("o", "n"), 1);
        let reviewer = |name: &str, state: &str| Reviewer {
            name: name.into(),
            state: Some(state.into()),
            user_id: None,
            still_against: false,
        };
        let check = |name: &str, state: &str| Check {
            name: name.into(),
            label: None,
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
        // Asked to review again, bo blocks it still.
        (pull.reviewers[1].state, pull.reviewers[1].still_against) = (None, true);
        assert_eq!(pull.missing()[0], "bo requested changes");
        assert!(pull.requires_check("lint") && !pull.requires_check("fmt"));
        pull.checks_unread = true;
        assert_eq!(
            pull.missing()[2..],
            [
                "required check lint failed",
                "required check test has not finished",
                "the token may not read the required checks: docs",
            ]
        );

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
