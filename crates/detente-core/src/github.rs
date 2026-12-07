//! GitHub access (ARCH-3): finding a work tree's repository on GitHub, the user's token, and
//! pull requests through the GraphQL API.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::git::Repo;

/// A repository on GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Repository {
    pub owner: String,
    pub name: String,
}

impl std::fmt::Display for Repository {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.owner, self.name)
    }
}

/// The repository a `github.com` remote URL names: `https://github.com/OWNER/NAME(.git)`,
/// `git@github.com:OWNER/NAME(.git)`, or `ssh://git@github.com/OWNER/NAME(.git)`.
pub fn parse_remote(url: &str) -> Option<Repository> {
    let url = url.trim();
    let rest = ["https://", "http://", "ssh://", "git://"]
        .iter()
        .find_map(|scheme| url.strip_prefix(scheme))
        .map(|rest| rest.split_once('@').map_or(rest, |(_, host)| host))
        .and_then(|rest| rest.strip_prefix("github.com/"))
        .or_else(|| url.strip_prefix("git@github.com:"))?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, name) = rest.split_once('/')?;
    let valid = |s: &str| !s.is_empty() && !s.contains('/');
    (valid(owner) && valid(name)).then(|| Repository {
        owner: owner.into(),
        name: name.into(),
    })
}

/// A pull request named on the command line or by an agent: its number, and its repository
/// when a URL or `OWNER/NAME#N` gave one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRef {
    pub repository: Option<Repository>,
    pub number: u64,
}

/// Parses `1234`, `#1234`, `OWNER/NAME#1234`, or `https://github.com/OWNER/NAME/pull/1234`
/// (with anything after the number).
pub fn parse_pull(arg: &str) -> Option<PullRef> {
    let arg = arg.trim();
    let number = |s: &str| s.parse::<u64>().ok().filter(|n| *n > 0);
    if let Some(path) = arg
        .strip_prefix("https://github.com/")
        .or_else(|| arg.strip_prefix("http://github.com/"))
    {
        let mut parts = path.split('/');
        let (owner, name, pull, n) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        let n = n.split(['?', '#']).next()?;
        return (pull == "pull" && !owner.is_empty() && !name.is_empty())
            .then_some(())
            .and_then(|_| number(n))
            .map(|number| PullRef {
                repository: Some(Repository {
                    owner: owner.into(),
                    name: name.into(),
                }),
                number,
            });
    }
    match arg.split_once('#') {
        Some(("", n)) => number(n).map(|number| PullRef {
            repository: None,
            number,
        }),
        Some((repo, n)) => {
            let (owner, name) = repo.split_once('/')?;
            let valid = |s: &str| !s.is_empty() && !s.contains('/');
            (valid(owner) && valid(name))
                .then_some(())
                .and_then(|_| number(n))
                .map(|number| PullRef {
                    repository: Some(Repository {
                        owner: owner.into(),
                        name: name.into(),
                    }),
                    number,
                })
        }
        None => number(arg).map(|number| PullRef {
            repository: None,
            number,
        }),
    }
}

impl Repo {
    /// The work tree's repository on GitHub and the remote naming it: `upstream` first (where
    /// a fork's pull requests live), then `origin`, then the other remotes in order.
    pub fn github(&self) -> Result<(String, Repository), String> {
        let out = self.git(&["remote"]).map_err(|e| e.to_string())?;
        let mut remotes: Vec<String> = String::from_utf8_lossy(&out)
            .lines()
            .map(str::to_owned)
            .collect();
        let rank = |r: &String| match r.as_str() {
            "upstream" => 0,
            "origin" => 1,
            _ => 2,
        };
        remotes.sort_by_key(rank);
        for remote in remotes {
            let Ok(url) = self.git(&["remote", "get-url", "--", &remote]) else {
                continue;
            };
            if let Some(repository) = parse_remote(&String::from_utf8_lossy(&url)) {
                return Ok((remote, repository));
            }
        }
        Err(format!(
            "{} has no github.com remote",
            self.root().display()
        ))
    }
}

/// The user's GitHub token: `gh auth token`, else `GITHUB_TOKEN`.
pub fn token() -> Result<String, String> {
    let from_gh = std::process::Command::new("gh")
        .args(["auth", "token", "--hostname", "github.com"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned());
    from_gh
        .into_iter()
        .chain(std::env::var("GITHUB_TOKEN").ok())
        .find(|t| !t.trim().is_empty())
        .ok_or_else(|| "no GitHub token: run `gh auth login` or set GITHUB_TOKEN".into())
}

/// Sends a GraphQL request body and returns the response body.
pub type Transport = dyn FnMut(Value) -> Result<Value, String> + Send;

/// The transport to `api.github.com` authenticated with `token`.
pub fn http(token: String) -> Box<Transport> {
    // ring rather than rustls's default aws-lc-rs, which needs cmake and a C toolchain to build.
    #[allow(deprecated)]
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(provider)
        .build();
    let agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .new_agent();
    Box::new(move |body| {
        let mut response = agent
            .post("https://api.github.com/graphql")
            .header("Authorization", &format!("bearer {token}"))
            .header("User-Agent", concat!("detente/", env!("CARGO_PKG_VERSION")))
            .send_json(&body)
            .map_err(|e| format!("could not reach GitHub: {e}"))?;
        let status = response.status();
        let value: Value = response
            .body_mut()
            .read_json()
            .map_err(|e| format!("GitHub answered {status} with no JSON: {e}"))?;
        if !status.is_success() {
            let message = value["message"].as_str().unwrap_or("no message");
            return Err(format!("GitHub answered {status}: {message}"));
        }
        Ok(value)
    })
}

/// A GraphQL client.
pub struct Client {
    transport: Box<Transport>,
}

/// The state of a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PullState {
    Open,
    Closed,
    Merged,
}

/// Whether the user marked a file of a pull request viewed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Viewed {
    Unviewed,
    Viewed,
    /// Viewed, then changed by a later commit.
    Dismissed,
}

/// A file a pull request changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullFile {
    pub path: String,
    pub additions: u64,
    pub deletions: u64,
    pub viewed: Viewed,
}

/// A pull request's overview and its changed files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    pub repository: Repository,
    pub number: u64,
    pub title: String,
    /// The description, in Markdown.
    pub body: String,
    pub url: String,
    pub state: PullState,
    pub draft: bool,
    /// The author's login; `None` for a deleted account.
    pub author: Option<String>,
    pub base_ref: String,
    pub head_ref: String,
    pub base_oid: String,
    pub head_oid: String,
    pub additions: u64,
    pub deletions: u64,
    pub files: Vec<PullFile>,
}

const PULL_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      number title body url state isDraft
      author { login }
      baseRefName headRefName baseRefOid headRefOid
      additions deletions
      files(first: 100, after: $after) {
        pageInfo { hasNextPage endCursor }
        nodes { path additions deletions viewerViewedState }
      }
    }
  }
}";

impl Client {
    pub fn new(transport: Box<Transport>) -> Client {
        Client { transport }
    }

    /// Runs `query` with `variables`, returning its `data`, or its errors joined.
    pub fn graphql(&mut self, query: &str, variables: Value) -> Result<Value, String> {
        let response = (self.transport)(json!({ "query": query, "variables": variables }))?;
        if let Some(errors) = response["errors"].as_array().filter(|e| !e.is_empty()) {
            let messages: Vec<&str> = errors
                .iter()
                .map(|e| e["message"].as_str().unwrap_or("unknown error"))
                .collect();
            return Err(messages.join("; "));
        }
        Ok(response["data"].clone())
    }

    /// Pull request `number` of `repository`, with every changed file.
    pub fn pull_request(
        &mut self,
        repository: &Repository,
        number: u64,
    ) -> Result<PullRequest, String> {
        let mut after = Value::Null;
        let mut pull: Option<PullRequest> = None;
        loop {
            let data = self.graphql(
                PULL_QUERY,
                json!({
                    "owner": repository.owner,
                    "name": repository.name,
                    "number": number,
                    "after": after,
                }),
            )?;
            let node = &data["repository"]["pullRequest"];
            if node.is_null() {
                return Err(format!("no pull request {repository}#{number}"));
            }
            let files = &node["files"];
            let page = files["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(pull_file)
                .collect::<Result<Vec<_>, _>>()?;
            match &mut pull {
                Some(pull) => pull.files.extend(page),
                None => {
                    let mut first = overview(repository, node)?;
                    first.files = page;
                    pull = Some(first);
                }
            }
            let info = &files["pageInfo"];
            if info["hasNextPage"].as_bool() != Some(true) {
                break;
            }
            after = info["endCursor"].clone();
        }
        pull.ok_or_else(|| format!("no pull request {repository}#{number}"))
    }
}

fn text(node: &Value, key: &str) -> Result<String, String> {
    node[key]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("GitHub sent no {key}"))
}

fn count(node: &Value, key: &str) -> Result<u64, String> {
    node[key]
        .as_u64()
        .ok_or_else(|| format!("GitHub sent no {key}"))
}

fn overview(repository: &Repository, node: &Value) -> Result<PullRequest, String> {
    let state = match node["state"].as_str() {
        Some("OPEN") => PullState::Open,
        Some("CLOSED") => PullState::Closed,
        Some("MERGED") => PullState::Merged,
        other => return Err(format!("unknown pull request state {other:?}")),
    };
    Ok(PullRequest {
        repository: repository.clone(),
        number: count(node, "number")?,
        title: text(node, "title")?,
        body: text(node, "body").unwrap_or_default(),
        url: text(node, "url")?,
        state,
        draft: node["isDraft"].as_bool().unwrap_or(false),
        author: node["author"]["login"].as_str().map(str::to_owned),
        base_ref: text(node, "baseRefName")?,
        head_ref: text(node, "headRefName")?,
        base_oid: text(node, "baseRefOid")?,
        head_oid: text(node, "headRefOid")?,
        additions: count(node, "additions")?,
        deletions: count(node, "deletions")?,
        files: Vec::new(),
    })
}

fn pull_file(node: &Value) -> Result<PullFile, String> {
    let viewed = match node["viewerViewedState"].as_str() {
        Some("VIEWED") => Viewed::Viewed,
        Some("DISMISSED") => Viewed::Dismissed,
        _ => Viewed::Unviewed,
    };
    Ok(PullFile {
        path: text(node, "path")?,
        additions: count(node, "additions")?,
        deletions: count(node, "deletions")?,
        viewed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command as Std;
    use std::sync::{Arc, Mutex};

    fn repository() -> Repository {
        Repository {
            owner: "o".into(),
            name: "n".into(),
        }
    }

    #[test]
    fn remotes_name_repositories() {
        for url in [
            "https://github.com/o/n.git",
            "https://github.com/o/n",
            "https://user@github.com/o/n/",
            "git@github.com:o/n.git",
            "ssh://git@github.com/o/n.git",
            "git://github.com/o/n.git\n",
        ] {
            assert_eq!(parse_remote(url), Some(repository()), "{url}");
        }
        for url in [
            "https://gitlab.com/o/n.git",
            "git@github.com:o.git",
            "https://github.com/o/n/extra",
            "/srv/git/n.git",
        ] {
            assert_eq!(parse_remote(url), None, "{url}");
        }
    }

    #[test]
    fn pull_requests_are_named_by_number_or_url() {
        let plain = |number| {
            Some(PullRef {
                repository: None,
                number,
            })
        };
        let full = |number| {
            Some(PullRef {
                repository: Some(repository()),
                number,
            })
        };
        assert_eq!(parse_pull("12"), plain(12));
        assert_eq!(parse_pull(" #12 "), plain(12));
        assert_eq!(parse_pull("o/n#12"), full(12));
        assert_eq!(parse_pull("https://github.com/o/n/pull/12"), full(12));
        assert_eq!(parse_pull("https://github.com/o/n/pull/12/files"), full(12));
        assert_eq!(
            parse_pull("https://github.com/o/n/pull/12#discussion"),
            full(12)
        );
        for bad in [
            "0",
            "#",
            "x",
            "o#12",
            "https://github.com/o/n/issues/12",
            "",
        ] {
            assert_eq!(parse_pull(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_repository_comes_from_upstream_then_origin() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let ok = Std::new("git")
                .args(args)
                .current_dir(dir.path())
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        let repo = Repo::discover(dir.path()).unwrap();
        assert!(
            repo.github()
                .unwrap_err()
                .ends_with("has no github.com remote")
        );
        git(&["remote", "add", "mirror", "https://example.com/m.git"]);
        git(&["remote", "add", "origin", "git@github.com:me/n.git"]);
        let mine = Repository {
            owner: "me".into(),
            name: "n".into(),
        };
        assert_eq!(repo.github(), Ok(("origin".into(), mine)));
        git(&["remote", "add", "upstream", "https://github.com/o/n.git"]);
        assert_eq!(repo.github(), Ok(("upstream".into(), repository())));
    }

    fn file(path: &str, viewed: &str) -> Value {
        json!({"path": path, "additions": 2, "deletions": 1, "viewerViewedState": viewed})
    }

    /// A transport answering with `pages` in turn, recording the requests.
    fn transport(pages: Vec<Value>, sent: Arc<Mutex<Vec<Value>>>) -> Box<Transport> {
        let mut pages = pages.into_iter();
        Box::new(move |body| {
            sent.lock().unwrap().push(body);
            Ok(pages.next().unwrap())
        })
    }

    #[test]
    fn pull_requests_are_read_with_every_file_page() {
        let node = |files: Vec<Value>, next: Option<&str>| {
            json!({"data": {"repository": {"pullRequest": {
                "number": 12, "title": "Fix", "body": "*why*", "url": "https://github.com/o/n/pull/12",
                "state": "OPEN", "isDraft": true, "author": null,
                "baseRefName": "main", "headRefName": "fix", "baseRefOid": "b0", "headRefOid": "h0",
                "additions": 4, "deletions": 2,
                "files": {
                    "pageInfo": {"hasNextPage": next.is_some(), "endCursor": next},
                    "nodes": files,
                },
            }}}})
        };
        let sent = Arc::new(Mutex::new(Vec::new()));
        let pages = vec![
            node(vec![file("a.rs", "VIEWED")], Some("c1")),
            node(
                vec![file("b.rs", "DISMISSED"), file("c.rs", "UNVIEWED")],
                None,
            ),
        ];
        let mut client = Client::new(transport(pages, sent.clone()));
        let pull = client.pull_request(&repository(), 12).unwrap();
        assert_eq!(
            (
                pull.title.as_str(),
                pull.state,
                pull.draft,
                pull.author.as_deref()
            ),
            ("Fix", PullState::Open, true, None)
        );
        assert_eq!(
            (pull.base_oid.as_str(), pull.head_oid.as_str()),
            ("b0", "h0")
        );
        let files: Vec<(&str, Viewed)> = pull
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.viewed))
            .collect();
        assert_eq!(
            files,
            [
                ("a.rs", Viewed::Viewed),
                ("b.rs", Viewed::Dismissed),
                ("c.rs", Viewed::Unviewed)
            ]
        );
        let sent = sent.lock().unwrap();
        assert_eq!(sent[0]["variables"]["after"], Value::Null);
        assert_eq!(sent[1]["variables"]["after"], "c1");
        assert_eq!(sent[1]["variables"]["number"], 12);
    }

    #[test]
    fn graphql_errors_and_missing_pull_requests_are_errors() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let pages = vec![
            json!({"data": {"repository": {"pullRequest": null}}}),
            json!({"errors": [{"message": "Bad credentials"}, {"message": "again"}]}),
        ];
        let mut client = Client::new(transport(pages, sent));
        assert_eq!(
            client.pull_request(&repository(), 3),
            Err("no pull request o/n#3".into())
        );
        assert_eq!(
            client.pull_request(&repository(), 3),
            Err("Bad credentials; again".into())
        );
    }
}
