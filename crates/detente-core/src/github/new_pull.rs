//! Opening a pull request from the branch checked out (REVIEW-9): what is read of the branch and
//! of GitHub to write one, pushing the branch, and the mutation.

use serde_json::json;

use super::{
    Client, Person, PullRequest, PullState, Repository, StackPlace, named_repository, timeline,
    triages,
};
use crate::git::{Commit, Repo};

/// How many commits of a branch are read.
const COMMITS: usize = 250;

/// The branch checked out, as the head of a new pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadBranch {
    /// The repository the pull request is opened on ([`Repo::github`]).
    pub repository: Repository,
    /// The remote of that repository.
    pub remote: String,
    pub branch: String,
    /// The commit it is at.
    pub oid: String,
    /// The remote it is pushed to, and that remote's repository: a fork's, or `repository`.
    pub push_remote: String,
    pub push_repository: Repository,
    /// Whether the remote had it at `oid` when last fetched or pushed.
    pub pushed: bool,
    /// Whether tracked files have changes that are not committed.
    pub uncommitted: bool,
    /// The branches of `repository` fetched here, by name.
    pub bases: Vec<String>,
}

impl HeadBranch {
    /// The branch as GitHub names it from `repository`: `branch`, or `owner:branch` in a fork.
    pub fn head_ref(&self) -> String {
        match self.push_repository.same(&self.repository) {
            true => self.branch.clone(),
            false => format!("{}:{}", self.push_repository.owner, self.branch),
        }
    }

    /// Whether `pull`, a pull request GitHub has of a branch of this name, is from the repository
    /// this one is pushed to.
    fn is_from(&self, pull: &serde_json::Value) -> bool {
        (pull["headRepositoryOwner"]["login"].as_str())
            .is_some_and(|owner| owner.eq_ignore_ascii_case(&self.push_repository.owner))
    }

    /// GitHub's page that compares the branch with branch `base`, its form for a pull request
    /// open.
    pub fn compare_url(&self, base: &str) -> String {
        let named = |branch: &str| super::percent_encoded(branch.as_bytes());
        let from = match self.push_repository.same(&self.repository) {
            true => named(&self.branch),
            false => format!("{}:{}", self.push_repository.owner, named(&self.branch)),
        };
        let url = self.repository.url();
        format!("{url}/compare/{}...{from}?expand=1", named(base))
    }
}

/// An open pull request from a branch of the repository itself, which others can be opened into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenBranch {
    pub number: u64,
    pub title: String,
    pub branch: String,
    /// Its place in a stack on GitHub.
    pub place: Option<StackPlace>,
}

impl OpenBranch {
    /// Whether a stack on GitHub takes another on top of it: it is in none, or at the top of its.
    pub fn is_top(&self) -> bool {
        self.place.is_none_or(|place| place.position == place.size)
    }
}

/// A template a pull request's description can start from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullTemplate {
    /// What its file name says: "Bug fix" of `bug_fix.md`.
    pub name: String,
    pub body: String,
    /// Whether it is the one GitHub fills in without being asked, `pull_request_template.md`,
    /// not one of a folder of them.
    pub usual: bool,
}

impl PullTemplate {
    fn read(node: &serde_json::Value) -> Option<Self> {
        let body = node["body"].as_str().filter(|b| !b.trim().is_empty())?;
        let file = node["filename"].as_str().unwrap_or("pull_request_template");
        let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
        let words = stem.to_lowercase().replace(['-', '_'], " ");
        let own = words.strip_suffix("pull request template");
        let own = own.unwrap_or(&words).trim();
        let name = match own.chars().next() {
            Some(first) => format!("{}{}", first.to_uppercase(), &own[first.len_utf8()..]),
            None => "Template".to_owned(),
        };
        Some(Self {
            name,
            body: body.to_owned(),
            usual: own.is_empty(),
        })
    }
}

/// What GitHub says of the repository a pull request is opened on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullTarget {
    /// The repository's node id.
    pub id: String,
    pub default_branch: Option<String>,
    /// The number of the pull request already open from the branch.
    pub open: Option<u64>,
    /// The repository's pull request templates that say something.
    pub templates: Vec<PullTemplate>,
    /// The user signed in, the pull request's author to be.
    pub viewer: Option<Person>,
    /// What the viewer may do in the repository, as [`PullRequest::permission`].
    pub permission: String,
    /// The open pull requests from the repository's own branches, the last changed ones.
    pub pulls: Vec<OpenBranch>,
    /// Whether the host links pull requests as a stack.
    pub stacks: bool,
}

/// What a pull request of a branch would change in its base, as last fetched.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Brings {
    /// The commit the branch left the base at.
    pub from: String,
    pub files: usize,
    pub additions: usize,
    pub deletions: usize,
    /// The files that conflict with the base, by path.
    pub conflicts: Vec<String>,
}

impl PullTarget {
    /// The template a description starts from unless another is chosen.
    pub fn usual_template(&self) -> Option<&PullTemplate> {
        self.templates.iter().find(|template| template.usual)
    }

    /// Whether the viewer may label and assign pull requests there, and ask for reviews. Yes
    /// when what they may do is not known.
    pub fn may_triage(&self) -> bool {
        self.permission.is_empty() || triages(&self.permission)
    }
}

/// The title and description suggested for a pull request of `commits` (newest first): a
/// single commit's message, else the first one's subject and the list of them. A `template`
/// takes the description's place.
pub fn suggest(commits: &[Commit], template: Option<&str>) -> (String, String) {
    let title = commits.last().map(|c| c.subject().trim().to_owned());
    let body = match (template, commits) {
        (Some(template), _) => template.trim_end().to_owned(),
        (None, [only]) => {
            let after = only.message.split_once('\n').map_or("", |(_, body)| body);
            after.trim().to_owned()
        }
        (None, commits) => {
            let lines: Vec<String> = (commits.iter().rev())
                .map(|c| format!("- {}", c.subject().trim()))
                .collect();
            lines.join("\n")
        }
    };
    (title.unwrap_or_default(), body)
}

impl Repo {
    /// The name of the branch checked out.
    pub fn checked_out(&self) -> Result<String, String> {
        // Not `--short`, which is `heads/fix` where a tag is named `fix` too.
        let out = self
            .git(&["symbolic-ref", "-q", "HEAD"])
            .unwrap_or_default();
        let full = String::from_utf8_lossy(&out);
        match full.trim().strip_prefix("refs/heads/") {
            Some(branch) => Ok(branch.to_owned()),
            None => Err("no branch is checked out: switch to one, or make one".into()),
        }
    }

    /// The branch checked out, as a new pull request's head.
    pub fn head_branch(&self) -> Result<HeadBranch, String> {
        let text = |args: &[&str]| -> Option<String> {
            let out = self.git(args).ok()?;
            let text = String::from_utf8_lossy(&out).trim().to_owned();
            (!text.is_empty()).then_some(text)
        };
        let (remote, repository) = self.github()?;
        let branch = self.checked_out()?;
        let oid = text(&["rev-parse", "--verify", "-q", "HEAD^{commit}"])
            .ok_or_else(|| format!("{branch} has no commits"))?;
        if let Some(upstream) = self.pull_upstream(&branch) {
            let of = upstream.shown();
            return Err(format!(
                "{branch} is the branch of a pull request, {of}: make one of your own from it"
            ));
        }
        // As `git push` picks it, except that a branch tracking no remote goes to `origin`, a
        // fork's when there is an `upstream`.
        let has_remote = |name: &String| {
            text(&["remote", "get-url", "--", name])
                .is_some_and(|url| named_repository(&url).is_some())
        };
        let push_remote = [
            text(&["config", &format!("branch.{branch}.pushRemote")]),
            text(&["config", "remote.pushDefault"]),
            Some("origin".to_owned()),
        ]
        .into_iter()
        .flatten()
        .find(has_remote)
        .unwrap_or_else(|| remote.clone());
        let push_repository = text(&["remote", "get-url", "--", &push_remote])
            .and_then(|url| named_repository(&url))
            .unwrap_or_else(|| repository.clone());
        let tracked = format!("refs/remotes/{push_remote}/{branch}");
        let pushed = text(&["rev-parse", "--verify", "-q", "--end-of-options", &tracked]);
        let bases = self.branches_of(&remote);
        let uncommitted = text(&["status", "--porcelain", "--untracked-files=no"]).is_some();
        Ok(HeadBranch {
            pushed: pushed.as_deref() == Some(&oid),
            uncommitted,
            repository,
            remote,
            branch,
            oid,
            push_remote,
            push_repository,
            bases,
        })
    }

    /// The branches of remote `remote` fetched here, by name.
    pub(super) fn branches_of(&self, remote: &str) -> Vec<String> {
        let prefix = format!("refs/remotes/{remote}/");
        let out = self.git(&["for-each-ref", "--format=%(refname)", &prefix]);
        String::from_utf8_lossy(&out.unwrap_or_default())
            .lines()
            .filter_map(|name| name.strip_prefix(&prefix))
            .filter(|name| *name != "HEAD")
            .map(str::to_owned)
            .collect()
    }

    /// The one of `pulls` that `head` is on top of, the nearest: `head` has all commits of its
    /// branch as last fetched, some that `base` does not have, and more of its own.
    pub fn pull_under<'a>(
        &self,
        head: &HeadBranch,
        base: &str,
        pulls: &'a [OpenBranch],
    ) -> Option<&'a OpenBranch> {
        let prefix = format!("refs/remotes/{}/", head.remote);
        let out = self.git(&[
            "for-each-ref",
            "--format=%(refname)",
            &format!("--merged={}", head.oid),
            &format!("--no-merged={prefix}{base}"),
            &prefix,
        ]);
        let out = String::from_utf8_lossy(&out.ok()?).into_owned();
        let under: Vec<&str> = (out.lines())
            .filter_map(|name| name.strip_prefix(&prefix))
            .collect();
        (pulls.iter())
            .filter(|pull| pull.branch != head.branch && under.contains(&pull.branch.as_str()))
            .filter_map(|pull| {
                let over = self.commits_over(head, &pull.branch).ok()?.len();
                (over > 0).then_some((over, pull))
            })
            .min_by_key(|(over, _)| *over)
            .map(|(_, pull)| pull)
    }

    /// The commits of `head` that its repository's branch `base` does not have as last
    /// fetched, newest first, less merges.
    pub fn commits_over(&self, head: &HeadBranch, base: &str) -> Result<Vec<Commit>, String> {
        let base_ref = format!("refs/remotes/{}/{base}", head.remote);
        if !self.has_commit(&base_ref) {
            return Err(format!("{base} is not fetched from {}", head.remote));
        }
        let (count, range) = (format!("-n{COMMITS}"), format!("{base_ref}..{}", head.oid));
        let out = self
            .git(&[
                "log",
                "-z",
                &count,
                "--no-merges",
                "--no-show-signature",
                Commit::FORMAT,
                "--end-of-options",
                &range,
            ])
            .map_err(|e| e.to_string())?;
        let commits = String::from_utf8_lossy(&out)
            .split('\0')
            .filter_map(Commit::read)
            .collect();
        Ok(commits)
    }

    /// What a pull request of `head` into its repository's branch `base` would change.
    pub fn brings(&self, head: &HeadBranch, base: &str) -> Result<Brings, String> {
        let base_ref = format!("refs/remotes/{}/{base}", head.remote);
        let text = |e: crate::git::Error| e.to_string();
        let from = self.merge_base(&base_ref, &head.oid).map_err(text)?;
        let changed = self.changed(&from, Some(&head.oid), None).map_err(text)?;
        Ok(Brings {
            from,
            files: changed.len(),
            additions: changed.iter().map(|file| file.additions).sum(),
            deletions: changed.iter().map(|file| file.deletions).sum(),
            conflicts: self.conflicting(&base_ref, &head.oid).map_err(text)?,
        })
    }

    /// Pushes `head`'s branch to its remote, under its own name, tracking it there when it
    /// tracks nothing. Refused when the branch has moved from `head`'s commit, and by git when
    /// the remote's has commits it lacks.
    pub fn push_head(&self, head: &HeadBranch) -> Result<(), String> {
        let full = format!("refs/heads/{}", head.branch);
        let at = self
            .git(&["rev-parse", "--verify", "-q", "--end-of-options", &full])
            .map_err(|_| format!("there is no branch {}", head.branch))?;
        if String::from_utf8_lossy(&at).trim() != head.oid {
            return Err(format!("{} has moved: read it again", head.branch));
        }
        let merge = format!("branch.{}.merge", head.branch);
        let tracks = self.git(&["config", &merge]).is_ok();
        let spec = format!("{full}:{full}");
        self.push(&head.push_remote, &spec, &head.branch, !tracks)
    }
}

impl Client {
    /// What GitHub says of `head`'s repository: its default branch and templates, and the pull
    /// request open from the branch already.
    pub fn pull_target(&mut self, head: &HeadBranch) -> Result<PullTarget, String> {
        let query = format!(
            "query($owner: String!, $name: String!, $branch: String!) {{ \
             viewer {{ id login }} \
             repository(owner: $owner, name: $name) {{ id viewerPermission defaultBranchRef {{ name }} \
             pullRequestTemplates {{ filename body }} \
             pullRequests(headRefName: $branch, states: OPEN, first: 20) {{ \
               nodes {{ number headRepositoryOwner {{ login }} }} }} \
             others: pullRequests(states: OPEN, first: 100, \
               orderBy: {{field: UPDATED_AT, direction: DESC}}) {{ \
               nodes {{ number title headRefName isCrossRepository {} }} }} }} }}",
            self.place_fields()
        );
        let repository = &head.repository;
        self.owns(repository)?;
        let variables = json!({ "owner": repository.owner, "name": repository.name,
            "branch": head.branch });
        let data = self.graphql(&query, variables)?;
        let node = &data["repository"];
        let nodes = |list: &serde_json::Value| list.as_array().cloned().unwrap_or_default();
        Ok(PullTarget {
            id: (node["id"].as_str())
                .ok_or_else(|| format!("no repository {repository}"))?
                .to_owned(),
            default_branch: node["defaultBranchRef"]["name"].as_str().map(str::to_owned),
            open: (nodes(&node["pullRequests"]["nodes"]).iter())
                .find(|pull| head.is_from(pull))
                .and_then(|pull| pull["number"].as_u64()),
            templates: (nodes(&node["pullRequestTemplates"]).iter())
                .filter_map(PullTemplate::read)
                .collect(),
            viewer: timeline::person(&data["viewer"]),
            permission: (node["viewerPermission"].as_str().unwrap_or_default()).to_lowercase(),
            pulls: (nodes(&node["others"]["nodes"]).iter())
                .filter(|pull| pull["isCrossRepository"].as_bool() == Some(false))
                .filter_map(|pull| {
                    Some(OpenBranch {
                        number: pull["number"].as_u64()?,
                        title: pull["title"].as_str()?.to_owned(),
                        branch: pull["headRefName"].as_str()?.to_owned(),
                        place: StackPlace::read(pull),
                    })
                })
                .collect(),
            stacks: self.has_stacks(),
        })
    }

    /// Opens a pull request of `head`, pushed already, into the branch `base` of the
    /// repository `target` describes. Returns its number and node id, also when GitHub's answer
    /// was lost and it has the pull request all the same.
    pub fn create_pull(
        &mut self,
        target: &PullTarget,
        head: &HeadBranch,
        base: &str,
        title: &str,
        body: &str,
        draft: bool,
    ) -> Result<(u64, String), String> {
        let query = "mutation($repository: ID!, $base: String!, $head: String!, $title: String!, \
             $body: String!, $draft: Boolean!) { createPullRequest(input: \
             {repositoryId: $repository, baseRefName: $base, headRefName: $head, title: $title, \
             body: $body, draft: $draft}) { pullRequest { number id } } }";
        let variables = json!({ "repository": target.id, "base": base, "head": head.head_ref(),
            "title": title, "body": body, "draft": draft });
        let at = jiff::Timestamp::now();
        let data = match self.graphql(query, variables) {
            Err(error) if super::Failure::of(&error) == super::Failure::Unknown => {
                let found = self.pull_opened_since(target, head, base, at);
                return found.ok().flatten().ok_or(error);
            }
            data => data?,
        };
        let pull = &data["createPullRequest"]["pullRequest"];
        match (pull["number"].as_u64(), pull["id"].as_str()) {
            (Some(number), Some(id)) => Ok((number, id.to_owned())),
            _ => Err("GitHub did not say what it opened".into()),
        }
    }

    /// The number and node id of the open pull request of `head` into `base` that the viewer
    /// opened since `at`, give or take a minute for the clocks. One that was there before is not
    /// it.
    fn pull_opened_since(
        &mut self,
        target: &PullTarget,
        head: &HeadBranch,
        base: &str,
        at: jiff::Timestamp,
    ) -> Result<Option<(u64, String)>, String> {
        let query = "query($repository: ID!, $base: String!, $head: String!) { \
             node(id: $repository) { ... on Repository { pullRequests(first: 10, \
             states: OPEN, baseRefName: $base, headRefName: $head, \
             orderBy: {field: CREATED_AT, direction: DESC}) { \
             nodes { number id createdAt viewerDidAuthor headRepositoryOwner { login } } } } } }";
        // By the branch alone: GitHub finds nothing by `owner:branch` here.
        let variables = json!({ "repository": target.id, "base": base, "head": head.branch });
        let data = self.graphql(query, variables)?;
        let since = at.as_second() - 60;
        let found = super::timeline::nodes(&data["node"]["pullRequests"]).find(|node| {
            let created = node["createdAt"]
                .as_str()
                .and_then(|c| c.parse::<jiff::Timestamp>().ok());
            node["viewerDidAuthor"] == true
                && head.is_from(node)
                && created.is_some_and(|c| c.as_second() >= since)
        });
        let pull = found.and_then(|n| Some((n["number"].as_u64()?, n["id"].as_str()?.to_owned())));
        Ok(pull)
    }

    /// Links pull request `number`, just opened of `head` into `base`, with those it stands on as
    /// a stack on GitHub, or adds it to theirs.
    pub fn stack_opened(
        &mut self,
        head: &HeadBranch,
        base: &str,
        number: u64,
    ) -> Result<(), String> {
        let mut pull = PullRequest::unread(head.repository.clone(), number);
        pull.state = PullState::Open;
        pull.base_ref = base.to_owned();
        pull.head_ref = head.branch.clone();
        pull.head_repository = Some(head.push_repository.full_name());
        let joining = (self.stack(&pull)?.joining(&pull))
            .ok_or("they are no single line of open pull requests")?;
        self.link_stack(&head.repository, &joining)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::path::Path;
    use std::process::Command as Std;
    use std::sync::{Arc, Mutex};

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Std::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn commit(dir: &Path, message: &str) -> String {
        git(dir, &["commit", "-q", "--allow-empty", "-m", message]);
        git(dir, &["rev-parse", "HEAD"])
    }

    /// A work tree on `fix`, two commits over `main`, whose remote named `remote` says it is
    /// on GitHub and pushes to the bare repository beside it.
    fn work_tree(dir: &Path, remote: &str, url: &str) -> Repo {
        let (bare, work) = (dir.join("bare"), dir.join("work"));
        std::fs::create_dir_all(&work).unwrap();
        git(dir, &["init", "-q", "--bare", bare.to_str().unwrap()]);
        git(&work, &["init", "-q", "-b", "main"]);
        commit(&work, "start");
        git(&work, &["remote", "add", remote, url]);
        let to = format!("url.{}.pushInsteadOf", bare.display());
        git(&work, &["config", &to, url]);
        git(&work, &["push", "-q", remote, "main"]);
        git(&work, &["switch", "-q", "-c", "fix"]);
        commit(&work, "fix it\n\nIt was broken.");
        commit(&work, "test it");
        Repo::discover(&work).unwrap()
    }

    #[test]
    fn a_branch_is_read_and_pushed() {
        let dir = tempfile::tempdir().unwrap();
        let repo = work_tree(dir.path(), "origin", "https://github.com/o/n.git");
        let work = repo.root().to_path_buf();
        let head = repo.head_branch().unwrap();
        assert_eq!(
            (head.branch.as_str(), head.push_remote.as_str()),
            ("fix", "origin")
        );
        assert_eq!(head.head_ref(), "fix");
        assert_eq!(head.bases, ["main"]);
        assert!(!head.pushed && !head.uncommitted);
        let subjects = |head: &HeadBranch, base: &str| -> Result<Vec<String>, String> {
            let commits = repo.commits_over(head, base)?;
            Ok(commits.iter().map(|c| c.subject().to_owned()).collect())
        };
        assert_eq!(subjects(&head, "main").unwrap(), ["test it", "fix it"]);
        assert_eq!(
            subjects(&head, "next"),
            Err("next is not fetched from origin".into())
        );

        repo.push_head(&head).unwrap();
        let bare = dir.path().join("bare");
        assert_eq!(git(&bare, &["rev-parse", "fix"]), head.oid);
        assert!(repo.head_branch().unwrap().pushed);
        assert_eq!(
            git(&work, &["config", "branch.fix.merge"]),
            "refs/heads/fix",
            "tracked from now on"
        );

        // A branch that moved since it was read is not pushed.
        commit(&work, "more");
        assert_eq!(
            repo.push_head(&head),
            Err("fix has moved: read it again".into())
        );
        assert_eq!(git(&bare, &["rev-parse", "fix"]), head.oid);

        // Nor is one the remote has other commits on.
        git(&work, &["reset", "-q", "--hard", "main"]);
        commit(&work, "other");
        let other = repo.head_branch().unwrap();
        let error = repo.push_head(&other).unwrap_err();
        assert!(
            error.starts_with("could not push fix: ! [rejected]"),
            "{error}"
        );

        git(&work, &["switch", "-q", "--detach"]);
        assert_eq!(
            repo.head_branch(),
            Err("no branch is checked out: switch to one, or make one".into())
        );
    }

    #[test]
    fn the_nearest_pull_request_a_branch_is_on_top_of_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let repo = work_tree(dir.path(), "origin", "https://github.com/o/n.git");
        let work = repo.root().to_path_buf();
        let fetched = |branch: &str, at: &str| {
            let name = format!("refs/remotes/origin/{branch}");
            git(&work, &["update-ref", &name, at]);
        };
        // `fix` is two commits over `main`: `low` has none of them, `mid` one, `fix` all. `side`
        // has one that `fix` lacks.
        fetched("low", "main");
        fetched("mid", "fix~1");
        fetched("fix", "fix");
        git(&work, &["switch", "-q", "-c", "side", "fix~1"]);
        commit(&work, "aside");
        fetched("side", "side");
        git(&work, &["switch", "-q", "fix"]);
        let head = repo.head_branch().unwrap();
        let pulls = |branches: &[&str]| -> Vec<OpenBranch> {
            (branches.iter().zip(1..))
                .map(|(branch, number)| OpenBranch {
                    number,
                    title: "t".into(),
                    branch: (*branch).into(),
                    place: None,
                })
                .collect()
        };
        let under = |branches: &[&str], head: &HeadBranch| {
            let pulls = pulls(branches);
            repo.pull_under(head, "main", &pulls)
                .map(|p| p.branch.clone())
        };
        let all = ["low", "fix", "side", "gone", "mid"];
        assert_eq!(under(&all, &head), Some("mid".into()));
        assert_eq!(under(&["low", "fix", "side", "gone"], &head), None);

        commit(&work, "more");
        fetched("top", "fix~1");
        let head = repo.head_branch().unwrap();
        assert_eq!(under(&["mid", "top"], &head), Some("top".into()));
    }

    #[test]
    fn what_a_branch_brings_is_counted_from_where_it_left_the_base() {
        let dir = tempfile::tempdir().unwrap();
        let repo = work_tree(dir.path(), "origin", "https://github.com/o/n.git");
        let work = repo.root().to_path_buf();
        let write = |name: &str, text: &str| {
            std::fs::write(work.join(name), text).unwrap();
            git(&work, &["add", "."]);
            git(&work, &["commit", "-qm", name]);
        };
        git(&work, &["switch", "-q", "-C", "main"]);
        write("shared", "one\ntwo\n");
        git(&work, &["switch", "-q", "-C", "fix"]);
        write("shared", "one\n2\n");
        write("mine", "a\nb\n");
        let from = git(&work, &["rev-parse", "main"]);
        // The base has gone on, elsewhere.
        git(&work, &["switch", "-q", "main"]);
        write("theirs", "x\n");
        git(&work, &["update-ref", "refs/remotes/origin/main", "main"]);
        git(&work, &["switch", "-q", "fix"]);
        let head = repo.head_branch().unwrap();
        let mut brings = Brings {
            from,
            files: 2,
            additions: 3,
            deletions: 1,
            conflicts: Vec::new(),
        };
        assert_eq!(repo.brings(&head, "main").as_ref(), Ok(&brings));
        // Then in the same line.
        git(&work, &["switch", "-q", "main"]);
        write("shared", "one\nTWO\n");
        git(&work, &["update-ref", "refs/remotes/origin/main", "main"]);
        brings.conflicts = vec!["shared".into()];
        assert_eq!(repo.brings(&head, "main").as_ref(), Ok(&brings));
        assert!(repo.brings(&head, "gone").is_err());
    }

    #[test]
    fn a_fork_s_branch_is_named_with_its_owner() {
        let dir = tempfile::tempdir().unwrap();
        let repo = work_tree(dir.path(), "origin", "https://github.com/me/n.git");
        let up = "https://github.com/o/n.git";
        git(repo.root(), &["remote", "add", "upstream", up]);
        git(
            repo.root(),
            &["update-ref", "refs/remotes/upstream/dev", "main"],
        );
        let head = repo.head_branch().unwrap();
        assert_eq!(head.repository.to_string(), "o/n");
        assert_eq!(head.push_repository.to_string(), "me/n");
        assert_eq!(head.head_ref(), "me:fix");
        assert_eq!(
            head.compare_url("v1#2"),
            "https://github.com/o/n/compare/v1%232...me:fix?expand=1"
        );
        assert_eq!(head.bases, ["dev"], "the upstream's, not the fork's");
        assert_eq!(repo.commits_over(&head, "dev").unwrap().len(), 2);

        git(
            repo.root(),
            &["config", "branch.fix.pushRemote", "upstream"],
        );
        let head = repo.head_branch().unwrap();
        assert_eq!(head.head_ref(), "fix");
        assert!(head.compare_url("dev").contains("/compare/dev...fix?"));
    }

    #[test]
    fn titles_and_descriptions_come_from_the_commits_or_the_template() {
        let commit = |message: &str| Commit {
            hash: "h".into(),
            id: "hash".into(),
            author: "a".into(),
            time: 0,
            message: message.into(),
            cut: false,
        };
        let one = [commit("fix it\n\nIt was\nbroken.")];
        let text = |title: &str, body: &str| (title.to_owned(), body.to_owned());
        assert_eq!(suggest(&one, None), text("fix it", "It was\nbroken."));
        assert_eq!(suggest(&one, Some("## What\n")), text("fix it", "## What"));
        let two = [commit("test it"), one[0].clone()];
        assert_eq!(suggest(&two, None), text("fix it", "- fix it\n- test it"));
        assert_eq!(suggest(&[], None), text("", ""));
    }

    #[test]
    fn a_pull_request_whose_answer_was_lost_is_looked_for() {
        let dir = tempfile::tempdir().unwrap();
        let repo = work_tree(dir.path(), "origin", "https://github.com/me/n.git");
        let up = "https://github.com/o/n.git";
        git(repo.root(), &["remote", "add", "upstream", up]);
        let head = repo.head_branch().unwrap();
        assert_eq!(head.head_ref(), "me:fix", "a fork's");
        let target = PullTarget {
            id: "R_1".into(),
            default_branch: Some("dev".into()),
            open: None,
            templates: Vec::new(),
            viewer: None,
            permission: "write".into(),
            pulls: Vec::new(),
            stacks: false,
        };
        let open = |number: u64, mine: bool, at: &str| {
            json!({"number": number, "id": format!("PR_{number}"), "viewerDidAuthor": mine,
                "createdAt": at, "headRepositoryOwner": {"login": "Me"}})
        };
        let mut others = open(13, true, &jiff::Timestamp::now().to_string());
        others["headRepositoryOwner"]["login"] = json!("team");
        let now = jiff::Timestamp::now().to_string();
        let case = |nodes: Vec<Value>| {
            let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
            let record = seen.clone();
            let mut client = Client::new(Box::new(move |body: Value| {
                record.lock().unwrap().push(body.clone());
                match body["query"].as_str().unwrap().contains("mutation") {
                    true => Err("GitHub did not answer: timeout".into()),
                    false => Ok(json!({"data": {"node": {"pullRequests": {"nodes": nodes}}}})),
                }
            }));
            let opened = client.create_pull(&target, &head, "dev", "Fix", "", false);
            (opened, std::mem::take(&mut *seen.lock().unwrap()))
        };
        let (found, asked) = case(vec![others.clone(), open(12, true, &now)]);
        assert_eq!(found, Ok((12, "PR_12".into())));
        assert_eq!(asked.len(), 2, "one look");
        assert_eq!(asked[1]["variables"]["head"], "fix");
        // Another's, one from before the send, one of another fork, and none are not it.
        for nodes in [
            vec![others],
            vec![open(12, false, &now)],
            vec![open(12, true, "2020-01-01T00:00:00Z")],
            vec![],
        ] {
            let (opened, _) = case(nodes);
            assert!(opened.unwrap_err().contains("did not answer"));
        }
    }

    #[test]
    fn the_target_is_read_and_the_pull_request_opened() {
        let dir = tempfile::tempdir().unwrap();
        let repo = work_tree(dir.path(), "origin", "https://github.com/me/n.git");
        let up = "https://github.com/o/n.git";
        git(repo.root(), &["remote", "add", "upstream", up]);
        let head = repo.head_branch().unwrap();
        let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
        let record = sent.clone();
        let mut client = Client::new(Box::new(move |body: Value| {
            let creating = body["query"].as_str().unwrap().contains("mutation");
            record.lock().unwrap().push(body["variables"].clone());
            Ok(match creating {
                true => {
                    json!({"data": {"createPullRequest": {"pullRequest": {"number": 12, "id": "PR_12"}}}})
                }
                false => json!({"data": {"viewer": {"id": "U_me", "login": "me"}, "repository": {
                    "id": "R_1", "viewerPermission": "WRITE",
                    "defaultBranchRef": {"name": "dev"},
                    "pullRequestTemplates": [
                        {"filename": "empty.md", "body": " "},
                        {"filename": "agent_pull_request_template.md", "body": "By an agent"},
                        {"filename": "PULL_REQUEST_TEMPLATE.md", "body": "## What"},
                        {"filename": "bug-fix.md", "body": "## Bug"}],
                    "others": {"nodes": [
                        {"number": 7, "title": "Seven", "headRefName": "seven",
                         "isCrossRepository": false, "stackEntry": null},
                        {"number": 8, "title": "Eight", "headRefName": "eight",
                         "isCrossRepository": false,
                         "stackEntry": {"position": 2, "stack": {"number": 1, "size": 3}}},
                        {"number": 9, "title": "Nine", "headRefName": "nine",
                         "isCrossRepository": true}]},
                    "pullRequests": {"nodes": [
                        {"number": 3, "headRepositoryOwner": {"login": "someone"}},
                        {"number": 4, "headRepositoryOwner": null},
                        {"number": 5, "headRepositoryOwner": {"login": "Me"}}]}}}}),
            })
        }));
        let target = client.pull_target(&head).unwrap();
        assert_eq!(
            target,
            PullTarget {
                id: "R_1".into(),
                default_branch: Some("dev".into()),
                open: Some(5),
                templates: [
                    ("Agent", "By an agent", false),
                    ("Template", "## What", true),
                    ("Bug fix", "## Bug", false),
                ]
                .map(|(name, body, usual)| PullTemplate {
                    name: name.into(),
                    body: body.into(),
                    usual,
                })
                .into(),
                viewer: Some(Person {
                    id: "U_me".into(),
                    login: "me".into(),
                }),
                permission: "write".into(),
                pulls: vec![
                    OpenBranch {
                        number: 7,
                        title: "Seven".into(),
                        branch: "seven".into(),
                        place: None,
                    },
                    OpenBranch {
                        number: 8,
                        title: "Eight".into(),
                        branch: "eight".into(),
                        place: Some(StackPlace {
                            stack: 1,
                            position: 2,
                            size: 3,
                        }),
                    },
                ],
                stacks: true,
            },
            "the one open from the fork's branch"
        );
        assert!(target.pulls[0].is_top() && !target.pulls[1].is_top());
        let number = client.create_pull(&target, &head, "dev", "Fix", "Text", true);
        assert_eq!(number, Ok((12, "PR_12".into())));
        let sent = sent.lock().unwrap();
        assert_eq!(
            *sent,
            [
                json!({"owner": "o", "name": "n", "branch": "fix"}),
                json!({"repository": "R_1", "base": "dev", "head": "me:fix", "title": "Fix",
                    "body": "Text", "draft": true}),
            ]
        );
    }
}
