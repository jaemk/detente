//! GitHub access (ARCH-3): finding a work tree's repository on GitHub, the user's token, and
//! pull requests through the GraphQL API.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::git::Repo;
use crate::outbox::CHANGED_SINCE;
use crate::settings::TokenSource;

mod about;
mod actions;
mod commit_comments;
mod details;
mod edits;
mod inbox;
mod installed;
mod new_pull;
mod news;
mod references;
mod replies;
mod resolve;
mod rules;
mod stack;
mod start;
mod suggestions;
mod tasks;
mod timeline;
mod upstream;

pub use about::{
    About, Deleted, Deployment, HIDE_REASONS, Hiding, Linked, LinkedBranch, Milestone,
    Subscription, branch_for_issue,
};
pub use actions::{
    ActionRun, Artifact, Gate, Job, RUNS_LISTED, RunFilter, RunPage, Runs, Step, Workflow,
};
pub use commit_comments::{CommitComment, CommitComments};
pub use details::{DETAILS, Details, fold_details};
pub use edits::{Edited, Saved, Texts, has_marks, join, same_text};
pub use inbox::{Notice, Subject};
pub use installed::{Installed, Lacking};
pub use new_pull::{Brings, HeadBranch, OpenBranch, PullTarget, PullTemplate, suggest};
pub use news::{News, Told, Verdict, What};
pub use references::{
    link_references, plain_links, plain_markdown, with_dark_pictures, with_emoji, with_plain_code,
};
pub use replies::SavedReply;
pub use rules::Rules;
pub use stack::{Branches, Joining, Landed, Merging, Stack, StackPlace, Stacked, stack_order};
pub use start::{InputKind, StartInput, Startable, Startables};
pub use suggestions::{NewCommit, Replaced, apply_suggestions};
pub use tasks::{Described, Task, task_at};
pub use timeline::{
    Check, Event, Label, Person, Reviewer, TimelineItem, row_labels, row_pushed, row_summary, rows,
};
pub(crate) use upstream::{SEEN, Upstream};

/// The host of GitHub itself.
pub const GITHUB: &str = "github.com";

fn github_host() -> String {
    GITHUB.to_owned()
}

/// A repository on GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Repository {
    /// The host it is on. What was kept before hosts were is github.com's.
    #[serde(default = "github_host")]
    pub host: String,
    pub owner: String,
    pub name: String,
}

impl Repository {
    /// `owner/name` on github.com.
    pub fn new(owner: impl Into<String>, name: impl Into<String>) -> Repository {
        Repository {
            host: github_host(),
            owner: owner.into(),
            name: name.into(),
        }
    }

    /// `OWNER/NAME`, as GitHub names it on its host, whichever that is.
    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    /// Its page: `https://HOST/OWNER/NAME`.
    pub fn url(&self) -> String {
        format!("https://{}/{}/{}", self.host, self.owner, self.name)
    }

    /// Whether `other` names the same repository: GitHub's names ignore case, as hosts do.
    pub fn same(&self, other: &Repository) -> bool {
        self.host.eq_ignore_ascii_case(&other.host)
            && self.owner.eq_ignore_ascii_case(&other.owner)
            && self.name.eq_ignore_ascii_case(&other.name)
    }
}

/// `OWNER/NAME`, with `HOST/` before it for a host other than github.com.
impl std::fmt::Display for Repository {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if !self.host.eq_ignore_ascii_case(GITHUB) {
            write!(f, "{}/", self.host)?;
        }
        write!(f, "{}/{}", self.owner, self.name)
    }
}

/// The repository a `github.com` remote URL names: `https://github.com/OWNER/NAME(.git)`,
/// `git@github.com:OWNER/NAME(.git)`, or `ssh://git@github.com/OWNER/NAME(.git)`.
pub fn parse_remote(url: &str) -> Option<Repository> {
    parse_remote_on(url, GITHUB)
}

/// [`parse_remote`] of a URL of `host`'s.
fn parse_remote_on(url: &str, host: &str) -> Option<Repository> {
    // A host's name ignores case.
    fn after<'a>(rest: &'a str, host: &str, mark: char) -> Option<&'a str> {
        let (named, rest) = rest.split_once(mark)?;
        named.eq_ignore_ascii_case(host).then_some(rest)
    }
    let url = url.trim();
    let rest = ["https://", "http://", "ssh://", "git://"]
        .iter()
        .find_map(|scheme| url.strip_prefix(scheme))
        .map(|rest| rest.split_once('@').map_or(rest, |(_, host)| host))
        .and_then(|rest| after(rest, host, '/'))
        .or_else(|| after(url.strip_prefix("git@")?, host, ':'))?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, name) = rest.split_once('/')?;
    let valid = |s: &str| !s.is_empty() && !s.contains('/');
    (valid(owner) && valid(name)).then(|| Repository {
        host: host.to_owned(),
        owner: owner.into(),
        name: name.into(),
    })
}

/// The repository a remote URL names: as [`parse_remote`], on a host the settings list, or an
/// ssh remote whose host is an alias of one of those in ssh's configuration
/// (`git@github-work:OWNER/NAME`).
fn named_repository(url: &str) -> Option<Repository> {
    // The settings are read only for a URL that is not github.com's.
    parse_remote(url).or_else(|| remote_repository(url, &listed_hosts(), ssh_hostname))
}

/// [`named_repository`], with the Enterprise `hosts`, and `resolve` saying which host an alias
/// stands for.
fn remote_repository(
    url: &str,
    hosts: &[String],
    resolve: impl Fn(&str) -> Option<String>,
) -> Option<Repository> {
    let mut known = std::iter::once(GITHUB).chain(hosts.iter().map(String::as_str));
    known
        .clone()
        .find_map(|host| parse_remote_on(url, host))
        .or_else(|| {
            let (alias, path) = ssh_remote(url.trim())?;
            let real = resolve(alias)?;
            let host = match real.eq_ignore_ascii_case("ssh.github.com") {
                true => GITHUB,
                false => known.find(|host| real.eq_ignore_ascii_case(host))?,
            };
            parse_remote_on(&format!("git@{host}:{path}"), host)
        })
}

/// The host of a remote URL that names `OWNER/NAME` on one that may be GitHub Enterprise.
fn enterprise_host(url: &str) -> Option<String> {
    let others = [
        "bitbucket.org",
        "codeberg.org",
        "gitlab.com",
        "ssh.dev.azure.com",
    ];
    let url = match ssh_remote(url) {
        Some((host, path)) => format!("https://{host}/{path}"),
        None => {
            let rest = url.strip_prefix("https://")?;
            let (authority, path) = rest.split_once('/')?;
            format!("https://{}/{path}", authority.rsplit('@').next()?)
        }
    };
    let host = crate::clones::parse_repository(&url)?.host;
    (host != GITHUB && !others.contains(&&*host)).then_some(host)
}

/// The Enterprise hosts the settings file lists; none when it cannot be read, which
/// [`token_for`] says.
fn listed_hosts() -> Vec<String> {
    let settings = crate::settings::path().map(|path| crate::settings::Settings::load(&path));
    match settings {
        Some(Ok(settings)) => settings.github.hosts.into_keys().collect(),
        _ => Vec::new(),
    }
}

/// The host and path of an ssh remote, when the host is plain enough to hand to `ssh`: one
/// starting with `-` would be read as an option.
fn ssh_remote(url: &str) -> Option<(&str, &str)> {
    let after_user = |authority: &'_ str| authority.rfind('@').map_or(0, |at| at + 1);
    let (host, path) = match url.strip_prefix("ssh://") {
        Some(rest) => {
            let (authority, path) = rest.split_once('/')?;
            let host = &authority[after_user(authority)..];
            (host.split_once(':').map_or(host, |(host, _)| host), path)
        }
        None if url.contains("://") => return None,
        None => {
            let (authority, path) = url.split_once(':')?;
            if authority.contains('/') {
                return None;
            }
            (&authority[after_user(authority)..], path)
        }
    };
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    // A single letter is a Windows drive.
    (host.len() > 1 && !host.starts_with('-') && host.chars().all(plain))
        .then(|| (host, path.trim_start_matches('/')))
}

/// The `hostname` ssh's configuration gives `host` (`ssh -G`, which connects to nothing),
/// asked once per run of the app.
fn ssh_hostname(host: &str) -> Option<String> {
    static KNOWN: std::sync::LazyLock<std::sync::Mutex<HashMap<String, Option<String>>>> =
        std::sync::LazyLock::new(Default::default);
    let known = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(answer) = known().get(host) {
        return answer.clone();
    }
    let answer = ask_ssh(host);
    known().insert(host.to_owned(), answer.clone());
    answer
}

/// Runs `ssh -G HOST`, giving it two seconds.
fn ask_ssh(host: &str) -> Option<String> {
    use std::process::{Command, Stdio};

    let mut child = Command::new("ssh")
        .args(["-G", host])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while child.try_wait().ok()?.is_none() {
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let out = child.wait_with_output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let name = text.lines().find_map(|line| line.strip_prefix("hostname "));
    out.status.success().then(|| name.map(str::to_owned))?
}

/// A pull request named on the command line or by an agent: its number, and its repository
/// when a URL or `OWNER/NAME#N` gave one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRef {
    pub repository: Option<Repository>,
    pub number: u64,
}

/// Parses `1234`, `#1234`, `OWNER/NAME#1234`, `HOST/OWNER/NAME#1234`, or
/// `https://HOST/OWNER/NAME/pull/1234` (with anything after the number). Naming a host does not
/// make it one a token is sent to ([`token_for`]).
pub fn parse_pull(arg: &str) -> Option<PullRef> {
    let arg = arg.trim();
    let number = |s: &str| s.parse::<u64>().ok().filter(|n| *n > 0);
    let host_like = |s: &str| {
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
        s.contains('.') && !s.starts_with(['.', '-']) && s.chars().all(plain)
    };
    let on = |host: &str, owner: &str, name: &str| {
        let host = match host.eq_ignore_ascii_case(GITHUB) {
            true => GITHUB,
            false => host,
        };
        Repository {
            host: host.to_owned(),
            owner: owner.into(),
            name: name.into(),
        }
    };
    if let Some(path) = arg
        .strip_prefix("https://")
        .or_else(|| arg.strip_prefix("http://"))
    {
        let mut parts = path.split('/');
        let (host, owner, name) = (parts.next()?, parts.next()?, parts.next()?);
        let (pull, n) = (parts.next()?, parts.next()?);
        let n = n.split(['?', '#']).next()?;
        return (pull == "pull" && host_like(host) && !owner.is_empty() && !name.is_empty())
            .then_some(())
            .and_then(|_| number(n))
            .map(|number| PullRef {
                repository: Some(on(host, owner, name)),
                number,
            });
    }
    match arg.split_once('#') {
        Some(("", n)) => number(n).map(|number| PullRef {
            repository: None,
            number,
        }),
        Some((repo, n)) => {
            // An owner's name has no `.`, so three parts that start with one are a host's.
            let (host, repo) = match repo.split_once('/') {
                Some((host, rest)) if host_like(host) && rest.contains('/') => (host, rest),
                _ => (GITHUB, repo),
            };
            let (owner, name) = repo.split_once('/')?;
            let valid = |s: &str| !s.is_empty() && !s.contains('/');
            (valid(owner) && valid(name))
                .then_some(())
                .and_then(|_| number(n))
                .map(|number| PullRef {
                    repository: Some(on(host, owner, name)),
                    number,
                })
        }
        None => number(arg).map(|number| PullRef {
            repository: None,
            number,
        }),
    }
}

/// `path` in a URL: unreserved characters and `/` as they are, other bytes percent-encoded.
pub(crate) fn percent_encoded(path: &[u8]) -> String {
    let mut encoded = String::new();
    for &byte in path {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                encoded.push(byte as char)
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// The link to `path` (relative to the root) at `commit` on GitHub, with `lines` (from 1,
/// inclusive) selected: `https://github.com/OWNER/NAME/blob/COMMIT/PATH#L10-L20`.
pub fn permalink(
    repository: &Repository,
    commit: &str,
    path: &Path,
    lines: Option<(usize, usize)>,
) -> String {
    let encoded = percent_encoded(path.to_string_lossy().replace('\\', "/").as_bytes());
    let anchor = match lines {
        Some((start, end)) if end > start => format!("#L{start}-L{end}"),
        Some((start, _)) => format!("#L{start}"),
        None => String::new(),
    };
    format!("{}/blob/{commit}/{encoded}{anchor}", repository.url())
}

/// A GitHub link to lines of a file ([`Repo::permalink`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Permalink {
    pub url: String,
    /// The remote the link is to, when the commit is on none of its branches: GitHub may not
    /// have it.
    pub unpushed: Option<String>,
}

/// Where a pull request's commits are fetched from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A remote of the repository, by name: git's own credentials and negotiation apply.
    Remote(String),
    /// A URL no remote names (a fork's upstream, or a fork): fetched from only into a
    /// repository that shares history with it.
    Url(String),
}

impl Source {
    fn as_str(&self) -> &str {
        match self {
            Source::Remote(name) => name,
            Source::Url(url) => url,
        }
    }
}

/// The most connections made for a pull request's earlier heads ([`Repo::fetch_earlier`]).
const EARLIER_FETCHES: u32 = 8;

/// Fetches `oids` together when `whole` (they are not known to fail so), and when that fails
/// each half the same way, while `left` connections remain.
fn fetch_halves(fetch: &dyn Fn(&[&str]) -> bool, oids: &[&str], whole: bool, left: &mut u32) {
    if oids.is_empty() {
        return;
    }
    if whole {
        if *left == 0 {
            return;
        }
        *left -= 1;
        if fetch(oids) || oids.len() == 1 {
            return;
        }
    }
    let (first, second) = oids.split_at(oids.len() / 2);
    fetch_halves(fetch, first, true, left);
    fetch_halves(fetch, second, true, left);
}

/// Where `repository`'s commits are fetched from into `repo`: its remote of that repository,
/// else the repository's URL.
pub fn source_for(repo: &Repo, repository: &Repository) -> Source {
    match repo.remote_naming(repository) {
        Some(remote) => Source::Remote(remote),
        None => Source::Url(format!("{}.git", repository.url())),
    }
}

/// What is said of a pull request whose repository is in none of the folders tried.
fn elsewhere(pull: &PullRequest) -> String {
    format!(
        "{} is not in a folder opened here, and shares no history with this one: run \
         `detente clone {}` first, or see {}",
        pull.repository, pull.repository, pull.url
    )
}

/// The refs kept of the pull requests fetched ([`Repo::fetch_pull`]).
const PULL_REFS: &str = "refs/detente/pull/";

/// The refs `REFS/head` and `REFS/base` kept of pull request `number` of `repository`; `None`
/// for a name GitHub does not give.
fn pull_refs(repository: &Repository, number: u64) -> Option<String> {
    let (owner, name) = crate::saved::names(repository)?;
    Some(format!("{PULL_REFS}{owner}/{name}/{number}"))
}

/// The pull request the ref `name` is kept of ([`pull_refs`]).
fn kept_pull(name: &str) -> Option<(Repository, u64)> {
    let mut parts = name.strip_prefix(PULL_REFS)?.split('/');
    let (owner, name, number) = (parts.next()?, parts.next()?, parts.next()?);
    let (owner, host) = owner.split_once('@').unwrap_or((owner, GITHUB));
    let mut repository = Repository::new(owner, name);
    repository.host = host.to_owned();
    Some((repository, number.parse().ok()?))
}

impl Repo {
    /// The link to `path`'s `lines` (from 1, inclusive) at the commit `rev` names, or `HEAD`'s
    /// for the work tree, on the repository [`Repo::github`] finds.
    pub fn permalink(
        &self,
        rev: Option<&str>,
        path: &Path,
        lines: Option<(usize, usize)>,
    ) -> Result<Permalink, String> {
        self.linked(rev, |repository, commit| {
            permalink(repository, commit, path, lines)
        })
    }

    /// The link to folder `path` at the commit `rev` names, as [`Repo::permalink`] has a file's.
    pub fn folder_permalink(&self, rev: Option<&str>, path: &Path) -> Result<Permalink, String> {
        self.linked(rev, |repository, commit| {
            permalink(repository, commit, path, None).replacen("/blob/", "/tree/", 1)
        })
    }

    /// What `url` makes of the repository on GitHub and the commit `rev` names.
    fn linked(
        &self,
        rev: Option<&str>,
        url: impl FnOnce(&Repository, &str) -> String,
    ) -> Result<Permalink, String> {
        let (remote, repository) = self.github()?;
        let commit = self.commit_hash(rev.unwrap_or("HEAD"))?;
        let pattern = format!("refs/remotes/{remote}/");
        let on = self
            .git(&["for-each-ref", "--count=1", "--contains", &commit, &pattern])
            .map(|out| !out.is_empty())
            .unwrap_or(false);
        Ok(Permalink {
            url: url(&repository, &commit),
            unpushed: (!on).then_some(remote),
        })
    }

    /// The remotes that name a repository on GitHub, with it: `upstream` first (where a
    /// fork's pull requests live), then `origin`, then the others in order.
    fn github_remotes(&self) -> Result<Vec<(String, Repository)>, String> {
        let named = (self.remote_urls()?.into_iter())
            .filter_map(|(remote, url)| Some((remote, named_repository(&url)?)));
        Ok(named.collect())
    }

    /// The remotes and their URLs, in the order of [`Repo::github_remotes`].
    fn remote_urls(&self) -> Result<Vec<(String, String)>, String> {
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
        let with_urls = remotes.into_iter().filter_map(|remote| {
            let url = self.git(&["remote", "get-url", "--", &remote]).ok()?;
            Some((remote, String::from_utf8_lossy(&url).trim().to_owned()))
        });
        Ok(with_urls.collect())
    }

    /// The work tree's repository on GitHub and the remote naming it, the first of
    /// `upstream`, `origin`, and the other remotes in order.
    pub fn github(&self) -> Result<(String, Repository), String> {
        if let Some(first) = self.github_remotes()?.into_iter().next() {
            return Ok(first);
        }
        let on = match listed_hosts().is_empty() {
            true => GITHUB,
            false => "GitHub",
        };
        let remotes = self.remote_urls()?;
        let elsewhere = (remotes.iter()).find_map(|(r, url)| Some((r, enterprise_host(url)?)));
        let hint = elsewhere.map(|(remote, host)| {
            format!(
                ": `{remote}` is on {host}. If that is GitHub Enterprise, add \
                 `[github.hosts.\"{host}\"]` to the settings"
            )
        });
        let root = self.root().display();
        Err(format!(
            "{root} has no {on} remote{}",
            hint.unwrap_or_default()
        ))
    }

    /// The remote that names `repository`, when one does.
    pub fn remote_naming(&self, repository: &Repository) -> Option<String> {
        let remotes = self.github_remotes().ok()?;
        (remotes.into_iter()).find_map(|(remote, named)| named.same(repository).then_some(remote))
    }

    /// Fetches `pull`'s base and head commits from `source` when they are not here: by
    /// commit, else by `refs/pull/N/head` and the base branch. Returns the merge base the pull
    /// request's diff starts from.
    pub fn fetch_pull(&self, source: &Source, pull: &PullRequest) -> Result<String, String> {
        self.fetch_commits(source, pull, &[])
    }

    /// What the repository at `url` offers: the commits its branches and tags are at, one a
    /// line; `None` when it cannot be asked.
    fn advertised(&self, url: &str) -> Option<Vec<u8>> {
        let mut args = self.ssh_options();
        args.extend(["ls-remote", "--heads", "--tags", "--", url]);
        let out = self.git(&args).ok()?;
        let tips = String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .fold(String::new(), |tips, oid| tips + oid + "\n");
        Some(tips.into_bytes())
    }

    /// Whether this repository shares history with the one at `url`, which `pull` is of: one
    /// of the pull request's commits is here, or a commit a branch or tag there is at
    /// (`tips`, read from `url` once and kept). Fetching from a repository that shares none
    /// would download all of it, into a repository it has nothing to do with.
    fn shares_history(&self, url: &str, pull: &PullRequest, tips: &mut Option<Vec<u8>>) -> bool {
        if self.has_commit(&pull.base_oid) || self.has_commit(&pull.head_oid) {
            return true;
        }
        let tips = tips.get_or_insert_with(|| self.advertised(url).unwrap_or_default());
        if tips.is_empty() {
            return false;
        }
        (self.git_with(
            &["cat-file", "--batch-check"],
            &[crate::git::no_lazy_fetch()],
            tips,
        ))
        .is_ok_and(|out| {
            (String::from_utf8_lossy(&out).lines()).any(|line| !line.ends_with(" missing"))
        })
    }

    /// The earlier heads of `pull` that are not here: the commit the viewer reviewed, and both
    /// ends of each force-push (REVIEW-7).
    pub fn earlier_missing(&self, pull: &PullRequest) -> Vec<String> {
        let pushed = pull.timeline.iter().flat_map(|item| match &item.event {
            Event::ForcePushed { before, after } => [before.as_ref(), after.as_ref()],
            _ => [None, None],
        });
        let mut earlier: Vec<String> = (pull.reviewed_oid.iter().chain(pushed.flatten()))
            .filter(|oid| !self.has_commit(oid))
            .cloned()
            .collect();
        earlier.sort_unstable();
        earlier.dedup();
        earlier
    }

    /// Fetches the earlier heads of `pull` ([`Self::earlier_missing`]) from `source`, for
    /// diffs since a review and across force-pushes, and returns those that could not be: a
    /// force-push may have left them unreachable. The diff itself does not need them, so this
    /// runs after [`Self::fetch_pull`]. They are asked for together; when that fails (one of
    /// them is not served), the reviewed commit is asked for alone, and the rest by halves
    /// to find those that are served: 8 connections at most, however many times the branch
    /// was pushed.
    pub fn fetch_earlier(&self, source: &Source, pull: &PullRequest) -> Vec<String> {
        let wanted = self.earlier_missing(pull);
        if wanted.is_empty()
            || matches!(source, Source::Url(url) if !self.shares_history(url, pull, &mut None))
        {
            return wanted;
        }
        let batch = self.ssh_options();
        // The head kept of the pull request is what the remote most likely has in common.
        let tip = pull_refs(&pull.repository, pull.number)
            .map(|refs| format!("{refs}/head"))
            .filter(|name| self.has_commit(name))
            .map(|name| format!("--negotiation-tip={name}"));
        let fetch = |oids: &[&str]| {
            let mut args = batch.clone();
            args.extend(["fetch", "--no-tags", "--quiet", "--no-write-fetch-head"]);
            args.extend(tip.as_deref());
            args.extend(["--", source.as_str()]);
            args.extend(oids);
            !oids.is_empty() && self.git_transfer(&args).is_ok()
        };
        let all: Vec<&str> = wanted.iter().map(String::as_str).collect();
        let mut left = EARLIER_FETCHES - 1;
        if !fetch(&all) && all.len() > 1 {
            let reviewed = pull.reviewed_oid.as_deref().filter(|oid| all.contains(oid));
            let rest: Vec<&str> = (all.iter().copied())
                .filter(|oid| Some(*oid) != reviewed)
                .collect();
            if let Some(reviewed) = reviewed {
                left -= 1;
                fetch(&[reviewed]);
                fetch_halves(&fetch, &rest, true, &mut left);
            } else {
                fetch_halves(&fetch, &rest, false, &mut left);
            }
        }
        self.earlier_missing(pull)
    }

    /// Names `pull`'s base and head under `refs/detente/pull/`, so the next fetch offers them
    /// as commits it has, and `git gc` keeps a pull request under review. Best effort.
    fn keep_pull(&self, pull: &PullRequest) {
        let Some(refs) = pull_refs(&pull.repository, pull.number) else {
            return;
        };
        for (name, oid) in [("base", &pull.base_oid), ("head", &pull.head_oid)] {
            let _ = self.git(&["update-ref", "--", &format!("{refs}/{name}"), oid]);
        }
    }

    /// A pull request fetched here ([`Self::keep_pull`]) whose head has `commit`, when no
    /// remote's branch does: `OWNER/NAME#N`.
    pub(crate) fn pull_with(&self, commit: &str) -> Option<String> {
        let with = |refs: &str| {
            let args = ["for-each-ref", "--contains", commit, "--format=%(refname)"];
            let out = self.git(&[&args[..], &[refs]].concat());
            String::from_utf8_lossy(&out.unwrap_or_default()).into_owned()
        };
        if !with("refs/remotes").is_empty() {
            return None;
        }
        let heads = with(PULL_REFS);
        let head = heads.lines().find(|name| name.ends_with("/head"))?;
        let (repository, number) = kept_pull(head)?;
        Some(format!("{repository}#{number}"))
    }

    /// Removes the refs [`Self::fetch_pull`] keeps of the pull requests `stale` says are no
    /// longer of use, leaving their commits to `git gc`. Returns how many pull requests'.
    pub fn prune_pulls(&self, stale: impl Fn(&Repository, u64) -> bool) -> usize {
        self.prune_seen();
        let listed = self.git(&["for-each-ref", "--format=%(refname)", PULL_REFS]);
        let listed = String::from_utf8_lossy(&listed.unwrap_or_default()).into_owned();
        let mut pruned = std::collections::BTreeSet::new();
        for name in listed.lines() {
            let Some((repository, number)) = kept_pull(name) else {
                continue;
            };
            if stale(&repository, number) && self.git(&["update-ref", "-d", "--", name]).is_ok() {
                pruned.insert((repository.to_string(), number));
            }
        }
        pruned.len()
    }

    /// The options for a git command that connects to a remote. ssh asks for a passphrase or a
    /// host key on the terminal, which may be an agent's: unless the user picked a command, it
    /// runs in batch mode and fails instead.
    fn ssh_options(&self) -> Vec<&'static str> {
        crate::ui_thread::waits("a git command to a remote");
        let own_ssh = crate::git::own_ssh() || self.git(&["config", "core.sshCommand"]).is_ok();
        match own_ssh {
            true => Vec::new(),
            false => crate::git::BATCH_SSH.to_vec(),
        }
    }

    /// Fetches as [`Self::fetch_pull`] does, with `options` given to each `git fetch`. A shallow
    /// clone, which may not have what the two have in common, is given more of its history.
    fn fetch_commits(
        &self,
        source: &Source,
        pull: &PullRequest,
        options: &[&str],
    ) -> Result<String, String> {
        if let Source::Url(url) = source
            && !self.shares_history(url, pull, &mut None)
        {
            return Err(elsewhere(pull));
        }
        let source = source.as_str();
        // Each fetch is a connection to the remote, so commits are fetched together when they
        // can be, and one by one when that fails (one of them is not served).
        let batch = self.ssh_options();
        let fetch_as = |deeper: Option<&str>, specs: &[&str]| {
            let mut args = batch.clone();
            args.extend(["fetch", "--no-tags", "--quiet"]);
            args.extend(deeper);
            args.extend(options);
            args.extend(["--", source]);
            args.extend(specs);
            self.git_transfer(&args).is_ok()
        };
        let fetch = |specs: &[&str]| fetch_as(None, specs);
        let wanted = [
            (&pull.base_oid, format!("refs/heads/{}", pull.base_ref)),
            (&pull.head_oid, format!("refs/pull/{}/head", pull.number)),
        ];
        let missing: Vec<&str> = (wanted.iter())
            .map(|(oid, _)| oid.as_str())
            .filter(|oid| !self.has_commit(oid))
            .collect();
        if !missing.is_empty() && !fetch(&missing) {
            for (oid, fallback) in &wanted {
                if !self.has_commit(oid) && !fetch(&[oid.as_str()]) {
                    fetch(&[fallback.as_str()]);
                }
            }
        }
        if let Some((oid, _)) = wanted.iter().find(|(oid, _)| !self.has_commit(oid)) {
            return Err(format!("could not fetch {oid} from {source}"));
        }
        self.keep_pull(pull);
        let both = [pull.base_oid.as_str(), pull.head_oid.as_str()];
        for deeper in [None, Some("--deepen=200"), Some("--unshallow")] {
            if deeper.is_some() && (self.shallow().is_empty() || !fetch_as(deeper, &both)) {
                break;
            }
            if let Ok(out) = self.git(&["merge-base", "--", both[0], both[1]]) {
                return Ok(String::from_utf8_lossy(&out).trim().to_owned());
            }
        }
        Err(format!(
            "#{} and {} have no commit in common here",
            pull.number, pull.base_ref
        ))
    }
}

/// How many reviewers approve a pull request, and how many ask for changes, by the latest of
/// each one's reviews that does either.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Reviews {
    pub approved: u64,
    pub changes_requested: u64,
}

impl PullRequest {
    /// Whether its branch was force-pushed.
    pub fn force_pushed(&self) -> bool {
        (self.timeline.iter()).any(|item| matches!(item.event, Event::ForcePushed { .. }))
    }
}

impl Reviews {
    /// The fields of a pull request [`Reviews::read`] counts.
    const FIELDS: &str = "latestOpinionatedReviews(first: 50) { nodes { state } }";

    fn read(node: &Value) -> Self {
        let count = |state: &str| {
            (node["latestOpinionatedReviews"]["nodes"].as_array())
                .into_iter()
                .flatten()
                .filter(|review| review["state"] == state)
                .count() as u64
        };
        Reviews {
            approved: count("APPROVED"),
            changes_requested: count("CHANGES_REQUESTED"),
        }
    }

    /// Whether no one approves or asks for changes.
    pub fn is_none(&self) -> bool {
        *self == Reviews::default()
    }

    /// `N approved`, `N requesting changes`, or both.
    pub fn text(&self) -> String {
        let counts = [
            (self.approved, "approved"),
            (self.changes_requested, "requesting changes"),
        ];
        counts
            .into_iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, what)| format!("{count} {what}"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// The fields [`timeline::checks`] reads a listed pull request's combined check state from.
const CHECKS_STATE_FIELDS: &str =
    "commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }";

/// The fields [`pushed_since_review`] reads of a pull request.
const REVIEWED_FIELDS: &str = "headRefOid viewerLatestReview { state commit { oid } }";

/// Whether commits were pushed to the pull request `node` since the viewer last sent a review of
/// it.
fn pushed_since_review(node: &Value) -> bool {
    let review = &node["viewerLatestReview"];
    // The commit of a review is null once it is gone.
    let reviewed = review["commit"]["oid"].as_str();
    let head = node["headRefOid"].as_str();
    !review.is_null() && review["state"] != "PENDING" && head.is_some() && head != reviewed
}

/// What combined check state `state` ([`PullRequest::checks_state`]) says of the checks:
/// `checks pass`, `checks fail`, or `checks running`.
pub fn checks_text(state: &str) -> &'static str {
    match state {
        "success" => "checks pass",
        "failure" | "error" => "checks fail",
        _ => "checks running",
    }
}

/// Check or review state `state` in the words the lists use: `passed`, `failed`, `running`.
pub fn check_word(state: &str) -> String {
    match state {
        "success" => "passed".into(),
        "failure" | "error" => "failed".into(),
        "pending" | "queued" | "in_progress" | "waiting" | "requested" | "expected" => {
            "running".into()
        }
        "startup_failure" => "failed to start".into(),
        "action_required" => "needs action".into(),
        other => other.replace('_', " "),
    }
}

/// What state `state` of a GitHub Actions run, job, or step says ([`ActionRun::state`]): as
/// [`check_word`], telling what is queued and what waits for someone.
pub fn run_word(state: &str) -> String {
    match state {
        "queued" | "requested" | "pending" => "queued".into(),
        "waiting" | "action_required" => "waiting for approval".into(),
        _ => check_word(state),
    }
}

/// The fields of a searched pull request [`read_item`] reads, with `place` those of its stack.
fn pull_item_fields(place: &str) -> String {
    format!(
        "number title url isDraft state updatedAt mergeable additions deletions \
         author {{ login ... on User {{ name }} }} labels(first: 5) {{ nodes {{ name color }} }} \
         comments {{ totalCount }} {} {CHECKS_STATE_FIELDS} {} {place}",
        Reviews::FIELDS,
        Branches::FIELDS
    )
}

/// The results of `search`: those that matched no fragment, as issues do one on pull requests, come
/// back empty.
fn found(search: &Value) -> impl Iterator<Item = &Value> {
    (search["nodes"].as_array())
        .into_iter()
        .flatten()
        .filter(|node| node.get("number").is_some())
}

/// A searched pull request or issue.
fn read_item(node: &Value) -> Result<Item, String> {
    let labels = timeline::labels(node);
    Ok(Item {
        number: node["number"].as_u64().ok_or("an item has no number")?,
        title: node["title"].as_str().unwrap_or_default().to_owned(),
        author: timeline::handle(&node["author"]),
        state: node["state"]
            .as_str()
            .unwrap_or_default()
            .to_ascii_lowercase(),
        state_reason: timeline::closed_as(&node["stateReason"]),
        draft: node["isDraft"].as_bool().unwrap_or(false),
        label_colors: labels.iter().map(|l| l.color.clone()).collect(),
        labels: labels.into_iter().map(|l| l.name).collect(),
        comments: node["comments"]["totalCount"].as_u64().unwrap_or(0),
        updated_at: node["updatedAt"].as_str().unwrap_or_default().to_owned(),
        url: node["url"].as_str().unwrap_or_default().to_owned(),
        reviews: Reviews::read(node),
        checks_state: timeline::checks(node).0,
        branches: Branches::read(node),
        stack: StackPlace::read(node),
        conflicts: node["mergeable"] == "CONFLICTING",
        lines: node["additions"].as_u64().zip(node["deletions"].as_u64()),
        pushed: pushed_since_review(node),
    })
}

/// A pull request or issue as a line of text: `#N TITLE (LOGIN) [LABEL]...`, then `facts` with
/// commas between them, those that are not empty.
fn listed(
    (number, title): (u64, &str),
    author: Option<&str>,
    labels: &[String],
    facts: impl IntoIterator<Item = String>,
) -> String {
    let mut line = format!("#{number} {title}");
    // `LOGIN (NAME)`: the login is enough here.
    if let Some(login) = author.and_then(|author| author.split(' ').next()) {
        line.push_str(&format!(" ({login})"));
    }
    for name in labels {
        line.push_str(&format!(" [{name}]"));
    }
    let facts: Vec<String> = facts.into_iter().filter(|f| !f.is_empty()).collect();
    if !facts.is_empty() {
        line.push_str(&format!(" {}", facts.join(", ")));
    }
    line
}

/// The reviews and checks of a listed pull request, for its line, e.g. `2 approved`,
/// `checks fail`.
fn standing(reviews: &Reviews, checks: Option<&str>) -> [String; 2] {
    [
        (!reviews.is_none()).then(|| reviews.text()),
        checks.map(|state| checks_text(state).to_owned()),
    ]
    .map(Option::unwrap_or_default)
}

/// A pull request in a list (REVIEW-1). The recently viewed are kept without what follows their
/// `url`, until they are read ([`Client::viewed`]).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PullSummary {
    pub number: u64,
    pub title: String,
    pub author: Option<String>,
    pub draft: bool,
    /// When it last changed, as GitHub gives it (RFC 3339).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub updated_at: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<PullState>,
    #[serde(default, skip_serializing_if = "Reviews::is_none")]
    pub reviews: Reviews,
    /// As [`PullRequest::checks_state`]; `None` without checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks_state: Option<String>,
    /// None on an issue, and until they are read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branches: Option<Branches>,
    /// Its place in a stack on GitHub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<StackPlace>,
    /// Whether it conflicts with its base.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub conflicts: bool,
    /// The lines it adds and deletes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<(u64, u64)>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub comments: u64,
}

fn is_zero(count: &u64) -> bool {
    *count == 0
}

impl PullSummary {
    /// The fields [`PullSummary::read`] reads, with `place` those of its stack.
    fn fields(place: &str) -> String {
        format!(
            "number title url isDraft updatedAt state mergeable additions deletions \
             comments {{ totalCount }} author {{ login ... on User {{ name }} }} \
             {} {CHECKS_STATE_FIELDS} {} {place}",
            Reviews::FIELDS,
            Branches::FIELDS
        )
    }

    fn read(node: &Value) -> Result<Self, String> {
        let text = |name: &str| node[name].as_str().unwrap_or_default().to_owned();
        let lines = node["additions"].as_u64().zip(node["deletions"].as_u64());
        Ok(PullSummary {
            number: (node["number"].as_u64()).ok_or("a pull request has no number")?,
            title: text("title"),
            author: timeline::handle(&node["author"]),
            draft: node["isDraft"].as_bool().unwrap_or(false),
            updated_at: text("updatedAt"),
            url: text("url"),
            state: match node["state"].as_str() {
                Some("OPEN") => Some(PullState::Open),
                Some("MERGED") => Some(PullState::Merged),
                Some("CLOSED") => Some(PullState::Closed),
                _ => None,
            },
            reviews: Reviews::read(node),
            checks_state: timeline::checks(node).0,
            branches: Branches::read(node),
            stack: StackPlace::read(node),
            conflicts: node["mergeable"] == "CONFLICTING",
            lines,
            comments: node["comments"]["totalCount"].as_u64().unwrap_or(0),
        })
    }

    /// The pull request as a line: `#N TITLE (LOGIN)`, then its reviews, checks, place in a
    /// stack, and state (`2 approved, checks pass, 1 of 3 in stack 9, draft`).
    pub fn line(&self) -> String {
        let state = match self.state {
            Some(PullState::Merged) => "merged",
            Some(PullState::Closed) => "closed",
            _ if self.conflicts => "conflicts",
            _ => "",
        };
        let facts = (standing(&self.reviews, self.checks_state.as_deref()).into_iter())
            .chain([StackPlace::text(self.stack), state.to_owned()])
            .chain(self.draft.then(|| "draft".to_owned()));
        listed(
            (self.number, &self.title),
            self.author.as_deref(),
            &[],
            facts,
        )
    }
}

/// The open pull requests of a repository the viewer has to do with.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PullLists {
    /// Those that ask for the viewer's review.
    pub review_requested: Vec<PullSummary>,
    /// Those the viewer reviewed that commits were pushed to since, without those that ask for
    /// another review.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pushed: Vec<PullSummary>,
    /// The viewer's own.
    pub mine: Vec<PullSummary>,
    /// Those opened here lately (`crate::recent`), open or not, latest first.
    #[serde(default)]
    pub recent: Vec<PullSummary>,
}

impl PullLists {
    /// The lists, in the order they are shown.
    pub fn groups(&self) -> [&[PullSummary]; 4] {
        [
            &self.review_requested,
            &self.pushed,
            &self.mine,
            &self.recent,
        ]
    }

    /// The lists as text: a heading for each, then a [`PullSummary::line`] for each pull
    /// request, or `none`. Those pushed since the review are left out when there are none.
    pub fn text(&self) -> String {
        let headings = [
            "Review requested",
            "Pushed since your review",
            "Mine",
            "Recently viewed",
        ];
        let mut out = String::new();
        for (at, (heading, pulls)) in headings.into_iter().zip(self.groups()).enumerate() {
            if at == 1 && pulls.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(heading);
            out.push_str(":\n");
            if pulls.is_empty() {
                out.push_str("  none\n");
            }
            for pull in pulls {
                out.push_str(&format!("  {}\n", pull.line()));
            }
        }
        out
    }
}

/// What a search of a repository lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pulls,
    Issues,
}

/// Which of a kind a search lists, by whether they are still open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Open {
    Open,
    Closed,
    All,
}

/// Why an issue is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseReason {
    Completed,
    NotPlanned,
}

/// The results of a search: those read, and how many matched in all.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Items {
    pub items: Vec<Item>,
    pub total: u64,
    /// Where the next page starts, when GitHub has more (the `after` of [`Client::items`]).
    pub next: Option<String>,
}

impl Items {
    /// `N results`, or `N of TOTAL results` when more matched than were read.
    pub fn count(&self) -> String {
        results(self.items.len(), self.total)
    }
}

/// `N results`, or `N of TOTAL results` when `total` is more than the `read`.
pub fn results(read: usize, total: u64) -> String {
    let n = read as u64;
    let noun = |n: u64| if n == 1 { "result" } else { "results" };
    if total > n {
        format!("{n} of {total} {}", noun(total))
    } else {
        format!("{n} {}", noun(n))
    }
}

/// How a pull request concerns the viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Concern {
    /// It asks for their review.
    #[default]
    Review,
    /// They reviewed it, and it asks for no other review of theirs.
    Reviewed,
    /// They opened it.
    Opened,
    /// It is assigned to them.
    Assigned,
    /// It or a comment on it mentions them.
    Mentioned,
}

/// What a search finds of others' pull requests the viewer reviewed that ask for no other review
/// of theirs.
const REVIEWED: &str = "reviewed-by:@me -author:@me -review-requested:@me";

impl Concern {
    fn qualifiers(self) -> &'static str {
        match self {
            Concern::Review => "review-requested:@me",
            Concern::Reviewed => REVIEWED,
            Concern::Opened => "author:@me",
            Concern::Assigned => "assignee:@me",
            Concern::Mentioned => "mentions:@me",
        }
    }

    /// `host`'s page of them.
    pub fn page(self, host: &str) -> String {
        let of = match self {
            Concern::Review => "/review-requested",
            Concern::Reviewed => return across_page(REVIEWED, host),
            Concern::Opened => "",
            Concern::Assigned => "/assigned",
            Concern::Mentioned => "/mentioned",
        };
        format!("https://{host}/pulls{of}")
    }
}

/// `host`'s page of what [`Client::pulls_matching`] finds for `text`.
pub fn across_page(text: &str, host: &str) -> String {
    let q = percent_encoded(across_query(text).as_bytes());
    format!("https://{host}/pulls?q={q}")
}

/// Whether a word of the search `text` starts with one of `starts`, or with `-` and that.
fn says(text: &str, starts: &[&str]) -> bool {
    text.split_whitespace().any(|word| {
        let word = word.to_ascii_lowercase();
        let word = word.trim_start_matches('-');
        starts.iter().any(|start| word.starts_with(start))
    })
}

/// Whether the search `text` says which states it is about: [`Client::pulls_matching`] finds only
/// open pull requests for one that does not.
pub fn says_state(text: &str) -> bool {
    let states = [
        "is:open",
        "is:closed",
        "is:merged",
        "is:unmerged",
        "state:",
        "closed:",
        "merged:",
    ];
    says(text, &states)
}

/// GitHub's search for the pull requests of any repository that match `text`, in its search
/// syntax (`org:acme label:bug`): the open ones outside of archived repositories, most recently
/// updated first, unless `text` says otherwise.
fn across_query(text: &str) -> String {
    // Of another kind, or still being typed: GitHub refuses a qualifier that names nothing.
    let left_out = |word: &str| {
        let bare = word.trim_start_matches('-');
        let unfinished = ["author:", "label:", "org:", "owner:", "repo:", "user:"];
        bare.starts_with("type:")
            || ["is:issue", "is:pr"].contains(&bare)
            || unfinished.contains(&bare)
    };
    let words = (text.split_whitespace()).filter(|word| !left_out(&word.to_ascii_lowercase()));
    let open = (!says_state(text)).then_some("is:open");
    let archived = (!says(text, &["archived:"])).then_some("archived:false");
    let sorted = (!says(text, &["sort:"])).then_some("sort:updated-desc");
    (["is:pr"].into_iter().chain(open).chain(words))
        .chain(archived)
        .chain(sorted)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Pull requests of any repository, as one search found them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Across {
    /// Each with its repository.
    pub pulls: Vec<(Repository, Item)>,
    /// How many there are in all.
    pub total: u64,
}

/// A pull request or issue in a search result.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Item {
    pub number: u64,
    pub title: String,
    pub author: Option<String>,
    /// `open`, `closed`, or `merged`.
    pub state: String,
    /// As [`Issue::state_reason`]; `None` on a pull request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_reason: Option<String>,
    pub draft: bool,
    pub labels: Vec<String>,
    /// The colors of `labels`, in order, as [`Label::color`]. Not given to agents.
    #[serde(skip)]
    pub label_colors: Vec<String>,
    pub comments: u64,
    /// When it last changed (RFC 3339).
    pub updated_at: String,
    pub url: String,
    /// None on an issue.
    #[serde(default, skip_serializing_if = "Reviews::is_none")]
    pub reviews: Reviews,
    /// As [`PullRequest::checks_state`]; `None` without checks and on an issue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks_state: Option<String>,
    /// None on an issue, and until they are read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branches: Option<Branches>,
    /// Its place in a stack on GitHub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<StackPlace>,
    /// As [`PullSummary::conflicts`] and [`PullSummary::lines`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub conflicts: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<(u64, u64)>,
    /// Whether commits were pushed to it since the viewer's review, where that was asked for
    /// ([`Concern::Reviewed`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pushed: bool,
}

impl Item {
    /// The item as a line: `#N TITLE (LOGIN)`, then its labels in brackets, its comment count,
    /// and what [`PullSummary::line`] says of a pull request.
    pub fn line(&self) -> String {
        let comments = match self.comments {
            0 => String::new(),
            1 => "1 comment".into(),
            count => format!("{count} comments"),
        };
        let state = match self.state.as_str() {
            "open" if self.conflicts => "conflicts",
            "open" => "",
            state => state,
        };
        let facts = [comments]
            .into_iter()
            .chain(standing(&self.reviews, self.checks_state.as_deref()))
            .chain([StackPlace::text(self.stack), state.to_owned()])
            .chain(self.draft.then(|| "draft".to_owned()));
        listed(
            (self.number, &self.title),
            self.author.as_deref(),
            &self.labels,
            facts,
        )
    }
}

/// The GitHub repository of the work tree at `dir`, and the open pull requests in it the
/// viewer has to do with.
pub fn list(dir: &std::path::Path, client: &mut Client) -> Result<(Repository, PullLists), String> {
    let repo = Repo::discover(dir).map_err(|e| e.to_string())?;
    let (_, repository) = repo.github()?;
    let lists = client.pulls(&repository)?;
    Ok((repository, lists))
}

/// The pull requests or issues of the GitHub repository of the work tree at `dir` that
/// match `text` (see [`Client::items`]).
pub fn search(
    dir: &std::path::Path,
    kind: Kind,
    open: Open,
    text: &str,
    page: Page,
    client: &mut Client,
) -> Result<Items, String> {
    let repo = Repo::discover(dir).map_err(|e| e.to_string())?;
    let (_, repository) = repo.github()?;
    client.items(&repository, kind, open, text, page)
}

/// A page of search results: up to `limit` (at most 100), from `after` (an earlier page's
/// [`Items::next`]) else from the first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Page {
    pub limit: usize,
    pub after: Option<String>,
}

impl Page {
    /// The first `limit` results.
    pub fn first(limit: usize) -> Self {
        Page { limit, after: None }
    }
}

/// Issue `number` of the GitHub repository of the work tree at `dir`.
pub fn issue(dir: &std::path::Path, number: u64, client: &mut Client) -> Result<Issue, String> {
    let repo = Repo::discover(dir).map_err(|e| e.to_string())?;
    let (_, repository) = repo.github()?;
    client.issue(&repository, number)
}

/// A pull request ready to show: the work tree it is shown from, the pull request, and the
/// merge base its diff starts from.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub repo: Repo,
    pub pull: PullRequest,
    pub base: String,
}

/// Reads pull request `arg` (as [`parse_pull`] takes) with `client` and fetches its commits
/// into the work tree at `dir`, or into a folder opened lately when the pull request is of
/// another repository than that work tree's ([`read_pull`]). Its earlier heads are fetched
/// too, when they can be ([`Repo::fetch_earlier`]): a command can wait for them.
pub fn load(dir: &std::path::Path, arg: &str, client: &mut Client) -> Result<Loaded, String> {
    let read = read_pull(dir, arg, client)?;
    let source = read.source.clone();
    let loaded = read.fetch()?;
    loaded.repo.fetch_earlier(&source, &loaded.pull);
    Ok(loaded)
}

/// A pull request read from GitHub, before its commits are fetched.
#[derive(Debug, Clone)]
pub struct Unfetched {
    pub repo: Repo,
    pub pull: PullRequest,
    /// Where its commits are fetched from.
    source: Source,
    /// The other work trees its commits may belong in, when `repo` has no remote of its
    /// repository: the first that shares history with it is fetched into.
    others: Vec<Repo>,
}

impl Unfetched {
    /// Fetches the pull request's commits into the work tree it was read for.
    pub fn fetch(self) -> Result<Loaded, String> {
        self.fetch_with(&[])
    }

    /// Fetches as [`Self::fetch`] does, for a pull request the user has not asked for: their
    /// `FETCH_HEAD` stays as it was. Fails on git before 2.29, which cannot leave it.
    pub fn fetch_ahead(self) -> Result<Loaded, String> {
        self.fetch_with(&["--no-write-fetch-head"])
    }

    fn fetch_with(self, options: &[&str]) -> Result<Loaded, String> {
        let repo = self.home()?;
        let base = repo.fetch_commits(&self.source, &self.pull, options)?;
        Ok(Loaded {
            repo,
            pull: self.pull,
            base,
        })
    }
}

impl Unfetched {
    /// The work tree the pull request's commits belong in: the one it was read for when a
    /// remote of it names the pull request's repository, else the first of it and the others
    /// that shares history with that repository. With none, nothing is fetched: a repository
    /// is never downloaded into one it has nothing to do with.
    fn home(&self) -> Result<Repo, String> {
        let Source::Url(url) = &self.source else {
            return Ok(self.repo.clone());
        };
        let mut tips = None;
        (std::iter::once(&self.repo).chain(&self.others))
            .find(|repo| repo.shares_history(url, &self.pull, &mut tips))
            .cloned()
            .ok_or_else(|| elsewhere(&self.pull))
    }
}

/// Reads pull request `arg` (as [`parse_pull`] takes) with `client`, fetching nothing. One
/// of a repository named in `arg` belongs in the work tree at `dir`, a folder opened
/// lately, or its clone ([`crate::clones::known`]), whichever has that repository.
pub fn read_pull(
    dir: &std::path::Path,
    arg: &str,
    client: &mut Client,
) -> Result<Unfetched, String> {
    read_pull_among(dir, &known_folders(arg), arg, client)
}

/// Reads as [`read_pull`] does, with `others` the folders tried after `dir`.
pub fn read_pull_among(
    dir: &std::path::Path,
    others: &[std::path::PathBuf],
    arg: &str,
    client: &mut Client,
) -> Result<Unfetched, String> {
    read_named(named_pull(dir, others, arg)?, client, &mut |_| {})
}

/// Reads as [`read_pull`] does, giving `first` the pull request as soon as its overview is
/// known ([`Client::pull_request_in_stages`]), which is enough to fetch it.
pub fn read_pull_in_stages(
    dir: &std::path::Path,
    arg: &str,
    client: &mut Client,
    first: &mut dyn FnMut(Unfetched),
) -> Result<Unfetched, String> {
    read_named(named_pull(dir, &known_folders(arg), arg)?, client, first)
}

/// The folders pull request `arg` may belong in ([`crate::clones::known`]).
fn known_folders(arg: &str) -> Vec<std::path::PathBuf> {
    crate::clones::known(parse_pull(arg).and_then(|named| named.repository).as_ref())
}

fn read_named(
    named: Named,
    client: &mut Client,
    first: &mut dyn FnMut(Unfetched),
) -> Result<Unfetched, String> {
    let unfetched = |pull: &PullRequest| Unfetched {
        repo: named.repo.clone(),
        pull: pull.clone(),
        source: named.source.clone(),
        others: named.others.clone(),
    };
    let pull = client.pull_request_in_stages(&named.repository, named.number, &mut |pull| {
        first(unfetched(pull))
    })?;
    Ok(unfetched(&pull))
}

/// The host pull request `arg` is on, for the client to read it with: the one `arg` names,
/// else that of the repository of the work tree at `dir`.
pub fn pull_host(dir: &std::path::Path, arg: &str) -> Result<String, String> {
    match parse_pull(arg).and_then(|named| named.repository) {
        Some(repository) => Ok(repository.host),
        None => named_pull(dir, &[], arg).map(|named| named.repository.host),
    }
}

/// A pull request named by the user, and where it belongs ([`named_pull`]).
struct Named {
    repo: Repo,
    source: Source,
    others: Vec<Repo>,
    repository: Repository,
    number: u64,
}

/// The host of the repository of the work tree at `dir` ([`Repo::github`]).
pub fn repo_host(dir: &std::path::Path) -> Result<String, String> {
    let repo = Repo::discover(dir).map_err(|e| e.to_string())?;
    repo.github().map(|(_, repository)| repository.host)
}

/// Pull request `arg`, with the work tree its commits belong in and where they are fetched
/// from. One with no repository named is the work tree at `dir`'s. One of a named repository
/// belongs in the first of `dir` and `others` with a remote of that repository; with none,
/// it is fetched by URL into the first that shares history with it (a fork, or a fork's
/// upstream), which is found once the pull request is read.
fn named_pull(
    dir: &std::path::Path,
    others: &[std::path::PathBuf],
    arg: &str,
) -> Result<Named, String> {
    let named = parse_pull(arg).ok_or(format!(
        "{arg}: not a pull request (N, #N, OWNER/NAME#N, HOST/OWNER/NAME#N, or a URL)"
    ))?;
    let here = Repo::discover(dir).map_err(|e| e.to_string());
    let Some(repository) = named.repository else {
        let repo = here?;
        let (remote, repository) = repo.github()?;
        return Ok(Named {
            repo,
            source: Source::Remote(remote),
            others: Vec::new(),
            repository,
            number: named.number,
        });
    };
    let mut repos: Vec<Repo> = here.iter().cloned().collect();
    for other in others {
        if let Ok(repo) = Repo::discover(other)
            && !repos.iter().any(|known| known.root() == repo.root())
        {
            repos.push(repo);
        }
    }
    let home = (repos.iter()).find_map(|repo| Some((repo, repo.remote_naming(&repository)?)));
    let (repo, source, others) = match home {
        Some((repo, remote)) => (repo.clone(), Source::Remote(remote), Vec::new()),
        None => {
            let mut repos = repos.into_iter();
            let Some(first) = repos.next() else {
                return Err(here.err().unwrap_or_default());
            };
            let url = format!("{}.git", repository.url());
            (first, Source::Url(url), repos.collect())
        }
    };
    Ok(Named {
        repo,
        source,
        others,
        repository,
        number: named.number,
    })
}

/// The user's token for github.com: [`token_for`] it.
pub fn token() -> Result<String, String> {
    token_for(GITHUB)
}

/// The user's GitHub token for `host`, from where the settings file's `[github]` table says
/// (ARCH-3). A settings file that can't be read is an error, not the default source: it may
/// name another.
pub fn token_for(host: &str) -> Result<String, String> {
    let settings = match crate::settings::path() {
        Some(path) => crate::settings::Settings::load(&path)
            .map_err(|e| format!("the settings cannot be read (see `detente config path`): {e}"))?,
        None => crate::settings::Settings::default(),
    };
    find_token(&settings.github, host, from_gh, env, keychain_token).map(|(token, _)| token)
}

/// The token from `gh auth token` for `host`, if it gives one.
pub fn from_gh(host: &str) -> Option<String> {
    crate::ui_thread::waits("`gh auth token`");
    let mut gh = std::process::Command::new("gh");
    // gh gives these for some hosts besides github.com (`*.ghe.com`).
    if !host.eq_ignore_ascii_case(GITHUB) {
        gh.env_remove("GH_TOKEN").env_remove("GITHUB_TOKEN");
    }
    gh.args(["auth", "token", "--hostname", host])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The environment variable `name`, if set.
pub fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// Where the settings say `host`'s token comes from, and the environment variable it is read
/// from, if one is named. A host that is neither github.com nor listed has none.
pub fn token_setting<'a>(
    github: &'a crate::settings::GitHub,
    host: &str,
) -> Result<(TokenSource, Option<&'a str>), String> {
    if host.eq_ignore_ascii_case(GITHUB) {
        return Ok((github.token, Some(&github.token_env)));
    }
    (github.hosts.iter())
        .find(|(name, _)| name.eq_ignore_ascii_case(host))
        .map(|(_, host)| (host.token, host.token_env.as_deref()))
        .ok_or_else(|| format!("{host} is not in [github.hosts] in the settings"))
}

/// The token for `host` from where `github` says, reading `gh auth token` with `gh`, an
/// environment variable with `env`, and the keychain with `keychain`, the first and last by
/// host; with where it came from. [`TokenSource::Auto`] tries the keychain, then `gh`, then
/// the environment. Blank tokens are none.
pub fn find_token(
    github: &crate::settings::GitHub,
    host: &str,
    gh: impl FnOnce(&str) -> Option<String>,
    env: impl FnOnce(&str) -> Option<String>,
    keychain: impl FnOnce(&str) -> Result<Option<String>, Unkept>,
) -> Result<(String, TokenSource), String> {
    let found =
        |token: Option<String>| token.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
    let (source, name) = token_setting(github, host)?;
    // How the commands name a host other than github.com.
    let other = !host.eq_ignore_ascii_case(GITHUB);
    let (login, set) = match other {
        true => (format!(" --hostname {host}"), format!(" --host {host}")),
        false => Default::default(),
    };
    match source {
        TokenSource::Gh => found(gh(host))
            .map(|t| (t, TokenSource::Gh))
            .ok_or_else(|| {
                format!("{NO_TOKEN} from `gh auth token{login}`: run `gh auth login{login}`")
            }),
        TokenSource::Env => found(name.and_then(env))
            .map(|t| (t, TokenSource::Env))
            .ok_or_else(|| format!("{NO_TOKEN} in {}", name.unwrap_or("token_env"))),
        TokenSource::Keychain => found(keychain(host).map_err(|e| e.to_string())?)
            .map(|t| (t, TokenSource::Keychain))
            .ok_or_else(|| {
                format!(
                    "{NO_TOKEN} in the keychain: run `detente auth login{set}` or `detente \
                     auth set-token{set}`"
                )
            }),
        TokenSource::Auto => {
            // A keychain that cannot be read is no token here. A sign in kept there that
            // has ended is said: the next source may be another account's token.
            let kept = match keychain(host) {
                Err(Unkept::Ended(error)) => return Err(error),
                kept => kept.ok().flatten(),
            };
            if let Some(token) = found(kept) {
                return Ok((token, TokenSource::Keychain));
            }
            if let Some(token) = found(gh(host)) {
                return Ok((token, TokenSource::Gh));
            }
            if let Some(token) = found(name.and_then(env)) {
                return Ok((token, TokenSource::Env));
            }
            let named = name.map_or(String::new(), |name| format!(" set {name},"));
            Err(format!(
                "{NO_TOKEN}: run `detente auth login{set}` or `gh auth login{login}`,{named} \
                 or run `detente auth set-token{set}`"
            ))
        }
    }
}

/// Why the keychain gave no token ([`keychain_token`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unkept {
    /// The keychain cannot be read.
    Unread(String),
    /// It holds a GitHub App sign in that could not be renewed.
    Ended(String),
}

impl std::fmt::Display for Unkept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Unkept::Unread(error) | Unkept::Ended(error)) = self;
        f.write_str(error)
    }
}

/// Holds the lock file beside the kept pull requests while a sign in is renewed, so two
/// programs (the app, a command, an MCP server) do not both spend its refresh token. `None`
/// when there is no such directory or it cannot be locked: the renewal still runs.
fn renewal_lock() -> Option<std::fs::File> {
    let path = crate::recent::path()?.with_file_name("renew.lock");
    std::fs::create_dir_all(path.parent()?).ok()?;
    let file = std::fs::File::create(path).ok()?;
    file.lock().ok()?;
    Some(file)
}

/// The keychain entry `host`'s token is stored in.
fn keychain_entry(host: &str) -> Result<keyring::Entry, String> {
    crate::ui_thread::waits("the keychain");
    keyring::Entry::new("detente", &host.to_ascii_lowercase())
        .map_err(|e| format!("the keychain cannot be used: {e}"))
}

/// The token for `host` stored in the system keychain, if there is one. One of the GitHub App
/// (`detente auth login`) is renewed when it is due.
pub fn keychain_token(host: &str) -> Result<Option<String>, Unkept> {
    use crate::github_app::{self, AppToken};

    let Some(stored) = stored_token(host).map_err(Unkept::Unread)? else {
        return Ok(None);
    };
    let Some(app) = AppToken::parse(&stored) else {
        return Ok(Some(stored));
    };
    let now = github_app::now();
    let renew = |old: &AppToken| github_app::renew(host, old, now);
    let store = |new: &AppToken| store_token(host, &new.to_stored());
    github_app::usable(app, now, renewal_lock, || stored_token(host), renew, store)
        .map(Some)
        .map_err(Unkept::Ended)
}

/// The installations of the GitHub App the token of `host` can use.
pub fn installations(host: &str, token: &str) -> Result<Installed, String> {
    crate::ui_thread::waits("a request to GitHub");
    let url = format!("{}/user/installations?per_page=100", api_urls(host).1);
    let mut response = rest_headers(agent().get(&url), (host, token), &url)
        .call()
        .map_err(|e| lost(&e))?;
    let status = response.status();
    let value = json_of(&mut response)?;
    match status.is_success() {
        true => Ok(Installed::of(&value, host)),
        false => Err(format!("GitHub answered {status}")),
    }
}

/// Whether the keychain can be used for `host`'s token: asked before signing in, so a locked
/// one is found before the code is entered, not after.
pub fn keychain_ready(host: &str) -> Result<(), String> {
    stored_token(host).map(|_| ()).map_err(|e| {
        format!("{e}: unlock the keychain (the desktop's login keyring) and run this again")
    })
}

/// What the keychain keeps for `host`: a token, or a GitHub App's token and its refresh token.
fn stored_token(host: &str) -> Result<Option<String>, String> {
    match keychain_entry(host)?.get_password() {
        Ok(token) => Ok(Some(token)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("the keychain cannot be read: {e}")),
    }
}

/// Stores `host`'s `token` in the system keychain, in place of any stored before.
pub fn store_token(host: &str, token: &str) -> Result<(), String> {
    keychain_entry(host)?
        .set_password(token.trim())
        .map_err(|e| format!("the keychain cannot be written: {e}"))
}

/// Removes `host`'s token from the system keychain. Returns whether there was one.
pub fn delete_token(host: &str) -> Result<bool, String> {
    match keychain_entry(host)?.delete_credential() {
        Ok(()) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(e) => Err(format!("the keychain cannot be written: {e}")),
    }
}

/// Sends a GraphQL request body and returns the response body.
pub type Transport = dyn FnMut(Value) -> Result<Value, String> + Send;

/// A request to GitHub's REST API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestMethod {
    Get,
    /// With a JSON body, or none.
    Post(Option<Value>),
    Put(Value),
    /// Without a body.
    Patch,
    Delete,
    /// With a JSON body, which says what to delete.
    DeleteOf(Value),
}

/// Sends a REST request to a path of the API (`/repos/...`) and returns the body answered.
pub type RestTransport = dyn FnMut(RestMethod, &str) -> Result<Vec<u8>, String> + Send;

/// `log`, a job's, without the timestamp each line starts with and without terminal colors.
fn plain_log(log: &str) -> String {
    let mut plain = String::with_capacity(log.len());
    for line in log.trim_start_matches('\u{feff}').lines() {
        // `2024-05-01T10:00:00.1234567Z text`
        let text = match line.split_once(' ') {
            Some((stamp, text)) if is_timestamp(stamp) => text,
            _ => line,
        };
        plain.push_str(&without_escapes(text));
        plain.push('\n');
    }
    plain
}

/// `text` without terminal colors.
pub(crate) fn without_escapes(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            // An escape sequence ends at its first letter.
            '\u{1b}' => {
                chars.find(char::is_ascii_alphabetic);
            }
            c => plain.push(c),
        }
    }
    plain
}

fn is_timestamp(word: &str) -> bool {
    let bytes = word.as_bytes();
    bytes.len() >= 20 && bytes[4] == b'-' && bytes[10] == b'T' && word.ends_with('Z')
}

/// The most a REST answer is read, in bytes: a job's log can be long.
const REST_LIMIT: u64 = 20 << 20;

/// How long a connection to GitHub may take.
const CONNECT_WITHIN: Duration = Duration::from_secs(15);

/// How the error of a request that was not sent starts: there was no connection to GitHub.
pub(crate) const UNREACHED: &str = "could not reach GitHub";

/// Whether `error`, which a [`Client`] gave, says that nothing was sent for want of a
/// connection, so that sending it again later cannot do it twice.
pub fn unreached(error: &str) -> bool {
    error.starts_with(UNREACHED)
}

/// How the error starts when there is no token to send ([`find_token`]).
const NO_TOKEN: &str = "no GitHub token";

/// How the error of a request starts whose token GitHub refused ([`unknown_token`]).
const UNKNOWN_TOKEN: &str = "GitHub does not take the token any more";

/// Whether `error` says that there is no token GitHub takes: another may be there later.
fn without_token(error: &str) -> bool {
    [NO_TOKEN, UNKNOWN_TOKEN, crate::github_app::EXPIRED]
        .iter()
        .any(|start| error.starts_with(start))
}

/// Whether `error` says that GitHub takes no more requests for now.
pub fn rate_limited(error: &str) -> bool {
    error.contains("rate limit")
}

/// How the error of a request that was sent and got no answer starts.
const NO_ANSWER: &str = "GitHub did not answer";

/// What to say of `error`, of a request to GitHub: whether it was not sent, or was and got no
/// answer.
fn lost(error: &ureq::Error) -> String {
    match not_sent(error) {
        true => unreached_for(error),
        false => format!("{NO_ANSWER}: {}", plainly(error)),
    }
}

/// What became of a write that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// It was not sent ([`unreached`]).
    Unreached,
    /// It was not done, and may be later: GitHub takes no more requests for now, or there is no
    /// token that it takes.
    NotNow,
    /// It was sent, and GitHub's answer was lost or says nothing: it may have been done.
    Unknown,
    /// GitHub refused it.
    Refused,
}

impl Failure {
    /// Of a write that failed with `error`, which a [`Client`] gave.
    pub fn of(error: &str) -> Failure {
        let status = (error.strip_prefix("GitHub answered "))
            .and_then(|rest| rest.get(..3)?.parse::<u16>().ok());
        match status {
            _ if unreached(error) => Failure::Unreached,
            _ if rate_limited(error) || without_token(error) => Failure::NotNow,
            Some(401) => Failure::NotNow,
            Some(500..) => Failure::Unknown,
            Some(_) if error.contains("with no JSON") => Failure::Unknown,
            _ if error.starts_with(NO_ANSWER)
                || error.starts_with(LOST_MEANWHILE)
                // What a mutation that took too long is answered with.
                || error.starts_with("Something went wrong while executing your query") =>
            {
                Failure::Unknown
            }
            _ => Failure::Refused,
        }
    }
}

/// How the error of a comment starts that some of was sent.
const LOST_MEANWHILE: &str = "the connection was lost while it was posted";

/// Says that `error` kept GitHub from being reached.
pub(crate) fn unreached_for(error: &ureq::Error) -> String {
    format!("{UNREACHED}: {}", plainly(error))
}

/// What `error` says: of the connection, what the system said.
fn plainly(error: &ureq::Error) -> String {
    let said = match error {
        ureq::Error::Io(error) => crate::files::said(error),
        error => error.to_string(),
    };
    let closed =
        matches!(error, ureq::Error::Io(e) if e.kind() == std::io::ErrorKind::UnexpectedEof);
    match said.contains("close_notify") || closed {
        true => "the connection was closed before the answer came".to_owned(),
        // Some errors end in a link to documentation.
        false => match said.split_once(": http") {
            Some((said, _)) => said.to_owned(),
            None => said,
        },
    }
}

/// What a response said, as JSON; or, when it is no JSON, what it was in words, after
/// "GitHub answered 502 Bad Gateway with no JSON".
pub(crate) fn json_of(response: &mut ureq::http::Response<ureq::Body>) -> Result<Value, String> {
    let status = response.status();
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("{NO_ANSWER}: {}", plainly(&e)))?;
    serde_json::from_str(&text).map_err(|_| {
        let said = match text.trim() {
            "" => "its answer was empty".to_owned(),
            page if page.starts_with('<') => "its answer was a web page, not data".to_owned(),
            text => {
                let text: String = text.chars().take(80).collect();
                format!("its answer was text, not data: {}", text.replace('\n', " "))
            }
        };
        format!("GitHub answered {status} with no JSON: {said}")
    })
}

/// Whether `error` is of making the connection, before anything is sent.
fn not_sent(error: &ureq::Error) -> bool {
    use std::io::ErrorKind;
    match error {
        ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::Timeout(ureq::Timeout::Resolve | ureq::Timeout::Connect) => true,
        ureq::Error::Io(error) => {
            matches!(
                error.kind(),
                ErrorKind::ConnectionRefused
                    | ErrorKind::NetworkUnreachable
                    | ErrorKind::HostUnreachable
                    | ErrorKind::NetworkDown
            ) || error.to_string().contains("failed to lookup address")
                || (error.get_ref())
                    .and_then(|e| e.downcast_ref::<rustls::Error>())
                    .is_some_and(not_github)
        }
        ureq::Error::Rustls(error) => not_github(error),
        _ => false,
    }
}

/// Whether `error` is of who answered, found while the connection is made: a network that wants
/// its page seen first, e.g. a hotel's, answers in GitHub's place.
fn not_github(error: &rustls::Error) -> bool {
    use rustls::Error::{InvalidCertificate, NoCertificatesPresented, PeerIncompatible};
    matches!(
        error,
        InvalidCertificate(_) | NoCertificatesPresented | PeerIncompatible(_)
    )
}

/// The transport to `api.github.com` authenticated with `token`.
pub fn http(token: String) -> Box<Transport> {
    let agent = agent();
    Box::new(move |body| send(&agent, GITHUB, &token, &body).map_err(|refused| refused.message))
}

/// An agent for `api.github.com`; its connections are kept and reused.
pub(crate) fn agent() -> ureq::Agent {
    // ring rather than rustls's default aws-lc-rs, which needs cmake and a C toolchain to build.
    #[allow(deprecated)]
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(provider)
        // The system's trust store, which holds the authority of a proxy that re-signs TLS.
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(60)))
        // Shorter, so that a network that drops packets counts as no connection ([`unreached`]).
        .timeout_resolve(Some(CONNECT_WITHIN))
        .timeout_connect(Some(CONNECT_WITHIN))
        .build()
        .new_agent()
}

/// Why a request failed, and whether GitHub refused the token.
struct Refused {
    message: String,
    /// The token is not one GitHub knows (401): a kept one is read again.
    unauthorized: bool,
    /// GitHub answered and will not serve the token: 401, or a 403 that is not a rate limit.
    refused: bool,
}

/// Whose token a host is asked with, and where it comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub login: String,
    pub source: TokenSource,
    /// Whether it is of the GitHub App, which reads and writes only where that is installed.
    pub app: bool,
    /// Whether `gh` has a token too, which could be used in place of the keychain's.
    pub gh: bool,
    /// Where the GitHub App was not given every permission detente uses.
    pub lacking: Vec<Lacking>,
}

/// Whose the token for `host` is that the settings `github` choose.
pub fn account(github: &crate::settings::GitHub, host: &str) -> Result<Account, String> {
    let (token, source) = find_token(github, host, from_gh, env, keychain_token)?;
    let login = viewer_login(host, &token).map_err(|why| match why {
        Unconfirmed::Refused(said) => format!("GitHub refuses the token: {said}"),
        Unconfirmed::Unasked(said) => said,
    })?;
    let kept = source == TokenSource::Keychain;
    let app = kept && matches!(kept_token(host), Ok(Some(Kept::App { .. })));
    // Not known, nothing is said to be missing.
    let installed = app.then(|| installations(host, &token).unwrap_or_default());
    Ok(Account {
        login,
        source,
        app,
        lacking: installed.unwrap_or_default().lacking,
        gh: kept && from_gh(host).is_some_and(|token| !token.trim().is_empty()),
    })
}

/// Why [`viewer_login`] has no login.
#[derive(Debug, PartialEq, Eq)]
pub enum Unconfirmed {
    /// GitHub refuses the token.
    Refused(String),
    /// GitHub could not be asked: unreachable, rate limited, or failing.
    Unasked(String),
}

/// The login `token` signs in to `host` as.
pub fn viewer_login(host: &str, token: &str) -> Result<String, Unconfirmed> {
    let body = json!({ "query": "query { viewer { login } }" });
    confirmed(send(&agent(), host, token, &body))
}

/// Where `host`'s APIs are: the GraphQL API's address, and what REST's paths follow.
fn api_urls(host: &str) -> (String, String) {
    match host.eq_ignore_ascii_case(GITHUB) {
        true => (
            "https://api.github.com/graphql".into(),
            "https://api.github.com".into(),
        ),
        false => (
            format!("https://{host}/api/graphql"),
            format!("https://{host}/api/v3"),
        ),
    }
}

/// The login in the answer to the viewer query.
fn confirmed(answer: Result<Value, Refused>) -> Result<String, Unconfirmed> {
    let value = answer.map_err(|why| match why.refused {
        true => Unconfirmed::Refused(why.message),
        false => Unconfirmed::Unasked(why.message),
    })?;
    value["data"]["viewer"]["login"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| {
            let error = value["errors"][0]["message"].as_str();
            Unconfirmed::Unasked(error.unwrap_or("GitHub named no login").to_owned())
        })
}

fn send(agent: &ureq::Agent, host: &str, token: &str, body: &Value) -> Result<Value, Refused> {
    crate::ui_thread::waits("a request to GitHub");
    let failed = |message: String| Refused {
        message,
        unauthorized: false,
        refused: false,
    };
    let mut response = agent
        .post(api_urls(host).0)
        .header("Authorization", &format!("bearer {token}"))
        .header("User-Agent", concat!("detente/", env!("CARGO_PKG_VERSION")))
        .send_json(body)
        .map_err(|e| failed(lost(&e)))?;
    let status = response.status();
    let limits = Limits::of(response.headers());
    let mut value = json_of(&mut response).map_err(failed)?;
    if !status.is_success() {
        let message = value["message"].as_str().unwrap_or("no message");
        return Err(limits.refusal(status.as_u16(), format!("{status}: {message}")));
    }
    // A spent GraphQL limit is an error in a 200 answer.
    note_rate_limit(&mut value, limits.wait(429));
    Ok(value)
}

/// What a response's headers say of the rate limit.
struct Limits {
    retry_after: Option<u64>,
    remaining: Option<u64>,
    reset: Option<u64>,
}

impl Limits {
    fn of(headers: &ureq::http::HeaderMap) -> Limits {
        let header = |name: &str| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())
        };
        Limits {
            retry_after: header("retry-after"),
            remaining: header("x-ratelimit-remaining"),
            reset: header("x-ratelimit-reset"),
        }
    }

    /// [`rate_limit_wait`] of a response with `status`, from now.
    fn wait(&self, status: u16) -> Option<u64> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        rate_limit_wait(status, self.retry_after, self.remaining, self.reset, now)
    }

    /// The refusal of a response with `status`, which `answered` describes.
    fn refusal(&self, status: u16, answered: String) -> Refused {
        let mut message = format!("GitHub answered {answered}");
        let wait = self.wait(status);
        if let Some(wait) = wait {
            message.push_str(&format!("; rate limited, try again in {}", minutes(wait)));
        }
        Refused {
            message,
            unauthorized: status == 401,
            refused: status == 401 || status == 403 && wait.is_none(),
        }
    }
}

/// Whether GitHub runs `host`, which has what GitHub added last.
fn hosted(host: &str) -> bool {
    host == GITHUB || host.ends_with(".ghe.com")
}

/// The version of the REST API that `path` of `host` is asked in. Stacks came with one that a
/// GitHub Enterprise Server may not have, so the rest stays on the one before. In the later one
/// GitHub also says which run a workflow started by hand became.
fn api_version(host: &str, path: &str) -> &'static str {
    let starts = path.ends_with("/dispatches") && hosted(host);
    match starts || path.contains("/stacks") || path.contains("/merge-async") {
        true => "2026-03-10",
        false => "2022-11-28",
    }
}

/// `request`, to `path`, with the headers of a REST request authenticated with `token`.
fn rest_headers<B>(
    request: ureq::RequestBuilder<B>,
    (host, token): (&str, &str),
    path: &str,
) -> ureq::RequestBuilder<B> {
    request
        .header("Authorization", &format!("bearer {token}"))
        .header("User-Agent", concat!("detente/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", api_version(host, path))
}

/// A REST request. A redirect is followed without the token: a job's log is on another host.
fn send_rest(
    agent: &ureq::Agent,
    host: &str,
    token: &str,
    method: &RestMethod,
    path: &str,
) -> Result<Vec<u8>, Refused> {
    crate::ui_thread::waits("a request to GitHub");
    let failed = |message: String| Refused {
        message,
        unauthorized: false,
        refused: false,
    };
    let url = format!("{}{path}", api_urls(host).1);
    let auth = (host, token);
    let sent = match method {
        RestMethod::Get => rest_headers(agent.get(&url), auth, path).call(),
        RestMethod::Post(body) => {
            let request = rest_headers(agent.post(&url), auth, path);
            match body {
                Some(body) => request.send_json(body),
                None => request.send_empty(),
            }
        }
        RestMethod::Put(body) => rest_headers(agent.put(&url), auth, path).send_json(body),
        RestMethod::Patch => rest_headers(agent.patch(&url), auth, path).send_empty(),
        RestMethod::Delete => rest_headers(agent.delete(&url), auth, path).call(),
        RestMethod::DeleteOf(body) => (rest_headers(agent.delete(&url), auth, path))
            .force_send_body()
            .send_json(body),
    };
    let mut response = sent.map_err(|e| failed(lost(&e)))?;
    let status = response.status();
    let limits = Limits::of(response.headers());
    let body = response
        .body_mut()
        .with_config()
        .limit(REST_LIMIT)
        .read_to_vec()
        .map_err(|e| failed(format!("GitHub's answer ({status}) was not read: {e}")));
    if !status.is_success() {
        let value: Option<Value> = (body.ok()).and_then(|b| serde_json::from_slice(&b).ok());
        let message = (value.as_ref()).and_then(|v| v["message"].as_str());
        let message = message.unwrap_or("no message");
        return Err(limits.refusal(status.as_u16(), format!("{status}: {message}")));
    }
    body
}

/// How many seconds to wait when a response with `status` and these headers says the rate
/// limit is spent: `Retry-After`, else the reset time of a spent limit.
fn rate_limit_wait(
    status: u16,
    retry_after: Option<u64>,
    remaining: Option<u64>,
    reset: Option<u64>,
    now: u64,
) -> Option<u64> {
    if !matches!(status, 403 | 429) {
        return None;
    }
    retry_after.or_else(|| match (remaining, reset) {
        (Some(0), Some(reset)) => Some(reset.saturating_sub(now)),
        _ => None,
    })
}

/// Adds when to try again, `wait` seconds from now, to the message of a GraphQL answer's
/// `RATE_LIMITED` errors.
fn note_rate_limit(value: &mut Value, wait: Option<u64>) {
    let Some(wait) = wait else {
        return;
    };
    let errors = value["errors"].as_array_mut().into_iter().flatten();
    for error in errors.filter(|e| e["type"] == "RATE_LIMITED") {
        let message = error["message"].as_str().unwrap_or("rate limited");
        error["message"] = format!("{message}; try again in {}", minutes(wait)).into();
    }
}

/// `n` seconds as whole minutes, rounded up: `1 minute`, `3 minutes`.
fn minutes(seconds: u64) -> String {
    match seconds.div_ceil(60).max(1) {
        1 => "1 minute".into(),
        n => format!("{n} minutes"),
    }
}

/// What GitHub says when a GitHub App's token asks for what the app may not do there.
const NOT_INSTALLED: &str = "Resource not accessible by integration";

/// What [`explained`] says of that.
const NOT_INSTALLED_HERE: &str =
    "the GitHub App is not installed on this repository, or may not do this there";

/// Whether `error`, as GitHub gave it or [`explained`], is its refusal of a GitHub App's token.
fn refuses_app(error: &str) -> bool {
    error.contains(NOT_INSTALLED) || error.contains(NOT_INSTALLED_HERE)
}

/// How GitHub starts saying that a repository does not exist or the token may not read it.
const UNSEEN: &str = "Could not resolve to a Repository with the name '";

/// What to use where the GitHub App cannot be installed, e.g. in an organization that does not
/// allow it.
pub const OTHER_TOKENS: &str =
    "https://jaemk.github.io/detente/guide/github-token.html#where-the-app-cannot-be-installed";

/// That `host` does not know the token it was asked with, which `error` says (401): it was
/// revoked, or has expired. A sign in goes before a token from elsewhere.
fn unknown_token(error: &str, host: &str) -> String {
    let said = error.strip_prefix("GitHub answered ").unwrap_or(error);
    let set = match host.eq_ignore_ascii_case(GITHUB) {
        true => String::new(),
        false => format!(" --host {host}"),
    };
    format!("{UNKNOWN_TOKEN} ({said}): run `detente auth login{set}`")
}

/// `error` as GitHub gave it, with what it means when it is the refusal of a GitHub App's
/// token: the app is not installed on the repository, and where it is installed. A private
/// repository without the app is answered as one that does not exist.
fn explained(error: &str, host: &str) -> String {
    let why = if error.contains(NOT_INSTALLED) {
        NOT_INSTALLED_HERE.to_owned()
    } else if let Some((name, _)) =
        (error.split_once(UNSEEN)).and_then(|(_, rest)| rest.split_once('\''))
    {
        format!("there is no repository {name}, or it is private and the token may not read it")
    } else {
        return no_such_number(error).unwrap_or_else(|| error.to_owned());
    };
    let install = crate::github_app::install_url(host, crate::github_app::SLUG);
    format!("{why}: install the GitHub App at {install}, or use another token (see {OTHER_TOKENS})")
}

/// `error` in plain words when it is GitHub's for a number that no pull request or issue has:
/// `Could not resolve to a PullRequest with the number of 9.`
fn no_such_number(error: &str) -> Option<String> {
    let (_, rest) = error.split_once("Could not resolve to a")?;
    let (what, number) = rest.split_once(" with the number of ")?;
    let number: u64 = number.trim_end_matches('.').parse().ok()?;
    let what = match what.trim_start_matches('n').trim() {
        "PullRequest" => "pull request",
        "Issue" => "issue",
        _ => "issue or pull request",
    };
    Some(format!("there is no {what} #{number} in the repository"))
}

/// What the keychain holds for a host ([`kept_token`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    /// A personal access token.
    Personal,
    /// A GitHub App's user token, with when it expires in unix seconds, if it does.
    App { expires: Option<i64> },
}

/// What kind of token the keychain holds for `host`, if it holds one.
pub fn kept_token(host: &str) -> Result<Option<Kept>, String> {
    Ok(stored_token(host)?.map(|stored| kind_of(&stored)))
}

fn kind_of(stored: &str) -> Kept {
    match crate::github_app::AppToken::parse(stored) {
        Some(app) => Kept::App {
            expires: app.expires,
        },
        None => Kept::Personal,
    }
}

/// The connections to GitHub for an app: an agent whose connections are reused, and each
/// host's token, so each request does not run `gh auth token` or read the keychain. A token
/// is read again 5 minutes after it was read (a GitHub App's expires, and is renewed when
/// read), and at once when the host does not know it.
pub struct Connection {
    agent: ureq::Agent,
    /// By host, in lowercase, with when each was read.
    tokens: std::sync::Mutex<HashMap<String, (String, std::time::Instant)>>,
    read_token: fn(&str) -> Result<String, String>,
}

impl Connection {
    /// A connection reading its tokens with [`token_for`].
    pub fn new() -> std::sync::Arc<Connection> {
        Connection::with_token(token_for)
    }

    /// A connection reading each host's token with `read_token`.
    pub fn with_token(
        read_token: fn(&str) -> Result<String, String>,
    ) -> std::sync::Arc<Connection> {
        std::sync::Arc::new(Connection {
            agent: agent(),
            tokens: Default::default(),
            read_token,
        })
    }

    /// How long a token is used before it is read again.
    const TOKEN_KEPT: Duration = Duration::from_secs(5 * 60);

    /// `host`'s token, read when none is kept.
    fn token(&self, host: &str) -> Result<String, String> {
        self.token_at(host, std::time::Instant::now())
    }

    /// `host`'s token at `now`: the kept one, or read when that is none or an old one.
    fn token_at(&self, host: &str, now: std::time::Instant) -> Result<String, String> {
        let mut kept = self.tokens.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((token, read)) = kept.get(host)
            && now.saturating_duration_since(*read) < Self::TOKEN_KEPT
        {
            return Ok(token.clone());
        }
        let token = (self.read_token)(host)?;
        kept.insert(host.to_owned(), (token.clone(), now));
        Ok(token)
    }

    /// What `send` answers with `host`'s token. When the host does not know the token (it
    /// expired, or was replaced), it is read again, and a new one is sent once more.
    fn sent<T>(&self, host: &str, send: impl Fn(&str) -> Result<T, Refused>) -> Result<T, String> {
        let token = self.token(host)?;
        let why = match send(&token) {
            Err(why) if why.unauthorized => why,
            other => return other.map_err(|why| explained(&why.message, host)),
        };
        self.forget(host, &token);
        match self.token(host) {
            Ok(fresh) if fresh != token => send(&fresh).map_err(|why| {
                if !why.unauthorized {
                    return explained(&why.message, host);
                }
                self.forget(host, &fresh);
                unknown_token(&why.message, host)
            }),
            Ok(_) => Err(unknown_token(&why.message, host)),
            // A sign in that ended says more than the refusal does.
            Err(error) => Err(error),
        }
    }

    /// Drops `host`'s kept token when it is `token`, so the next request reads it again.
    fn forget(&self, host: &str, token: &str) {
        let mut kept = self.tokens.lock().unwrap_or_else(|e| e.into_inner());
        if kept.get(host).is_some_and(|(kept, _)| kept == token) {
            kept.remove(host);
        }
    }

    /// A client of `host`, sending over this connection. Fails when the host has no token.
    pub fn client(self: &std::sync::Arc<Self>, host: &str) -> Result<Client, String> {
        let host = host.to_ascii_lowercase();
        self.token(&host)?;
        let (connection, rest) = (self.clone(), self.clone());
        let (at, rest_host) = (host.clone(), host.clone());
        let graphql = Box::new(move |body: Value| {
            connection.sent(&at, |token| send(&connection.agent, &at, token, &body))
        });
        let client = Client::new(graphql).with_host(&host);
        let more = self.clone();
        let client = client.with_more(Box::new(move || more.client(&host)));
        Ok(client.with_rest(Box::new(move |method, path| {
            rest.sent(&rest_host, |token| {
                send_rest(&rest.agent, &rest_host, token, &method, path)
            })
        })))
    }
}

/// A GitHub client: GraphQL, and REST for what GraphQL lacks.
pub struct Client {
    transport: Box<Transport>,
    rest: Option<Box<RestTransport>>,
    /// The host the transports reach.
    host: String,
    /// Makes another client of the same host, to read with at the same time.
    more: Option<Box<MoreClients>>,
}

/// Makes a client like the one it is given to.
pub type MoreClients = dyn Fn() -> Result<Client, String> + Send;

/// The later pages of a list, after the one ending at `after`.
struct Later {
    query: String,
    /// The query's variables but `after`.
    variables: Value,
    /// A JSON pointer to the list in the answer.
    list: &'static str,
    after: Value,
}

/// Why a pull request was not read.
enum Stopped {
    /// Its head moved while it was read, so the pages are of two states.
    Moved,
    Failed(String),
}

impl From<String> for Stopped {
    fn from(why: String) -> Stopped {
        Stopped::Failed(why)
    }
}

/// The cursor after the page `list` is, when there are more.
fn next_page(list: &Value) -> Option<Value> {
    let info = &list["pageInfo"];
    (info["hasNextPage"].as_bool() == Some(true)).then(|| info["endCursor"].clone())
}

/// The nodes of the page `list` is.
fn page_nodes(list: &Value) -> Vec<Value> {
    list["nodes"].as_array().cloned().unwrap_or_default()
}

/// What a pull request is now ([`Client::pull_look`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullLook {
    pub state: PullState,
    pub draft: bool,
    /// The head branch's node id, when the viewer can delete it ([`PullRequest::head_ref_id`]).
    pub head_ref_id: Option<String>,
    /// Whether the head branch is not there any more.
    pub head_ref_gone: bool,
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

/// An issue and its comments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    /// The node id, which comments are posted to.
    pub id: String,
    pub number: u64,
    pub title: String,
    pub body: String,
    pub url: String,
    /// `open` or `closed`.
    pub state: String,
    pub author: Option<String>,
    pub labels: Vec<String>,
    /// The node ids of `labels`, in order.
    pub label_ids: Vec<String>,
    /// The colors of `labels`, in order, as [`Label::color`]. Not given to agents.
    #[serde(skip)]
    pub label_colors: Vec<String>,
    pub assignees: Vec<String>,
    /// The node ids of `assignees`, in order.
    #[serde(default)]
    pub assignee_ids: Vec<String>,
    /// Why it was closed: `completed`, `not planned`, or `duplicate`.
    #[serde(default)]
    pub state_reason: Option<String>,
    /// Whether the viewer may edit it.
    #[serde(default)]
    pub can_edit: bool,
    /// Whether the viewer opened it.
    #[serde(skip)]
    pub viewers: bool,
    /// The user signed in, when they could be read.
    #[serde(skip)]
    pub viewer: Option<Person>,
    /// What the viewer may do in its repository, as [`PullRequest::permission`].
    #[serde(skip)]
    pub permission: String,
    /// When it was opened (RFC 3339).
    pub created_at: String,
    /// The reactions to its description.
    #[serde(default)]
    pub reactions: Vec<Reaction>,
    /// Its comments, oldest first, as `Event::Comment` timeline items.
    pub comments: Vec<TimelineItem>,
    /// What else happened to it, oldest first: labels, closing, what mentions it.
    #[serde(default)]
    pub events: Vec<TimelineItem>,
}

impl Issue {
    /// Whether the viewer may label and assign it. Yes when what they may do is not known: GitHub
    /// refuses those who may not.
    pub fn may_triage(&self) -> bool {
        self.permission.is_empty() || triages(&self.permission)
    }

    /// Whether the viewer may close it or open it again: its author, and those who may label it.
    pub fn may_close(&self) -> bool {
        self.viewers || self.may_triage()
    }
}

/// Whether `permission` in a repository is enough to label, assign, and close what is not one's
/// own there.
fn triages(permission: &str) -> bool {
    matches!(permission, "triage" | "write" | "maintain" | "admin")
}

/// Whether `permission` in a repository is enough to push to it.
fn writes(permission: &str) -> bool {
    matches!(permission, "write" | "maintain" | "admin")
}

/// A template an issue can be written from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IssueTemplate {
    pub name: String,
    /// What it is for, which may be empty.
    pub about: String,
    /// The title it starts an issue with, which may be empty.
    pub title: String,
    pub body: String,
    /// The labels and assignees an issue written from it gets.
    pub labels: Vec<Label>,
    pub assignees: Vec<Person>,
}

/// What GitHub says of a repository an issue is to be opened in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IssueTarget {
    /// The repository's node id.
    pub id: String,
    /// Its Markdown templates; issue forms are not among them.
    pub templates: Vec<IssueTemplate>,
    /// What the viewer may do there, as [`PullRequest::permission`].
    pub permission: String,
    /// The user signed in, the issue's author to be.
    pub viewer: Option<Person>,
}

impl IssueTarget {
    /// Whether the viewer may label and assign issues there. Yes when what they may do is not
    /// known.
    pub fn may_triage(&self) -> bool {
        self.permission.is_empty() || triages(&self.permission)
    }
}

/// An issue to open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewIssue {
    pub title: String,
    pub body: String,
    /// The node ids of its labels and of its assignees. GitHub drops them when the viewer may
    /// not set them.
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    /// The name of the template whose labels and assignees GitHub is to add, whoever opens it.
    pub template: Option<String>,
}

/// A pull request's overview and its changed files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    /// The GraphQL node id, which mutations name it by.
    #[serde(default)]
    pub id: String,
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
    /// Whether the viewer is its author, who GitHub does not let approve it or request changes.
    #[serde(default)]
    pub viewer_is_author: bool,
    pub base_ref: String,
    pub head_ref: String,
    pub base_oid: String,
    pub head_oid: String,
    /// The repository the head branch is in (`OWNER/NAME`, a fork's for a pull request from
    /// one); `None` when it was deleted.
    #[serde(default)]
    pub head_repository: Option<String>,
    pub additions: u64,
    pub deletions: u64,
    pub files: Vec<PullFile>,
    /// The review threads, oldest first.
    #[serde(default)]
    pub threads: Vec<ReviewThread>,
    /// The node id of the viewer's pending review, if they have one.
    #[serde(default)]
    pub pending_review: Option<String>,
    /// The commit the viewer's latest submitted review was on, if they reviewed it.
    #[serde(default)]
    pub reviewed_oid: Option<String>,
    #[serde(default)]
    pub labels: Vec<Label>,
    #[serde(default)]
    pub reviewers: Vec<Reviewer>,
    /// The head commit's combined check state (`success`, `failure`, `pending`, ...), if it has
    /// checks: GitHub's, unless a workflow ran more than once for it (then that of `checks`,
    /// when there are no more than 100).
    #[serde(default)]
    pub checks_state: Option<String>,
    #[serde(default)]
    pub checks: Vec<Check>,
    /// Whether the token may not read them: a fine-grained personal access token never may.
    #[serde(default)]
    pub checks_unread: bool,
    /// Events oldest first: commits, force-pushes, reviews, comments, and changes.
    #[serde(default)]
    pub timeline: Vec<TimelineItem>,
    /// When it last changed on GitHub, as read with it: what later checks compare against.
    #[serde(default)]
    pub updated_at: Option<String>,
    /// Whether it can be merged; `None` unless it is open.
    #[serde(default)]
    pub merge_state: Option<MergeState>,
    /// The ways its repository allows merging, the one the viewer used last first; empty when
    /// they were not read.
    #[serde(default)]
    pub merge_methods: Vec<MergeMethod>,
    /// Whether the viewer can bring the head branch up to date with the base: it is behind,
    /// and they can push to it.
    #[serde(default)]
    pub can_update_branch: bool,
    /// The message GitHub would give a merge commit.
    #[serde(default)]
    pub merge_message: Option<MergeMessage>,
    /// The message GitHub would give a squashed commit.
    #[serde(default)]
    pub squash_message: Option<MergeMessage>,
    /// The node id of the head branch, when the viewer can delete it after merging: it is in
    /// this repository, not a fork's.
    #[serde(default)]
    pub head_ref_id: Option<String>,
    /// Set when GitHub is to merge it once its requirements are met.
    #[serde(default)]
    pub auto_merge: Option<AutoMerge>,
    /// Whether the viewer can turn auto-merge on, and off.
    #[serde(default)]
    pub can_enable_auto_merge: bool,
    #[serde(default)]
    pub can_disable_auto_merge: bool,
    /// Whether the viewer can change its title, description, and base.
    #[serde(default)]
    pub can_edit: bool,
    #[serde(default)]
    pub assignees: Vec<Person>,
    /// What its base branch's rules ask of it.
    #[serde(default)]
    pub rules: Rules,
    /// What the viewer may do in its repository (`read`, `triage`, `write`, `maintain`, or
    /// `admin`); empty when it is not known.
    #[serde(default)]
    pub permission: String,
    /// The user signed in, when they could be read.
    #[serde(skip)]
    pub viewer: Option<Person>,
    /// How many commits it has; 0 when it is not known.
    #[serde(default)]
    pub commits: u64,
    /// Whether the viewer may push to its branch, when that is known.
    #[serde(default)]
    pub can_push: Option<bool>,
}

/// A merge GitHub is to make once a pull request's requirements are met.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoMerge {
    pub method: MergeMethod,
    /// The login that turned it on.
    pub by: Option<String>,
}

/// The title and message of the commit a merge makes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeMessage {
    pub headline: String,
    pub body: String,
}

impl PullRequest {
    /// The message GitHub would give the commit of a merge by `method`: a rebase makes none.
    pub fn message_for(&self, method: MergeMethod) -> Option<&MergeMessage> {
        match method {
            MergeMethod::Merge => self.merge_message.as_ref(),
            MergeMethod::Squash => self.squash_message.as_ref(),
            MergeMethod::Rebase => None,
        }
    }

    /// The repository its branch is in, `None` when that was deleted.
    pub fn head(&self) -> Option<Repository> {
        let (owner, name) = self.head_repository.as_deref()?.split_once('/')?;
        Some(Repository {
            host: self.repository.host.clone(),
            owner: owner.to_owned(),
            name: name.to_owned(),
        })
    }

    /// Whether its branch is one of its own repository's, not a fork's.
    pub fn own_branch(&self) -> bool {
        self.head().is_some_and(|head| head.same(&self.repository))
    }

    /// Whether `thread` waits for the viewer: it is unresolved, they took part in it or opened the
    /// pull request, and the last word in it is someone else's.
    pub fn waits_for_viewer(&self, thread: &ReviewThread) -> bool {
        // A kept copy says only whether the viewer is the author.
        let author = self.author.as_deref().filter(|_| self.viewer_is_author);
        let viewer = (self.viewer.as_ref().map(|viewer| &*viewer.login)).or(author);
        let viewers = |comment: &ReviewComment| {
            let by = comment.author.as_deref().map(timeline::login);
            comment.pending
                || crate::outbox::waiting_id(&comment.id).is_some()
                || (by.is_some() && by == viewer.map(timeline::login))
        };
        !thread.resolved
            && thread.comments.last().is_some_and(|last| !viewers(last))
            && (self.viewer_is_author || thread.comments.iter().any(viewers))
    }

    /// Pull request `number` of `repository`, not read yet: nothing else of it is known.
    pub fn unread(repository: Repository, number: u64) -> Self {
        PullRequest {
            id: String::new(),
            url: format!("{}/pull/{number}", repository.url()),
            repository,
            number,
            title: String::new(),
            body: String::new(),
            state: PullState::Open,
            draft: false,
            author: None,
            base_ref: String::new(),
            head_ref: String::new(),
            base_oid: String::new(),
            head_oid: String::new(),
            head_repository: None,
            additions: 0,
            deletions: 0,
            files: Vec::new(),
            threads: Vec::new(),
            pending_review: None,
            reviewed_oid: None,
            viewer_is_author: false,
            labels: Vec::new(),
            reviewers: Vec::new(),
            checks_state: None,
            checks: Vec::new(),
            checks_unread: false,
            timeline: Vec::new(),
            updated_at: None,
            merge_state: None,
            merge_methods: Vec::new(),
            can_update_branch: false,
            merge_message: None,
            squash_message: None,
            head_ref_id: None,
            auto_merge: None,
            can_enable_auto_merge: false,
            can_disable_auto_merge: false,
            can_edit: false,
            assignees: Vec::new(),
            rules: Rules::default(),
            permission: String::new(),
            viewer: None,
            commits: 0,
            can_push: None,
        }
    }
}

/// The side of a diff a review thread is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// The base: the thread's lines are old lines.
    Left,
    /// The head: the thread's lines are new lines.
    Right,
}

/// A review thread: comments on lines of a file of a pull request, or on the whole file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewThread {
    /// The GraphQL node id.
    pub id: String,
    pub path: String,
    pub side: Side,
    /// The last line commented on, on `side` at the head; `None` when outdated.
    pub line: Option<u64>,
    /// The first line, for a thread on several lines.
    pub start_line: Option<u64>,
    /// The side of the first line, when another than `side`: a thread from a removed line
    /// to an added one.
    #[serde(default)]
    pub start_side: Option<Side>,
    /// The last line at the commit commented on.
    pub original_line: Option<u64>,
    pub resolved: bool,
    /// Whether the lines changed after the comments.
    pub outdated: bool,
    /// Whether it is on the whole file: it has no lines, and is never outdated.
    #[serde(default)]
    pub file: bool,
    /// The first 100 comments, oldest first.
    pub comments: Vec<ReviewComment>,
}

impl ReviewThread {
    /// The first line, when it is on [`ReviewThread::side`] as the last is.
    pub fn start_on_side(&self) -> Option<u64> {
        self.start_line.filter(|_| self.start_side.is_none())
    }

    /// Its lines as [`lines_said`] says them: those commented on when it is outdated. `None` when
    /// it is on the whole file.
    pub fn lines(&self) -> Option<String> {
        let last = self.line.or(self.original_line)?;
        let first = self.start_line.filter(|_| self.line.is_some());
        Some(lines_said(self.side, first, self.start_side, last))
    }

    /// Where it is, as [`NewThread::place`].
    pub fn place(&self) -> String {
        let last = self.line.or(self.original_line);
        let first = self.start_line.filter(|_| self.line.is_some());
        place(&self.path, self.side, first, self.start_side, last)
    }
}

/// Lines `first` to `last` of `side` in words: `line 3`, `lines 1-3`, `old line 3`, `old lines
/// 1-3`, or `old line 1 to line 3` when the first is on another side, `start_side`.
fn lines_said(side: Side, first: Option<u64>, start_side: Option<Side>, last: u64) -> String {
    let old = |side| match side {
        Side::Left => "old ",
        Side::Right => "",
    };
    let (on, start_on) = (old(side), start_side.map(old));
    match (first, start_on) {
        (Some(first), Some(start_on)) => format!("{start_on}line {first} to {on}line {last}"),
        (Some(first), None) if first != last => format!("{on}lines {first}-{last}"),
        _ => format!("{on}line {last}"),
    }
}

/// [`lines_said`] of the file at `path`, those of the new side only by their numbers.
fn place(
    path: &str,
    side: Side,
    first: Option<u64>,
    start_side: Option<Side>,
    last: Option<u64>,
) -> String {
    match (first, last) {
        (_, None) => path.to_owned(),
        (_, Some(last)) if side == Side::Left || (first.is_some() && start_side.is_some()) => {
            format!("{path}, {}", lines_said(side, first, start_side, last))
        }
        (Some(first), Some(last)) if first != last => format!("{path}:{first}-{last}"),
        (_, Some(last)) => format!("{path}:{last}"),
    }
}

/// A comment of a review thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewComment {
    pub id: String,
    /// The author's login; `None` for a deleted account.
    pub author: Option<String>,
    /// In Markdown.
    pub body: String,
    /// RFC 3339.
    pub created_at: String,
    pub url: String,
    /// Whether the comment is in the viewer's pending review, unseen by others until it is
    /// submitted.
    #[serde(default)]
    pub pending: bool,
    /// Whether the viewer may edit it.
    #[serde(default)]
    pub can_edit: bool,
    /// Whether the viewer may delete it.
    #[serde(default)]
    pub can_delete: bool,
    #[serde(default)]
    pub hiding: Hiding,
    #[serde(default)]
    pub reactions: Vec<Reaction>,
}

/// The reactions of one kind on a comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reaction {
    /// One of [`REACTIONS`]' names, e.g. `thumbs_up`.
    pub content: String,
    pub count: u64,
    /// Whether the viewer is one of them.
    pub viewer: bool,
}

/// The reactions GitHub has, by name, with the emoji each shows as.
pub const REACTIONS: [(&str, &str); 8] = [
    ("thumbs_up", "\u{1F44D}"),
    ("thumbs_down", "\u{1F44E}"),
    ("laugh", "\u{1F604}"),
    ("hooray", "\u{1F389}"),
    ("confused", "\u{1F615}"),
    ("heart", "\u{2764}\u{FE0F}"),
    ("rocket", "\u{1F680}"),
    ("eyes", "\u{1F440}"),
];

/// The emoji reaction `content` shows as, or the name itself when it is not one of
/// [`REACTIONS`].
pub fn reaction_emoji(content: &str) -> &str {
    REACTIONS
        .iter()
        .find(|(name, _)| *name == content)
        .map_or(content, |(_, emoji)| emoji)
}

/// How a pull request is merged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeMethod {
    /// A merge commit.
    Merge,
    /// One commit of all the changes.
    Squash,
    /// Each commit applied on the base.
    Rebase,
}

impl MergeMethod {
    fn graphql(self) -> &'static str {
        match self {
            MergeMethod::Merge => "MERGE",
            MergeMethod::Squash => "SQUASH",
            MergeMethod::Rebase => "REBASE",
        }
    }
}

/// How a pull request's branch gets the commits of its base that it lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateMethod {
    /// The base is merged into it.
    Merge,
    /// Its commits are made anew on top of the base.
    Rebase,
}

/// Whether an open pull request can be merged, as GitHub last worked it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeState {
    /// GitHub is still working it out.
    Unknown,
    /// Nothing stands in the way.
    Clean,
    /// It can be merged, though checks that are not required fail or have not finished.
    Unstable,
    /// The base branch has commits the head branch must have first.
    Behind,
    /// A required review or check is missing, or another rule forbids it.
    Blocked,
    /// It conflicts with the base branch.
    Conflicts,
}

/// What can change on a pull request without its being read again, from a small query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullStatus {
    /// When it last changed (RFC 3339): a new comment, review, push, or label moves it.
    pub updated_at: String,
    /// [`PullRequest::checks_state`], which changes without `updated_at`.
    pub checks_state: Option<String>,
    /// [`PullRequest::merge_state`], which changes without `updated_at`.
    pub merge_state: Option<MergeState>,
}

/// The fields [`merge_state`] reads.
const MERGE_FIELDS: &str = "state mergeable mergeStateStatus";

/// Whether the pull request of `node` can be merged; `None` unless it is open.
fn merge_state(node: &Value) -> Option<MergeState> {
    if node["state"] != "OPEN" {
        return None;
    }
    if node["mergeable"] == "CONFLICTING" {
        return Some(MergeState::Conflicts);
    }
    Some(match node["mergeStateStatus"].as_str()? {
        "DIRTY" => MergeState::Conflicts,
        "CLEAN" | "HAS_HOOKS" => MergeState::Clean,
        "UNSTABLE" => MergeState::Unstable,
        "BEHIND" => MergeState::Behind,
        "BLOCKED" => MergeState::Blocked,
        _ => MergeState::Unknown,
    })
}

/// The ways the repository of `node` allows merging, the one the viewer used last first.
fn merge_methods(node: &Value) -> Vec<MergeMethod> {
    let mut methods: Vec<MergeMethod> = [
        ("squashMergeAllowed", MergeMethod::Squash),
        ("mergeCommitAllowed", MergeMethod::Merge),
        ("rebaseMergeAllowed", MergeMethod::Rebase),
    ]
    .into_iter()
    .filter(|(allowed, _)| node[allowed] == true)
    .map(|(_, method)| method)
    .collect();
    methods.sort_by_key(|method| node["viewerDefaultMergeMethod"] != method.graphql());
    methods
}

/// Which kind of comment an id is, for the mutations that differ by kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentKind {
    /// A comment of a review thread.
    Review,
    /// A top-level comment on a pull request or issue.
    Issue,
    /// What a submitted review says as a whole. GitHub deletes only reviews not submitted.
    Summary,
}

/// A review thread to start: a comment on lines of a file, or on the whole file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewThread {
    pub path: String,
    pub side: Side,
    /// The last line, on `side`; `None` for a comment on the whole file.
    pub line: Option<u64>,
    /// The first line, for a comment on several lines.
    pub start_line: Option<u64>,
    /// The side of the first line, when another than `side`: a comment from a removed line to
    /// an added one.
    #[serde(default)]
    pub start_side: Option<Side>,
    /// In Markdown.
    pub body: String,
}

impl NewThread {
    /// The first line, when it is on [`NewThread::side`] as the last is.
    pub fn start_on_side(&self) -> Option<u64> {
        self.start_line.filter(|_| self.start_side.is_none())
    }

    /// Where it is: `PATH`, `PATH:LINE`, `PATH:FIRST-LAST`, `PATH, old line LINE` or `PATH, old
    /// lines FIRST-LAST` on removed lines, or `PATH, old line FIRST to line LAST` when it starts
    /// on a removed line and ends on an added one.
    pub fn place(&self) -> String {
        place(
            &self.path,
            self.side,
            self.start_line,
            self.start_side,
            self.line,
        )
    }
}

/// Why GitHub starts no thread on lines it does not show in the diff.
pub const FAR_FROM_CHANGES: &str = "GitHub takes comments only on changed lines and the 3 before \
     and after them; comment on the whole file instead";

/// How a review is submitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewEvent {
    Comment,
    Approve,
    RequestChanges,
}

impl ReviewEvent {
    fn graphql(self) -> &'static str {
        match self {
            ReviewEvent::Comment => "COMMENT",
            ReviewEvent::Approve => "APPROVE",
            ReviewEvent::RequestChanges => "REQUEST_CHANGES",
        }
    }
}

fn side(side: Side) -> &'static str {
    match side {
        Side::Left => "LEFT",
        Side::Right => "RIGHT",
    }
}

/// How many changes are asked for in one request ([`Client::each`]).
const MUTATIONS: usize = 25;

/// Fields a pull request or an issue is read without when the token may not read them, or a field
/// in them.
const UNREADABLE: &[&str] = &[
    "requestedReviewer",
    "checkSuite",
    "baseRef",
    "assignee",
    "source",
    "closer",
    "canonical",
    "fromRepository",
    "statusCheckRollup",
];

/// What GitHub says of a query with a field that the scopes of a classic token do not allow.
const NOT_IN_SCOPE: &str = "has not been granted the required scopes";

/// `query` without what it asks of teams, when it asks for any. GitHub refuses the whole query of
/// a classic token for those without `read:org`, whether or not there is a team.
fn without_teams(query: &str) -> Option<String> {
    let mut parts = query.split(" ... on Team {");
    let mut less = parts.next()?.to_owned();
    let mut any = false;
    for part in parts {
        less.push_str(part.split_once('}')?.1);
        any = true;
    }
    any.then_some(less)
}

/// The one of `fields` that `error` is on: the deepest in its path.
fn field_of<'a>(error: &Value, fields: &[&'a str]) -> Option<&'a str> {
    let mut path = error["path"].as_array()?.iter().rev();
    path.find_map(|part| fields.iter().copied().find(|field| part == field))
}

/// The repository on `host` that `node` names (`nameWithOwner`).
fn named(host: &str, node: &Value) -> Option<Repository> {
    let (owner, name) = node["nameWithOwner"].as_str()?.split_once('/')?;
    Some(Repository {
        host: host.to_owned(),
        owner: owner.to_owned(),
        name: name.to_owned(),
    })
}

/// Fields pull requests are listed without when the token may not read them.
const UNLISTED: &[&str] = &["statusCheckRollup", "defaultBranchRef"];

const COMMENT_FIELDS: &str = "id author { login ... on User { name } } body createdAt url state \
     viewerCanUpdate viewerCanDelete isMinimized minimizedReason viewerCanMinimize \
     reactionGroups { content viewerHasReacted reactors { totalCount } }";

/// The fields of a review thread read into a [`ReviewThread`], with its first page of comments
/// (the rest: [`thread_comments_query`]).
fn thread_fields() -> String {
    format!(
        "id path diffSide line startLine startDiffSide originalLine isResolved isOutdated \
         subjectType \
         comments(first: 100) {{ pageInfo {{ hasNextPage endCursor }} nodes {{ {COMMENT_FIELDS} }} }}"
    )
}

/// A later page of the comments of the review thread with node id `$id`.
fn thread_comments_query() -> String {
    format!(
        "query($id: ID!, $after: String) {{
  node(id: $id) {{
    ... on PullRequestReviewThread {{
      comments(first: 100, after: $after) {{
        pageInfo {{ hasNextPage endCursor }}
        nodes {{ {COMMENT_FIELDS} }}
      }}
    }}
  }}
}}"
    )
}

/// A later page of the checks of the commit `$oid`, by oid so a push meanwhile does not mix
/// another commit's checks in.
fn checks_query() -> String {
    format!(
        "query($owner: String!, $name: String!, $oid: GitObjectID!, $after: String) {{
  repository(owner: $owner, name: $name) {{
    object(oid: $oid) {{
      ... on Commit {{ statusCheckRollup {{ contexts(first: 100, after: $after) {{
        pageInfo {{ hasNextPage endCursor }}
        nodes {{ {} }}
      }} }} }}
    }}
  }}
}}",
        timeline::CHECK_FIELDS
    )
}

/// A page of changed files, after cursor `$after`.
const FILES_FIELDS: &str = "files(first: 100, after: $after) {
        pageInfo { hasNextPage endCursor }
        nodes { path additions deletions viewerViewedState }
      }";

/// A page of review threads, after cursor `$after`.
fn threads_list() -> String {
    format!(
        "reviewThreads(first: 50, after: $after) {{
        pageInfo {{ hasNextPage endCursor }}
        nodes {{ {} }}
      }}",
        thread_fields()
    )
}

/// The overview, the viewer's pending review, and the first page of each list (`$after` null),
/// `talk` ([`Client::talk_fields`]) with them unless it is empty.
fn pull_query(talk: &str) -> String {
    let (overview, rules) = (timeline::OVERVIEW_FIELDS, rules::FIELDS);
    format!(
        "query($owner: String!, $name: String!, $number: Int!, $after: String) {{
  viewer {{ id login }}
  repository(owner: $owner, name: $name) {{
    squashMergeAllowed mergeCommitAllowed rebaseMergeAllowed viewerDefaultMergeMethod
    viewerPermission
    pullRequest(number: $number) {{
      id number title body url isDraft updatedAt viewerDidAuthor viewerCanUpdateBranch {MERGE_FIELDS}
      autoMergeRequest {{ mergeMethod enabledBy {{ login }} }}
      viewerCanEnableAutoMerge viewerCanDisableAutoMerge viewerCanUpdate
      author {{ login ... on User {{ name }} }}
      baseRefName headRefName baseRefOid headRefOid
      headRepository {{ nameWithOwner viewerPermission }} maintainerCanModify
      viewerCanDeleteHeadRef headRef {{ id }}
      mergeTitle: viewerMergeHeadlineText(mergeType: MERGE)
      mergeBody: viewerMergeBodyText(mergeType: MERGE)
      squashTitle: viewerMergeHeadlineText(mergeType: SQUASH)
      squashBody: viewerMergeBodyText(mergeType: SQUASH)
      additions deletions
      {FILES_FIELDS}
      reviews(states: [PENDING], first: 1) {{ nodes {{ id }} }}
      viewerLatestReview {{ state commit {{ oid }} }}
      {rules}
      {overview} {talk}
    }}
  }}
}}"
    )
}

/// A later page of `list`, one of the lists of [`pull_query`], with the head it was read at.
fn later_query(list: &str) -> String {
    format!(
        "query($owner: String!, $name: String!, $number: Int!, $after: String) {{
  repository(owner: $owner, name: $name) {{
    pullRequest(number: $number) {{ headRefOid {list} }}
  }}
}}"
    )
}

impl Client {
    pub fn new(transport: Box<Transport>) -> Client {
        Client {
            transport,
            rest: None,
            host: GITHUB.into(),
            more: None,
        }
    }

    /// The client with `more` making others like it, so the lists of a pull request are read at
    /// the same time.
    pub fn with_more(mut self, more: Box<MoreClients>) -> Client {
        self.more = Some(more);
        self
    }

    /// The client as one of `host`'s: a repository of another host is refused.
    pub fn with_host(mut self, host: &str) -> Client {
        self.host = host.to_ascii_lowercase();
        self
    }

    /// The host the client reaches.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Refuses a repository of another host: its names would be read on this one.
    fn owns(&self, repository: &Repository) -> Result<(), String> {
        match repository.host.eq_ignore_ascii_case(&self.host) {
            true => Ok(()),
            false => Err(format!("{repository} is not on {}", self.host)),
        }
    }

    /// The client with `rest` for its REST requests.
    pub fn with_rest(mut self, rest: Box<RestTransport>) -> Client {
        self.rest = Some(rest);
        self
    }

    /// Sends `method` to `path` of the REST API and returns the body answered, read up to
    /// 20 MB.
    pub fn rest(&mut self, method: RestMethod, path: &str) -> Result<Vec<u8>, String> {
        let rest = self.rest.as_mut().ok_or("this client has no REST API")?;
        rest(method, path)
    }

    /// Runs `query` with `variables`, returning its `data`, or its errors joined.
    pub fn graphql(&mut self, query: &str, variables: Value) -> Result<Value, String> {
        self.graphql_skipping(query, variables, &[])
    }

    /// [`Client::graphql`], taking what was read when each error is on a field named in
    /// `skipped` (left null in it): e.g. a team reviewer's name, which the token may not be
    /// allowed to read.
    fn graphql_skipping(
        &mut self,
        query: &str,
        variables: Value,
        skipped: &[&str],
    ) -> Result<Value, String> {
        self.graphql_where(query, variables, |error| field_of(error, skipped).is_some())
    }

    /// [`Client::graphql`] for a pull request or an issue, without the [`UNREADABLE`] fields the
    /// token may not read, and whether its checks are one of them: those are left out only when
    /// the token is refused, not when GitHub failed to answer.
    fn graphql_on(&mut self, query: &str, variables: Value) -> Result<(Value, bool), String> {
        let mut unread = false;
        let data = self.graphql_where(query, variables, |error| {
            match field_of(error, UNREADABLE) {
                Some("statusCheckRollup") => {
                    let why = error["message"].as_str().unwrap_or_default();
                    let refused = error["type"] == "FORBIDDEN" || why.contains("not accessible");
                    unread |= refused;
                    refused
                }
                field => field.is_some(),
            }
        })?;
        Ok((data, unread))
    }

    /// [`Client::graphql`], taking what was read when `skips` each of the errors. A query refused
    /// for the scopes of the token is asked again [`without_teams`].
    fn graphql_where(
        &mut self,
        query: &str,
        variables: Value,
        mut skips: impl FnMut(&Value) -> bool,
    ) -> Result<Value, String> {
        let mut query = Cow::Borrowed(query);
        loop {
            let body = json!({ "query": query, "variables": variables });
            let mut response = (self.transport)(body)?;
            let errors = response["errors"].as_array().filter(|e| !e.is_empty());
            let Some(errors) =
                errors.filter(|e| !(response["data"].is_object() && e.iter().all(&mut skips)))
            else {
                return Ok(response["data"].take());
            };
            let messages: Vec<&str> = errors
                .iter()
                .map(|e| e["message"].as_str().unwrap_or("unknown error"))
                .collect();
            let messages = messages.join("; ");
            let scopes = messages.contains(NOT_IN_SCOPE);
            match without_teams(&query).filter(|_| scopes) {
                Some(less) => query = Cow::Owned(less),
                None => return Err(explained(&messages, &self.host)),
            }
        }
    }

    /// Pull request `number` of `repository`, with every changed file and review thread.
    /// Requested reviewers the token cannot read (a team, without `read:org`) are left out, as
    /// are checks a later run has again (all are kept when the token cannot read runs).
    pub fn pull_request(
        &mut self,
        repository: &Repository,
        number: u64,
    ) -> Result<PullRequest, String> {
        self.pull_request_in_stages(repository, number, &mut |_| {})
    }

    /// Reads as [`Client::pull_request`] does, giving `first` the pull request as soon as its
    /// overview is known: without its threads and timeline, and with the first 100 of its files
    /// and of its checks. It is given again when the pull request changed while it was read,
    /// and not at all by a client that cannot make others, which reads all of it at once.
    pub fn pull_request_in_stages(
        &mut self,
        repository: &Repository,
        number: u64,
        first: &mut dyn FnMut(&PullRequest),
    ) -> Result<PullRequest, String> {
        self.owns(repository)?;
        for _ in 0..2 {
            match self.read_pull(repository, number, first) {
                Ok(pull) => return Ok(pull),
                Err(Stopped::Failed(why)) => return Err(why),
                Err(Stopped::Moved) => {}
            }
        }
        Err("the pull request changed while it was read".into())
    }

    /// [`Client::pull_request_in_stages`], once. What is said on it, slow for GitHub to answer
    /// when long, is asked for at the same time as the rest when the client can make others.
    fn read_pull(
        &mut self,
        repository: &Repository,
        number: u64,
        first: &mut dyn FnMut(&PullRequest),
    ) -> Result<PullRequest, Stopped> {
        let of_pull = json!({
            "owner": repository.owner,
            "name": repository.name,
            "number": number,
        });
        let Some(more) = &self.more else {
            let (mut pull, node) = self.read_overview(repository, &of_pull, &self.talk_fields())?;
            self.read_files_and_checks(&mut pull, &of_pull, &node)?;
            let talk = self.read_talk(&of_pull, &node, &pull.head_oid)?;
            (pull.threads, pull.timeline) = talk;
            return Ok(pull);
        };
        let mut other = more()?;
        std::thread::scope(|scope| {
            let of_talk = of_pull.clone();
            let talk = scope.spawn(move || {
                let mut variables = of_talk.clone();
                variables["after"] = Value::Null;
                let query = later_query(&other.talk_fields());
                let (data, _) = other.graphql_on(&query, variables)?;
                let node = &data["repository"]["pullRequest"];
                let head = node["headRefOid"].as_str().unwrap_or_default().to_owned();
                Ok::<_, Stopped>((other.read_talk(&of_talk, node, &head)?, head))
            });
            let (mut pull, node) = self.read_overview(repository, &of_pull, "")?;
            first(&pull);
            self.read_files_and_checks(&mut pull, &of_pull, &node)?;
            let (talk, head) =
                (talk.join()).map_err(|_| "reading the pull request failed".to_owned())??;
            if head != pull.head_oid {
                return Err(Stopped::Moved);
            }
            (pull.threads, pull.timeline) = talk;
            Ok(pull)
        })
    }

    /// The pull request `of_pull` names with the first page of its files and checks, and the
    /// node it was read from, which has the `talk` fields asked for too.
    fn read_overview(
        &mut self,
        repository: &Repository,
        of_pull: &Value,
        talk: &str,
    ) -> Result<(PullRequest, Value), Stopped> {
        let mut variables = of_pull.clone();
        variables["after"] = Value::Null;
        let (mut data, checks_unread) = self.graphql_on(&pull_query(talk), variables)?;
        let node = data["repository"]["pullRequest"].take();
        if node.is_null() {
            let number = &of_pull["number"];
            return Err(format!("no pull request {repository}#{number}").into());
        }
        let mut pull = overview(repository, &node)?;
        pull.merge_methods = merge_methods(&data["repository"]);
        let permission = data["repository"]["viewerPermission"].as_str();
        pull.permission = permission.unwrap_or_default().to_lowercase();
        pull.can_push = can_push(&node, &pull.permission);
        pull.viewer = timeline::person(&data["viewer"]);
        pull.pending_review = node["reviews"]["nodes"][0]["id"]
            .as_str()
            .map(str::to_owned);
        let latest = &node["viewerLatestReview"];
        pull.reviewed_oid = latest["commit"]["oid"]
            .as_str()
            .filter(|_| latest["state"] != "PENDING")
            .map(str::to_owned);
        pull.files = (page_nodes(&node["files"]).iter())
            .map(pull_file)
            .collect::<Result<_, _>>()?;
        let (state, checks) = timeline::checks(&node);
        pull.checks_state = state;
        pull.checks = timeline::latest_checks(&checks);
        pull.checks_unread = checks_unread;
        Ok((pull, node))
    }

    /// Reads the later pages of the files and checks `pull`, read from `node`, has the first of.
    fn read_files_and_checks(
        &mut self,
        pull: &mut PullRequest,
        of_pull: &Value,
        node: &Value,
    ) -> Result<(), Stopped> {
        let files = next_page(&node["files"]).map(|after| Later {
            query: later_query(FILES_FIELDS),
            variables: of_pull.clone(),
            list: "/repository/pullRequest/files",
            after,
        });
        let checks = timeline::more_checks(node).map(|(oid, after)| Later {
            query: checks_query(),
            variables: json!({
                "owner": of_pull["owner"],
                "name": of_pull["name"],
                "oid": oid,
            }),
            list: "/repository/object/statusCheckRollup/contexts",
            after: after.clone(),
        });
        let [files, more_checks] = self.later_pages([files, checks], &pull.head_oid)?;
        for file in &files {
            pull.files.push(pull_file(file)?);
        }
        if !more_checks.is_empty() {
            let (_, mut checks) = timeline::checks(node);
            checks.extend(more_checks);
            pull.checks = timeline::latest_checks(&checks);
        }
        Ok(())
    }

    /// The fields of what is said on a pull request: the first page of its threads and timeline.
    fn talk_fields(&self) -> String {
        format!("{} {}", threads_list(), timeline::fields(self.has_stacks()))
    }

    /// The review threads and timeline of the pull request at `head`, whose first pages `node`
    /// has.
    fn read_talk(
        &mut self,
        of_pull: &Value,
        node: &Value,
        head: &str,
    ) -> Result<(Vec<ReviewThread>, Vec<TimelineItem>), Stopped> {
        let later = |list: &Value, at, fields: &str| {
            next_page(list).map(|after| Later {
                query: later_query(fields),
                variables: of_pull.clone(),
                list: at,
                after,
            })
        };
        let lists = [
            later(
                &node["reviewThreads"],
                "/repository/pullRequest/reviewThreads",
                &threads_list(),
            ),
            later(
                &node["timelineItems"],
                "/repository/pullRequest/timelineItems",
                &timeline::fields(self.has_stacks()),
            ),
        ];
        let [more_threads, more_events] = self.later_pages(lists, head)?;
        let mut events = page_nodes(&node["timelineItems"]);
        events.extend(more_events);
        let timeline = timeline::items(&json!({ "nodes": events }))?;

        let mut nodes = page_nodes(&node["reviewThreads"]);
        nodes.extend(more_threads);
        let mut threads = Vec::with_capacity(nodes.len());
        for node in &nodes {
            let mut thread = review_thread(node)?;
            let comments = next_page(&node["comments"]).map(|after| Later {
                query: thread_comments_query(),
                variables: json!({ "id": thread.id }),
                list: "/node/comments",
                after,
            });
            if let Some(comments) = comments {
                for comment in self.pages(&comments, head)? {
                    thread.comments.push(review_comment(&comment)?);
                }
            }
            threads.push(thread);
        }
        Ok((threads, timeline))
    }

    /// The nodes of the later pages of each of `lists` (none for `None`), read at the same time
    /// when the client can make others, else in turn. The first list's error is the one given.
    fn later_pages(
        &mut self,
        lists: [Option<Later>; 2],
        head: &str,
    ) -> Result<[Vec<Value>; 2], Stopped> {
        let mut read: [Vec<Value>; 2] = Default::default();
        let mut wanted = (lists.iter().enumerate()).filter_map(|(i, l)| Some((i, l.as_ref()?)));
        let Some((own, first)) = wanted.next() else {
            return Ok(read);
        };
        let Some(more) = &self.more else {
            read[own] = self.pages(first, head)?;
            for (i, list) in wanted {
                read[i] = self.pages(list, head)?;
            }
            return Ok(read);
        };
        let others = wanted
            .map(|(i, list)| Ok((i, list, more()?)))
            .collect::<Result<Vec<_>, String>>()?;
        std::thread::scope(|scope| {
            let others: Vec<_> = (others.into_iter())
                .map(|(i, list, mut client)| (i, scope.spawn(move || client.pages(list, head))))
                .collect();
            read[own] = self.pages(first, head)?;
            for (i, reading) in others {
                read[i] = (reading.join())
                    .map_err(|_| "reading the pull request failed".to_owned())??;
            }
            Ok(read)
        })
    }

    /// The nodes of every page of `later`, each needing the cursor the last one ended at. A page
    /// read at another head than `head` stops it.
    fn pages(&mut self, later: &Later, head: &str) -> Result<Vec<Value>, Stopped> {
        let mut nodes = Vec::new();
        let mut after = Some(later.after.clone());
        while let Some(cursor) = after {
            let mut variables = later.variables.clone();
            variables["after"] = cursor;
            let (data, _) = self.graphql_on(&later.query, variables)?;
            let now = &data["repository"]["pullRequest"]["headRefOid"];
            if now.as_str().is_some_and(|now| now != head) {
                return Err(Stopped::Moved);
            }
            let list = data.pointer(later.list).unwrap_or(&Value::Null);
            nodes.extend(page_nodes(list));
            after = next_page(list);
        }
        Ok(nodes)
    }

    /// The open pull requests of `repository` that ask for the viewer's review, those pushed to
    /// since their review, and the viewer's own, most recently updated first (of up to 50 each),
    /// those of a stack together.
    pub fn pulls(&mut self, repository: &Repository) -> Result<PullLists, String> {
        self.owns(repository)?;
        let lists = self.pulls_named(repository)?;
        if lists.groups().iter().any(|group| !group.is_empty()) {
            return Ok(lists);
        }
        match self.moved_to(repository)? {
            Some(now) => self.pulls_named(&now),
            None => Ok(lists),
        }
    }

    /// What `repository` is called now, when it was renamed or moved. A search by its old name, or
    /// for one there is not, or that the token may not see, finds nothing and does not say so: the
    /// last two are errors here.
    fn moved_to(&mut self, repository: &Repository) -> Result<Option<Repository>, String> {
        let query = "query($owner: String!, $name: String!) { \
             repository(owner: $owner, name: $name) { nameWithOwner } }";
        let variables = json!({ "owner": repository.owner, "name": repository.name });
        let data = self.graphql(query, variables)?;
        let now = named(&repository.host, &data["repository"]);
        Ok(now.filter(|now| !now.same(repository)))
    }

    /// What each of `repositories` is called now, `None` for one that can not be read.
    pub fn names_now(&mut self, repositories: &[Repository]) -> Vec<Option<Repository>> {
        if repositories.is_empty() {
            return Vec::new();
        }
        let (mut declared, mut fields) = (Vec::new(), String::new());
        let mut variables = json!({});
        for (i, repository) in repositories.iter().enumerate() {
            declared.push(format!("$o{i}: String!, $n{i}: String!"));
            fields.push_str(&format!(
                " r{i}: repository(owner: $o{i}, name: $n{i}) {{ nameWithOwner }}"
            ));
            variables[format!("o{i}")] = json!(repository.owner);
            variables[format!("n{i}")] = json!(repository.name);
        }
        let query = format!("query({}) {{{fields} }}", declared.join(", "));
        // One that is gone is an error on its own name.
        let data = self.graphql_where(&query, variables, |error| error["path"].is_array());
        let data = data.unwrap_or_default();
        (repositories.iter().enumerate())
            .map(|(i, was)| named(&was.host, &data[format!("r{i}")]))
            .collect()
    }

    /// [`Self::pulls`] of the repository now called that.
    fn pulls_named(&mut self, repository: &Repository) -> Result<PullLists, String> {
        let query = format!(
            "query($requested: String!, $reviewed: String!, $mine: String!) {{ \
             requested: search(type: ISSUE, query: $requested, first: 50) {{ nodes {{ ...pull }} }} \
             reviewed: search(type: ISSUE, query: $reviewed, first: 50) {{ nodes {{ ...pull \
             ... on PullRequest {{ {REVIEWED_FIELDS} }} }} }} \
             mine: search(type: ISSUE, query: $mine, first: 50) {{ nodes {{ ...pull }} }} }} \
             fragment pull on PullRequest {{ {} }}",
            PullSummary::fields(self.place_fields())
        );
        let name = repository.full_name();
        let search = |filter: &str| format!("repo:{name} is:pr is:open {filter} sort:updated-desc");
        let data = self.graphql_skipping(
            &query,
            json!({
                "requested": search("review-requested:@me"),
                "reviewed": search(REVIEWED),
                "mine": search("author:@me"),
            }),
            UNLISTED,
        )?;
        let list = |nodes: &mut dyn Iterator<Item = &Value>| -> Result<Vec<PullSummary>, String> {
            let pulls = nodes.map(PullSummary::read).collect::<Result<_, _>>();
            pulls.map(stack::by_stack)
        };
        let mut pushed = found(&data["reviewed"]).filter(|node| pushed_since_review(node));
        Ok(PullLists {
            review_requested: list(&mut found(&data["requested"]))?,
            pushed: list(&mut pushed)?,
            mine: list(&mut found(&data["mine"]))?,
            recent: Vec::new(),
        })
    }

    /// `viewed`, pull requests of `repository` opened lately, as they are now. One GitHub does not
    /// give stays as it was, as all of them do when it cannot be asked.
    pub fn viewed(
        &mut self,
        repository: &Repository,
        mut viewed: Vec<PullSummary>,
    ) -> Vec<PullSummary> {
        if viewed.is_empty() || self.owns(repository).is_err() {
            return viewed;
        }
        let names: Vec<String> = viewed.iter().map(|p| format!("p{}", p.number)).collect();
        let asked: String = (viewed.iter().zip(&names))
            .map(|(pull, name)| {
                format!(
                    "{name}: pullRequest(number: {}) {{ ...pull }} ",
                    pull.number
                )
            })
            .collect();
        let query = format!(
            "query($owner: String!, $name: String!) {{ \
             repository(owner: $owner, name: $name) {{ {asked}}} }} \
             fragment pull on PullRequest {{ {} }}",
            PullSummary::fields(self.place_fields())
        );
        // One that is gone is an error on its own name.
        let skipped: Vec<&str> = (names.iter().map(String::as_str))
            .chain(UNLISTED.iter().copied())
            .collect();
        let variables = json!({ "owner": repository.owner, "name": repository.name });
        let Ok(data) = self.graphql_skipping(&query, variables, &skipped) else {
            return viewed;
        };
        for (pull, name) in viewed.iter_mut().zip(&names) {
            if let Ok(read) = PullSummary::read(&data["repository"][name]) {
                *pull = read;
            }
        }
        viewed
    }

    /// The pull requests or issues of `repository` that are `open` and match `text`, most
    /// recently updated first, a `page` at a time. `text` is GitHub's search syntax, so words
    /// match titles and bodies and `label:bug` or `author:ann` narrow the list.
    pub fn items(
        &mut self,
        repository: &Repository,
        kind: Kind,
        open: Open,
        text: &str,
        page: Page,
    ) -> Result<Items, String> {
        self.owns(repository)?;
        let found = self.items_named(repository, kind, open, text, &page)?;
        if found.total > 0 {
            return Ok(found);
        }
        match self.moved_to(repository)? {
            Some(now) => self.items_named(&now, kind, open, text, &page),
            None => Ok(found),
        }
    }

    /// [`Self::items`] of the repository now called that.
    fn items_named(
        &mut self,
        repository: &Repository,
        kind: Kind,
        open: Open,
        text: &str,
        page: &Page,
    ) -> Result<Items, String> {
        let query = format!(
            "query($q: String!, $limit: Int!, $after: String) {{ \
             search(type: ISSUE, query: $q, first: $limit, after: $after) {{ issueCount \
             pageInfo {{ hasNextPage endCursor }} nodes {{ \
             ... on PullRequest {{ {} }} \
             ... on Issue {{ number title url state stateReason updatedAt \
               author {{ login ... on User {{ name }} }} labels(first: 5) {{ nodes {{ name color }} }} \
               comments {{ totalCount }} }} }} }} }}",
            pull_item_fields(self.place_fields())
        );
        let kind = match kind {
            Kind::Pulls => "is:pr",
            Kind::Issues => "is:issue",
        };
        let open = match open {
            Open::Open => "is:open",
            Open::Closed => "is:closed",
            Open::All => "",
        };
        let repo = format!("repo:{}", repository.full_name());
        // Qualifiers that would widen the search past this repository and kind are dropped:
        // a result is opened as a number of this repository.
        let scoped = text
            .split_whitespace()
            .filter(|word| {
                let word = word.to_ascii_lowercase();
                // Another `type:` is one of the organization's own, as `type:bug`. `author:` alone
                // is one still being typed.
                !["author:", "type:", "type:pr", "type:issue"].contains(&word.as_str())
                    && !["repo:", "org:", "user:", "owner:", "is:pr", "is:issue"]
                        .iter()
                        .any(|q| word.starts_with(q))
            })
            .collect::<Vec<_>>()
            .join(" ");
        let sorted = scoped.split(' ').any(|word| {
            let word = word.to_ascii_lowercase();
            word.starts_with("sort:") && word != "sort:"
        });
        let q = [
            repo.as_str(),
            kind,
            open,
            scoped.as_str(),
            if sorted { "" } else { "sort:updated-desc" },
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
        let data = self.graphql_skipping(
            &query,
            json!({ "q": q, "limit": page.limit.clamp(1, 100), "after": page.after }),
            UNLISTED,
        )?;
        let items = found(&data["search"])
            .map(read_item)
            .collect::<Result<Vec<_>, String>>()?;
        let total = data["search"]["issueCount"]
            .as_u64()
            .unwrap_or(items.len() as u64);
        let info = &data["search"]["pageInfo"];
        let next = (info["hasNextPage"].as_bool() == Some(true))
            .then(|| info["endCursor"].as_str().map(str::to_owned))
            .flatten();
        Ok(Items { items, total, next })
    }

    /// The open pull requests of any repository that concern the viewer as each of `concerns`
    /// says, in one request, most recently updated first: up to `limit` (at most 100) of each.
    /// Of those they reviewed the ones pushed to since come first. Those of archived repositories
    /// are left out.
    pub fn concerning(
        &mut self,
        concerns: &[Concern],
        limit: usize,
    ) -> Result<Vec<Across>, String> {
        let searches = concerns.iter().map(|concern| {
            let q = across_query(concern.qualifiers());
            (q, *concern == Concern::Reviewed)
        });
        self.search_across(searches.collect(), limit)
    }

    /// The pull requests of any repository that match `text`, as [`across_query`] asks for them:
    /// up to `limit` (at most 100).
    pub fn pulls_matching(&mut self, text: &str, limit: usize) -> Result<Across, String> {
        let found = self.search_across(vec![(across_query(text), false)], limit)?;
        Ok(found.into_iter().next().unwrap_or_default())
    }

    /// What each of `searches` finds, in one request. With one that is of reviewed ones, those
    /// pushed to since are told apart, and come first.
    fn search_across(
        &mut self,
        asked_for: Vec<(String, bool)>,
        limit: usize,
    ) -> Result<Vec<Across>, String> {
        let count = asked_for.len();
        let mut variables = json!({ "limit": limit.clamp(1, 100) });
        let (mut asked, mut searches) = (String::new(), String::new());
        for (i, (q, reviewed)) in asked_for.into_iter().enumerate() {
            variables[format!("q{i}")] = q.into();
            let reviewed = match reviewed {
                true => format!("... on PullRequest {{ {REVIEWED_FIELDS} }}"),
                false => String::new(),
            };
            asked.push_str(&format!("$q{i}: String!, "));
            searches.push_str(&format!(
                "s{i}: search(type: ISSUE, query: $q{i}, first: $limit) {{ issueCount \
                 nodes {{ ...pull {reviewed} }} }} "
            ));
        }
        let query = format!(
            "query({asked}$limit: Int!) {{ {searches}}} \
             fragment pull on PullRequest {{ {} repository {{ name owner {{ login }} }} }}",
            pull_item_fields(self.place_fields())
        );
        let data = self.graphql_skipping(&query, variables, UNLISTED)?;
        (0..count)
            .map(|i| {
                let mut found = self.across(&data[format!("s{i}")])?;
                found.pulls.sort_by_key(|(_, item)| !item.pushed);
                Ok(found)
            })
            .collect()
    }

    /// The pull requests `search` found, each with its repository.
    fn across(&self, search: &Value) -> Result<Across, String> {
        let pulls = found(search)
            .map(|node| {
                let repository = &node["repository"];
                let named = |value: &Value| value.as_str().map(str::to_owned);
                let repository = Repository {
                    host: self.host.clone(),
                    owner: named(&repository["owner"]["login"])
                        .ok_or("a pull request has no repository")?,
                    name: named(&repository["name"]).ok_or("a pull request has no repository")?,
                };
                Ok((repository, read_item(node)?))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let total = search["issueCount"].as_u64().unwrap_or(pulls.len() as u64);
        Ok(Across { pulls, total })
    }

    /// What opening an issue in `repository` needs: its node id, its templates, and what the
    /// viewer may set.
    pub fn issue_target(&mut self, repository: &Repository) -> Result<IssueTarget, String> {
        self.owns(repository)?;
        let query = "query($owner: String!, $name: String!) { viewer { id login } \
             repository(owner: $owner, name: $name) { id hasIssuesEnabled viewerPermission \
             issueTemplates { name about title body labels(first: 100) { nodes { id name color } } \
             assignees(first: 100) { nodes { id login } } } } }";
        let variables = json!({ "owner": repository.owner, "name": repository.name });
        let data = self.graphql(query, variables)?;
        let node = &data["repository"];
        let id = node["id"]
            .as_str()
            .ok_or_else(|| format!("no repository {repository}"))?;
        if node["hasIssuesEnabled"].as_bool() == Some(false) {
            return Err(format!("issues are turned off for {repository}"));
        }
        let templates = node["issueTemplates"].as_array().into_iter().flatten();
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        Ok(IssueTarget {
            id: id.to_owned(),
            templates: templates
                .map(|t| IssueTemplate {
                    name: text(&t["name"]),
                    about: text(&t["about"]),
                    title: text(&t["title"]),
                    body: text(&t["body"]),
                    labels: timeline::labels(t),
                    assignees: timeline::people(&t["assignees"]),
                })
                .collect(),
            permission: text(&node["viewerPermission"]).to_lowercase(),
            viewer: timeline::person(&data["viewer"]),
        })
    }

    /// Opens `issue` in the repository with node id `repository`. Returns its number, also when
    /// GitHub's answer was lost and it has the issue all the same.
    pub fn create_issue(&mut self, repository: &str, issue: &NewIssue) -> Result<u64, String> {
        let at = jiff::Timestamp::now().to_string();
        let query = "mutation($repository: ID!, $title: String!, $body: String!, \
             $labels: [ID!], $assignees: [ID!], $template: String) { \
             createIssue(input: {repositoryId: $repository, title: $title, body: $body, \
             labelIds: $labels, assigneeIds: $assignees, issueTemplate: $template}) { \
             issue { number } } }";
        let variables = json!({ "repository": repository, "title": issue.title,
            "body": issue.body, "labels": issue.labels, "assignees": issue.assignees,
            "template": issue.template });
        let data = match self.graphql(query, variables) {
            Err(error) if Failure::of(&error) == Failure::Unknown => {
                let opened = self.opened_since(repository, issue, &at);
                return opened.ok().flatten().ok_or(error);
            }
            data => data?,
        };
        data["createIssue"]["issue"]["number"]
            .as_u64()
            .ok_or_else(|| "GitHub did not say what it opened".into())
    }

    /// The number of the issue the viewer opened as `issue` since `at` (RFC 3339), if they did.
    fn opened_since(
        &mut self,
        repository: &str,
        issue: &NewIssue,
        at: &str,
    ) -> Result<Option<u64>, String> {
        let query = "query($id: ID!) { node(id: $id) { ... on Repository { \
             issues(first: 20, orderBy: {field: CREATED_AT, direction: DESC}) { \
             nodes { number title body createdAt viewerDidAuthor } } } } }";
        let data = self.graphql(query, json!({ "id": repository }))?;
        let opened = timeline::nodes(&data["node"]["issues"]).find(|node| {
            node["title"] == issue.title.as_str() && crate::outbox::is_ours(node, &issue.body, at)
        });
        Ok(opened.and_then(|node| node["number"].as_u64()))
    }

    /// Sets the title and description of the issue with node id `issue`: each that is given.
    pub fn update_issue(
        &mut self,
        issue: &str,
        title: Option<&str>,
        body: Option<&str>,
    ) -> Result<(), String> {
        let query = "mutation($issue: ID!, $title: String, $body: String) { \
             updateIssue(input: {id: $issue, title: $title, body: $body}) { clientMutationId } }";
        let mut variables = json!({ "issue": issue });
        for (name, value) in [("title", title), ("body", body)] {
            if let Some(value) = value {
                variables[name] = json!(value);
            }
        }
        self.graphql(query, variables).map(drop)
    }

    /// Closes the issue with node id `issue` for `reason`.
    pub fn close_issue(&mut self, issue: &str, reason: CloseReason) -> Result<(), String> {
        let query = "mutation($issue: ID!, $reason: IssueClosedStateReason!) { \
             closeIssue(input: {issueId: $issue, stateReason: $reason}) { clientMutationId } }";
        let reason = match reason {
            CloseReason::Completed => "COMPLETED",
            CloseReason::NotPlanned => "NOT_PLANNED",
        };
        self.graphql(query, json!({ "issue": issue, "reason": reason }))
            .map(drop)
    }

    /// Closes the issue with node id `issue` as saying the same as issue `number` of `repository`.
    pub fn close_as_duplicate(
        &mut self,
        issue: &str,
        repository: &Repository,
        number: u64,
    ) -> Result<(), String> {
        self.owns(repository)?;
        let query = "query($owner: String!, $name: String!, $number: Int!) { \
             repository(owner: $owner, name: $name) { issue(number: $number) { id } } }";
        let variables =
            json!({ "owner": repository.owner, "name": repository.name, "number": number });
        let data = self.graphql(query, variables)?;
        let of = (data["repository"]["issue"]["id"].as_str())
            .ok_or_else(|| format!("no issue {repository}#{number}"))?;
        if of == issue {
            return Err("an issue cannot be a duplicate of itself".into());
        }
        let query = "mutation($issue: ID!, $of: ID!) { closeIssue(input: {issueId: $issue, \
             stateReason: DUPLICATE, duplicateIssueId: $of}) { clientMutationId } }";
        self.graphql(query, json!({ "issue": issue, "of": of }))
            .map(drop)
    }

    /// Reopens the issue with node id `issue`.
    pub fn reopen_issue(&mut self, issue: &str) -> Result<(), String> {
        let query =
            "mutation($issue: ID!) { reopenIssue(input: {issueId: $issue}) { clientMutationId } }";
        self.graphql(query, json!({ "issue": issue })).map(drop)
    }

    /// The labels of `repository`, by name: all of them, a page at a time.
    pub fn repo_labels(&mut self, repository: &Repository) -> Result<Vec<Label>, String> {
        self.owns(repository)?;
        let query = "query($owner: String!, $name: String!, $after: String) { \
             repository(owner: $owner, name: $name) { \
             labels(first: 100, after: $after, orderBy: {field: NAME, direction: ASC}) { \
             pageInfo { hasNextPage endCursor } nodes { id name color } } } }";
        let mut labels = Vec::new();
        let mut after = Value::Null;
        loop {
            let data = self.graphql(
                query,
                json!({ "owner": repository.owner, "name": repository.name, "after": after }),
            )?;
            let page = &data["repository"]["labels"];
            let read = timeline::labels(&data["repository"]).into_iter();
            labels.extend(read.filter(|label| !label.id.is_empty()));
            if page["pageInfo"]["hasNextPage"].as_bool() != Some(true) {
                return Ok(labels);
            }
            after = page["pageInfo"]["endCursor"].clone();
        }
    }

    /// The users who can be assigned in `repository` whose login or name matches `typed`, the
    /// first 100 of them.
    pub fn assignable_users(
        &mut self,
        repository: &Repository,
        typed: &str,
    ) -> Result<Vec<Person>, String> {
        self.owns(repository)?;
        let query = "query($owner: String!, $name: String!, $query: String) { \
             repository(owner: $owner, name: $name) { \
             assignableUsers(first: 100, query: $query) { nodes { id login } } } }";
        let variables =
            json!({ "owner": repository.owner, "name": repository.name, "query": typed });
        let data = self.graphql(query, variables)?;
        Ok(timeline::people(&data["repository"]["assignableUsers"]))
    }

    /// Those GitHub suggests to review pull request `number` of `repository`: who changed or
    /// reviewed its code before, and bots as Copilot. Without a number, for one that is not opened
    /// yet, the bots suggested for the last ones. Each has as its id what
    /// [`Client::request_review`] takes.
    pub fn suggested_reviewers(
        &mut self,
        repository: &Repository,
        number: Option<u64>,
    ) -> Result<Vec<Person>, String> {
        self.owns(repository)?;
        let of = match number {
            Some(number) => format!("pullRequest(number: {number})"),
            None => "pullRequests(last: 5)".to_owned(),
        };
        let suggested = "suggestedReviewerActors(first: 10) { \
             nodes { reviewer { __typename login ... on User { id } } } }";
        let suggested = match number {
            Some(_) => suggested.to_owned(),
            None => format!("nodes {{ {suggested} }}"),
        };
        let query = format!(
            "query($owner: String!, $name: String!) {{ \
             repository(owner: $owner, name: $name) {{ {of} {{ {suggested} }} }} }}"
        );
        let variables = json!({ "owner": repository.owner, "name": repository.name });
        let data = self.graphql(&query, variables)?;
        let found = &data["repository"];
        Ok(match number {
            Some(_) => timeline::suggested(&found["pullRequest"]),
            None => {
                let mut bots: Vec<Person> = (timeline::nodes(&found["pullRequests"]))
                    .flat_map(timeline::suggested)
                    .filter(|person| person.id.ends_with("[bot]"))
                    .collect();
                bots.sort_by(|a, b| a.login.cmp(&b.login));
                bots.dedup();
                bots
            }
        })
    }

    /// Assigns the users with node ids `users` to the issue or pull request with node id `to`,
    /// or unassigns them.
    pub fn set_assignees(&mut self, to: &str, users: &[String], add: bool) -> Result<(), String> {
        let mutation = if add {
            "addAssigneesToAssignable"
        } else {
            "removeAssigneesFromAssignable"
        };
        let query = format!(
            "mutation($to: ID!, $users: [ID!]!) {{ \
             {mutation}(input: {{assignableId: $to, assigneeIds: $users}}) {{ clientMutationId }} }}"
        );
        self.graphql(&query, json!({ "to": to, "users": users }))
            .map(drop)
    }

    /// Adds the labels with node ids `labels` to the issue or pull request with node id `to`,
    /// or removes them.
    pub fn set_labels(&mut self, to: &str, labels: &[String], add: bool) -> Result<(), String> {
        let mutation = if add {
            "addLabelsToLabelable"
        } else {
            "removeLabelsFromLabelable"
        };
        let query = format!(
            "mutation($to: ID!, $labels: [ID!]!) {{ \
             {mutation}(input: {{labelableId: $to, labelIds: $labels}}) {{ clientMutationId }} }}"
        );
        self.graphql(&query, json!({ "to": to, "labels": labels }))
            .map(drop)
    }

    /// Issue `number` of `repository` with all its comments.
    pub fn issue(&mut self, repository: &Repository, number: u64) -> Result<Issue, String> {
        self.owns(repository)?;
        let query = "query($owner: String!, $name: String!, $number: Int!, $after: String, \
             $events: String, $moreComments: Boolean!, $moreEvents: Boolean!) { \
             viewer { id login } \
             repository(owner: $owner, name: $name) { viewerPermission issue(number: $number) { \
             id number title body url state stateReason createdAt viewerCanUpdate viewerDidAuthor \
             author { login ... on User { name } } \
             reactionGroups { content viewerHasReacted reactors { totalCount } } \
             labels(first: 100) { nodes { id name color } } assignees(first: 10) { nodes { id login } } \
             comments(first: 100, after: $after) @include(if: $moreComments) { \
               pageInfo { hasNextPage endCursor } nodes { \
               __typename id createdAt author { login ... on User { name } } body url \
               viewerCanUpdate viewerCanDelete isMinimized minimizedReason viewerCanMinimize \
               reactionGroups { content viewerHasReacted reactors { totalCount } } } } EVENTS } } }";
        let query = &query.replacen("EVENTS", &timeline::issue_events(), 1);
        // A page of the comments after one cursor, and of the events after the other: `None`
        // for one read whole.
        let variables = |after: Option<&Value>, events: Option<&Value>| {
            json!({ "owner": repository.owner, "name": repository.name, "number": number,
                    "after": after, "events": events,
                    "moreComments": after.is_some(), "moreEvents": events.is_some() })
        };
        let first = variables(Some(&Value::Null), Some(&Value::Null));
        let (data, _) = self.graphql_on(query, first)?;
        let node = &data["repository"]["issue"];
        if node.is_null() {
            return Err(format!("no issue {repository}#{number}"));
        }
        let names = |list: &Value, key: &str| -> Vec<String> {
            list["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|n| n[key].as_str().map(str::to_owned))
                .collect()
        };
        let labels = timeline::labels(node);
        let mut issue = Issue {
            id: node["id"].as_str().unwrap_or_default().to_owned(),
            number,
            title: node["title"].as_str().unwrap_or_default().to_owned(),
            body: node["body"].as_str().unwrap_or_default().to_owned(),
            url: node["url"].as_str().unwrap_or_default().to_owned(),
            state: node["state"]
                .as_str()
                .unwrap_or_default()
                .to_ascii_lowercase(),
            author: timeline::handle(&node["author"]),
            label_ids: labels.iter().map(|l| l.id.clone()).collect(),
            label_colors: labels.iter().map(|l| l.color.clone()).collect(),
            labels: labels.into_iter().map(|l| l.name).collect(),
            assignees: names(&node["assignees"], "login"),
            assignee_ids: names(&node["assignees"], "id"),
            state_reason: timeline::closed_as(&node["stateReason"])
                .filter(|_| node["state"] == "CLOSED"),
            can_edit: node["viewerCanUpdate"].as_bool() == Some(true),
            viewers: node["viewerDidAuthor"].as_bool() == Some(true),
            viewer: timeline::person(&data["viewer"]),
            permission: (data["repository"]["viewerPermission"].as_str())
                .unwrap_or_default()
                .to_lowercase(),
            created_at: node["createdAt"].as_str().unwrap_or_default().to_owned(),
            reactions: timeline::reactions(node),
            comments: Vec::new(),
            events: Vec::new(),
        };
        let mut page = node.clone();
        loop {
            issue.comments.extend(timeline::items(&page["comments"])?);
            issue
                .events
                .extend(timeline::items(&page["timelineItems"])?);
            let next = |list: &str| {
                let info = &page[list]["pageInfo"];
                (info["hasNextPage"] == true).then(|| info["endCursor"].clone())
            };
            let (comments, events) = (next("comments"), next("timelineItems"));
            if comments.is_none() && events.is_none() {
                break;
            }
            let next = variables(comments.as_ref(), events.as_ref());
            let (mut data, _) = self.graphql_on(query, next)?;
            page = data["repository"]["issue"].take();
        }
        Ok(issue)
    }

    /// When the pull request with node id `pull` last changed, its checks' state, and whether it
    /// can be merged. A small query, to tell whether to read the pull request again.
    pub fn pull_status(&mut self, pull: &str) -> Result<PullStatus, String> {
        let query = format!(
            "query($id: ID!) {{ node(id: $id) {{ ... on PullRequest {{ updatedAt {MERGE_FIELDS} \
             commits(last: 1) {{ nodes {{ commit {{ statusCheckRollup {{ state \
             contexts(first: 100) {{ pageInfo {{ hasNextPage }} nodes {{ {} }} }} }} }} }} }} }} }} }}",
            timeline::CHECK_FIELDS
        );
        let (data, _) = self.graphql_on(&query, json!({ "id": pull }))?;
        let node = &data["node"];
        Ok(PullStatus {
            updated_at: node["updatedAt"]
                .as_str()
                .ok_or("no pull request")?
                .to_owned(),
            checks_state: timeline::checks(node).0,
            merge_state: merge_state(node),
        })
    }

    /// Marks file `path` of the pull request with node id `pull` viewed, or not. GitHub marks it as
    /// it is in the head there is: when that is not `read`, the commit it was read at, and the file
    /// is another there, the mark is taken back and it is [`CHANGED_SINCE`].
    pub fn set_viewed(
        &mut self,
        pull: &str,
        path: &str,
        viewed: bool,
        read: Option<&str>,
    ) -> Result<(), String> {
        let data = self.mark_viewed(pull, path, viewed)?;
        let head = &data["markFileAsViewed"]["pullRequest"]["headRefOid"];
        match read.filter(|_| viewed) {
            Some(read) => self.still_as_read(pull, path, read, head.as_str()),
            None => Ok(()),
        }
    }

    /// Takes the viewed mark off the file at `path`, just marked, when `head`, where it was, is not
    /// `read` and has it otherwise. It is taken off too when that can not be told.
    fn still_as_read(
        &mut self,
        pull: &str,
        path: &str,
        read: &str,
        head: Option<&str>,
    ) -> Result<(), String> {
        if head.is_none_or(|head| head == read) || self.changed_since(pull, path, read) == Ok(false)
        {
            return Ok(());
        }
        self.mark_viewed(pull, path, false)?;
        Err(CHANGED_SINCE.into())
    }

    fn mark_viewed(&mut self, pull: &str, path: &str, viewed: bool) -> Result<Value, String> {
        let mutation = if viewed {
            "markFileAsViewed"
        } else {
            "unmarkFileAsViewed"
        };
        let query = format!(
            "mutation($pull: ID!, $path: String!) {{ \
             {mutation}(input: {{pullRequestId: $pull, path: $path}}) \
             {{ pullRequest {{ headRefOid }} }} }}"
        );
        self.graphql(&query, json!({ "pull": pull, "path": path }))
    }

    /// Whether the file at `path` is not as it was in commit `was` in the head of the pull request
    /// with node id `pull`, also when that commit is gone.
    pub fn changed_since(&mut self, pull: &str, path: &str, was: &str) -> Result<bool, String> {
        let query = "query($pull: ID!, $path: String!, $was: GitObjectID!) { node(id: $pull) { \
             ... on PullRequest { \
             commits(last: 1) { nodes { commit { oid file(path: $path) { oid } } } } \
             repository { was: object(oid: $was) { \
             ... on Commit { oid file(path: $path) { oid } } } } } } }";
        let variables = json!({ "pull": pull, "path": path, "was": was });
        let data = self.graphql(query, variables)?;
        let now = &data["node"]["commits"]["nodes"][0]["commit"];
        let was = &data["node"]["repository"]["was"];
        Ok(was["oid"].is_null() || now["oid"].is_null() || now["file"] != was["file"])
    }

    /// Marks the files `paths` of the pull request with node id `pull` viewed, many in one
    /// request: those marked, and why the others are not. As with [`Self::set_viewed`], one that is
    /// not as it was `read` is not.
    pub fn view_all(
        &mut self,
        pull: &str,
        paths: &[String],
        read: Option<&str>,
    ) -> (Vec<String>, Option<String>) {
        let field = "markFileAsViewed(input: {pullRequestId: $pull, path: $of}) \
             { pullRequest { headRefOid } }";
        let shared = json!({ "pull": pull });
        let (mut done, mut refused, answer) = self.each(field, "String!", shared, paths);
        let head = (answer.as_object().into_iter().flatten())
            .find_map(|(_, of)| of["pullRequest"]["headRefOid"].as_str());
        if let Some(read) = read.filter(|_| head.is_some()) {
            done.retain(|path| {
                let still = self.still_as_read(pull, path, read, head);
                still.map_err(|why| refused.get_or_insert(why)).is_ok()
            });
        }
        (done, refused)
    }

    /// Resolves the review threads with node ids `threads`, many in one request: those resolved,
    /// and why the others are not.
    pub fn resolve_all(&mut self, threads: &[String]) -> (Vec<String>, Option<String>) {
        let field = "resolveReviewThread(input: {threadId: $of}) { clientMutationId }";
        let (done, refused, _) = self.each(field, "ID!", json!({}), threads);
        (done, refused)
    }

    /// Runs the mutation `field` for each of `items`, its variable `$of` of type `kind`, with the
    /// ids `shared` by all: the items it was done for, an error when it was not for all, and what
    /// was answered last. An item refused does not keep the others from being done; a request that failed does.
    fn each(
        &mut self,
        field: &str,
        kind: &str,
        shared: Value,
        items: &[String],
    ) -> (Vec<String>, Option<String>, Value) {
        let (mut done, mut refused, mut answer) = (Vec::new(), None, Value::Null);
        for items in items.chunks(MUTATIONS) {
            let mut variables = shared.clone();
            let ids: Vec<String> = (shared.as_object().into_iter().flatten())
                .map(|(name, _)| format!("${name}: ID!"))
                .collect();
            let (mut declared, mut fields) = (ids, String::new());
            for (i, item) in items.iter().enumerate() {
                declared.push(format!("$of{i}: {kind}"));
                let field = field.replace("$of", &format!("$of{i}"));
                fields.push_str(&format!(" of{i}: {field}"));
                variables[format!("of{i}")] = json!(item);
            }
            let query = format!("mutation({}) {{{fields} }}", declared.join(", "));
            let sent = (self.transport)(json!({ "query": query, "variables": variables }));
            let response = match sent {
                Ok(response) => response,
                Err(error) => return (done, Some(error), answer),
            };
            let errors = response["errors"].as_array().map_or(&[][..], Vec::as_slice);
            let of = |e: &Value| e["path"][0].as_str().map(str::to_owned);
            let why =
                |e: &Value| explained(e["message"].as_str().unwrap_or("unknown error"), &self.host);
            if let Some(error) = errors.iter().find(|e| of(e).is_none()) {
                return (done, Some(why(error)), answer);
            }
            refused = refused.or_else(|| errors.first().map(why));
            let failed: Vec<String> = errors.iter().filter_map(of).collect();
            if response["data"].is_object() {
                answer = response["data"].clone();
            }
            let kept = (items.iter().enumerate())
                .filter(|(i, _)| !failed.contains(&format!("of{i}")))
                .map(|(_, item)| item.clone());
            done.extend(kept);
        }
        (done, refused, answer)
    }

    /// Replies `body` to the review thread with node id `thread`, returning the comment: in
    /// the pending review with node id `review`, or posted at once when `None`.
    pub fn reply(
        &mut self,
        thread: &str,
        body: &str,
        review: Option<&str>,
    ) -> Result<ReviewComment, String> {
        let query = format!(
            "mutation($thread: ID!, $body: String!, $review: ID) {{ \
             addPullRequestReviewThreadReply(input: {{pullRequestReviewThreadId: $thread, \
             body: $body, pullRequestReviewId: $review}}) \
             {{ comment {{ {COMMENT_FIELDS} }} }} }}"
        );
        let variables = json!({ "thread": thread, "body": body, "review": review });
        let data = self.graphql(&query, variables)?;
        review_comment(&data["addPullRequestReviewThreadReply"]["comment"])
    }

    /// The node id of the viewer's pending review of the pull request with node id `pull`.
    pub fn pending_review(&mut self, pull: &str) -> Result<Option<String>, String> {
        let query = "query($pull: ID!) { node(id: $pull) { ... on PullRequest { \
             reviews(states: [PENDING], first: 1) { nodes { id } } } } }";
        let data = self.graphql(query, json!({ "pull": pull }))?;
        let review = &data["node"]["reviews"]["nodes"][0]["id"];
        Ok(review.as_str().map(str::to_owned))
    }

    /// Starts a pending review of the pull request with node id `pull` as of `commit`, the head
    /// that was read (its latest when `None`), returning its node id.
    pub fn start_review(&mut self, pull: &str, commit: Option<&str>) -> Result<String, String> {
        let query = "mutation($pull: ID!, $commit: GitObjectID) { \
             addPullRequestReview(input: {pullRequestId: $pull, commitOID: $commit}) { \
             pullRequestReview { id } } }";
        let mut variables = json!({ "pull": pull });
        if let Some(commit) = commit {
            variables["commit"] = commit.into();
        }
        let data = self.graphql(query, variables)?;
        text(&data["addPullRequestReview"]["pullRequestReview"], "id")
    }

    /// Starts review thread `new` in the pending review with node id `review`. GitHub takes one
    /// only on lines near those changed ([`FAR_FROM_CHANGES`]).
    pub fn add_thread(&mut self, review: &str, new: &NewThread) -> Result<ReviewThread, String> {
        if new.line.is_none() {
            let query = format!(
                "mutation($review: ID!, $path: String!, $body: String!) {{ \
                 addPullRequestReviewThread(input: {{pullRequestReviewId: $review, path: $path, \
                 body: $body, subjectType: FILE}}) {{ thread {{ {} }} }} }}",
                thread_fields()
            );
            let variables = json!({ "review": review, "path": new.path, "body": new.body });
            let data = self.graphql(&query, variables)?;
            return match &data["addPullRequestReviewThread"]["thread"] {
                Value::Null => Err("the pull request does not change the file".into()),
                thread => review_thread(thread),
            };
        }
        let query = format!(
            "mutation($review: ID!, $path: String!, $body: String!, $line: Int!, $side: DiffSide!, \
             $startLine: Int, $startSide: DiffSide) {{ \
             addPullRequestReviewThread(input: {{pullRequestReviewId: $review, path: $path, \
             body: $body, line: $line, side: $side, startLine: $startLine, startSide: $startSide, \
             subjectType: LINE}}) {{ thread {{ {} }} }} }}",
            thread_fields()
        );
        let variables = json!({
            "review": review,
            "path": new.path,
            "body": new.body,
            "line": new.line,
            "side": side(new.side),
            "startLine": new.start_line,
            "startSide": new.start_line.map(|_| side(new.start_side.unwrap_or(new.side))),
        });
        let data = self.graphql(&query, variables)?;
        // Refused with no error.
        match &data["addPullRequestReviewThread"]["thread"] {
            Value::Null => Err(FAR_FROM_CHANGES.into()),
            thread => review_thread(thread),
        }
    }

    /// Submits the pending review with node id `review` as `event`, with summary `body`.
    pub fn submit_review(
        &mut self,
        review: &str,
        event: ReviewEvent,
        body: &str,
    ) -> Result<(), String> {
        let query = "mutation($review: ID!, $event: PullRequestReviewEvent!, $body: String) { \
             submitPullRequestReview(input: {pullRequestReviewId: $review, event: $event, \
             body: $body}) { pullRequestReview { id } } }";
        let variables = json!({ "review": review, "event": event.graphql(), "body": body });
        self.graphql(query, variables).map(drop)
    }

    /// Posts thread `new` on the pull request with node id `pull` at once, as a review of just
    /// it as of `commit` ([`Self::start_review`]), returning the thread. The viewer must have no
    /// pending review (GitHub allows one); a review started here and not submitted is deleted. An
    /// error after it was started is never [`unreached`]: some of it was sent.
    pub fn comment(
        &mut self,
        pull: &str,
        commit: Option<&str>,
        new: &NewThread,
    ) -> Result<ReviewThread, String> {
        let review = self.start_review(pull, commit)?;
        let posted = self.add_thread(&review, new).and_then(|thread| {
            self.submit_review(&review, ReviewEvent::Comment, "")
                .map(|()| thread)
        });
        let mut thread = match posted {
            Ok(thread) => thread,
            Err(error) => {
                let _ = self.discard_review(&review);
                return Err(match unreached(&error) {
                    true => format!("{LOST_MEANWHILE}: {error}"),
                    false => error,
                });
            }
        };
        for comment in &mut thread.comments {
            comment.pending = false;
        }
        Ok(thread)
    }

    /// Posts top-level comment `body` on the pull request or issue with node id `pull`,
    /// returning it as a timeline item.
    pub fn add_comment(&mut self, pull: &str, body: &str) -> Result<TimelineItem, String> {
        let query = "mutation($pull: ID!, $body: String!) { \
             addComment(input: {subjectId: $pull, body: $body}) { commentEdge { node { \
             __typename id createdAt author { login ... on User { name } } body url \
             viewerCanUpdate viewerCanDelete isMinimized minimizedReason viewerCanMinimize \
             reactionGroups { content viewerHasReacted reactors { totalCount } } } } } }";
        let data = self.graphql(query, json!({ "pull": pull, "body": body }))?;
        let node = &data["addComment"]["commentEdge"]["node"];
        timeline::item(node)?.ok_or_else(|| "GitHub sent no comment".to_owned())
    }

    /// Deletes the pending review with node id `review` and its comments.
    pub fn discard_review(&mut self, review: &str) -> Result<(), String> {
        let query = "mutation($review: ID!) { \
             deletePullRequestReview(input: {pullRequestReviewId: $review}) { clientMutationId } }";
        self.graphql(query, json!({ "review": review })).map(drop)
    }

    /// Resolves the review thread with node id `thread`, or unresolves it.
    pub fn set_resolved(&mut self, thread: &str, resolved: bool) -> Result<(), String> {
        let mutation = if resolved {
            "resolveReviewThread"
        } else {
            "unresolveReviewThread"
        };
        let query = format!(
            "mutation($thread: ID!) {{ \
             {mutation}(input: {{threadId: $thread}}) {{ thread {{ isResolved }} }} }}"
        );
        self.graphql(&query, json!({ "thread": thread })).map(drop)
    }

    /// Replaces the body of the comment with node id `id` with `body`.
    pub fn edit_comment(&mut self, kind: CommentKind, id: &str, body: &str) -> Result<(), String> {
        let query = match kind {
            CommentKind::Review => {
                "mutation($id: ID!, $body: String!) { updatePullRequestReviewComment(input: \
                 {pullRequestReviewCommentId: $id, body: $body}) { clientMutationId } }"
            }
            CommentKind::Issue => {
                "mutation($id: ID!, $body: String!) { \
                 updateIssueComment(input: {id: $id, body: $body}) { clientMutationId } }"
            }
            CommentKind::Summary => {
                "mutation($id: ID!, $body: String!) { updatePullRequestReview(input: \
                 {pullRequestReviewId: $id, body: $body}) { clientMutationId } }"
            }
        };
        self.graphql(query, json!({ "id": id, "body": body }))
            .map(drop)
    }

    /// Deletes the comment with node id `id`.
    pub fn delete_comment(&mut self, kind: CommentKind, id: &str) -> Result<(), String> {
        let mutation = match kind {
            CommentKind::Review => "deletePullRequestReviewComment",
            CommentKind::Issue => "deleteIssueComment",
            CommentKind::Summary => return Err("a submitted review cannot be deleted".into()),
        };
        let query = format!(
            "mutation($id: ID!) {{ {mutation}(input: {{id: $id}}) {{ clientMutationId }} }}"
        );
        self.graphql(&query, json!({ "id": id })).map(drop)
    }

    /// Adds the viewer's reaction `content` (one of [`REACTIONS`]' names) to the comment with
    /// node id `subject`, or removes it.
    pub fn react(&mut self, subject: &str, content: &str, add: bool) -> Result<(), String> {
        if !REACTIONS.iter().any(|(name, _)| *name == content) {
            return Err(format!("no reaction {content}"));
        }
        let mutation = if add { "addReaction" } else { "removeReaction" };
        let query = format!(
            "mutation($subject: ID!, $content: ReactionContent!) {{ \
             {mutation}(input: {{subjectId: $subject, content: $content}}) {{ clientMutationId }} }}"
        );
        let variables = json!({ "subject": subject, "content": content.to_uppercase() });
        self.graphql(&query, variables).map(drop)
    }

    /// Who left the reaction `content` (one of [`REACTIONS`]' names) on the comment with node id
    /// `subject`, in words: `ann, you, and 9 more`. Asked for one comment at a time, as with every
    /// comment of a pull request it costs much of what GitHub allows an hour.
    pub fn who_reacted(&mut self, subject: &str, content: &str) -> Result<String, String> {
        // GitHub names 11 at most, however many are asked for.
        let query = "query($subject: ID!) { viewer { login } node(id: $subject) { ... on Reactable { \
             reactionGroups { content reactors(first: 30) { totalCount \
             nodes { ... on Actor { login } } } } } } }";
        let data = self.graphql(query, json!({ "subject": subject }))?;
        let groups = data["node"]["reactionGroups"].as_array();
        let groups = groups.ok_or("GitHub does not have that comment any more")?;
        let content = content.to_uppercase();
        let group = groups.iter().find(|g| g["content"] == content.as_str());
        let reactors = group.map_or(&Value::Null, |g| &g["reactors"]);
        Ok(timeline::reactors(
            reactors,
            data["viewer"]["login"].as_str(),
        ))
    }

    /// Merges the pull request with node id `pull` by `method`, when its head is still `head`,
    /// the commit titled and worded as `message` (title, then body) when given, else as
    /// GitHub would.
    pub fn merge(
        &mut self,
        pull: &str,
        method: MergeMethod,
        head: &str,
        message: Option<(&str, &str)>,
    ) -> Result<(), String> {
        let query = "mutation($pull: ID!, $method: PullRequestMergeMethod!, $head: GitObjectID, \
             $headline: String, $body: String) { mergePullRequest(input: {pullRequestId: $pull, \
             mergeMethod: $method, expectedHeadOid: $head, commitHeadline: $headline, \
             commitBody: $body}) { clientMutationId } }";
        let mut variables = json!({ "pull": pull, "method": method.graphql(), "head": head });
        if let Some((headline, body)) = message {
            variables["headline"] = json!(headline);
            variables["body"] = json!(body);
        }
        self.graphql(query, variables).map(drop)
    }

    /// Has GitHub merge the pull request with node id `pull` by `method` once its
    /// requirements are met, when its head is still `head`; `message` as [`Client::merge`].
    pub fn enable_auto_merge(
        &mut self,
        pull: &str,
        method: MergeMethod,
        head: &str,
        message: Option<(&str, &str)>,
    ) -> Result<(), String> {
        let query = "mutation($pull: ID!, $method: PullRequestMergeMethod!, $head: GitObjectID, \
             $headline: String, $body: String) { enablePullRequestAutoMerge(input: \
             {pullRequestId: $pull, mergeMethod: $method, expectedHeadOid: $head, \
             commitHeadline: $headline, commitBody: $body}) { clientMutationId } }";
        let mut variables = json!({ "pull": pull, "method": method.graphql(), "head": head });
        if let Some((headline, body)) = message {
            variables["headline"] = json!(headline);
            variables["body"] = json!(body);
        }
        self.graphql(query, variables).map(drop)
    }

    /// Turns the pull request's auto-merge off.
    pub fn disable_auto_merge(&mut self, pull: &str) -> Result<(), String> {
        let query = "mutation($pull: ID!) { \
             disablePullRequestAutoMerge(input: {pullRequestId: $pull}) { clientMutationId } }";
        self.graphql(query, json!({ "pull": pull })).map(drop)
    }

    /// Makes the pull request a draft again.
    pub fn convert_to_draft(&mut self, pull: &str) -> Result<(), String> {
        let query = "mutation($pull: ID!) { \
             convertPullRequestToDraft(input: {pullRequestId: $pull}) { clientMutationId } }";
        self.graphql(query, json!({ "pull": pull })).map(drop)
    }

    /// Changes the pull request's title, description, and base branch: those given.
    pub fn update_pull(
        &mut self,
        pull: &str,
        title: Option<&str>,
        body: Option<&str>,
        base: Option<&str>,
    ) -> Result<(), String> {
        let query = "mutation($pull: ID!, $title: String, $body: String, $base: String) { \
             updatePullRequest(input: {pullRequestId: $pull, title: $title, body: $body, \
             baseRefName: $base}) { clientMutationId } }";
        let mut variables = json!({ "pull": pull });
        for (name, value) in [("title", title), ("body", body), ("base", base)] {
            if let Some(value) = value {
                variables[name] = json!(value);
            }
        }
        self.graphql(query, variables).map(drop)
    }

    /// The login of who is signed in.
    pub fn viewer(&mut self) -> Result<String, String> {
        let data = self.graphql("query { viewer { login } }", json!({}))?;
        let login = data["viewer"]["login"].as_str();
        Ok(login
            .ok_or("GitHub did not say who is signed in")?
            .to_owned())
    }

    /// Deletes the branch with node id `branch` from GitHub.
    pub fn delete_ref(&mut self, branch: &str) -> Result<(), String> {
        let query = "mutation($branch: ID!) { \
             deleteRef(input: {refId: $branch}) { clientMutationId } }";
        self.graphql(query, json!({ "branch": branch })).map(drop)
    }

    /// What a change of the pull request with node id `pull` of `repository` shows now: asked for
    /// after GitHub's answer to the change was lost.
    pub fn pull_look(&mut self, repository: &Repository, pull: &str) -> Result<PullLook, String> {
        let query = "query($id: ID!) { node(id: $id) { ... on PullRequest { state isDraft \
             viewerCanDeleteHeadRef headRef { id } headRepository { nameWithOwner } } } }";
        let data = self.graphql(query, json!({ "id": pull }))?;
        let node = &data["node"];
        let state = match node["state"].as_str() {
            Some("OPEN") => PullState::Open,
            Some("CLOSED") => PullState::Closed,
            Some("MERGED") => PullState::Merged,
            other => return Err(format!("unknown pull request state {other:?}")),
        };
        Ok(PullLook {
            state,
            draft: node["isDraft"].as_bool().unwrap_or(false),
            head_ref_id: deletable_head(repository, node),
            head_ref_gone: node["headRef"].is_null(),
        })
    }

    /// Brings the head branch of the pull request with node id `pull` up to date with its base
    /// by `method`, when its head is still `head`.
    pub fn update_branch(
        &mut self,
        pull: &str,
        head: &str,
        method: UpdateMethod,
    ) -> Result<(), String> {
        let query = "mutation($pull: ID!, $head: GitObjectID, \
             $method: PullRequestBranchUpdateMethod) { \
             updatePullRequestBranch(input: {pullRequestId: $pull, expectedHeadOid: $head, \
             updateMethod: $method}) { clientMutationId } }";
        let method = match method {
            UpdateMethod::Merge => "MERGE",
            UpdateMethod::Rebase => "REBASE",
        };
        let variables = json!({ "pull": pull, "head": head, "method": method });
        self.graphql(query, variables).map(drop)
    }

    /// Closes the pull request with node id `pull`, or reopens it.
    pub fn set_open(&mut self, pull: &str, open: bool) -> Result<(), String> {
        let mutation = if open {
            "reopenPullRequest"
        } else {
            "closePullRequest"
        };
        let query = format!(
            "mutation($pull: ID!) {{ \
             {mutation}(input: {{pullRequestId: $pull}}) {{ clientMutationId }} }}"
        );
        self.graphql(&query, json!({ "pull": pull })).map(drop)
    }

    /// Marks the draft pull request with node id `pull` ready for review.
    pub fn ready_for_review(&mut self, pull: &str) -> Result<(), String> {
        let query = "mutation($pull: ID!) { \
             markPullRequestReadyForReview(input: {pullRequestId: $pull}) { clientMutationId } }";
        self.graphql(query, json!({ "pull": pull })).map(drop)
    }

    /// Requests the review of `user` on the pull request with node id `pull`, again when they
    /// reviewed it, keeping the other requests. `user` is a user's node id, a bot's login with
    /// `[bot]`, or a team's `ORG/SLUG` ([`Reviewer::user_id`]).
    pub fn request_review(&mut self, pull: &str, user: &str) -> Result<(), String> {
        let (of, by, mutation) = match (user.contains('/'), user.ends_with("[bot]")) {
            (true, _) => ("String", "teamSlugs", "requestReviewsByLogin"),
            (_, true) => ("String", "botLogins", "requestReviewsByLogin"),
            _ => ("ID", "userIds", "requestReviews"),
        };
        let query = format!(
            "mutation($pull: ID!, $user: {of}!) {{ {mutation}(input: \
             {{pullRequestId: $pull, {by}: [$user], union: true}}) {{ clientMutationId }} }}"
        );
        self.graphql(&query, json!({ "pull": pull, "user": user }))
            .map(drop)
    }

    /// Takes back the request for a review of pull request `number` of `repository` by `login`: a
    /// user's login, a bot's with `[bot]`, or a team's `ORG/SLUG`.
    pub fn unrequest_review(
        &mut self,
        repository: &Repository,
        number: u64,
        login: &str,
    ) -> Result<(), String> {
        let (owner, name) = (&repository.owner, &repository.name);
        let path = format!("/repos/{owner}/{name}/pulls/{number}/requested_reviewers");
        // GitHub wants a list of users with one of teams.
        let body = match login.split_once('/') {
            Some((_, team)) => json!({ "reviewers": [], "team_reviewers": [team] }),
            None => json!({ "reviewers": [login] }),
        };
        self.rest(RestMethod::DeleteOf(body), &path).map(drop)
    }
}

/// `bytes` in standard base64, padded.
fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | (u32::from(b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(DIGITS[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A part of a comment's body: its text, or the lines of a `suggestion` block, each ending in
/// a line break.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyPart {
    Text(String),
    Suggestion(String),
}

/// The backticks `line` starts with, after any indent, and what follows them.
fn fence(line: &str) -> (usize, &str) {
    let line = line.trim_start();
    let rest = line.trim_start_matches('`');
    (line.len() - rest.len(), rest)
}

/// Comment `body` in order, split at its `suggestion` blocks. A block's fence is three backticks
/// or more, and one at least as long closes it; a block left open is text, as is one inside
/// another code block.
pub fn body_parts(body: &str) -> Vec<BodyPart> {
    let mut parts = Vec::new();
    let mut text = String::new();
    // The length of the fence of the code block the lines are in, when it is not a suggestion.
    let mut code = 0;
    let mut lines = body.split_inclusive('\n');
    while let Some(line) = lines.next() {
        let (ticks, rest) = fence(line);
        if code > 0 {
            if ticks >= code && rest.trim().is_empty() {
                code = 0;
            }
        } else if ticks >= 3 && rest.trim_end() == "suggestion" {
            let mut after = lines.clone();
            if let Some(suggested) = block(&mut after, ticks) {
                if !text.is_empty() {
                    parts.push(BodyPart::Text(std::mem::take(&mut text)));
                }
                parts.push(BodyPart::Suggestion(suggested));
                lines = after;
                continue;
            }
        } else if ticks >= 3 && !rest.contains('`') {
            code = ticks;
        }
        text.push_str(line);
    }
    if !text.is_empty() {
        parts.push(BodyPart::Text(text));
    }
    parts
}

/// The lines up to the fence closing one of `ticks` backticks, when `lines` has it.
fn block<'a>(lines: &mut impl Iterator<Item = &'a str>, ticks: usize) -> Option<String> {
    let mut inside = String::new();
    for line in lines {
        let (closing, rest) = fence(line);
        if closing >= ticks && rest.trim().is_empty() {
            return Some(inside);
        }
        // Comments written on GitHub's site end their lines in CRLF.
        inside.push_str(line.trim_end_matches(['\r', '\n']));
        inside.push('\n');
    }
    None
}

/// The lines of the first `suggestion` block in comment `body`, each ending in a line break.
pub fn suggestion(body: &str) -> Option<String> {
    body_parts(body).into_iter().find_map(|part| match part {
        BodyPart::Suggestion(lines) => Some(lines),
        BodyPart::Text(_) => None,
    })
}

/// How many `suggestion` blocks comment `body` has; [`suggestion`] gives the first.
pub fn suggestions_in(body: &str) -> usize {
    let parts = body_parts(body).into_iter();
    parts
        .filter(|p| matches!(p, BodyPart::Suggestion(_)))
        .count()
}

/// A `suggestion` block replacing lines with `text`, fenced by more backticks than any run in
/// it.
pub fn suggestion_block(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat((longest + 1).max(3));
    let end = match text.is_empty() || text.ends_with('\n') {
        true => "",
        false => "\n",
    };
    format!("{fence}suggestion\n{text}{end}{fence}\n")
}

/// `text` with lines `start` to `end` (1-based, inclusive) replaced by `replacement` (lines
/// each ending in a line break, as [`suggestion`] gives).
pub fn apply_suggestion(
    text: &str,
    start: u64,
    end: u64,
    replacement: &str,
) -> Result<String, String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let (start, end) = (start as usize, end as usize);
    if start == 0 || end < start || end > lines.len() {
        return Err(format!("lines {start}-{end} are not in the file"));
    }
    let mut out: String = lines[..start - 1].concat();
    // The lines keep their line ending, or the file's when the last line alone has none.
    let crlf = (lines[start - 1..end].iter().chain(&lines))
        .find(|line| line.ends_with('\n'))
        .is_some_and(|line| line.ends_with("\r\n"));
    let mut replacement = match crlf {
        true => replacement.replace("\r\n", "\n").replace('\n', "\r\n"),
        false => replacement.to_owned(),
    };
    if end == lines.len() && !lines[end - 1].ends_with('\n') {
        // Keep a file without a last line break without one.
        let kept = replacement.strip_suffix('\n').unwrap_or(&replacement);
        replacement = kept.strip_suffix('\r').unwrap_or(kept).to_owned();
    }
    out.push_str(&replacement);
    out.push_str(&lines[end..].concat());
    Ok(out)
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
        id: text(node, "id")?,
        repository: repository.clone(),
        number: count(node, "number")?,
        title: text(node, "title")?,
        body: text(node, "body").unwrap_or_default(),
        url: text(node, "url")?,
        state,
        draft: node["isDraft"].as_bool().unwrap_or(false),
        author: timeline::handle(&node["author"]),
        base_ref: text(node, "baseRefName")?,
        head_ref: text(node, "headRefName")?,
        base_oid: text(node, "baseRefOid")?,
        head_oid: text(node, "headRefOid")?,
        head_repository: node["headRepository"]["nameWithOwner"]
            .as_str()
            .map(str::to_owned),
        additions: count(node, "additions")?,
        deletions: count(node, "deletions")?,
        files: Vec::new(),
        threads: Vec::new(),
        pending_review: None,
        reviewed_oid: None,
        viewer_is_author: node["viewerDidAuthor"].as_bool() == Some(true),
        labels: timeline::labels(node),
        reviewers: timeline::reviewers(node),
        checks_state: None,
        checks: Vec::new(),
        checks_unread: false,
        timeline: Vec::new(),
        updated_at: node["updatedAt"].as_str().map(str::to_owned),
        merge_state: merge_state(node),
        merge_methods: Vec::new(),
        can_update_branch: node["viewerCanUpdateBranch"].as_bool() == Some(true),
        merge_message: merge_message(node, "mergeTitle", "mergeBody"),
        squash_message: merge_message(node, "squashTitle", "squashBody"),
        head_ref_id: deletable_head(repository, node),
        auto_merge: auto_merge(&node["autoMergeRequest"]),
        can_enable_auto_merge: node["viewerCanEnableAutoMerge"].as_bool() == Some(true),
        can_disable_auto_merge: node["viewerCanDisableAutoMerge"].as_bool() == Some(true),
        can_edit: node["viewerCanUpdate"].as_bool() == Some(true),
        assignees: timeline::people(&node["assignees"]),
        rules: rules::rules(node),
        permission: String::new(),
        viewer: None,
        commits: node["commits"]["totalCount"].as_u64().unwrap_or(0),
        can_push: None,
    })
}

fn auto_merge(node: &Value) -> Option<AutoMerge> {
    let method = node["mergeMethod"].as_str()?;
    Some(AutoMerge {
        method: [MergeMethod::Merge, MergeMethod::Squash, MergeMethod::Rebase]
            .into_iter()
            .find(|of| of.graphql() == method)?,
        by: node["enabledBy"]["login"].as_str().map(str::to_owned),
    })
}

fn merge_message(node: &Value, headline: &str, body: &str) -> Option<MergeMessage> {
    Some(MergeMessage {
        headline: node[headline].as_str()?.to_owned(),
        body: node[body].as_str()?.to_owned(),
    })
}

/// Whether the viewer, with `permission` in the pull request's repository, may push to its branch:
/// they may write to the repository it is in, or its author lets those who may write to this one.
fn can_push(node: &Value, permission: &str) -> Option<bool> {
    let there = node["headRepository"]["viewerPermission"].as_str()?;
    let shared = node["maintainerCanModify"].as_bool() == Some(true);
    Some(writes(&there.to_lowercase()) || shared && writes(permission))
}

/// The head branch's node id, when the viewer can delete it and it is in `repository`.
fn deletable_head(repository: &Repository, node: &Value) -> Option<String> {
    let ours = repository.full_name();
    let head = node["headRepository"]["nameWithOwner"].as_str()?;
    (node["viewerCanDeleteHeadRef"].as_bool() == Some(true) && head.eq_ignore_ascii_case(&ours))
        .then(|| node["headRef"]["id"].as_str().map(str::to_owned))
        .flatten()
}

fn review_thread(node: &Value) -> Result<ReviewThread, String> {
    let side_of = |value: &Value| match value.as_str() {
        Some("LEFT") => Ok(Side::Left),
        Some("RIGHT") => Ok(Side::Right),
        other => Err(format!("unknown diff side {other:?}")),
    };
    let side = side_of(&node["diffSide"])?;
    let start_side = match &node["startDiffSide"] {
        Value::Null => None,
        start => Some(side_of(start)?).filter(|&start| start != side),
    };
    let comments = node["comments"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(review_comment)
        .collect::<Result<Vec<_>, String>>()?;
    let file = node["subjectType"] == "FILE";
    Ok(ReviewThread {
        id: text(node, "id")?,
        path: text(node, "path")?,
        side,
        line: node["line"].as_u64(),
        start_line: node["startLine"].as_u64(),
        start_side,
        original_line: node["originalLine"].as_u64(),
        resolved: node["isResolved"].as_bool().unwrap_or(false),
        outdated: !file && node["isOutdated"].as_bool().unwrap_or(false),
        file,
        comments,
    })
}

fn review_comment(node: &Value) -> Result<ReviewComment, String> {
    Ok(ReviewComment {
        id: text(node, "id")?,
        author: timeline::handle(&node["author"]),
        body: text(node, "body").unwrap_or_default(),
        created_at: text(node, "createdAt")?,
        url: text(node, "url")?,
        pending: node["state"] == "PENDING",
        can_edit: node["viewerCanUpdate"].as_bool().unwrap_or(false),
        can_delete: node["viewerCanDelete"].as_bool().unwrap_or(false),
        hiding: about::hiding(node),
        reactions: timeline::reactions(node),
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

    #[test]
    fn threads_from_removed_to_added_lines_keep_their_start_side() {
        let node = |start: Value| {
            json!({"id": "T_1", "path": "a.rs", "diffSide": "RIGHT", "line": 4,
                "startLine": 2, "startDiffSide": start, "originalLine": 4,
                "isResolved": false, "isOutdated": false, "comments": {"nodes": []}})
        };
        let thread = review_thread(&node(json!("LEFT"))).unwrap();
        assert_eq!(
            (thread.start_side, thread.start_on_side()),
            (Some(Side::Left), None)
        );
        let thread = review_thread(&node(json!("RIGHT"))).unwrap();
        assert_eq!((thread.start_side, thread.start_on_side()), (None, Some(2)));
        let thread = review_thread(&node(Value::Null)).unwrap();
        assert_eq!(thread.start_side, None);
        assert!(review_thread(&node(json!("UP"))).is_err());
    }
    use std::process::Command as Std;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_viewer_answer_names_the_login_or_says_why_not() {
        let answer = json!({"data": {"viewer": {"login": "octocat"}}});
        assert_eq!(confirmed(Ok(answer)), Ok("octocat".to_owned()));
        let limited = json!({"errors": [{"message": "rate limited"}]});
        assert_eq!(
            confirmed(Ok(limited)),
            Err(Unconfirmed::Unasked("rate limited".into()))
        );
        let why = |refused| Refused {
            message: "no".into(),
            unauthorized: false,
            refused,
        };
        assert_eq!(
            confirmed(Err(why(true))),
            Err(Unconfirmed::Refused("no".into()))
        );
        assert_eq!(
            confirmed(Err(why(false))),
            Err(Unconfirmed::Unasked("no".into()))
        );
    }

    #[test]
    fn tokens_come_from_the_chosen_source() {
        let github = |token, env: &str| crate::settings::GitHub {
            token,
            token_env: env.into(),
            ..Default::default()
        };
        let some = |t: &str| Some(t.to_owned());
        let find = |github: &crate::settings::GitHub,
                    gh: Option<String>,
                    var: Option<(&str, &str)>,
                    keychain: Result<Option<String>, String>| {
            find_token(
                github,
                GITHUB,
                |_| gh,
                |name| var.filter(|(n, _)| *n == name).map(|(_, v)| v.to_owned()),
                |_| keychain.map_err(Unkept::Unread),
            )
        };
        let all = |g: crate::settings::GitHub| {
            find(&g, some("gh\n"), Some(("PAT", "env")), Ok(some("kc")))
        };

        let auto = github(TokenSource::Auto, "PAT");
        assert_eq!(
            all(auto.clone()),
            Ok(("kc".into(), TokenSource::Keychain)),
            "the keychain comes first"
        );
        assert_eq!(
            find(&auto, some("gh\n"), Some(("PAT", "env")), Ok(None)),
            Ok(("gh".into(), TokenSource::Gh))
        );
        assert_eq!(
            find(&auto, some(" "), Some(("PAT", "env")), Ok(some(" "))),
            Ok(("env".into(), TokenSource::Env)),
            "a blank token is none"
        );
        assert_eq!(
            find(&auto, some("gh"), None, Err("locked".into())),
            Ok(("gh".into(), TokenSource::Gh)),
            "an unreadable keychain is none"
        );
        assert_eq!(
            find(&auto, None, Some(("OTHER", "env")), Err("locked".into())),
            Err(
                "no GitHub token: run `detente auth login` or `gh auth login`, set PAT, or run \
                 `detente auth set-token`"
                    .into()
            ),
            "only the named variable counts, and an unreadable keychain is none"
        );

        // A sign in kept there that ended is said, not passed over for `gh`'s token, which
        // may be another account's.
        let ended = find_token(
            &auto,
            GITHUB,
            |_| panic!("gh was asked"),
            |_| panic!("the environment was read"),
            |_| Err(Unkept::Ended("the GitHub sign in expired".into())),
        );
        assert_eq!(ended, Err("the GitHub sign in expired".into()));

        assert_eq!(
            all(github(TokenSource::Env, "PAT")),
            Ok(("env".into(), TokenSource::Env))
        );
        assert_eq!(
            find(&github(TokenSource::Env, "PAT"), some("gh"), None, Ok(None)),
            Err("no GitHub token in PAT".into())
        );
        assert_eq!(
            all(github(TokenSource::Keychain, "PAT")),
            Ok(("kc".into(), TokenSource::Keychain))
        );
        assert_eq!(
            find(
                &github(TokenSource::Keychain, "PAT"),
                some("gh"),
                None,
                Ok(None)
            ),
            Err(
                "no GitHub token in the keychain: run `detente auth login` or `detente auth \
                 set-token`"
                    .into()
            )
        );
        assert_eq!(
            find(
                &github(TokenSource::Keychain, "PAT"),
                None,
                None,
                Err("locked".into())
            ),
            Err("locked".into())
        );
        assert_eq!(
            find(
                &github(TokenSource::Gh, "PAT"),
                None,
                Some(("PAT", "env")),
                Ok(None)
            ),
            Err("no GitHub token from `gh auth token`: run `gh auth login`".into())
        );
    }

    #[test]
    fn another_host_s_token_is_never_github_com_s() {
        let mut github = crate::settings::GitHub::default();
        github
            .hosts
            .insert("ghe.example.com".into(), Default::default());
        // github.com's variable is set, and only github.com's login and entry have a token.
        let asked = std::cell::RefCell::new(Vec::new());
        let find = |host: &str| {
            let on = |source: &str, at: &str| {
                asked.borrow_mut().push(format!("{source} {at}"));
                (at == GITHUB).then(|| "github.com's".to_owned())
            };
            find_token(
                &github,
                host,
                |at| on("gh", at),
                |_| Some("github.com's".into()),
                |at| Ok(on("keychain", at)),
            )
        };
        assert_eq!(
            find("GHE.example.com"),
            Err(
                "no GitHub token: run `detente auth login --host GHE.example.com` or `gh auth \
                 login --hostname GHE.example.com`, or run `detente auth set-token --host \
                 GHE.example.com`"
                    .into()
            )
        );
        assert_eq!(
            *asked.borrow(),
            ["keychain GHE.example.com", "gh GHE.example.com"]
        );
        asked.borrow_mut().clear();
        assert_eq!(
            find("other.example.com"),
            Err("other.example.com is not in [github.hosts] in the settings".into())
        );
        assert!(asked.borrow().is_empty(), "nothing is read for it");
    }

    fn repository() -> Repository {
        Repository::new("o", "n")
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
    fn ssh_aliases_of_github_name_repositories() {
        let resolve = |host: &str| match host {
            "github-work" => Some("github.com".to_owned()),
            "over-https" => Some("ssh.github.com".to_owned()),
            "lab" => Some("gitlab.com".to_owned()),
            _ => None,
        };
        for url in [
            "git@github-work:o/n.git",
            "github-work:o/n\n",
            "ssh://git@over-https:443/o/n.git",
        ] {
            assert_eq!(
                remote_repository(url, &[], resolve),
                Some(repository()),
                "{url}"
            );
        }
        for url in [
            "git@lab:o/n.git",
            "git@unknown:o/n",
            "https://github-work/o/n",
            "git@github-work:o",
        ] {
            assert_eq!(remote_repository(url, &[], resolve), None, "{url}");
        }
        // Never handed to `ssh`.
        for url in [
            "/srv/github-work:o/n",
            "git@-oProxyCommand=x:o/n",
            "git@a$(x):o/n",
            "c:/o/n",
        ] {
            assert_eq!(ssh_remote(url), None, "{url}");
        }
    }

    fn enterprise() -> Repository {
        Repository {
            host: "ghe.example.com".into(),
            owner: "o".into(),
            name: "n".into(),
        }
    }

    #[test]
    fn remotes_on_a_listed_host_name_its_repositories() {
        let hosts = ["ghe.example.com".to_owned()];
        let resolve = |alias: &str| (alias == "work").then(|| "GHE.example.com".to_owned());
        for url in [
            "https://ghe.example.com/o/n.git",
            "git@ghe.example.com:o/n.git",
            "ssh://git@GHE.example.com/o/n",
            "git@work:o/n.git",
        ] {
            assert_eq!(
                remote_repository(url, &hosts, resolve),
                Some(enterprise()),
                "{url}"
            );
            assert_eq!(remote_repository(url, &[], resolve), None, "{url}");
        }
        assert_eq!(
            remote_repository("git@github.com:o/n.git", &hosts, resolve),
            Some(repository())
        );
        assert_eq!(
            remote_repository("https://ghe.example.com.other.net/o/n", &hosts, resolve),
            None
        );
    }

    #[test]
    fn a_host_s_repository_has_its_own_links_and_api() {
        assert_eq!(enterprise().to_string(), "ghe.example.com/o/n");
        assert_eq!(enterprise().full_name(), "o/n");
        assert_eq!(enterprise().url(), "https://ghe.example.com/o/n");
        let mut pull = PullRequest::unread(enterprise(), 3);
        assert_eq!(pull.url, "https://ghe.example.com/o/n/pull/3");
        assert!(pull.head().is_none() && !pull.own_branch());
        pull.head_repository = Some("O/N".into());
        assert!(pull.own_branch());
        pull.head_repository = Some("them/n".into());
        assert_eq!(pull.head().unwrap().url(), "https://ghe.example.com/them/n");
        assert!(!pull.own_branch());
        let page = |concern: Concern| concern.page("ghe.example.com");
        assert_eq!(page(Concern::Opened), "https://ghe.example.com/pulls");
        assert_eq!(
            page(Concern::Review),
            "https://ghe.example.com/pulls/review-requested"
        );
        assert_eq!(
            permalink(&enterprise(), "abc", Path::new("a.rs"), None),
            "https://ghe.example.com/o/n/blob/abc/a.rs"
        );
        for named in [
            "ghe.example.com/o/n#12",
            "https://ghe.example.com/o/n/pull/12/files",
        ] {
            let parsed = parse_pull(named).and_then(|p| p.repository);
            assert_eq!(parsed, Some(enterprise()), "{named}");
        }
        for bad in ["lab/o/n#12", "https://ghe.example.com/o/n/issues/12"] {
            assert_eq!(parse_pull(bad), None, "{bad}");
        }
        assert_eq!(
            api_urls("ghe.example.com"),
            (
                "https://ghe.example.com/api/graphql".into(),
                "https://ghe.example.com/api/v3".into()
            )
        );
        assert_eq!(api_urls("GitHub.com").1, "https://api.github.com");
    }

    #[test]
    fn a_client_refuses_another_host_s_repository() {
        let asked = Arc::default();
        let mut client = Client::new(transport(vec![], Arc::clone(&asked)));
        assert_eq!(
            client.pulls(&enterprise()).err().as_deref(),
            Some("ghe.example.com/o/n is not on github.com")
        );
        assert_eq!(
            client.pull_request(&enterprise(), 1).err().as_deref(),
            Some("ghe.example.com/o/n is not on github.com")
        );
        assert!(asked.lock().unwrap().is_empty(), "nothing is sent");
    }

    #[test]
    fn another_host_is_searched_by_the_name_it_knows() {
        let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
        let none = json!({"nodes": []});
        let found = json!({"nodes": [], "pageInfo": {"hasNextPage": false}, "issueCount": 0});
        let answers = vec![
            json!({"data": {"requested": none, "mine": none}}),
            json!({"data": {"repository": {"nameWithOwner": "o/n"}}}),
            json!({"data": {"search": found}}),
            json!({"data": {"repository": {"nameWithOwner": "o/n"}}}),
        ];
        let transport = transport(answers, Arc::clone(&asked));
        let mut client = Client::new(transport).with_host("ghe.example.com");
        client.pulls(&enterprise()).unwrap();
        let page = Page {
            limit: 5,
            after: None,
        };
        (client.items(&enterprise(), Kind::Issues, Open::Open, "", page)).unwrap();
        let asked = asked.lock().unwrap();
        let mine = "repo:o/n is:pr is:open author:@me sort:updated-desc";
        assert_eq!(asked[0]["variables"]["mine"], mine);
        let issues = "repo:o/n is:issue is:open sort:updated-desc";
        assert_eq!(asked[2]["variables"]["q"], issues);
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
    fn a_host_that_may_be_an_enterprise_one_is_named() {
        for url in [
            "https://me@ghe.example.com/o/n.git",
            "ssh://git@ghe.example.com:2222/o/n.git",
            "git@ghe.example.com:o/n",
        ] {
            assert_eq!(enterprise_host(url).as_deref(), Some("ghe.example.com"));
        }
        for url in [
            "https://gitlab.com/o/n.git",
            "git@work:o/n.git",
            "/srv/n.git",
            "https://ghe.example.com/n.git",
        ] {
            assert_eq!(enterprise_host(url), None, "{url}");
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
        git(&["remote", "add", "work", "git@git.example.com:me/n.git"]);
        assert!(repo.github().unwrap_err().ends_with(
            "has no github.com remote: `work` is on git.example.com. If that is GitHub \
             Enterprise, add `[github.hosts.\"git.example.com\"]` to the settings"
        ));
        git(&["remote", "add", "origin", "git@github.com:me/n.git"]);
        let mine = Repository::new("me", "n");
        assert_eq!(repo.github(), Ok(("origin".into(), mine)));
        git(&["remote", "add", "upstream", "https://github.com/o/n.git"]);
        assert_eq!(repo.github(), Ok(("upstream".into(), repository())));
    }

    #[test]
    fn permalinks_name_the_commit_and_lines() {
        let path = Path::new("src/a b#.rs");
        assert_eq!(
            permalink(&repository(), "abc", path, Some((3, 7))),
            "https://github.com/o/n/blob/abc/src/a%20b%23.rs#L3-L7"
        );
        assert_eq!(
            permalink(&repository(), "abc", Path::new("x.rs"), Some((3, 3))),
            "https://github.com/o/n/blob/abc/x.rs#L3"
        );
        assert_eq!(
            permalink(&repository(), "abc", Path::new("x.rs"), None),
            "https://github.com/o/n/blob/abc/x.rs"
        );

        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let out = Std::new("git")
                .args(args)
                .current_dir(dir.path())
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.com")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.com")
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["remote", "add", "origin", "https://github.com/o/n.git"]);
        git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        let one = git(&["rev-parse", "HEAD"]);
        let repo = Repo::discover(dir.path()).unwrap();
        let link = repo
            .permalink(None, Path::new("x.rs"), Some((1, 2)))
            .unwrap();
        assert_eq!(
            link,
            Permalink {
                url: format!("https://github.com/o/n/blob/{one}/x.rs#L1-L2"),
                unpushed: Some("origin".into()),
            }
        );
        // On a remote branch: pushed. A revision by name is the commit it names.
        git(&["update-ref", "refs/remotes/origin/main", &one]);
        git(&["commit", "-q", "--allow-empty", "-m", "two"]);
        let link = repo
            .permalink(Some("HEAD~1"), Path::new("x.rs"), None)
            .unwrap();
        assert_eq!(link.url, format!("https://github.com/o/n/blob/{one}/x.rs"));
        assert_eq!(link.unpushed, None);
        let folder = repo.folder_permalink(Some("HEAD~1"), Path::new("a b/c"));
        let url = format!("https://github.com/o/n/tree/{one}/a%20b/c");
        assert_eq!(folder.map(|link| link.url), Ok(url));
        assert_eq!(
            repo.permalink(Some("-x"), Path::new("x.rs"), None),
            Err("git rev-parse -x: not a revision".into())
        );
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
                "id": "PR_12", "number": 12, "title": "Fix", "body": "*why*", "url": "https://github.com/o/n/pull/12",
                "state": "OPEN", "isDraft": true, "author": null,
                "baseRefName": "main", "headRefName": "fix", "baseRefOid": "b0", "headRefOid": "h0",
                "additions": 4, "deletions": 2,
                "files": {
                    "pageInfo": {"hasNextPage": next.is_some(), "endCursor": next},
                    "nodes": files,
                },
            }}}})
        };
        let thread = |id: &str, side: &str, line: Option<u64>| {
            json!({
                "id": id, "path": "a.rs", "diffSide": side, "line": line, "startLine": null,
                "originalLine": 7, "isResolved": line.is_none(), "isOutdated": line.is_none(),
                "comments": {"nodes": [
                    {"id": "C1", "author": {"login": "me"}, "body": "why?", "createdAt": "2026-12-01T00:00:00Z", "url": "u1"},
                    {"id": "C2", "author": null, "body": "because", "createdAt": "2026-12-02T00:00:00Z", "url": "u2", "state": "PENDING"},
                ]},
            })
        };
        let mut first = node(vec![file("a.rs", "VIEWED")], Some("c1"));
        let pr = &mut first["data"]["repository"]["pullRequest"];
        pr["viewerDidAuthor"] = json!(true);
        pr["mergeTitle"] = json!("Merge pull request #12");
        pr["mergeBody"] = json!("Fix");
        pr["squashTitle"] = json!("Fix (#12)");
        pr["squashBody"] = json!("");
        pr["viewerCanDeleteHeadRef"] = json!(true);
        pr["headRef"] = json!({"id": "REF_1"});
        pr["headRepository"] = json!({"nameWithOwner": "O/N"});
        pr["autoMergeRequest"] = json!({"mergeMethod": "SQUASH", "enabledBy": {"login": "me"}});
        pr["viewerCanDisableAutoMerge"] = json!(true);
        pr["viewerCanUpdate"] = json!(true);
        first["data"]["repository"]["pullRequest"]["reviewThreads"] = json!({
            "pageInfo": {"hasNextPage": true, "endCursor": "t1"},
            "nodes": [thread("T1", "RIGHT", Some(9))],
        });
        first["data"]["repository"]["pullRequest"]["reviews"] = json!({"nodes": [{"id": "R_1"}]});
        first["data"]["repository"]["pullRequest"]["viewerLatestReview"] =
            json!({"state": "COMMENTED", "commit": {"oid": "r1"}});
        let more = json!({"data": {"repository": {"pullRequest": {"reviewThreads": {
            "pageInfo": {"hasNextPage": false, "endCursor": null},
            "nodes": [thread("T2", "LEFT", None)],
        }}}}});
        let sent = Arc::new(Mutex::new(Vec::new()));
        let pages = vec![
            first,
            node(
                vec![file("b.rs", "DISMISSED"), file("c.rs", "UNVIEWED")],
                None,
            ),
            more,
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
            (
                pull.id.as_str(),
                pull.base_oid.as_str(),
                pull.head_oid.as_str()
            ),
            ("PR_12", "b0", "h0")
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
        let threads: Vec<_> = pull
            .threads
            .iter()
            .map(|t| (t.id.as_str(), t.side, t.line, t.original_line, t.outdated))
            .collect();
        assert_eq!(
            threads,
            [
                ("T1", Side::Right, Some(9), Some(7), false),
                ("T2", Side::Left, None, Some(7), true)
            ]
        );
        let comment = &pull.threads[0].comments[1];
        assert_eq!(
            (
                comment.author.as_deref(),
                comment.body.as_str(),
                comment.pending
            ),
            (None, "because", true)
        );
        assert!(!pull.threads[0].comments[0].pending);
        assert_eq!(pull.pending_review.as_deref(), Some("R_1"));
        assert_eq!(pull.reviewed_oid.as_deref(), Some("r1"));
        assert!(pull.viewer_is_author);
        let message = |method| pull.message_for(method).map(|m| (&*m.headline, &*m.body));
        assert_eq!(
            [MergeMethod::Merge, MergeMethod::Squash, MergeMethod::Rebase].map(message),
            [
                Some(("Merge pull request #12", "Fix")),
                Some(("Fix (#12)", "")),
                None
            ]
        );
        assert_eq!(pull.head_ref_id.as_deref(), Some("REF_1"));
        let auto = AutoMerge {
            method: MergeMethod::Squash,
            by: Some("me".into()),
        };
        assert_eq!(pull.auto_merge, Some(auto));
        assert!(pull.can_disable_auto_merge && !pull.can_enable_auto_merge);
        assert!(pull.can_edit);
        // A fork's branch is not ours to delete.
        let fork = json!({"viewerCanDeleteHeadRef": true, "headRef": {"id": "REF_2"},
            "headRepository": {"nameWithOwner": "them/n"}});
        assert_eq!(deletable_head(&repository(), &fork), None);
        let sent = sent.lock().unwrap();
        assert_eq!(sent[0]["variables"]["after"], Value::Null);
        assert_eq!(sent[1]["variables"]["after"], "c1");
        assert_eq!(sent[1]["variables"]["number"], 12);
        let query = sent[1]["query"].as_str().unwrap();
        assert!(query.contains("files(first: 100, after: $after)"));
        assert!(
            !query.contains("title") && !query.contains("reviewThreads"),
            "a later page asks for its list alone: {query}"
        );
        assert!(
            sent[2]["query"]
                .as_str()
                .unwrap()
                .contains("reviewThreads(first: 50, after: $after)")
        );
        assert_eq!(sent[2]["variables"]["after"], "t1");
    }

    /// What GitHub answers for a pull request whose files and timeline have three pages, by the
    /// query's variables, at head `head`.
    fn paged(body: &Value, head: &str) -> Value {
        let query = body["query"].as_str().unwrap();
        let page = match body["variables"]["after"].as_str() {
            None => 1,
            Some(after) => after.parse::<u64>().unwrap() + 1,
        };
        let info =
            json!({"hasNextPage": page < 3, "endCursor": (page < 3).then(|| page.to_string())});
        let mut node = json!({
            "id": "PR_12", "number": 12, "title": "Fix", "body": "", "url": "u",
            "state": "OPEN", "isDraft": false, "author": null,
            "baseRefName": "main", "headRefName": "fix", "baseRefOid": "b0", "headRefOid": head,
            "additions": 1, "deletions": 1,
        });
        if query.contains("files(") {
            node["files"] =
                json!({"pageInfo": info, "nodes": [file(&format!("{page}.rs"), "VIEWED")]});
        }
        if query.contains("timelineItems(") {
            node["timelineItems"] = json!({"pageInfo": info, "nodes": [{
                "__typename": "ClosedEvent", "createdAt": format!("2026-12-0{page}T00:00:00Z"),
                "actor": {"login": "ann"}}]});
        }
        json!({"data": {"repository": {"pullRequest": node}}})
    }

    #[test]
    fn the_lists_of_a_pull_request_are_read_at_the_same_time() {
        // Each list's second page waits for the other's, so reading them in turn never ends it.
        let both = Arc::new(std::sync::Barrier::new(2));
        fn client(both: Arc<std::sync::Barrier>) -> Client {
            let wait = both.clone();
            Client::new(Box::new(move |body| {
                if body["variables"]["after"] == "1" {
                    wait.wait();
                }
                Ok(paged(&body, "h0"))
            }))
            .with_more(Box::new(move || Ok(client(both.clone()))))
        }
        let pull = client(both).pull_request(&repository(), 12).unwrap();
        let files: Vec<&str> = pull.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(files, ["1.rs", "2.rs", "3.rs"]);
        let at: Vec<&str> = pull.timeline.iter().map(|i| &i.at[..10]).collect();
        assert_eq!(at, ["2026-12-01", "2026-12-02", "2026-12-03"]);
    }

    #[test]
    fn the_overview_of_a_pull_request_is_given_before_what_is_said_on_it() {
        // The timeline is answered once the overview was given; at another head, all is read
        // again.
        let (given, wait) = std::sync::mpsc::channel();
        let wait = Arc::new(Mutex::new(wait));
        let talks = Arc::new(Mutex::new(0));
        let more = move || {
            let (wait, talks) = (wait.clone(), talks.clone());
            Ok(Client::new(Box::new(move |body| {
                if body["variables"]["after"].is_null() {
                    let given = wait.lock().unwrap().recv_timeout(Duration::from_secs(10));
                    given.map_err(|_| "the overview was not given")?;
                    *talks.lock().unwrap() += 1;
                }
                let head = if *talks.lock().unwrap() == 1 {
                    "h0"
                } else {
                    "h1"
                };
                Ok(paged(&body, head))
            })))
        };
        let mut client = Client::new(Box::new(move |body| {
            assert!(!body["query"].as_str().unwrap().contains("timelineItems("));
            Ok(paged(&body, "h1"))
        }))
        .with_more(Box::new(more));
        let mut firsts = Vec::new();
        let pull = client.pull_request_in_stages(&repository(), 12, &mut |pull| {
            firsts.push((pull.title.clone(), pull.files.len(), pull.timeline.len()));
            given.send(()).unwrap();
        });
        let pull = pull.unwrap();
        assert_eq!((pull.files.len(), pull.timeline.len()), (3, 3));
        let first = ("Fix".to_owned(), 1, 0);
        assert_eq!(firsts, [first.clone(), first]);
    }

    #[test]
    fn a_pull_request_pushed_to_while_read_is_read_again_once() {
        let read = |moves: usize| {
            let (mut reads, mut asked) = (0, 0);
            let sent = Arc::new(Mutex::new(0));
            let count = sent.clone();
            let mut client = Client::new(Box::new(move |body| {
                asked += 1;
                *count.lock().unwrap() = asked;
                let first = body["variables"]["after"].is_null();
                reads += usize::from(first);
                // The later pages of the first `moves` reads are of another head.
                let moved = !first && reads <= moves;
                Ok(paged(&body, if moved { "h1" } else { "h0" }))
            }));
            let pull = client.pull_request(&repository(), 12);
            let asked = *sent.lock().unwrap();
            (pull.map(|p| p.files.len()), asked)
        };
        assert_eq!(read(0), (Ok(3), 5));
        assert_eq!(read(1), (Ok(3), 7), "its first later page, then all again");
        assert_eq!(
            read(2),
            (Err("the pull request changed while it was read".into()), 4)
        );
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

    #[test]
    fn the_status_of_a_pull_request_is_read() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let pages = vec![
            json!({"data": {"node": {"updatedAt": "2026-12-11T10:00:00Z", "state": "OPEN",
                "mergeable": "MERGEABLE", "mergeStateStatus": "BLOCKED",
                "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "PENDING"}}}]}}}}),
            json!({"data": {"node": null}}),
        ];
        let mut client = Client::new(transport(pages, sent.clone()));
        assert_eq!(
            client.pull_status("PR_1"),
            Ok(PullStatus {
                updated_at: "2026-12-11T10:00:00Z".into(),
                checks_state: Some("pending".into()),
                merge_state: Some(MergeState::Blocked),
            })
        );
        assert_eq!(client.pull_status("PR_1"), Err("no pull request".into()));
        assert_eq!(sent.lock().unwrap()[0]["variables"]["id"], "PR_1");
    }

    #[test]
    fn the_state_of_the_checks_is_of_each_workflows_last_run() {
        let check = |run: u64, conclusion: &str| {
            let run = json!({"databaseId": run, "event": "push", "workflow": {"id": "W_1", "name": "ci"}});
            let conclusion = (!conclusion.is_empty()).then_some(conclusion);
            json!({"__typename": "CheckRun", "name": "test", "conclusion": conclusion,
                "checkSuite": {"workflowRun": run}})
        };
        let status =
            |state: &str| json!({"__typename": "StatusContext", "context": "x", "state": state});
        let read = |more: bool, nodes: &[Value]| {
            let sent = Arc::new(Mutex::new(Vec::new()));
            let rollup = json!({"state": "FAILURE",
                "contexts": {"pageInfo": {"hasNextPage": more}, "nodes": nodes}});
            let page = json!({"data": {"node": {"updatedAt": "", "state": "OPEN",
                "commits": {"nodes": [{"commit": {"statusCheckRollup": rollup}}]}}}});
            let read = Client::new(transport(vec![page], sent)).pull_status("PR_1");
            read.unwrap().checks_state.unwrap()
        };
        let replaced = check(1, "CANCELLED");
        for (last, other, state) in [
            ("SUCCESS", "SUCCESS", "success"),
            ("SKIPPED", "SUCCESS", "success"),
            ("", "SUCCESS", "pending"),
            ("SUCCESS", "EXPECTED", "pending"),
            ("TIMED_OUT", "PENDING", "failure"),
            ("", "ERROR", "failure"),
        ] {
            let nodes = [replaced.clone(), check(2, last), status(other)];
            assert_eq!(read(false, &nodes), state, "{last} {other}");
        }
        // GitHub's, with more checks than these, or none that another replaces.
        assert_eq!(
            read(true, &[replaced.clone(), check(2, "SUCCESS")]),
            "failure"
        );
        assert_eq!(read(false, &[check(2, "SUCCESS")]), "failure");
    }

    #[test]
    fn whether_and_how_a_pull_request_can_be_merged_is_read() {
        let state = |state: &str, mergeable: &str, status: &str| {
            merge_state(
                &json!({"state": state, "mergeable": mergeable, "mergeStateStatus": status}),
            )
        };
        for (mergeable, status, read) in [
            ("UNKNOWN", "UNKNOWN", MergeState::Unknown),
            ("MERGEABLE", "CLEAN", MergeState::Clean),
            ("MERGEABLE", "HAS_HOOKS", MergeState::Clean),
            ("MERGEABLE", "UNSTABLE", MergeState::Unstable),
            ("MERGEABLE", "BEHIND", MergeState::Behind),
            ("MERGEABLE", "BLOCKED", MergeState::Blocked),
            ("CONFLICTING", "BLOCKED", MergeState::Conflicts),
            ("UNKNOWN", "DIRTY", MergeState::Conflicts),
            ("MERGEABLE", "SOMETHING_NEW", MergeState::Unknown),
        ] {
            assert_eq!(state("OPEN", mergeable, status), Some(read), "{status}");
        }
        assert_eq!(state("MERGED", "UNKNOWN", "UNKNOWN"), None);
        assert_eq!(merge_state(&json!({"state": "OPEN"})), None, "not read");

        let methods = |squash: bool, last: &str| {
            merge_methods(
                &json!({"squashMergeAllowed": squash, "mergeCommitAllowed": true,
                "rebaseMergeAllowed": true, "viewerDefaultMergeMethod": last}),
            )
        };
        use MergeMethod::*;
        assert_eq!(methods(true, "REBASE"), [Rebase, Squash, Merge]);
        assert_eq!(methods(false, "SQUASH"), [Merge, Rebase]);
        assert_eq!(merge_methods(&json!({})), [], "not read");
    }

    #[test]
    fn files_are_marked_viewed_and_unviewed() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let pages = vec![
            json!({"data": {"markFileAsViewed": {"clientMutationId": null}}}),
            json!({"data": {"unmarkFileAsViewed": {"clientMutationId": null}}}),
            json!({"errors": [{"message": "Resource not accessible"}]}),
        ];
        let mut client = Client::new(transport(pages, sent.clone()));
        assert_eq!(client.set_viewed("PR_1", "a.rs", true, None), Ok(()));
        assert_eq!(client.set_viewed("PR_1", "b.rs", false, None), Ok(()));
        assert_eq!(
            client.set_viewed("PR_1", "c.rs", true, None),
            Err("Resource not accessible".into())
        );
        let sent = sent.lock().unwrap();
        let query = |i: usize| sent[i]["query"].as_str().unwrap().to_owned();
        assert!(
            query(0).contains("markFileAsViewed(input") && !query(0).contains("unmark"),
            "{}",
            query(0)
        );
        assert!(
            query(1).contains("unmarkFileAsViewed(input"),
            "{}",
            query(1)
        );
        assert_eq!(
            sent[1]["variables"],
            json!({"pull": "PR_1", "path": "b.rs"})
        );
    }

    #[test]
    fn a_file_pushed_to_since_it_was_read_is_not_marked_viewed() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let marked = |of: &str| json!({"data": {of: {"pullRequest": {"headRefOid": "h2"}}}});
        let blobs = |was: &str, now: &str| {
            let commit = |oid: &str, file: &str| json!({"oid": oid, "file": {"oid": file}});
            json!({"data": {"node": {
                "commits": {"nodes": [{"commit": commit("h2", now)}]},
                "repository": {"was": commit("h1", was)},
            }}})
        };
        let one = "markFileAsViewed";
        let pages = vec![
            marked(one),
            marked(one),
            blobs("1", "1"),
            marked(one),
            blobs("1", "2"),
            json!({"data": {}}),
            marked("of0"),
            blobs("1", "2"),
            json!({"data": {}}),
            blobs("1", "1"),
        ];
        let mut client = Client::new(transport(pages, sent.clone()));
        let mut mark = |read: &str| client.set_viewed("PR_1", "a.rs", true, Some(read));
        assert_eq!(mark("h2"), Ok(()));
        assert_eq!(mark("h1"), Ok(()), "the push left the file as it was");
        assert_eq!(mark("h1"), Err(CHANGED_SINCE.into()));
        let paths = ["a.rs", "b.rs"].map(str::to_owned);
        let (done, refused) = client.view_all("PR_1", &paths, Some("h1"));
        assert_eq!(
            (done, refused),
            (vec!["b.rs".into()], Some(CHANGED_SINCE.into()))
        );
        let sent = sent.lock().unwrap();
        let undone = |i: usize| sent[i]["query"].as_str().unwrap().contains("unmarkFile");
        assert_eq!((undone(5), undone(8), sent.len()), (true, true, 10));
    }

    #[test]
    fn a_repository_that_was_renamed_is_listed_by_its_name_now() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let none = json!({"data": {"search": {"nodes": [], "issueCount": 0}}});
        let now = |name: &str| json!({"data": {"repository": {"nameWithOwner": name}}});
        let why = "Could not resolve to a Repository with the name 'o/n'.";
        let gone = json!({"data": {"repository": null}, "errors": [{"message": why}]});
        let pages = vec![
            none.clone(),
            now("O/n"),
            none.clone(),
            now("new/name"),
            none.clone(),
            none,
            gone,
        ];
        let mut client = Client::new(transport(pages, sent.clone()));
        let repository = Repository::new("o", "n");
        let mut read = || {
            let page = Page {
                limit: 5,
                after: None,
            };
            client.items(
                &repository,
                Kind::Issues,
                Open::All,
                "type:Bug type:pr",
                page,
            )
        };
        assert_eq!(read().unwrap().total, 0);
        read().unwrap();
        assert!(read().unwrap_err().contains("there is no repository o/n"));
        let sent = sent.lock().unwrap();
        let q = "is:issue type:Bug sort:updated-desc";
        assert_eq!(sent[2]["variables"]["q"], format!("repo:o/n {q}"));
        assert_eq!(sent[4]["variables"]["q"], format!("repo:new/name {q}"));
    }

    #[test]
    fn many_files_are_marked_viewed_in_few_requests() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let no = |at: &str| json!({"message": format!("no {at}"), "path": [at]});
        let pages = vec![
            json!({"data": {"of0": null}, "errors": [no("of3"), no("of10")]}),
            json!({"data": {}}),
            json!({"data": null, "errors": [{"message": "too many requests"}]}),
        ];
        let mut client = Client::new(transport(pages, sent.clone()));
        let paths: Vec<String> = (0..MUTATIONS + 2).map(|i| format!("{i}.rs")).collect();
        // Those refused do not keep the rest from being marked.
        let (done, error) = client.view_all("PR_1", &paths, None);
        let marked = paths.iter().filter(|p| *p != "3.rs" && *p != "10.rs");
        assert_eq!(done, marked.cloned().collect::<Vec<_>>());
        assert_eq!(error.as_deref(), Some("no of3"));
        // A request that failed marked none, and no more is asked.
        let (done, error) = client.view_all("PR_1", &paths, None);
        assert_eq!(
            (done.len(), error.as_deref()),
            (0, Some("too many requests"))
        );

        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), 3);
        let query = "mutation($pull: ID!, $of0: String!, $of1: String!) { \
             of0: markFileAsViewed(input: {pullRequestId: $pull, path: $of0}) { pullRequest { headRefOid } } \
             of1: markFileAsViewed(input: {pullRequestId: $pull, path: $of1}) { pullRequest { headRefOid } } }";
        assert_eq!(sent[1]["query"], query);
        let variables = json!({"pull": "PR_1", "of0": "25.rs", "of1": "26.rs"});
        assert_eq!(sent[1]["variables"], variables);
    }

    #[test]
    fn threads_are_resolved_together() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let mut client = Client::new(transport(vec![json!({"data": {}})], sent.clone()));
        let threads = ["T_1".to_owned(), "T_2".to_owned()];
        assert_eq!(client.resolve_all(&threads), (threads.to_vec(), None));
        let query = "mutation($of0: ID!, $of1: ID!) { \
             of0: resolveReviewThread(input: {threadId: $of0}) { clientMutationId } \
             of1: resolveReviewThread(input: {threadId: $of1}) { clientMutationId } }";
        assert_eq!(sent.lock().unwrap()[0]["query"], query);
    }

    #[test]
    fn threads_are_replied_to_resolved_and_unresolved() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let comment = json!({"id": "C_9", "author": {"login": "me"}, "body": "done",
            "createdAt": "2026-12-06T00:00:00Z", "url": "https://github.com/o/n/pull/1#c9",
            "state": "SUBMITTED", "viewerCanUpdate": true, "viewerCanDelete": true,
            "reactionGroups": [{"content": "HEART", "viewerHasReacted": false,
                "reactors": {"totalCount": 1}}]});
        let pending = json!({"id": "C_10", "author": {"login": "me"}, "body": "later",
            "createdAt": "2026-12-06T00:00:00Z", "url": "u", "state": "PENDING"});
        let pages = vec![
            json!({"data": {"addPullRequestReviewThreadReply": {"comment": comment}}}),
            json!({"data": {"addPullRequestReviewThreadReply": {"comment": pending}}}),
            json!({"data": {"resolveReviewThread": {"thread": {"isResolved": true}}}}),
            json!({"data": {"unresolveReviewThread": {"thread": {"isResolved": false}}}}),
            json!({"errors": [{"message": "Resource not accessible"}]}),
        ];
        let mut client = Client::new(transport(pages, sent.clone()));
        assert_eq!(
            client.reply("T_1", "done", None),
            Ok(ReviewComment {
                id: "C_9".into(),
                author: Some("me".into()),
                body: "done".into(),
                created_at: "2026-12-06T00:00:00Z".into(),
                url: "https://github.com/o/n/pull/1#c9".into(),
                pending: false,
                can_edit: true,
                can_delete: true,
                hiding: Default::default(),
                reactions: vec![Reaction {
                    content: "heart".into(),
                    count: 1,
                    viewer: false,
                }],
            })
        );
        let later = client.reply("T_1", "later", Some("R_1")).unwrap();
        assert!(later.pending, "a reply in the pending review is pending");
        assert_eq!(client.set_resolved("T_1", true), Ok(()));
        assert_eq!(client.set_resolved("T_1", false), Ok(()));
        assert_eq!(
            client.set_resolved("T_2", true),
            Err("Resource not accessible".into())
        );
        let sent = sent.lock().unwrap();
        let query = |i: usize| sent[i]["query"].as_str().unwrap().to_owned();
        assert!(query(0).contains("addPullRequestReviewThreadReply(input"));
        assert_eq!(
            sent[0]["variables"],
            json!({"thread": "T_1", "body": "done", "review": null})
        );
        assert_eq!(sent[1]["variables"]["review"], "R_1");
        assert!(query(2).contains("resolveReviewThread(input") && !query(2).contains("unresolve"));
        assert!(query(3).contains("unresolveReviewThread(input"));
        assert_eq!(sent[3]["variables"], json!({"thread": "T_1"}));
    }

    #[test]
    fn threads_wait_for_the_viewer_when_someone_else_spoke_last() {
        let said = |by: &str| ReviewComment {
            id: format!("C_{by}"),
            author: Some(by.into()),
            body: String::new(),
            created_at: String::new(),
            url: String::new(),
            pending: false,
            can_edit: false,
            can_delete: false,
            hiding: Default::default(),
            reactions: Vec::new(),
        };
        let thread = |comments: Vec<ReviewComment>| ReviewThread {
            id: "T_1".into(),
            path: "a.rs".into(),
            side: Side::Right,
            line: Some(1),
            start_line: None,
            start_side: None,
            original_line: Some(1),
            resolved: false,
            outdated: false,
            file: false,
            comments,
        };
        let mut pull = PullRequest::unread(repository(), 1);
        pull.author = Some("ann (Ann Lee)".into());
        let answered = thread(vec![said("me"), said("ann (Ann Lee)")]);
        assert!(!pull.waits_for_viewer(&answered), "who reads it is unknown");
        pull.viewer = Some(Person {
            id: "U_1".into(),
            login: "me".into(),
        });
        assert!(pull.waits_for_viewer(&answered));
        let resolved = ReviewThread {
            resolved: true,
            ..answered.clone()
        };
        assert!(!pull.waits_for_viewer(&resolved));
        assert!(!pull.waits_for_viewer(&thread(vec![said("ann"), said("me (Me)")])));
        let others = thread(vec![said("bob"), said("ann")]);
        assert!(!pull.waits_for_viewer(&others), "not part of it");
        assert!(!pull.waits_for_viewer(&thread(Vec::new())));
        // An answer that others do not see yet is one too.
        for (id, pending) in [("C_2", true), ("not-sent-2", false)] {
            let mut answer = said("me");
            (answer.id, answer.pending, answer.author) = (id.into(), pending, None);
            let written = thread(vec![said("me"), said("ann"), answer]);
            assert!(!pull.waits_for_viewer(&written), "{id}");
        }

        // On their own pull request every thread is the viewer's, also in a kept copy, which does
        // not say who they are.
        (pull.viewer, pull.viewer_is_author) = (None, true);
        assert!(pull.waits_for_viewer(&thread(vec![said("bob")])));
        assert!(!pull.waits_for_viewer(&thread(vec![said("bob"), said("ann")])));
    }

    #[test]
    fn who_left_a_reaction_is_said_in_words() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let page = |count: u64, logins: &[Value]| {
            let nodes: Vec<Value> = (logins.iter())
                .map(|login| match login {
                    Value::Null => Value::Null,
                    login => json!({ "login": login }),
                })
                .collect();
            json!({"data": {"viewer": {"login": "me"}, "node": {"reactionGroups": [
                {"content": "EYES", "reactors": {"totalCount": 1, "nodes": [{"login": "eve"}]}},
                {"content": "THUMBS_UP", "reactors": {"totalCount": count, "nodes": nodes}},
            ]}}})
        };
        let said = [
            (page(1, &[json!("me")]), "you"),
            (page(2, &[json!("ann"), json!("me")]), "ann and you"),
            (
                page(3, &[json!("ann"), json!("me"), json!("bo")]),
                "ann, you, and bo",
            ),
            (page(40, &[json!("ann")]), "ann and 39 more"),
            (
                page(3, &[json!("copilot-swe-agent"), Value::Null, json!("bo")]),
                "Copilot, bo, and 1 more",
            ),
            (page(2, &[Value::Null]), "2 whose accounts are gone"),
            (page(0, &[]), "nobody any more"),
            (
                json!({"data": {"viewer": {"login": "me"}, "node": {"reactionGroups": []}}}),
                "nobody any more",
            ),
        ];
        let mut pages: Vec<Value> = said.iter().map(|(page, _)| page.clone()).collect();
        pages.push(json!({"data": {"viewer": {"login": "me"}, "node": null}}));
        pages.push(json!({"errors": [{"message": "Resource not accessible"}]}));
        let mut client = Client::new(transport(pages, sent.clone()));
        for (_, words) in &said {
            assert_eq!(
                client.who_reacted("C_1", "thumbs_up").as_deref(),
                Ok(*words)
            );
        }
        assert_eq!(
            client.who_reacted("C_1", "thumbs_up"),
            Err("GitHub does not have that comment any more".into())
        );
        assert_eq!(
            client.who_reacted("C_1", "thumbs_up"),
            Err("Resource not accessible".into())
        );
        let sent = sent.lock().unwrap();
        assert_eq!(sent[0]["variables"], json!({"subject": "C_1"}));
    }

    #[test]
    fn comments_are_edited_deleted_and_reacted_to() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let done = |mutation: &str| json!({"data": {mutation: {"clientMutationId": null}}});
        let pages = vec![
            done("updatePullRequestReviewComment"),
            done("updateIssueComment"),
            done("deletePullRequestReviewComment"),
            done("deleteIssueComment"),
            done("addReaction"),
            done("removeReaction"),
            json!({"errors": [{"message": "Resource not accessible"}]}),
            done("updatePullRequestReview"),
        ];
        let mut client = Client::new(transport(pages, sent.clone()));
        assert_eq!(
            client.edit_comment(CommentKind::Review, "C_1", "new"),
            Ok(())
        );
        assert_eq!(
            client.edit_comment(CommentKind::Issue, "IC_1", "new"),
            Ok(())
        );
        assert_eq!(client.delete_comment(CommentKind::Review, "C_1"), Ok(()));
        assert_eq!(client.delete_comment(CommentKind::Issue, "IC_1"), Ok(()));
        assert_eq!(client.react("C_1", "thumbs_up", true), Ok(()));
        assert_eq!(client.react("C_1", "eyes", false), Ok(()));
        assert_eq!(
            client.react("C_1", "shrug", true),
            Err("no reaction shrug".into()),
            "refused before it is sent"
        );
        assert_eq!(
            client.delete_comment(CommentKind::Issue, "IC_2"),
            Err("Resource not accessible".into())
        );
        assert_eq!(
            client.edit_comment(CommentKind::Summary, "R_1", "new"),
            Ok(())
        );
        assert_eq!(
            client.delete_comment(CommentKind::Summary, "R_1"),
            Err("a submitted review cannot be deleted".into())
        );
        let sent = sent.lock().unwrap();
        let query = |i: usize| sent[i]["query"].as_str().unwrap().to_owned();
        assert!(query(0).contains("updatePullRequestReviewComment(input"));
        assert_eq!(sent[0]["variables"], json!({"id": "C_1", "body": "new"}));
        assert!(query(1).contains("updateIssueComment(input"));
        assert!(query(2).contains("deletePullRequestReviewComment(input"));
        assert!(query(3).contains("deleteIssueComment(input"));
        assert_eq!(sent[3]["variables"], json!({"id": "IC_1"}));
        assert!(query(4).contains("addReaction(input"));
        assert_eq!(
            sent[4]["variables"],
            json!({"subject": "C_1", "content": "THUMBS_UP"})
        );
        assert!(query(5).contains("removeReaction(input"));
        assert!(query(7).contains("updatePullRequestReview(input: {pullRequestReviewId: $id"));
        assert_eq!(sent[7]["variables"], json!({"id": "R_1", "body": "new"}));
        assert_eq!(sent.len(), 8);
    }

    #[test]
    fn pull_requests_are_merged_closed_reopened_readied_and_rerequested() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let done = |mutation: &str| json!({"data": {mutation: {"clientMutationId": null}}});
        let pages = vec![
            done("mergePullRequest"),
            done("closePullRequest"),
            done("reopenPullRequest"),
            done("markPullRequestReadyForReview"),
            done("requestReviews"),
            done("updatePullRequestBranch"),
            json!({"errors": [{"message": "Head branch was modified"}]}),
            done("mergePullRequest"),
            done("deleteRef"),
            done("enablePullRequestAutoMerge"),
            done("disablePullRequestAutoMerge"),
            done("convertPullRequestToDraft"),
            done("updatePullRequest"),
            done("addAssigneesToAssignable"),
            done("removeAssigneesFromAssignable"),
            json!({"data": {"repository": {"assignableUsers": {"nodes": [
                {"id": "U_cy", "login": "cy"}]}}}}),
        ];
        let mut client = Client::new(transport(pages, sent.clone()));
        assert_eq!(
            client.merge("PR_1", MergeMethod::Squash, "abc", None),
            Ok(())
        );
        assert_eq!(client.set_open("PR_1", false), Ok(()));
        assert_eq!(client.set_open("PR_1", true), Ok(()));
        assert_eq!(client.ready_for_review("PR_1"), Ok(()));
        assert_eq!(client.request_review("PR_1", "U_bob"), Ok(()));
        assert_eq!(
            client.update_branch("PR_1", "abc", UpdateMethod::Rebase),
            Ok(())
        );
        assert_eq!(
            client.merge("PR_1", MergeMethod::Rebase, "old", None),
            Err("Head branch was modified".into())
        );
        let message = Some(("Fix (#1)", "because"));
        assert_eq!(
            client.merge("PR_1", MergeMethod::Merge, "abc", message),
            Ok(())
        );
        assert_eq!(client.delete_ref("REF_1"), Ok(()));
        assert_eq!(
            client.enable_auto_merge("PR_1", MergeMethod::Squash, "abc", None),
            Ok(())
        );
        assert_eq!(client.disable_auto_merge("PR_1"), Ok(()));
        assert_eq!(client.convert_to_draft("PR_1"), Ok(()));
        assert_eq!(
            client.update_pull("PR_1", Some("New"), None, Some("next")),
            Ok(())
        );
        let users = ["U_cy".to_owned()];
        assert_eq!(client.set_assignees("PR_1", &users, true), Ok(()));
        assert_eq!(client.set_assignees("PR_1", &users, false), Ok(()));
        let cy = Person {
            id: "U_cy".into(),
            login: "cy".into(),
        };
        assert_eq!(client.assignable_users(&repository(), "c"), Ok(vec![cy]));
        let sent = sent.lock().unwrap();
        let query = |i: usize| sent[i]["query"].as_str().unwrap().to_owned();
        assert!(query(0).contains("mergePullRequest(input"));
        assert_eq!(
            sent[0]["variables"],
            json!({"pull": "PR_1", "method": "SQUASH", "head": "abc"})
        );
        assert!(query(1).contains("closePullRequest(input"));
        assert!(query(2).contains("reopenPullRequest(input"));
        assert!(query(3).contains("markPullRequestReadyForReview(input"));
        assert!(query(4).contains("requestReviews(input") && query(4).contains("union: true"));
        assert_eq!(
            sent[4]["variables"],
            json!({"pull": "PR_1", "user": "U_bob"})
        );
        assert!(query(5).contains("updatePullRequestBranch(input"));
        assert_eq!(
            sent[5]["variables"],
            json!({"pull": "PR_1", "head": "abc", "method": "REBASE"})
        );
        assert_eq!(sent[6]["variables"]["method"], "REBASE");
        assert_eq!(
            sent[7]["variables"],
            json!({"pull": "PR_1", "method": "MERGE", "head": "abc",
                "headline": "Fix (#1)", "body": "because"})
        );
        assert!(query(8).contains("deleteRef(input"));
        assert_eq!(sent[8]["variables"], json!({"branch": "REF_1"}));
        assert!(query(9).contains("enablePullRequestAutoMerge(input"));
        assert_eq!(
            sent[9]["variables"],
            json!({"pull": "PR_1", "method": "SQUASH", "head": "abc"})
        );
        assert!(query(10).contains("disablePullRequestAutoMerge(input"));
        assert!(query(11).contains("convertPullRequestToDraft(input"));
        assert_eq!(sent[11]["variables"], json!({"pull": "PR_1"}));
        assert!(query(12).contains("updatePullRequest(input"));
        assert_eq!(
            sent[12]["variables"],
            json!({"pull": "PR_1", "title": "New", "base": "next"})
        );
        assert!(query(13).contains("addAssigneesToAssignable(input"));
        assert!(query(14).contains("removeAssigneesFromAssignable(input"));
        assert_eq!(
            sent[14]["variables"],
            json!({"to": "PR_1", "users": ["U_cy"]})
        );
        assert_eq!(
            sent[15]["variables"],
            json!({"owner": "o", "name": "n", "query": "c"})
        );
    }

    #[test]
    fn teams_and_bots_are_asked_by_name_and_no_longer_asked() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let done = json!({"data": {"requestReviewsByLogin": {"clientMutationId": null}}});
        let rest = Arc::new(Mutex::new(Vec::new()));
        let asked = rest.clone();
        let mut client = Client::new(transport(vec![done.clone(), done], sent.clone())).with_rest(
            Box::new(move |method, path: &str| {
                asked.lock().unwrap().push((method, path.to_owned()));
                Ok(b"{}".to_vec())
            }),
        );
        let named = [
            ("acme/core", "teamSlugs: [$user], union: true"),
            ("robot[bot]", "botLogins: [$user], union: true"),
        ];
        for (i, (name, by)) in named.into_iter().enumerate() {
            client.request_review("PR_1", name).unwrap();
            let sent = sent.lock().unwrap();
            let query = sent[i]["query"].as_str().unwrap();
            assert!(
                query.contains("$user: String!") && query.contains(by),
                "{query}"
            );
            assert_eq!(sent[i]["variables"], json!({"pull": "PR_1", "user": name}));
        }

        let repository = Repository::new("o", "n");
        for reviewer in ["bob", "robot[bot]", "acme/core"] {
            client.unrequest_review(&repository, 7, reviewer).unwrap();
        }
        let delete = |body: Value| {
            let path = "/repos/o/n/pulls/7/requested_reviewers".to_owned();
            (RestMethod::DeleteOf(body), path)
        };
        assert_eq!(
            *rest.lock().unwrap(),
            [
                delete(json!({"reviewers": ["bob"]})),
                delete(json!({"reviewers": ["robot[bot]"]})),
                delete(json!({"reviewers": [], "team_reviewers": ["core"]})),
            ]
        );
    }

    #[test]
    fn suggested_reviewers_are_read_and_the_bots_of_the_last_pull_requests() {
        let user = json!({"reviewer": {"__typename": "User", "login": "cy", "id": "U_cy"}});
        let bot = json!({"reviewer": {"__typename": "Bot", "login": "robot"}});
        let of = |nodes: Value| json!({"suggestedReviewerActors": {"nodes": nodes}});
        let pages = vec![
            json!({"data": {"repository": {"pullRequest": of(json!([user, bot]))}}}),
            json!({"data": {"repository": {"pullRequests": {"nodes": [
                of(json!([bot])), of(json!([])), of(json!([user, bot]))]}}}}),
        ];
        let sent = Arc::new(Mutex::new(Vec::new()));
        let mut client = Client::new(transport(pages, sent.clone()));
        let person = |id: &str, login: &str| Person {
            id: id.into(),
            login: login.into(),
        };
        let robot = person("robot[bot]", "robot");
        assert_eq!(
            client.suggested_reviewers(&repository(), Some(7)),
            Ok(vec![person("U_cy", "cy"), robot.clone()])
        );
        assert_eq!(
            client.suggested_reviewers(&repository(), None),
            Ok(vec![robot])
        );
        let sent = sent.lock().unwrap();
        for (i, of) in ["pullRequest(number: 7) {", "pullRequests(last: 5) {"]
            .iter()
            .enumerate()
        {
            let query = sent[i]["query"].as_str().unwrap();
            assert!(query.contains(of), "{query}");
        }
    }

    #[test]
    fn a_comment_on_a_whole_file_has_no_lines() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let thread = json!({
            "id": "T_1", "path": "a.png", "diffSide": "RIGHT", "line": null, "startLine": null,
            "startDiffSide": null, "originalLine": null, "isResolved": false, "isOutdated": true,
            "subjectType": "FILE", "comments": {"nodes": []},
        });
        let pages = vec![json!({"data": {"addPullRequestReviewThread": {"thread": thread}}})];
        let mut client = Client::new(transport(pages, sent.clone()));
        let new = NewThread {
            path: "a.png".into(),
            side: Side::Right,
            line: None,
            start_line: None,
            start_side: None,
            body: "too big".into(),
        };
        let added = client.add_thread("R_1", &new).unwrap();
        assert!(added.file);
        assert!(!added.outdated, "a file does not move out from under it");
        assert_eq!(added.line, None);
        let sent = sent.lock().unwrap();
        let query = sent[0]["query"].as_str().unwrap();
        assert!(query.contains("subjectType: FILE"), "{query}");
        assert!(!query.contains("$line"), "{query}");
        assert_eq!(
            sent[0]["variables"],
            json!({"review": "R_1", "path": "a.png", "body": "too big"})
        );
    }

    #[test]
    fn a_comment_from_removed_to_added_lines_starts_on_the_old_side() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let thread = json!({"id": "T_9", "path": "a.rs", "diffSide": "RIGHT", "line": 4,
            "startLine": 2, "startDiffSide": "LEFT", "originalLine": 4, "isResolved": false,
            "isOutdated": false, "comments": {"nodes": []}});
        let pages = vec![json!({"data": {"addPullRequestReviewThread": {"thread": thread}}})];
        let mut client = Client::new(transport(pages, sent.clone()));
        let new = NewThread {
            path: "a.rs".into(),
            side: Side::Right,
            line: Some(4),
            start_line: Some(2),
            start_side: Some(Side::Left),
            body: "why?".into(),
        };
        assert_eq!(new.place(), "a.rs, old line 2 to line 4");
        let old = |line, start| NewThread {
            side: Side::Left,
            line: Some(line),
            start_line: start,
            start_side: None,
            ..new.clone()
        };
        assert_eq!(old(37, None).place(), "a.rs, old line 37");
        assert_eq!(old(4, Some(2)).place(), "a.rs, old lines 2-4");
        // A thread names its lines alike; one that is outdated the last of those it was on.
        let thread = |line, original| ReviewThread {
            id: "T_1".into(),
            path: "a.rs".into(),
            side: Side::Right,
            line,
            start_line: Some(21),
            start_side: None,
            original_line: original,
            resolved: false,
            outdated: line.is_none(),
            file: original.is_none(),
            comments: Vec::new(),
        };
        let said = |thread: ReviewThread| (thread.place(), thread.lines());
        let lines = |place: &str, lines: Option<&str>| (place.into(), lines.map(str::to_owned));
        let on = thread(Some(23), Some(23));
        assert_eq!(said(on), lines("a.rs:21-23", Some("lines 21-23")));
        let was = thread(None, Some(23));
        assert_eq!(said(was), lines("a.rs:23", Some("line 23")));
        assert_eq!(said(thread(None, None)), lines("a.rs", None));
        assert_eq!(new.start_on_side(), None);
        let added = client.add_thread("R_1", &new).unwrap();
        assert_eq!(added.start_side, Some(Side::Left));
        let sent = sent.lock().unwrap();
        assert_eq!(sent[0]["variables"]["side"], "RIGHT");
        assert_eq!(sent[0]["variables"]["startSide"], "LEFT");
        assert_eq!(sent[0]["variables"]["startLine"], 2);
        // A file kept before the field existed has no start side.
        let kept = json!({"path": "a.rs", "side": "right", "line": 4, "start_line": 2,
            "body": "x"});
        let kept: NewThread = serde_json::from_value(kept).unwrap();
        assert_eq!(kept.start_side, None);
    }

    #[test]
    fn reviews_are_started_added_to_submitted_and_discarded() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let thread = json!({"id": "T_9", "path": "a.rs", "diffSide": "LEFT", "line": 4,
            "startLine": 2, "originalLine": 4, "isResolved": false, "isOutdated": false,
            "comments": {"nodes": [{"id": "C_1", "author": {"login": "me"}, "body": "why?",
                "createdAt": "2026-12-06T00:00:00Z", "url": "u", "state": "PENDING"}]}});
        let pages = vec![
            json!({"data": {"addPullRequestReview": {"pullRequestReview": {"id": "R_1"}}}}),
            json!({"data": {"addPullRequestReviewThread": {"thread": thread}}}),
            json!({"data": {"addPullRequestReviewThread": {"thread": null}}}),
            json!({"data": {"addPullRequestReviewThread": {"thread": null}}}),
            json!({"data": {"submitPullRequestReview": {"pullRequestReview": {"id": "R_1"}}}}),
            json!({"data": {"deletePullRequestReview": {"clientMutationId": null}}}),
        ];
        let mut client = Client::new(transport(pages, sent.clone()));
        assert_eq!(client.start_review("PR_1", Some("abc")), Ok("R_1".into()));
        let new = NewThread {
            path: "a.rs".into(),
            side: Side::Left,
            line: Some(4),
            start_line: Some(2),
            start_side: None,
            body: "why?".into(),
        };
        let added = client.add_thread("R_1", &new).unwrap();
        assert_eq!(
            (added.id.as_str(), added.start_line, added.line),
            ("T_9", Some(2), Some(4))
        );
        assert!(added.comments[0].pending);
        let single = NewThread {
            start_line: None,
            ..new
        };
        assert_eq!(
            client.add_thread("R_1", &single),
            Err(FAR_FROM_CHANGES.into())
        );
        let file = NewThread {
            line: None,
            ..single
        };
        assert_eq!(
            client.add_thread("R_1", &file),
            Err("the pull request does not change the file".into())
        );
        assert_eq!(
            client.submit_review("R_1", ReviewEvent::RequestChanges, "fix it"),
            Ok(())
        );
        assert_eq!(client.discard_review("R_1"), Ok(()));

        let sent = sent.lock().unwrap();
        let query = |i: usize| sent[i]["query"].as_str().unwrap().to_owned();
        assert!(query(0).contains("addPullRequestReview(input"));
        assert_eq!(
            sent[0]["variables"],
            json!({"pull": "PR_1", "commit": "abc"})
        );
        assert!(query(1).contains("addPullRequestReviewThread(input"));
        assert_eq!(
            sent[1]["variables"],
            json!({"review": "R_1", "path": "a.rs", "body": "why?", "line": 4, "side": "LEFT",
                "startLine": 2, "startSide": "LEFT"})
        );
        assert_eq!(sent[2]["variables"]["startLine"], Value::Null);
        assert_eq!(sent[2]["variables"]["startSide"], Value::Null);
        assert!(query(4).contains("submitPullRequestReview(input"));
        assert_eq!(
            sent[4]["variables"],
            json!({"review": "R_1", "event": "REQUEST_CHANGES", "body": "fix it"})
        );
        assert!(query(5).contains("deletePullRequestReview(input"));
        assert_eq!(sent[5]["variables"], json!({"review": "R_1"}));
    }

    #[test]
    fn checks_the_token_may_not_read_are_said_not_to_be_read() {
        let read = |rollup: Value, path: Value, message: &str| {
            let mut path: Vec<Value> = path.as_array().unwrap().clone();
            let on = [
                "repository",
                "pullRequest",
                "commits",
                "nodes",
                "0",
                "commit",
            ];
            path.splice(0..0, on.map(Value::from));
            let answer = json!({"data": {"repository": {"pullRequest": {
                "id": "PR_12", "number": 12, "title": "Fix", "body": "", "url": "u",
                "state": "OPEN", "isDraft": false, "author": {"login": "ann"},
                "baseRefName": "main", "headRefName": "fix", "baseRefOid": "b0",
                "headRefOid": "h0", "additions": 1, "deletions": 1,
                "files": {"pageInfo": {"hasNextPage": false}, "nodes": []},
                "commits": {"nodes": [{"commit": {"oid": "h0", "statusCheckRollup": rollup}}]},
            }}}, "errors": [{"message": message, "path": path}]});
            let mut client = Client::new(transport(vec![answer], Arc::default()));
            let pull = client.pull_request(&repository(), 12)?;
            Ok::<_, String>((pull.checks_unread, pull.checks_state, pull.checks.len()))
        };
        let refused = "Resource not accessible by personal access token";
        let all = json!(["statusCheckRollup"]);
        assert_eq!(read(Value::Null, all.clone(), refused), Ok((true, None, 0)));
        // GitHub may give the state, and refuse each check.
        let checks = json!({"state": "FAILURE", "contexts": {
            "pageInfo": {"hasNextPage": false}, "nodes": [null]}});
        let one = json!(["statusCheckRollup", "contexts", "nodes", 0]);
        let state = Some("failure".to_owned());
        assert_eq!(read(checks, one, refused), Ok((true, state, 0)));
        // Only of which run one is.
        let check = json!({"state": "SUCCESS", "contexts": {
            "pageInfo": {"hasNextPage": false}, "nodes": [
                {"__typename": "CheckRun", "name": "test", "status": "COMPLETED",
                 "conclusion": "SUCCESS", "checkSuite": null}]}});
        let suite = json!(["statusCheckRollup", "contexts", "nodes", 0, "checkSuite"]);
        let state = Some("success".to_owned());
        assert_eq!(read(check, suite, refused), Ok((false, state, 1)));
        // What GitHub failed to answer is not taken for a refusal.
        let error = read(Value::Null, all, "Something went wrong").unwrap_err();
        assert_eq!(error, "Something went wrong");
    }

    #[test]
    fn team_reviewers_the_token_cannot_read_are_left_out() {
        let page = |errors: Value| {
            json!({"data": {"repository": {"pullRequest": {
                "id": "PR_12", "number": 12, "title": "Fix", "body": "", "url": "u",
                "state": "OPEN", "isDraft": false, "author": {"login": "ann"},
                "baseRefName": "main", "headRefName": "fix", "baseRefOid": "b0",
                "headRefOid": "h0", "headRepository": {"nameWithOwner": "ann/n"},
                "additions": 1, "deletions": 1,
                "files": {"pageInfo": {"hasNextPage": false}, "nodes": []},
                "reviewRequests": {"nodes": [
                    {"requestedReviewer": {"login": "bob"}},
                    {"requestedReviewer": null}]},
                "timelineItems": {"pageInfo": {"hasNextPage": false}, "nodes": []},
            }}}, "errors": errors})
        };
        let on = |path: Value| json!([{"type": "INSUFFICIENT_SCOPES", "message": "read:org", "path": path}]);
        let team = on(json!([
            "repository",
            "pullRequest",
            "reviewRequests",
            "nodes",
            1,
            "requestedReviewer"
        ]));
        let sent = Arc::new(Mutex::new(Vec::new()));
        let mut client = Client::new(transport(vec![page(team)], sent.clone()));
        let pull = client.pull_request(&repository(), 12).unwrap();
        let names: Vec<&str> = pull.reviewers.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["bob"]);

        // GitHub refuses the whole of what a classic token without `read:org` asks for.
        let said = "Your token has not been granted the required scopes to execute this query. \
            The 'name' field requires one of the following scopes: ['read:org', 'read:discussion']";
        let whole = || json!({ "errors": [{ "type": "INSUFFICIENT_SCOPES", "message": said }] });
        let asked = Arc::new(Mutex::new(Vec::new()));
        let pages = vec![whole(), page(json!([]))];
        let mut client = Client::new(transport(pages, asked.clone()));
        let pull = client.pull_request(&repository(), 12).unwrap();
        assert_eq!(pull.reviewers.len(), 1);
        let queries: Vec<String> = asked
            .lock()
            .unwrap()
            .iter()
            .map(|b| b["query"].to_string())
            .collect();
        assert_eq!(queries.len(), 2);
        assert!(queries[0].contains("on Team {") && !queries[1].contains("on Team"));
        assert!(queries[1].contains(
            "requestedReviewer { __typename ... on Actor { login } ... on User { id name } }"
        ));
        let braces = |of: &str, brace: char| of.matches(brace).count();
        assert_eq!(braces(&queries[1], '{'), braces(&queries[1], '}'));
        // One refused for something else is not asked again and again.
        let mut client = Client::new(transport(vec![whole(), whole()], sent.clone()));
        let error = client.pull_request(&repository(), 12).err().unwrap();
        assert!(error.contains("read:org"), "{error}");

        // Any other error is the read's.
        let files = on(json!(["repository", "pullRequest", "files"]));
        let mut client = Client::new(transport(vec![page(files)], sent));
        assert_eq!(
            client.pull_request(&repository(), 12).err().as_deref(),
            Some("read:org")
        );
    }

    #[test]
    fn checks_and_thread_comments_past_a_page_are_read() {
        let check = |name: &str| {
            json!({"__typename": "CheckRun", "name": name, "conclusion": "SUCCESS",
                "status": "COMPLETED", "detailsUrl": null})
        };
        let comment = |id: &str| json!({"id": id, "author": null, "body": id, "createdAt": "2026-12-01T00:00:00Z", "url": "u"});
        let first = json!({"data": {"repository": {"pullRequest": {
            "id": "PR_12", "number": 12, "title": "Fix", "body": "", "url": "u",
            "state": "OPEN", "isDraft": false, "author": null,
            "baseRefName": "main", "headRefName": "fix", "baseRefOid": "b0", "headRefOid": "h0",
            "additions": 1, "deletions": 1,
            "files": {"pageInfo": {"hasNextPage": false}, "nodes": []},
            "commits": {"nodes": [{"commit": {"oid": "h0", "statusCheckRollup": {"state": "SUCCESS",
                "contexts": {"pageInfo": {"hasNextPage": true, "endCursor": "k1"},
                    "nodes": [check("a")]}}}}]},
            "reviewThreads": {"pageInfo": {"hasNextPage": false}, "nodes": [{
                "id": "T1", "path": "a.rs", "diffSide": "RIGHT", "line": 1, "startLine": null,
                "originalLine": 1, "isResolved": false, "isOutdated": false,
                "comments": {"pageInfo": {"hasNextPage": true, "endCursor": "m1"},
                    "nodes": [comment("C1")]},
            }]},
            "timelineItems": {"pageInfo": {"hasNextPage": false}, "nodes": []},
        }}}});
        let object = |nodes: Vec<Value>, next: Option<&str>| {
            json!({"data": {"repository": {"object": {"statusCheckRollup": {"contexts": {
                "pageInfo": {"hasNextPage": next.is_some(), "endCursor": next}, "nodes": nodes}}}}}})
        };
        let comments = |nodes: Vec<Value>, next: Option<&str>| {
            json!({"data": {"node": {"comments": {
                "pageInfo": {"hasNextPage": next.is_some(), "endCursor": next}, "nodes": nodes}}}})
        };
        // A check on one page that a later run has again on the next, and a run the token may not
        // read.
        let of_run = |id: u64| {
            let mut check = check("c");
            check["checkSuite"] = json!({"workflowRun": {
                "databaseId": id, "event": "push", "workflow": {"id": "W_1", "name": "ci"}}});
            check
        };
        let mut refused = object(vec![of_run(2)], None);
        refused["errors"] = json!([{"message": "Resource not accessible", "path": ["repository",
            "object", "statusCheckRollup", "contexts", "nodes", 1, "checkSuite", "workflowRun"]}]);
        let pages = vec![
            first,
            object(vec![check("b"), of_run(1)], Some("k2")),
            refused,
            comments(vec![comment("C2")], Some("m2")),
            comments(vec![comment("C3")], None),
        ];
        let sent = Arc::new(Mutex::new(Vec::new()));
        let mut client = Client::new(transport(pages, sent.clone()));
        let pull = client.pull_request(&repository(), 12).unwrap();
        let names: Vec<&str> = pull.checks.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["a", "b", "c"]);
        let ids: Vec<&str> = (pull.threads[0].comments.iter())
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(ids, ["C1", "C2", "C3"]);
        let sent = sent.lock().unwrap();
        // The checks of the commit read first, by oid.
        assert_eq!(sent[1]["variables"]["oid"], "h0");
        assert_eq!(sent[1]["variables"]["after"], "k1");
        assert_eq!(sent[2]["variables"]["after"], "k2");
        assert_eq!(sent[3]["variables"]["id"], "T1");
        assert_eq!(sent[3]["variables"]["after"], "m1");
        assert_eq!(sent[4]["variables"]["after"], "m2");
        assert_eq!(sent.len(), 5);
    }

    #[test]
    fn checks_a_later_run_has_again_are_left_out() {
        let check = |name: &str, conclusion: &str, run: Value| {
            json!({"__typename": "CheckRun", "name": name, "conclusion": conclusion,
                "status": "COMPLETED", "detailsUrl": null, "checkSuite": {"workflowRun": run}})
        };
        let of = |workflow: Value, id: u64, event: &str| json!({"databaseId": id, "event": event, "workflow": workflow});
        let run = |id: u64, workflow: &str, event: &str| {
            of(json!({"id": workflow, "name": workflow}), id, event)
        };
        let contexts = [
            check("test", "CANCELLED", run(1, "ci", "pull_request")),
            check("lint", "SUCCESS", run(1, "ci", "pull_request")),
            check("test", "SUCCESS", run(2, "ci", "pull_request")),
            // Two of a name in one run, as a matrix can have.
            check("test", "FAILURE", run(2, "ci", "pull_request")),
            check("test", "SKIPPED", run(1, "ci", "push")),
            check("test", "NEUTRAL", run(1, "docs", "pull_request")),
            // Another file's workflow that took the name.
            check(
                "lint",
                "NEUTRAL",
                of(json!({"id": "new", "name": "ci"}), 9, "pull_request"),
            ),
            // Of another app than Actions, or a run the token cannot read.
            check("test", "TIMED_OUT", Value::Null),
            check("test", "STALE", Value::Null),
        ];
        let checks = timeline::latest_checks(&contexts);
        let states: Vec<(&str, &str)> = (checks.iter())
            .map(|c| (c.name.as_str(), c.state.as_str()))
            .collect();
        assert_eq!(
            states,
            [
                ("lint", "success"),
                ("test", "success"),
                ("test", "failure"),
                ("test", "skipped"),
                ("test", "neutral"),
                ("lint", "neutral"),
                ("test", "timed_out"),
                ("test", "stale"),
            ]
        );
        // Those that share a name are told apart by their workflow and event.
        let shown: Vec<&str> = checks.iter().map(Check::shown).collect();
        assert_eq!(
            shown,
            [
                "ci / lint (pull_request)",
                "ci / test (pull_request)",
                "ci / test (pull_request)",
                "ci / test (push)",
                "docs / test (pull_request)",
                "ci / lint (pull_request)",
                "test",
                "test",
            ]
        );
    }

    #[test]
    fn checks_reviewers_labels_and_the_timeline_are_read() {
        let at = "2026-12-01T00:00:00Z";
        let actor = json!({"login": "ann"});
        let mut first = json!({"data": {"repository": {"pullRequest": {
            "id": "PR_12", "number": 12, "title": "Fix", "body": "", "url": "u",
            "state": "OPEN", "isDraft": false, "author": {"login": "ann"},
            "baseRefName": "main", "headRefName": "fix", "baseRefOid": "b0", "headRefOid": "h0",
            "headRepository": {"nameWithOwner": "ann/n"},
            "additions": 1, "deletions": 1,
            "files": {"pageInfo": {"hasNextPage": false}, "nodes": []},
            "labels": {"nodes": [{"id": "L1", "name": "bug", "color": "d73a4a"}]},
            "latestReviews": {"nodes": [
                {"author": {"login": "bob", "id": "U_bob"}, "state": "CHANGES_REQUESTED"},
                {"author": {"login": "cy", "id": "U_cy"}, "state": "COMMENTED"},
                {"author": {"login": "di", "id": "U_di"}, "state": "COMMENTED"},
                {"author": {"__typename": "Bot", "login": "copilot-pull-request-reviewer"}, "state": "COMMENTED"},
                {"author": {"__typename": "Bot", "login": "github-actions"}, "state": "COMMENTED"}]},
            "reviewRequests": {"nodes": [
                {"requestedReviewer": {"login": "bob", "id": "U_bob"}},
                {"requestedReviewer": {"__typename": "Bot", "login": "robot"}},
                {"requestedReviewer": {"__typename": "Team", "name": "core", "combinedSlug": "acme/core"}}]},
            "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "FAILURE",
                "contexts": {"nodes": [
                    {"__typename": "CheckRun", "name": "test", "conclusion": "FAILURE", "status": "COMPLETED", "detailsUrl": "d"},
                    {"__typename": "CheckRun", "name": "lint", "conclusion": null, "status": "IN_PROGRESS", "detailsUrl": null},
                    {"__typename": "StatusContext", "context": "ci/legacy", "state": "SUCCESS", "targetUrl": "t"}]}}}}]},
            "timelineItems": {"pageInfo": {"hasNextPage": true, "endCursor": "e1"}, "nodes": [
                {"__typename": "PullRequestCommit", "commit": {"oid": "c1", "messageHeadline": "fix it",
                    "committedDate": at, "author": {"name": "Ann", "user": null}}},
                {"__typename": "HeadRefForcePushedEvent", "createdAt": at, "actor": actor,
                    "beforeCommit": {"oid": "c1"}, "afterCommit": {"oid": "c2"}},
                {"__typename": "PullRequestReview", "id": "R1", "submittedAt": at, "createdAt": at,
                    "author": {"login": "bob"}, "state": "CHANGES_REQUESTED", "body": "no", "url": "r",
                    "viewerCanUpdate": true, "isMinimized": true, "minimizedReason": "resolved",
                    "viewerCanMinimize": true, "reactionGroups": [{"content": "HEART",
                        "viewerHasReacted": true, "reactors": {"totalCount": 2}}]},
                {"__typename": "PullRequestReview", "id": "R2", "submittedAt": null, "createdAt": at,
                    "author": {"login": "me"}, "state": "PENDING", "body": "", "url": "r"},
                {"__typename": "SomethingNew", "createdAt": at},
                {"__typename": "LabeledEvent", "createdAt": at, "actor": actor, "label": {"name": "bug"}}]},
        }}}});
        first["data"]["repository"]["pullRequest"]["assignees"] =
            json!({"nodes": [{"id": "U_cy", "login": "cy"}]});
        // Set apart: the macro nests too deep with them in it.
        first["data"]["repository"]["pullRequest"]["latestOpinionatedReviews"] = json!({"nodes": [
            {"author": {"login": "bob"}, "state": "CHANGES_REQUESTED"},
            {"author": {"login": "cy"}, "state": "APPROVED"}]});
        let second = json!({"data": {"repository": {"pullRequest": {"timelineItems": {
            "pageInfo": {"hasNextPage": false, "endCursor": null}, "nodes": [
                {"__typename": "IssueComment", "id": "IC1", "createdAt": at, "author": actor, "body": "ok", "url": "c"},
                {"__typename": "ReviewRequestedEvent", "createdAt": at, "actor": actor,
                    "requestedReviewer": {"name": "core"}},
                {"__typename": "RenamedTitleEvent", "createdAt": at, "actor": actor,
                    "previousTitle": "Fx", "currentTitle": "Fix"},
                {"__typename": "MergedEvent", "createdAt": at, "actor": actor, "commit": {"oid": "m1"}}]}}}}});
        let sent = Arc::new(Mutex::new(Vec::new()));
        let mut client = Client::new(transport(vec![first, second], sent.clone()));
        let pull = client.pull_request(&repository(), 12).unwrap();
        assert_eq!(pull.head_repository.as_deref(), Some("ann/n"));
        assert_eq!(
            pull.labels,
            [Label {
                id: "L1".into(),
                name: "bug".into(),
                color: "d73a4a".into()
            }]
        );
        let assignees: Vec<&str> = pull.assignees.iter().map(|a| &*a.login).collect();
        assert_eq!(assignees, ["cy"]);
        let reviewer = |name: &str, state: Option<&str>, user: Option<&str>| Reviewer {
            name: name.into(),
            state: state.map(Into::into),
            user_id: user.map(Into::into),
            still_against: name == "bob",
        };
        assert_eq!(
            pull.reviewers,
            [
                reviewer("cy", Some("approved"), Some("U_cy")),
                reviewer("di", Some("commented"), Some("U_di")),
                reviewer(
                    "Copilot",
                    Some("commented"),
                    Some("copilot-pull-request-reviewer[bot]")
                ),
                reviewer("github-actions", Some("commented"), None),
                reviewer("bob", None, Some("U_bob")),
                reviewer("robot", None, Some("robot[bot]")),
                reviewer("core", None, Some("acme/core"))
            ],
            "an approval stands past a comment; one asked to review again shows as \
             requested and still asks for changes; not every bot that reviews can be asked to"
        );
        assert_eq!(pull.checks_state.as_deref(), Some("failure"));
        let checks: Vec<(&str, &str)> = pull
            .checks
            .iter()
            .map(|c| (c.name.as_str(), c.state.as_str()))
            .collect();
        assert_eq!(
            checks,
            [
                ("test", "failure"),
                ("lint", "pending"),
                ("ci/legacy", "success")
            ]
        );
        let events: Vec<(Option<&str>, &Event)> = pull
            .timeline
            .iter()
            .map(|i| (i.actor.as_deref(), &i.event))
            .collect();
        assert_eq!(
            events,
            [
                (
                    Some("Ann"),
                    &Event::Commit {
                        oid: "c1".into(),
                        headline: "fix it".into()
                    }
                ),
                (
                    Some("ann"),
                    &Event::ForcePushed {
                        before: Some("c1".into()),
                        after: Some("c2".into())
                    }
                ),
                (
                    Some("bob"),
                    &Event::Review {
                        id: "R1".into(),
                        state: "changes_requested".into(),
                        body: "no".into(),
                        url: "r".into(),
                        can_edit: true,
                        hiding: Hiding {
                            allowed: true,
                            hidden: Some("resolved".into()),
                        },
                        reactions: vec![Reaction {
                            content: "heart".into(),
                            count: 2,
                            viewer: true,
                        }],
                    }
                ),
                (
                    Some("ann"),
                    &Event::Labeled {
                        label: "bug".into(),
                        color: String::new(),
                    }
                ),
                (
                    Some("ann"),
                    &Event::Comment {
                        id: "IC1".into(),
                        body: "ok".into(),
                        url: "c".into(),
                        can_edit: false,
                        can_delete: false,
                        hiding: Default::default(),
                        reactions: vec![],
                    }
                ),
                (
                    Some("ann"),
                    &Event::ReviewRequested {
                        reviewer: Some("core".into())
                    }
                ),
                (
                    Some("ann"),
                    &Event::Renamed {
                        from: "Fx".into(),
                        to: "Fix".into()
                    }
                ),
                (
                    Some("ann"),
                    &Event::Merged {
                        commit: Some("m1".into())
                    }
                ),
            ],
            "pending reviews and unknown events are skipped"
        );
        let sent = sent.lock().unwrap();
        assert_eq!(sent[1]["variables"]["after"], "e1");
        assert!(sent[1]["query"].as_str().unwrap().contains("timelineItems"));
        // Events serialize with their kind beside their time and actor.
        assert_eq!(
            serde_json::to_value(&pull.timeline[7]).unwrap(),
            json!({"at": at, "actor": "ann", "kind": "merged", "commit": "m1"})
        );
    }

    #[test]
    fn pull_requests_are_listed_by_review_requested_and_mine() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let pull = |n: u64, draft| {
            json!({"number": n, "title": format!("T{n}"), "url": format!("u{n}"),
                "isDraft": draft, "updatedAt": "2026-12-07T00:00:00Z", "author": {"login": "a"},
                "state": "OPEN", "mergeable": if draft { "CONFLICTING" } else { "MERGEABLE" },
                "additions": 4, "deletions": 1, "comments": {"totalCount": 2},
                "baseRefName": "main", "headRefName": format!("b{n}"),
                "latestOpinionatedReviews": {"nodes": [
                    {"state": "APPROVED"}, {"state": "CHANGES_REQUESTED"}, {"state": "APPROVED"},
                    {"state": "DISMISSED"}]},
                "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "FAILURE"}}}]}})
        };
        let mut unchecked = pull(5, true);
        unchecked["commits"]["nodes"][0]["commit"]["statusCheckRollup"] = json!(null);
        // A token that may not read the checks lists the pull requests without them.
        let path = json!([
            "mine",
            "nodes",
            0,
            "commits",
            "nodes",
            0,
            "commit",
            "statusCheckRollup"
        ]);
        // Of those reviewed: pushed to since, as it was reviewed, a review not sent, and one of a
        // commit that is gone.
        let reviewed = |n: u64, state: &str, commit: Value| {
            let mut pull = pull(n, false);
            pull["headRefOid"] = json!("h1");
            pull["viewerLatestReview"] = json!({"state": state, "commit": commit});
            pull
        };
        let reviewed = [
            reviewed(7, "APPROVED", json!({"oid": "h0"})),
            reviewed(8, "COMMENTED", json!({"oid": "h1"})),
            reviewed(9, "PENDING", json!({"oid": "h0"})),
            reviewed(10, "CHANGES_REQUESTED", json!(null)),
        ];
        let pages = vec![json!({"data": {
            "requested": {"nodes": [pull(3, false), {}]},
            "reviewed": {"nodes": reviewed},
            "mine": {"nodes": [unchecked]},
        }, "errors": [{"message": "Resource not accessible", "path": path}]})];
        let mut client = Client::new(transport(pages, sent.clone()));
        let repository = Repository::new("o", "n");
        let lists = client.pulls(&repository).unwrap();
        assert_eq!(
            lists.review_requested,
            [PullSummary {
                number: 3,
                title: "T3".into(),
                author: Some("a".into()),
                draft: false,
                updated_at: "2026-12-07T00:00:00Z".into(),
                url: "u3".into(),
                state: Some(PullState::Open),
                lines: Some((4, 1)),
                comments: 2,
                conflicts: false,
                reviews: Reviews {
                    approved: 2,
                    changes_requested: 1,
                },
                checks_state: Some("failure".into()),
                branches: Some(Branches {
                    base: "main".into(),
                    head: "b3".into(),
                    apart: false,
                }),
                stack: None,
            }]
        );
        assert_eq!(lists.mine.len(), 1);
        assert!(lists.mine[0].draft);
        let pushed: Vec<u64> = lists.pushed.iter().map(|p| p.number).collect();
        assert_eq!(pushed, [7, 10]);
        let sent = sent.lock().unwrap();
        assert_eq!(
            sent[0]["variables"],
            json!({
                "requested": "repo:o/n is:pr is:open review-requested:@me sort:updated-desc",
                "reviewed": "repo:o/n is:pr is:open reviewed-by:@me -author:@me \
                             -review-requested:@me sort:updated-desc",
                "mine": "repo:o/n is:pr is:open author:@me sort:updated-desc",
            })
        );
        let shorter = PullLists {
            pushed: lists.pushed[..1].to_vec(),
            ..lists
        };
        assert_eq!(
            shorter.text(),
            "Review requested:\n  #3 T3 (a) 2 approved, 1 requesting changes, checks fail\n\n\
             Pushed since your review:\n  #7 T7 (a) 2 approved, 1 requesting changes, checks fail\n\n\
             Mine:\n  #5 T5 (a) 2 approved, 1 requesting changes, conflicts, draft\n\n\
             Recently viewed:\n  none\n"
        );
        assert_eq!(
            PullLists::default().text(),
            "Review requested:\n  none\n\nMine:\n  none\n\nRecently viewed:\n  none\n"
        );
    }

    #[test]
    fn the_viewed_pull_requests_are_read_as_they_are_now() {
        let viewed = |number: u64| PullSummary {
            number,
            title: "as it was".into(),
            ..Default::default()
        };
        let page = json!({"data": {"repository": {
            "p4": {"number": 4, "title": "as it is", "state": "MERGED", "isDraft": false},
            "p5": null,
        }}, "errors": [{"message": "Could not resolve", "path": ["repository", "p5"]}]});
        let sent = Arc::new(Mutex::new(Vec::new()));
        let mut client = Client::new(transport(vec![page], sent.clone()));
        let repository = Repository::new("o", "n");
        let read = client.viewed(&repository, vec![viewed(4), viewed(5)]);
        let lines: Vec<String> = read.iter().map(PullSummary::line).collect();
        assert_eq!(lines, ["#4 as it is merged", "#5 as it was"]);

        // Refused, they stay; and none are asked for when there are none.
        let refuses = |_: Value| Err("offline".into());
        let mut client = Client::new(Box::new(refuses));
        assert_eq!(client.viewed(&repository, vec![viewed(4)]), [viewed(4)]);
        let mut client = Client::new(transport(Vec::new(), sent.clone()));
        assert_eq!(client.viewed(&repository, Vec::new()), []);
        assert_eq!(sent.lock().unwrap().len(), 1);
    }

    #[test]
    fn review_requests_of_every_repository_are_searched() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let reviewed = |number: u64, commit: &str| {
            json!({"number": number, "title": "T", "url": "u", "state": "OPEN", "headRefOid": "h1",
                "viewerLatestReview": {"state": "APPROVED", "commit": {"oid": commit}},
                "repository": {"name": "tool", "owner": {"login": "them"}}})
        };
        let reviewed = [reviewed(1, "h1"), reviewed(2, "h0"), reviewed(3, "h0")];
        let page = json!({"data": {"s1": {"issueCount": 3, "nodes": reviewed},
            "s0": {"issueCount": 9, "nodes": [
            {"number": 7, "title": "Crash", "url": "u7", "state": "OPEN", "updatedAt": "t",
             "author": {"login": "ann"}, "labels": {"nodes": []},
             "comments": {"totalCount": 1},
             "repository": {"name": "tool", "owner": {"login": "them"}}},
            {},
        ]}}});
        let mut client = Client::new(transport(vec![page], sent.clone()));
        let concerns = [Concern::Review, Concern::Reviewed];
        let read = client.concerning(&concerns, 30).unwrap();
        assert_eq!((read[0].total, read[0].pulls.len()), (9, 1));
        let (repository, item) = &read[0].pulls[0];
        assert_eq!(repository.to_string(), "them/tool");
        assert_eq!((item.number, item.comments, item.pushed), (7, 1, false));
        let reviewed = read[1].pulls.iter().map(|(_, i)| (i.number, i.pushed));
        let reviewed: Vec<_> = reviewed.collect();
        assert_eq!(
            reviewed,
            [(2, true), (3, true), (1, false)],
            "those pushed to first"
        );
        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), 1, "both in one request");
        let asked = json!({
            "q0": "is:pr is:open review-requested:@me archived:false sort:updated-desc",
            "q1": "is:pr is:open reviewed-by:@me -author:@me -review-requested:@me \
                   archived:false sort:updated-desc",
            "limit": 30,
        });
        assert_eq!(sent[0]["variables"], asked);
    }

    #[test]
    fn pull_requests_of_every_repository_are_searched_by_text() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let page = json!({"data": {"s0": {"issueCount": 60, "nodes": [
            {"number": 7, "title": "Crash", "url": "u7", "state": "MERGED",
             "repository": {"name": "tool", "owner": {"login": "acme"}}}]}}});
        let mut client = Client::new(transport(vec![page], sent.clone()));
        let found = client.pulls_matching("org:acme  is:merged", 50).unwrap();
        assert_eq!((found.total, found.pulls.len()), (60, 1));
        assert_eq!(found.pulls[0].0.to_string(), "acme/tool");
        assert_eq!(found.pulls[0].1.state, "merged");
        let sent = sent.lock().unwrap();
        let asked = "is:pr org:acme is:merged archived:false sort:updated-desc";
        assert_eq!(sent[0]["variables"]["q0"], asked);

        for (text, q) in [
            (
                "crash repo:a/b label:bug",
                "is:pr is:open crash repo:a/b label:bug archived:false sort:updated-desc",
            ),
            (
                "is:issue type:issue IS:PR org: State:closed -archived:true sort:created",
                "is:pr State:closed -archived:true sort:created",
            ),
            (
                "-is:open",
                "is:pr -is:open archived:false sort:updated-desc",
            ),
        ] {
            assert_eq!(across_query(text), q);
        }
        assert_eq!(
            across_page("org:a", "ghe.example.com"),
            "https://ghe.example.com/pulls?q=\
             is%3Apr%20is%3Aopen%20org%3Aa%20archived%3Afalse%20sort%3Aupdated-desc"
        );
    }

    #[test]
    fn pull_requests_and_issues_are_searched_by_state_and_text() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let page = json!({"data": {"search": {"nodes": [
            {"number": 7, "title": "Crash", "url": "u7", "state": "OPEN", "updatedAt": "t",
             "author": {"login": "ann"}, "labels": {"nodes": [{"name": "bug", "color": "d73a4a"}]},
             "comments": {"totalCount": 3}},
            {},
            {"number": 6, "title": "Add", "url": "u6", "state": "MERGED", "isDraft": false,
             "updatedAt": "s", "author": null, "labels": {"nodes": []},
             "comments": {"totalCount": 0},
             "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "PENDING"}}}]}},
        ]}}});
        let mut paged = page.clone();
        paged["data"]["search"]["pageInfo"] = json!({"hasNextPage": true, "endCursor": "c2"});
        let mut client = Client::new(transport(vec![page, paged], sent.clone()));
        let repository = Repository::new("o", "n");
        let found = client
            .items(
                &repository,
                Kind::Issues,
                Open::Open,
                " label:bug repo:x/y Org:z is:pr crash author: ",
                Page::first(30),
            )
            .unwrap();
        assert_eq!(
            (found.items.len(), found.total, found.next.clone()),
            (2, 2, None),
            "no count: those read; no page info: no more"
        );
        assert_eq!(found.count(), "2 results");
        assert_eq!(results(50, 1234), "50 of 1234 results");
        assert_eq!(results(1, 1), "1 result");
        let found = found.items;
        assert_eq!(
            found[0],
            Item {
                number: 7,
                title: "Crash".into(),
                author: Some("ann".into()),
                state: "open".into(),
                state_reason: None,
                draft: false,
                labels: vec!["bug".into()],
                label_colors: vec!["d73a4a".into()],
                comments: 3,
                updated_at: "t".into(),
                url: "u7".into(),
                ..Item::default()
            }
        );
        assert_eq!(found[0].line(), "#7 Crash (ann) [bug] 3 comments");
        assert_eq!(found[1].line(), "#6 Add checks running, merged");
        let named = Item {
            author: Some("ann (Ann Example)".into()),
            comments: 1,
            conflicts: true,
            ..found[0].clone()
        };
        assert_eq!(named.line(), "#7 Crash (ann) [bug] 1 comment, conflicts");
        let page = Page {
            limit: 500,
            after: Some("c1".into()),
        };
        let more = client
            .items(&repository, Kind::Pulls, Open::All, "", page)
            .unwrap();
        assert_eq!(more.next.as_deref(), Some("c2"), "GitHub has more");
        let sent = sent.lock().unwrap();
        assert_eq!(
            sent[0]["variables"],
            json!({"q": "repo:o/n is:issue is:open label:bug crash sort:updated-desc",
                   "limit": 30, "after": null})
        );
        assert_eq!(
            sent[1]["variables"],
            json!({"q": "repo:o/n is:pr sort:updated-desc", "limit": 100, "after": "c1"})
        );
    }

    #[test]
    fn an_issue_is_closed_as_a_duplicate_of_one_there_is() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let found = |id: &str| json!({"data": {"repository": {"issue": {"id": id}}}});
        let gone = json!({"data": {"repository": {"issue": null}}, "errors": [{"message":
            "Could not resolve to an Issue with the number of 9."}]});
        let answers = vec![found("I_4"), json!({"data": {}}), gone, found("I_7")];
        let mut client = Client::new(transport(answers, sent.clone()));
        let repository = Repository::new("o", "n");
        client.close_as_duplicate("I_7", &repository, 4).unwrap();
        assert_eq!(
            client.close_as_duplicate("I_7", &repository, 9),
            Err("there is no issue #9 in the repository".into())
        );
        assert_eq!(
            client.close_as_duplicate("I_7", &repository, 7),
            Err("an issue cannot be a duplicate of itself".into())
        );
        let sent = sent.lock().unwrap();
        assert_eq!(sent[1]["variables"], json!({"issue": "I_7", "of": "I_4"}));
        assert_eq!(sent.len(), 4, "nothing is closed without the other");
    }

    #[test]
    fn issues_are_read_with_every_page_of_comments_and_events() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let comment = |id: &str| {
            json!({"__typename": "IssueComment", "id": id, "createdAt": "t",
                "author": {"login": "bob"}, "body": format!("says {id}"), "url": "c"})
        };
        let pages = vec![
            json!({"data": {"repository": {"issue": {
                "id": "I_1", "number": 7, "title": "Crash", "body": "It crashes", "url": "u",
                "state": "CLOSED", "stateReason": "NOT_PLANNED", "viewerDidAuthor": false,
                "createdAt": "s", "author": {"login": "ann", "name": "Ann"},
                "labels": {"nodes": [{"id": "L1", "name": "bug"}]}, "assignees": {"nodes": [{"login": "cy"}]},
                "comments": {"pageInfo": {"hasNextPage": true, "endCursor": "c1"},
                    "nodes": [comment("IC_1")]},
                "timelineItems": {"pageInfo": {"hasNextPage": true, "endCursor": "e1"}, "nodes": [
                    {"__typename": "LabeledEvent", "createdAt": "t", "actor": {"login": "bob"},
                     "label": {"name": "bug"}}]},
            }, "viewerPermission": "READ"}}}),
            json!({"data": {"repository": {"issue": {
                "comments": {"pageInfo": {"hasNextPage": false}, "nodes": [comment("IC_2")]},
                "timelineItems": {"pageInfo": {"hasNextPage": true, "endCursor": "e2"}, "nodes": []},
            }}}}),
            // One the token may not read all of is read without that.
            json!({"data": {"repository": {"issue": {
                "timelineItems": {"pageInfo": {"hasNextPage": false}, "nodes": [
                    {"__typename": "ClosedEvent", "createdAt": "t", "actor": {"login": "bob"},
                     "stateReason": "NOT_PLANNED", "closer": null}]},
            }}}, "errors": [{"message": "Resource protected",
                "path": ["repository", "issue", "timelineItems", "nodes", 0, "closer"]}]}),
            json!({"data": {"repository": {"issue": null}}}),
        ];
        let mut client = Client::new(transport(pages, sent.clone()));
        let repository = Repository::new("o", "n");
        let issue = client.issue(&repository, 7).unwrap();
        assert_eq!(
            (
                issue.id.as_str(),
                issue.title.as_str(),
                issue.state.as_str(),
                issue.author.as_deref(),
                issue.labels.clone(),
                issue.assignees.clone(),
            ),
            (
                "I_1",
                "Crash",
                "closed",
                Some("ann (Ann)"),
                vec!["bug".to_string()],
                vec!["cy".to_string()]
            )
        );
        assert_eq!(issue.label_ids, ["L1"]);
        assert_eq!(issue.state_reason.as_deref(), Some("not planned"));
        assert!(!issue.may_triage() && !issue.may_close());
        let own = Issue {
            viewers: true,
            ..issue.clone()
        };
        assert!(!own.may_triage() && own.may_close());
        let helper = Issue {
            permission: "triage".into(),
            ..issue.clone()
        };
        assert!(helper.may_triage() && helper.may_close());
        let happened: Vec<_> = issue.events.iter().map(TimelineItem::summary).collect();
        assert_eq!(
            happened,
            ["bob added the label bug", "bob closed it as not planned"]
        );
        let bodies: Vec<_> = issue
            .comments
            .iter()
            .map(|c| match &c.event {
                Event::Comment { body, .. } => (c.actor.clone(), body.clone()),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            bodies,
            [
                (Some("bob".into()), "says IC_1".into()),
                (Some("bob".into()), "says IC_2".into())
            ]
        );
        assert_eq!(
            client.issue(&repository, 8),
            Err("no issue o/n#8".to_string())
        );
        let sent = sent.lock().unwrap();
        let pages: Vec<_> = (sent.iter())
            .map(|sent| {
                let v = &sent["variables"];
                (
                    v["after"].as_str(),
                    v["moreComments"] == true,
                    v["events"].as_str(),
                    v["moreEvents"] == true,
                )
            })
            .collect();
        assert_eq!(
            pages,
            [
                (None, true, None, true),
                (Some("c1"), true, Some("e1"), true),
                (None, false, Some("e2"), true),
                (None, true, None, true),
            ]
        );
        assert_eq!(sent[3]["variables"]["number"], 8);
    }

    #[test]
    fn rate_limits_say_how_long_to_wait() {
        let now = 1_000;
        assert_eq!(rate_limit_wait(403, Some(30), None, None, now), Some(30));
        assert_eq!(
            rate_limit_wait(429, None, Some(0), Some(1_600), now),
            Some(600)
        );
        assert_eq!(
            rate_limit_wait(403, None, Some(5), Some(1_600), now),
            None,
            "a 403 with limit left is not about the rate"
        );
        assert_eq!(rate_limit_wait(500, Some(30), None, None, now), None);
        assert_eq!(minutes(0), "1 minute");
        assert_eq!(minutes(61), "2 minutes");

        // A spent GraphQL limit: its error says when, others stay as they are.
        let mut answer = json!({"data": null, "errors": [
            {"type": "RATE_LIMITED", "message": "API rate limit exceeded"},
            {"type": "NOT_FOUND", "message": "gone"}]});
        note_rate_limit(&mut answer, Some(90));
        assert_eq!(
            answer["errors"][0]["message"],
            "API rate limit exceeded; try again in 2 minutes"
        );
        assert_eq!(answer["errors"][1]["message"], "gone");
        let mut client = Client::new(transport(vec![answer], Arc::default()));
        let read = client.graphql("query { viewer { login } }", Value::Null);
        assert!(
            read.unwrap_err()
                .starts_with("API rate limit exceeded; try again in 2 minutes")
        );
    }

    #[test]
    fn a_connection_reads_its_token_once() {
        static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        fn read(host: &str) -> Result<String, String> {
            READS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(format!("token of {host}"))
        }
        let reads = || READS.load(std::sync::atomic::Ordering::SeqCst);
        let connection = Connection::with_token(read);
        connection.client(GITHUB).unwrap();
        connection.client("GitHub.com").unwrap();
        assert_eq!(reads(), 1);
        // Another host's is its own, read once too.
        let other = connection.client("ghe.example.com").unwrap();
        connection.client("ghe.example.com").unwrap();
        assert_eq!((reads(), other.host()), (2, "ghe.example.com"));
        let kept = connection.tokens.lock().unwrap().clone();
        assert_eq!(kept["ghe.example.com"].0, "token of ghe.example.com");
        assert_eq!(kept[GITHUB].0, "token of github.com");
        connection.tokens.lock().unwrap().clear();
        connection.client(GITHUB).unwrap();
        assert_eq!(reads(), 3);
        // An old one is read again: a GitHub App's expires, and reading renews it.
        let read = kept[GITHUB].1;
        let soon = read + Connection::TOKEN_KEPT - Duration::from_secs(1);
        connection.token_at(GITHUB, soon).unwrap();
        assert_eq!(reads(), 3);
        connection
            .token_at(GITHUB, soon + Duration::from_secs(60))
            .unwrap();
        assert_eq!(reads(), 4);
        let failing = Connection::with_token(|_| Err("no GitHub token".into()));
        assert_eq!(
            failing.client(GITHUB).err().as_deref(),
            Some("no GitHub token")
        );
    }

    #[test]
    fn an_app_s_refusal_says_to_install_it() {
        let answer = json!({"data": null, "errors": [
            {"message": "Resource not accessible by integration", "path": ["markFileAsViewed"]}]});
        let mut client = Client::new(transport(vec![answer], Arc::default()));
        let refused = client.graphql("mutation { x }", Value::Null).unwrap_err();
        assert_eq!(
            refused,
            "the GitHub App is not installed on this repository, or may not do this there: \
             install the GitHub App at https://github.com/apps/detente-app/installations/new, or \
             use another token (see https://jaemk.github.io/detente/guide/github-token.html\
             #where-the-app-cannot-be-installed)"
        );
        let unseen = "Could not resolve to a Repository with the name 'o/secret'.";
        assert_eq!(
            explained(unseen, GITHUB),
            "there is no repository o/secret, or it is private and the token may not read it: \
             install the GitHub App at https://github.com/apps/detente-app/installations/new, or \
             use another token (see https://jaemk.github.io/detente/guide/github-token.html\
             #where-the-app-cannot-be-installed)"
        );
        assert_eq!(explained("Bad credentials", GITHUB), "Bad credentials");
        for (what, said) in [
            ("a PullRequest", "pull request"),
            ("an Issue", "issue"),
            ("an issue or pull request", "issue or pull request"),
        ] {
            let error = format!("Could not resolve to {what} with the number of 9.");
            let said = format!("there is no {said} #9 in the repository");
            assert_eq!(explained(&error, GITHUB), said);
        }
        let rest = "GitHub answered 403 Forbidden: Resource not accessible by integration";
        assert!(
            explained(rest, "ghe.example.com")
                .contains("install the GitHub App at https://ghe.example.com/apps/detente-app/")
        );
        assert_eq!(kind_of("ghp_abc"), Kept::Personal);
        let app = crate::github_app::AppToken {
            token: "t".into(),
            expires: Some(9),
            refresh: None,
            client_id: "c".into(),
        };
        assert_eq!(kind_of(&app.to_stored()), Kept::App { expires: Some(9) });
    }

    #[test]
    fn a_request_is_sent_again_with_a_new_token_after_a_401() {
        static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        fn read(_: &str) -> Result<String, String> {
            let n = READS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            // The third read finds the same token again: nothing replaced it.
            Ok(format!("t{}", n.min(1)))
        }
        // Another one each time.
        fn read_new(_: &str) -> Result<String, String> {
            static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = READS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(format!("n{n}"))
        }
        let unknown = || Refused {
            message: "GitHub answered 401 Unauthorized: Bad credentials".into(),
            unauthorized: true,
            refused: true,
        };
        let connection = Connection::with_token(read);
        let sent = std::cell::RefCell::new(Vec::new());
        let send = |token: &str| {
            sent.borrow_mut().push(token.to_owned());
            match token {
                "t0" => Err(unknown()),
                _ => Ok(7),
            }
        };
        assert_eq!(connection.sent(GITHUB, send), Ok(7));
        assert_eq!(*sent.borrow(), ["t0", "t1"]);
        // The new one is kept for what follows.
        assert_eq!(connection.sent(GITHUB, send), Ok(7));
        assert_eq!(sent.borrow().len(), 3);
        // Refused with the new one too, or with no other to read: said, sent no more.
        sent.borrow_mut().clear();
        let never = |token: &str| {
            sent.borrow_mut().push(token.to_owned());
            Err::<u8, _>(unknown())
        };
        let said = "GitHub does not take the token any more (401 Unauthorized: Bad credentials): \
                    run `detente auth login`";
        assert_eq!(connection.sent(GITHUB, never), Err(said.into()));
        // What waits to be sent waits for a token that is taken.
        assert_eq!(Failure::of(said), Failure::NotNow);
        assert_eq!(*sent.borrow(), ["t1"], "the token read again is the same");
        let replaced = Connection::with_token(read_new);
        assert_eq!(
            replaced.sent("ghe.example.com", |_| Err::<u8, _>(unknown())),
            Err(said.replace("login`", "login --host ghe.example.com`")),
            "nor the one that took its place"
        );
        // With none to read any more, why is said.
        static KEPT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
        let ended = Connection::with_token(|_| {
            match KEPT.swap(false, std::sync::atomic::Ordering::SeqCst) {
                true => Ok("t0".into()),
                false => Err("the GitHub sign in expired".into()),
            }
        });
        assert_eq!(Failure::of("the GitHub sign in expired"), Failure::NotNow);
        assert_eq!(Failure::of("no GitHub token in PAT"), Failure::NotNow);
        assert_eq!(
            ended.sent(GITHUB, |_| Err::<u8, _>(unknown())),
            Err("the GitHub sign in expired".into())
        );
        // Other failures are not sent again.
        let down = |_: &str| {
            Err::<u8, _>(Refused {
                message: "could not reach GitHub".into(),
                unauthorized: false,
                refused: false,
            })
        };
        assert_eq!(
            connection.sent(GITHUB, down),
            Err("could not reach GitHub".into())
        );
    }

    #[test]
    fn an_issue_is_opened_with_what_its_repository_offers() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let repository = |enabled: bool| {
            json!({"data": {"viewer": {"id": "U_me", "login": "me"}, "repository": {"id": "R_1",
                "hasIssuesEnabled": enabled, "viewerPermission": "READ",
                "issueTemplates": [
                    {"name": "Bug", "about": "It fails", "title": "bug: ", "body": "## Seen",
                     "labels": {"nodes": [{"id": "L1", "name": "bug", "color": "d73a4a"}]},
                     "assignees": {"nodes": [{"id": "U_al", "login": "al"}]}},
                    {"name": "Idea", "about": null, "title": null, "body": null}]}}})
        };
        let pages = vec![
            repository(true),
            repository(false),
            json!({"data": {"repository": null}}),
            json!({"data": {"createIssue": {"issue": {"number": 7}}}}),
            json!({"data": {"createIssue": null}}),
        ];
        let mut client = Client::new(transport(pages, sent.clone()));
        let at = Repository::new("o", "n");
        let person = |id: &str, login: &str| Person {
            id: id.into(),
            login: login.into(),
        };
        let bug = IssueTemplate {
            name: "Bug".into(),
            about: "It fails".into(),
            title: "bug: ".into(),
            body: "## Seen".into(),
            labels: vec![Label {
                id: "L1".into(),
                name: "bug".into(),
                color: "d73a4a".into(),
            }],
            assignees: vec![person("U_al", "al")],
        };
        let idea = IssueTemplate {
            name: "Idea".into(),
            ..Default::default()
        };
        let mut target = IssueTarget {
            id: "R_1".into(),
            templates: vec![bug, idea],
            permission: "read".into(),
            viewer: Some(person("U_me", "me")),
        };
        assert_eq!(client.issue_target(&at).as_ref(), Ok(&target));
        assert!(!target.may_triage());
        target.permission = "triage".into();
        assert!(target.may_triage());
        target.permission.clear();
        assert!(target.may_triage(), "it is not known");
        assert_eq!(
            client.issue_target(&at),
            Err("issues are turned off for o/n".into())
        );
        assert_eq!(client.issue_target(&at), Err("no repository o/n".into()));
        let issue = NewIssue {
            title: "Fix".into(),
            body: "Text".into(),
            labels: vec!["L1".into()],
            assignees: vec!["U_al".into()],
            template: Some("Bug".into()),
        };
        assert_eq!(client.create_issue("R_1", &issue), Ok(7));
        assert_eq!(
            client.create_issue("R_1", &NewIssue::default()),
            Err("GitHub did not say what it opened".into())
        );
        let sent = sent.lock().unwrap();
        assert!(sent[3]["query"].as_str().unwrap().contains("createIssue("));
        assert_eq!(
            sent[3]["variables"],
            json!({"repository": "R_1", "title": "Fix", "body": "Text", "labels": ["L1"],
                "assignees": ["U_al"], "template": "Bug"})
        );
    }

    #[test]
    fn an_issue_whose_answer_was_lost_is_looked_for() {
        const LOST: &str = "GitHub did not answer: timeout: global";
        let issue = NewIssue {
            title: "Fix".into(),
            body: "Text".into(),
            ..Default::default()
        };
        let listed = |number: u64, title: &str, body: &str, mine: bool, at: &str| {
            json!({"number": number, "title": title, "body": body, "viewerDidAuthor": mine,
                "createdAt": at})
        };
        let later = "2100-01-01T00:00:00Z";
        let others = [
            listed(9, "Fix", "Text", false, later),
            listed(8, "Fix it", "Text", true, later),
            listed(6, "Fix", "Text", true, "2026-01-01T00:00:00Z"),
        ];
        for (answer, ours, expected) in [
            (LOST, true, Ok(7)),
            (LOST, false, Err(LOST)),
            ("no such label", true, Err("no such label")),
        ] {
            let mut issues = others.to_vec();
            issues.extend(ours.then(|| listed(7, "Fix", "Text", true, later)));
            let mut client = Client::new(Box::new(move |body: Value| {
                match body["query"].as_str().unwrap().starts_with("mutation") {
                    true => Err(answer.into()),
                    false => Ok(json!({"data": {"node": {"issues": {"nodes": issues}}}})),
                }
            }));
            let opened = client.create_issue("R_1", &issue);
            assert_eq!(opened, expected.map_err(str::to_owned));
        }
    }

    #[test]
    fn issues_are_closed_reopened_and_labeled() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let pages = vec![
            json!({"data": {"closeIssue": {"clientMutationId": null}}}),
            json!({"data": {"reopenIssue": {"clientMutationId": null}}}),
            json!({"data": {"updateIssue": {"clientMutationId": null}}}),
            json!({"data": {"repository": {"labels": {
                "pageInfo": {"hasNextPage": true, "endCursor": "l1"},
                "nodes": [{"id": "L1", "name": "bug", "color": "d73a4a"}, {"name": "no id"}]}}}}),
            json!({"data": {"repository": {"labels": {
                "pageInfo": {"hasNextPage": false, "endCursor": null},
                "nodes": [{"id": "L2", "name": "ui"}]}}}}),
            json!({"data": {}}),
            json!({"data": {}}),
        ];
        let mut client = Client::new(transport(pages, sent.clone()));
        let repository = Repository::new("o", "n");
        client.close_issue("I_1", CloseReason::NotPlanned).unwrap();
        client.reopen_issue("I_1").unwrap();
        client.update_issue("I_1", Some("New"), None).unwrap();
        let label = |id: &str, name: &str, color: &str| Label {
            id: id.into(),
            name: name.into(),
            color: color.into(),
        };
        assert_eq!(
            client.repo_labels(&repository).unwrap(),
            [label("L1", "bug", "d73a4a"), label("L2", "ui", "")]
        );
        client.set_labels("I_1", &["L1".into()], true).unwrap();
        client.set_labels("I_1", &["L2".into()], false).unwrap();
        let sent = sent.lock().unwrap();
        let query = |i: usize| sent[i]["query"].as_str().unwrap().to_owned();
        assert!(query(0).contains("closeIssue(input: {issueId: $issue, stateReason: $reason})"));
        assert_eq!(sent[0]["variables"]["reason"], "NOT_PLANNED");
        assert!(query(1).contains("reopenIssue("));
        assert!(query(2).contains("updateIssue("));
        assert_eq!(
            sent[2]["variables"],
            json!({"issue": "I_1", "title": "New"}),
            "only what was changed"
        );
        assert_eq!(sent[3]["variables"]["after"], Value::Null);
        assert_eq!(sent[4]["variables"]["after"], "l1", "the next page");
        assert!(query(5).contains("addLabelsToLabelable("));
        assert!(query(6).contains("removeLabelsFromLabelable("));
        assert_eq!(sent[5]["variables"], json!({"to": "I_1", "labels": ["L1"]}));
    }

    #[test]
    fn top_level_comments_are_added() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let pages = vec![
            json!({"data": {"addComment": {"commentEdge": {"node": {"__typename": "IssueComment",
                "id": "IC_1", "createdAt": "2026-12-07T00:00:00Z", "author": {"login": "me"},
                "body": "ok", "url": "u", "viewerCanUpdate": true, "viewerCanDelete": true,
                "reactionGroups": [
                    {"content": "THUMBS_UP", "viewerHasReacted": true, "reactors": {"totalCount": 2}},
                    {"content": "EYES", "viewerHasReacted": false, "reactors": {"totalCount": 0}}]}}}}}),
            json!({"errors": [{"message": "no"}]}),
        ];
        let mut client = Client::new(transport(pages, sent.clone()));
        let item = client.add_comment("PR_1", "ok").unwrap();
        assert_eq!(item.actor.as_deref(), Some("me"));
        assert_eq!(
            item.event,
            Event::Comment {
                id: "IC_1".into(),
                body: "ok".into(),
                url: "u".into(),
                can_edit: true,
                can_delete: true,
                hiding: Default::default(),
                reactions: vec![Reaction {
                    content: "thumbs_up".into(),
                    count: 2,
                    viewer: true,
                }],
            },
            "kinds no one has are left out"
        );
        assert_eq!(client.add_comment("PR_1", "ok"), Err("no".into()));
        let sent = sent.lock().unwrap();
        assert!(
            sent[0]["query"]
                .as_str()
                .unwrap()
                .contains("addComment(input")
        );
        assert_eq!(sent[0]["variables"], json!({"pull": "PR_1", "body": "ok"}));
    }

    #[test]
    fn a_pull_request_is_looked_at_for_what_a_lost_answer_did() {
        let answers = Mutex::new(
            vec![
                json!({"node": {"state": "MERGED", "isDraft": false, "headRef": null,
                    "viewerCanDeleteHeadRef": false,
                    "headRepository": {"nameWithOwner": "o/n"}}}),
                json!({"node": {"state": "OPEN", "isDraft": true,
                    "headRef": {"id": "REF_1"}, "viewerCanDeleteHeadRef": true,
                    "headRepository": {"nameWithOwner": "o/n"}}}),
                json!({"node": {"state": "ODD"}}),
            ]
            .into_iter(),
        );
        let mut client = Client::new(Box::new(move |_| {
            Ok(json!({ "data": answers.lock().unwrap().next().unwrap() }))
        }));
        let repository = Repository::new("o", "n");
        let merged = client.pull_look(&repository, "PR_1").unwrap();
        assert_eq!(
            merged,
            PullLook {
                state: PullState::Merged,
                draft: false,
                head_ref_id: None,
                head_ref_gone: true
            }
        );
        let open = client.pull_look(&repository, "PR_1").unwrap();
        assert_eq!(open.state, PullState::Open);
        assert!(open.draft && !open.head_ref_gone);
        assert_eq!(open.head_ref_id.as_deref(), Some("REF_1"));
        assert!(client.pull_look(&repository, "PR_1").is_err());
    }

    #[test]
    fn a_closed_connection_is_said_in_words() {
        use std::io::{Error, ErrorKind};
        let closed = ureq::Error::Io(Error::new(
            ErrorKind::UnexpectedEof,
            "peer closed connection without sending TLS close_notify: https://docs.rs/rustls/latest/rustls/manual/_03_howto/index.html#unexpected-eof",
        ));
        assert_eq!(
            lost(&closed),
            "GitHub did not answer: the connection was closed before the answer came"
        );
        assert_eq!(Failure::of(&lost(&closed)), Failure::Unknown);
        let linked = ureq::Error::Io(Error::other("odd: https://example.com/docs#odd"));
        assert_eq!(lost(&linked), "GitHub did not answer: odd");
    }

    #[test]
    fn an_answer_that_is_no_json_is_said_in_words() {
        let said = |status: u16, text: &str| {
            let body = ureq::Body::builder().data(text.to_owned());
            let mut response = ureq::http::Response::builder()
                .status(status)
                .body(body)
                .unwrap();
            json_of(&mut response)
        };
        assert_eq!(said(200, "{\"a\": 1}"), Ok(json!({"a": 1})));
        for (text, words) in [
            ("", "its answer was empty"),
            ("<html>Bad</html>", "its answer was a web page, not data"),
            (
                "upstream down",
                "its answer was text, not data: upstream down",
            ),
        ] {
            let error = said(502, text).unwrap_err();
            assert_eq!(
                error,
                format!("GitHub answered 502 Bad Gateway with no JSON: {words}")
            );
            assert_eq!(Failure::of(&error), Failure::Unknown);
            assert!(!error.contains("line 1 column"), "{error}");
        }
    }

    #[test]
    fn a_connection_that_failed_is_told_from_an_answer_that_was_lost() {
        use std::io::{Error, ErrorKind};
        let io = |kind| ureq::Error::Io(Error::from(kind));
        for error in [
            ureq::Error::HostNotFound,
            ureq::Error::ConnectionFailed,
            ureq::Error::Timeout(ureq::Timeout::Connect),
            io(ErrorKind::ConnectionRefused),
            io(ErrorKind::NetworkUnreachable),
            ureq::Error::Io(Error::other(
                "failed to lookup address information: Temporary failure in name resolution",
            )),
            // Another server answers in GitHub's place.
            ureq::Error::Io(Error::new(
                ErrorKind::InvalidData,
                rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer),
            )),
        ] {
            assert!(unreached(&lost(&error)), "{error}");
        }
        for error in [
            ureq::Error::Timeout(ureq::Timeout::Global),
            ureq::Error::Timeout(ureq::Timeout::RecvResponse),
            io(ErrorKind::ConnectionReset),
            ureq::Error::Io(Error::new(
                ErrorKind::InvalidData,
                rustls::Error::DecryptError,
            )),
        ] {
            assert_eq!(Failure::of(&lost(&error)), Failure::Unknown, "{error}");
        }

        // Of a comment posted at once, the review may be there when the rest is lost.
        let answers = Mutex::new(vec![
            Err("could not reach GitHub: no route".to_owned()),
            Ok(json!({"data": {"addPullRequestReview": {"pullRequestReview": {"id": "R"}}}})),
        ]);
        let answer = move |_| {
            let next = answers.lock().unwrap().pop();
            next.unwrap_or(Err("could not reach GitHub: no route".into()))
        };
        let new = NewThread {
            path: "a.rs".into(),
            side: Side::Right,
            line: Some(4),
            start_line: None,
            start_side: None,
            body: "why?".into(),
        };
        let error = Client::new(Box::new(answer)).comment("PR", None, &new);
        assert_eq!(Failure::of(&error.unwrap_err()), Failure::Unknown);
        let none = |_| Err("could not reach GitHub: no route".into());
        let error = Client::new(Box::new(none)).comment("PR", None, &new);
        assert!(unreached(&error.unwrap_err()));
    }

    #[test]
    fn a_write_that_failed_was_refused_or_may_be_sent_again() {
        for (error, failure) in [
            ("could not reach GitHub: no route", Failure::Unreached),
            (
                "GitHub answered 401 Unauthorized: Bad credentials",
                Failure::NotNow,
            ),
            (
                "GitHub answered 403 Forbidden: slow down; rate limited, try again in 1 minute",
                Failure::NotNow,
            ),
            (
                "GitHub answered 502 Bad Gateway: no message",
                Failure::Unknown,
            ),
            (
                "GitHub answered 200 OK with no JSON: expected value",
                Failure::Unknown,
            ),
            ("GitHub did not answer: timeout: global", Failure::Unknown),
            (
                "Something went wrong while executing your query. This may be the result of a timeout",
                Failure::Unknown,
            ),
            ("GitHub answered 403 Forbidden: no access", Failure::Refused),
            ("the pull request is locked", Failure::Refused),
        ] {
            assert_eq!(Failure::of(error), failure, "{error}");
        }
    }

    #[test]
    fn a_file_changed_since_a_commit_when_it_differs_or_the_commit_is_gone() {
        let commit = |oid: &str, file: Value| json!({"oid": oid, "file": file});
        let blob = |oid: &str| json!({"oid": oid});
        for (now, was, changed) in [
            (commit("b", blob("1")), commit("a", blob("1")), false),
            (commit("b", Value::Null), commit("a", Value::Null), false),
            (commit("b", blob("2")), commit("a", blob("1")), true),
            (commit("b", Value::Null), commit("a", blob("1")), true),
            (commit("b", blob("1")), Value::Null, true),
        ] {
            let answer = json!({"data": {"node": {
                "commits": {"nodes": [{"commit": now}]}, "repository": {"was": was}}}});
            let mut client = Client::new(Box::new(move |_| Ok(answer.clone())));
            assert_eq!(client.changed_since("PR", "a.rs", "a"), Ok(changed));
        }
    }

    #[test]
    fn comments_are_posted_at_once_as_a_review_of_one() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let thread = json!({"id": "T_9", "path": "a.rs", "diffSide": "RIGHT", "line": 4,
            "startLine": null, "originalLine": 4, "isResolved": false, "isOutdated": false,
            "comments": {"nodes": [{"id": "C_1", "author": {"login": "me"}, "body": "why?",
                "createdAt": "2026-12-06T00:00:00Z", "url": "u", "state": "PENDING"}]}});
        let started =
            json!({"data": {"addPullRequestReview": {"pullRequestReview": {"id": "R_1"}}}});
        let pages = vec![
            started.clone(),
            json!({"data": {"addPullRequestReviewThread": {"thread": thread}}}),
            json!({"data": {"submitPullRequestReview": {"pullRequestReview": {"id": "R_1"}}}}),
            // Refused: the review started is deleted.
            started,
            json!({"errors": [{"message": "no"}]}),
            json!({"data": {"deletePullRequestReview": {"clientMutationId": null}}}),
        ];
        let mut client = Client::new(transport(pages, sent.clone()));
        let new = NewThread {
            path: "a.rs".into(),
            side: Side::Right,
            line: Some(4),
            start_line: None,
            start_side: None,
            body: "why?".into(),
        };
        let posted = client.comment("PR_1", None, &new).unwrap();
        assert_eq!(posted.id, "T_9");
        assert!(!posted.comments[0].pending, "submitted");
        assert_eq!(client.comment("PR_1", None, &new), Err("no".into()));

        let sent = sent.lock().unwrap();
        let calls: Vec<(bool, &Value)> = sent
            .iter()
            .map(|b| {
                let query = b["query"].as_str().unwrap();
                (query.contains("submitPullRequestReview"), &b["variables"])
            })
            .collect();
        assert_eq!(
            calls[2],
            (
                true,
                &json!({"review": "R_1", "event": "COMMENT", "body": ""})
            )
        );
        assert!(
            sent[5]["query"]
                .as_str()
                .unwrap()
                .contains("deletePullRequestReview")
        );
        assert_eq!(sent.len(), 6);
    }

    /// Runs git in `dir`, returning its trimmed output.
    fn git(dir: &std::path::Path, args: &[&str]) -> String {
        let out = Std::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn commit(dir: &std::path::Path, file: &str, text: &str) -> String {
        std::fs::write(dir.join(file), text).unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", file]);
        git(dir, &["rev-parse", "HEAD"])
    }

    fn pull(number: u64, base_oid: &str, head_oid: &str) -> PullRequest {
        PullRequest {
            id: String::new(),
            repository: repository(),
            number,
            title: "t".into(),
            body: String::new(),
            url: String::new(),
            state: PullState::Open,
            draft: false,
            author: None,
            base_ref: "main".into(),
            head_ref: "fix".into(),
            base_oid: base_oid.into(),
            head_oid: head_oid.into(),
            head_repository: None,
            additions: 0,
            deletions: 0,
            files: Vec::new(),
            threads: Vec::new(),
            pending_review: None,
            reviewed_oid: None,
            viewer_is_author: false,
            labels: Vec::new(),
            reviewers: Vec::new(),
            checks_state: None,
            checks: Vec::new(),
            checks_unread: false,
            timeline: Vec::new(),
            updated_at: None,
            merge_state: None,
            merge_methods: Vec::new(),
            can_update_branch: false,
            merge_message: None,
            squash_message: None,
            head_ref_id: None,
            auto_merge: None,
            can_enable_auto_merge: false,
            can_disable_auto_merge: false,
            can_edit: false,
            assignees: Vec::new(),
            rules: Rules::default(),
            permission: String::new(),
            viewer: None,
            commits: 0,
            can_push: None,
        }
    }

    #[test]
    fn a_branch_is_pushed_to_by_those_who_may_write_there_or_are_let_to() {
        let may = |there: Value, shared: bool, here: &str| {
            let node = json!({"headRepository": {"viewerPermission": there},
                "maintainerCanModify": shared});
            can_push(&node, here)
        };
        assert_eq!(may(json!("ADMIN"), false, "read"), Some(true), "their own");
        assert_eq!(may(json!("READ"), true, "write"), Some(true));
        assert_eq!(may(json!("READ"), false, "admin"), Some(false));
        assert_eq!(may(json!("READ"), true, "read"), Some(false));
        assert_eq!(may(Value::Null, true, "write"), None);
    }

    #[test]
    fn base64_is_padded() {
        let cases = [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("hi\n?>", "aGkKPz4="),
        ];
        for (text, encoded) in cases {
            assert_eq!(base64(text.as_bytes()), encoded, "{text:?}");
        }
        assert_eq!(base64(&[0xff, 0xfe, 0xfd]), "//79");
    }

    #[test]
    fn suggestions_are_read_and_applied() {
        let body = "Try:\n```suggestion\nlet a = 1;\nlet b = 2;\n```\nok";
        let suggested = suggestion(body).unwrap();
        assert_eq!(suggested, "let a = 1;\nlet b = 2;\n");
        assert_eq!(suggestion("```suggestion\n```"), Some(String::new()));
        assert_eq!(suggestion("```rust\nx\n```"), None);
        assert_eq!(suggestion("```suggestion\nunclosed"), None);
        let two = format!("{body}\n```suggestion\nc\n```\n```rust\nx\n```\n");
        assert_eq!((suggestions_in(&two), suggestions_in("none")), (2, 0));
        assert_eq!(suggestion(&two), suggestion(body), "the first");
        // Lines holding fences of their own, and a block quoted inside another.
        for text in ["```\nx\n```\n", "````rust\n", "a ``` b\n", ""] {
            let block = suggestion_block(text);
            assert_eq!(
                body_parts(&format!("a\n{block}b")),
                [
                    BodyPart::Text("a\n".into()),
                    BodyPart::Suggestion(text.into()),
                    BodyPart::Text("b".into()),
                ],
                "{block}"
            );
        }
        assert_eq!(suggestion_block("x"), "```suggestion\nx\n```\n");
        assert_eq!(suggestion_block("````"), "`````suggestion\n````\n`````\n");
        let quoted = "````\n```suggestion\nx\n```\n````\n";
        assert_eq!(body_parts(quoted), [BodyPart::Text(quoted.into())]);

        let text = "one\ntwo\nthree\n";
        assert_eq!(
            apply_suggestion(text, 2, 2, &suggested).unwrap(),
            "one\nlet a = 1;\nlet b = 2;\nthree\n"
        );
        assert_eq!(
            apply_suggestion(text, 1, 3, "").unwrap(),
            "",
            "an empty suggestion deletes the lines"
        );
        assert_eq!(
            apply_suggestion("one\ntwo", 2, 2, "2\n").unwrap(),
            "one\n2",
            "no last line break is added"
        );
        assert_eq!(
            apply_suggestion(text, 3, 4, "x\n"),
            Err("lines 3-4 are not in the file".into())
        );
        // A comment from GitHub's site ends its lines in CRLF; the file's ending is kept.
        let crlf = suggestion("```suggestion\r\nx\r\ny\r\n```\r\n").unwrap();
        assert_eq!(crlf, "x\ny\n");
        assert_eq!(
            apply_suggestion(text, 1, 1, &crlf).unwrap(),
            "x\ny\ntwo\nthree\n"
        );
        assert_eq!(
            apply_suggestion("one\r\ntwo\r\n", 1, 1, &crlf).unwrap(),
            "x\r\ny\r\ntwo\r\n"
        );
        // A CRLF file without a last line break: lines up to it, and it alone.
        assert_eq!(
            apply_suggestion("a\r\nb\r\nc", 2, 3, &crlf).unwrap(),
            "a\r\nx\r\ny"
        );
        assert_eq!(
            apply_suggestion("a\r\nb\r\nc", 3, 3, &crlf).unwrap(),
            "a\r\nb\r\nx\r\ny"
        );
    }

    #[test]
    fn a_shallow_clone_is_given_the_history_a_pull_request_needs() {
        let remote = tempfile::tempdir().unwrap();
        let r = remote.path();
        git(r, &["init", "-q", "-b", "main"]);
        git(r, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
        let fork = commit(r, "a.rs", "one\n");
        let base = (0..4).fold(String::new(), |_, n| commit(r, "b.rs", &format!("{n}\n")));
        git(r, &["checkout", "-q", "-b", "fix", &fork]);
        let head = commit(r, "a.rs", "two\n");
        git(r, &["checkout", "-q", "--orphan", "apart"]);
        let apart = commit(r, "a.rs", "other\n");
        git(r, &["checkout", "-q", "main"]);

        let local = tempfile::tempdir().unwrap();
        let url = format!("file://{}", r.display());
        git(local.path(), &["clone", "-q", "--depth", "1", &url, "."]);
        let repo = Repo::discover(local.path()).unwrap();
        let origin = Source::Remote("origin".into());
        assert!(repo.has_commit(&base) && !repo.has_commit(&fork));
        assert_eq!(repo.fetch_pull(&origin, &pull(7, &base, &head)), Ok(fork));
        assert_eq!(
            repo.fetch_pull(&origin, &pull(8, &base, &apart)),
            Err("#8 and main have no commit in common here".into())
        );
    }

    #[test]
    fn pull_commits_are_fetched_when_missing() {
        let remote = tempfile::tempdir().unwrap();
        let r = remote.path();
        git(r, &["init", "-q", "-b", "main"]);
        let fork = commit(r, "a.rs", "one\n");
        let local = tempfile::tempdir().unwrap();
        let source = r.to_str().unwrap();
        git(local.path(), &["clone", "-q", source, "."]);
        // The base moves on, and the head is only a pull request ref.
        let base = commit(r, "b.rs", "base\n");
        git(r, &["checkout", "-q", "-b", "fix", &fork]);
        let head = commit(r, "a.rs", "two\n");
        git(r, &["update-ref", "refs/pull/7/head", &head]);
        git(r, &["checkout", "-q", "main"]);
        git(r, &["branch", "-qD", "fix"]);

        // The head reviewed was force-pushed away; GitHub still serves it by commit.
        git(r, &["checkout", "-q", "-b", "old", &fork]);
        let reviewed = commit(r, "a.rs", "old\n");
        git(r, &["checkout", "-q", "main"]);
        git(r, &["branch", "-qD", "old"]);
        git(r, &["config", "uploadpack.allowAnySHA1InWant", "true"]);

        let repo = Repo::discover(local.path()).unwrap();
        assert!(!repo.has_commit(&base) && !repo.has_commit(&head));
        // Ahead of the user asking, what they fetched last stays what `FETCH_HEAD` names.
        let fetched = local.path().join(".git").join("FETCH_HEAD");
        std::fs::write(&fetched, "theirs\n").unwrap();
        let ahead = Unfetched {
            repo: repo.clone(),
            pull: pull(9, &base, &fork),
            source: Source::Remote("origin".into()),
            others: Vec::new(),
        };
        assert_eq!(ahead.fetch_ahead().unwrap().base, fork);
        assert!(repo.has_commit(&base));
        assert_eq!(std::fs::read_to_string(&fetched).unwrap(), "theirs\n");
        let mut seven = pull(7, &base, &head);
        seven.reviewed_oid = Some(reviewed.clone());
        seven.timeline = vec![TimelineItem {
            at: "t".into(),
            actor: None,
            event: Event::ForcePushed {
                before: Some("0123456789012345678901234567890123456789".into()),
                after: Some(head.clone()),
            },
        }];
        let origin = Source::Remote("origin".into());
        assert_eq!(repo.fetch_pull(&origin, &seven), Ok(fork));
        assert!(repo.has_commit(&base) && repo.has_commit(&head));
        // The diff does not wait for earlier heads: they are fetched after, when they can be.
        assert!(!repo.has_commit(&reviewed));
        let gone = "0123456789012345678901234567890123456789".to_owned();
        // In the order of their names, whatever the reviewed commit's is.
        let mut missing = [gone.clone(), reviewed.clone()];
        missing.sort_unstable();
        assert_eq!(repo.earlier_missing(&seven), missing);
        std::fs::write(&fetched, "theirs\n").unwrap();
        assert_eq!(repo.fetch_earlier(&origin, &seven), [gone]);
        assert!(repo.has_commit(&reviewed));
        assert_eq!(std::fs::read_to_string(&fetched).unwrap(), "theirs\n");
        assert_eq!(
            source_for(&repo, &Repository::new("a", "b")),
            Source::Url("https://github.com/a/b.git".into())
        );
        let missing = "0123456789012345678901234567890123456789";
        assert_eq!(
            repo.fetch_pull(&origin, &pull(8, &base, missing)),
            Err(format!("could not fetch {missing} from origin"))
        );
        // What was fetched is named, so the next fetch starts from it and gc keeps it.
        let kept = |name: &str| git(local.path(), &["rev-parse", name]);
        assert_eq!(kept("refs/detente/pull/o/n/7/head"), head);
        assert_eq!(kept("refs/detente/pull/o/n/7/base"), base);
        assert_eq!(kept("refs/detente/pull/o/n/9/base"), base);
        let branches = git(local.path(), &["branch", "-a", "--format=%(refname)"]);
        assert!(!branches.contains("detente"), "{branches}");
        // Only the pull requests said to be stale lose theirs.
        assert_eq!(
            repo.prune_pulls(|repository, number| {
                assert_eq!(repository, &Repository::new("o", "n"));
                number == 9
            }),
            1
        );
        let left = git(
            local.path(),
            &["for-each-ref", "--format=%(refname)", PULL_REFS],
        );
        assert_eq!(
            left,
            "refs/detente/pull/o/n/7/base\nrefs/detente/pull/o/n/7/head"
        );
    }

    #[test]
    fn earlier_heads_are_found_in_few_connections() {
        let (remote, local) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let r = remote.path();
        git(r, &["init", "-q", "-b", "main"]);
        let base = commit(r, "a.rs", "one\n");
        git(local.path(), &["clone", "-q", r.to_str().unwrap(), "."]);
        // Six heads pushed over, kept by the remote under no branch.
        let mut heads = Vec::new();
        for n in 0..6 {
            git(r, &["checkout", "-q", "-B", "fix", &base]);
            heads.push(commit(r, "a.rs", &format!("push {n}\n")));
        }
        let head = heads.pop().unwrap();
        git(r, &["checkout", "-q", "main"]);
        git(r, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
        // Each connection is counted by the program the remote is served with.
        let count = local.path().join("connections");
        let serve = local.path().join("serve.sh");
        let script = format!(
            "#!/bin/sh\necho x >> '{}'\nexec git-upload-pack \"$@\"\n",
            count.display()
        );
        std::fs::write(&serve, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&serve, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        git(
            local.path(),
            &[
                "config",
                "remote.origin.uploadpack",
                serve.to_str().unwrap(),
            ],
        );
        let connections = || std::fs::read_to_string(&count).map_or(0, |c| c.lines().count());

        let repo = Repo::discover(local.path()).unwrap();
        let origin = Source::Remote("origin".into());
        let mut one = pull(1, &base, &head);
        let pushed = |before: &str, after: &str| TimelineItem {
            at: "t".into(),
            actor: None,
            event: Event::ForcePushed {
                before: Some(before.into()),
                after: Some(after.into()),
            },
        };
        let gone = "0123456789012345678901234567890123456789";
        one.reviewed_oid = Some(heads[0].clone());
        one.timeline = vec![
            pushed(&heads[0], &heads[1]),
            pushed(gone, &heads[2]),
            pushed(&heads[3], &heads[4]),
        ];
        repo.fetch_pull(&origin, &one).unwrap();
        let before = connections();
        assert_eq!(repo.fetch_earlier(&origin, &one), [gone.to_owned()]);
        assert!(heads.iter().all(|oid| repo.has_commit(oid)));
        let made = connections() - before;
        assert!((3..=8).contains(&made), "{made} connections");
        // With nothing missing but what is gone, it is asked for once; with nothing, not at all.
        let before = connections();
        repo.fetch_earlier(&origin, &one);
        assert_eq!(connections() - before, 1);
        one.timeline.remove(1);
        repo.fetch_earlier(&origin, &one);
        assert_eq!(connections() - before, 1);
    }

    /// How many objects the repository at `dir` holds.
    fn objects(dir: &std::path::Path) -> usize {
        let counted = git(dir, &["count-objects", "-v"]);
        let field = |name: &str| {
            let line = counted.lines().find_map(|line| line.strip_prefix(name));
            line.unwrap().trim().parse::<usize>().unwrap()
        };
        field("count:") + field("in-pack:")
    }

    #[test]
    fn a_repository_that_shares_no_history_is_not_fetched() {
        let (theirs, ours, fork) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let t = theirs.path();
        git(t, &["init", "-q", "-b", "main"]);
        commit(t, "a.rs", "one\n");
        git(t, &["tag", "v1"]);
        // A fork made at the first commit, which has not followed since.
        git(fork.path(), &["clone", "-q", t.to_str().unwrap(), "."]);
        let base = commit(t, "a.rs", "two\n");
        git(t, &["checkout", "-q", "-b", "fix"]);
        let head = commit(t, "a.rs", "three\n");
        git(t, &["checkout", "-q", "main"]);
        git(t, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
        git(ours.path(), &["init", "-q", "-b", "main"]);
        commit(ours.path(), "b.rs", "ours\n");

        let url = Source::Url(t.to_str().unwrap().to_owned());
        let mut one = pull(1, &base, &head);
        one.url = "https://github.com/o/n/pull/1".into();
        let unrelated = Repo::discover(ours.path()).unwrap();
        let before = objects(ours.path());
        let refused = unrelated.fetch_pull(&url, &one).unwrap_err();
        assert_eq!(
            refused,
            "o/n is not in a folder opened here, and shares no history with this one: run \
             `detente clone o/n` first, or see https://github.com/o/n/pull/1"
        );
        assert_eq!(objects(ours.path()), before, "nothing was downloaded");
        let refs = git(ours.path(), &["for-each-ref", PULL_REFS]);
        assert_eq!(refs, "");

        // The fork has neither commit, but the tag both have: only what is new comes.
        let forked = Repo::discover(fork.path()).unwrap();
        let before = objects(fork.path());
        assert_eq!(forked.fetch_pull(&url, &one), Ok(base.clone()));
        assert_eq!(
            objects(fork.path()),
            before + 6,
            "two commits, trees, and files"
        );

        // Read from the unrelated work tree, it goes to the folder that has its history.
        let read = Unfetched {
            repo: unrelated.clone(),
            pull: one.clone(),
            source: url.clone(),
            others: vec![forked.clone()],
        };
        assert_eq!(read.fetch().unwrap().repo.root(), forked.root());
        let nowhere = Unfetched {
            repo: unrelated,
            pull: one,
            source: url,
            others: Vec::new(),
        };
        assert_eq!(nowhere.fetch().unwrap_err(), refused);
    }

    #[test]
    fn a_later_fetch_brings_only_what_is_new() {
        let (remote, local) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let r = remote.path();
        git(r, &["init", "-q", "-b", "main"]);
        let base = commit(r, "a.rs", "one\n");
        git(local.path(), &["clone", "-q", r.to_str().unwrap(), "."]);
        git(r, &["checkout", "-q", "-b", "fix"]);
        let head = commit(r, "a.rs", "two\n");
        git(r, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
        let repo = Repo::discover(local.path()).unwrap();
        let origin = Source::Remote("origin".into());
        repo.fetch_pull(&origin, &pull(2, &base, &head)).unwrap();
        // Nothing but the kept ref names the head here.
        git(local.path(), &["gc", "-q", "--prune=now"]);
        assert!(
            repo.has_commit(&head),
            "gc keeps a pull request under review"
        );
        let before = objects(local.path());
        let next = commit(r, "a.rs", "three\n");
        repo.fetch_pull(&origin, &pull(2, &base, &next)).unwrap();
        assert_eq!(
            objects(local.path()),
            before + 3,
            "one commit, tree, and file"
        );
        assert_eq!(
            git(local.path(), &["rev-parse", "refs/detente/pull/o/n/2/head"]),
            next
        );
    }

    #[test]
    fn a_named_pull_request_belongs_where_a_remote_names_its_repository() {
        let (here, there, none) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        for (dir, url) in [
            (&here, "https://github.com/o/n.git"),
            (&there, "git@github.com:X/Y"),
        ] {
            git(dir.path(), &["init", "-q", "-b", "main"]);
            git(
                dir.path(),
                &["remote", "add", "fork", "https://github.com/me/fork"],
            );
            git(dir.path(), &["remote", "add", "origin", url]);
        }
        let others = [none.path().to_path_buf(), there.path().to_path_buf()];
        let root = |dir: &tempfile::TempDir| Repo::discover(dir.path()).unwrap().root().to_owned();
        let named = named_pull(here.path(), &others, "x/y#4").unwrap();
        assert_eq!(named.repo.root(), root(&there));
        assert_eq!(named.source, Source::Remote("origin".into()));
        // A remote that is not the first names it too.
        let named = named_pull(here.path(), &others, "me/fork#1").unwrap();
        assert_eq!(named.repo.root(), root(&here));
        assert_eq!(named.source, Source::Remote("fork".into()));
        // No folder has it: by URL, into whichever shares its history.
        let named = named_pull(here.path(), &others, "a/b#2").unwrap();
        assert_eq!(
            named.source,
            Source::Url("https://github.com/a/b.git".into())
        );
        assert_eq!(named.repo.root(), root(&here));
        let tried: Vec<_> = named
            .others
            .iter()
            .map(|repo| repo.root().to_owned())
            .collect();
        assert_eq!(tried, [root(&there)]);
        // Outside a repository, one named is found in the other folders.
        let named = named_pull(none.path(), &others, "x/y#4").unwrap();
        assert_eq!(named.repo.root(), root(&there));
        assert!(named_pull(none.path(), &[], "x/y#4").is_err());
        assert!(
            named_pull(none.path(), &others, "#4").is_err(),
            "the work tree's own"
        );
        assert_eq!(
            pull_host(none.path(), "ghe.example.com/x/y#4").unwrap(),
            "ghe.example.com"
        );
    }

    #[test]
    fn loading_reads_the_pull_request_of_the_remote_or_the_one_named() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q", "-b", "main"]);
        let base = commit(d, "a.rs", "one\n");
        let head = commit(d, "a.rs", "two\n");
        let answer = |number: u64| {
            json!({"data": {"repository": {"pullRequest": {
                "id": "PR", "number": number, "title": "Fix", "body": "", "url": "u",
                "state": "MERGED", "isDraft": false, "author": {"login": "me"},
                "baseRefName": "main", "headRefName": "fix", "baseRefOid": base, "headRefOid": head,
                "additions": 1, "deletions": 1,
                "files": {"pageInfo": {"hasNextPage": false}, "nodes": [file("a.rs", "UNVIEWED")]},
            }}}})
        };
        let sent = Arc::new(Mutex::new(Vec::new()));
        let mut client = Client::new(transport(vec![answer(3), answer(4)], sent.clone()));
        assert!(
            load(d, "3", &mut client)
                .unwrap_err()
                .ends_with("has no github.com remote")
        );
        assert_eq!(
            load(d, "nope", &mut client).unwrap_err(),
            "nope: not a pull request (N, #N, OWNER/NAME#N, HOST/OWNER/NAME#N, or a URL)"
        );
        git(
            d,
            &["remote", "add", "origin", "https://github.com/o/n.git"],
        );
        let loaded = load(d, "#3", &mut client).unwrap();
        assert_eq!(
            (loaded.pull.number, loaded.base.as_str()),
            (3, base.as_str())
        );
        assert_eq!(loaded.pull.state, PullState::Merged);
        // Its commits are here, so another repository's is shown from this work tree.
        let read = read_pull_among(d, &[], "x/y#4", &mut client).unwrap();
        let other = read.fetch().unwrap();
        assert_eq!(other.pull.repository.to_string(), "x/y");
        let sent = sent.lock().unwrap();
        assert_eq!(
            (
                &sent[0]["variables"]["owner"],
                &sent[1]["variables"]["owner"]
            ),
            (&json!("o"), &json!("x"))
        );
    }

    #[test]
    fn a_repository_names_its_host_unless_it_is_github_s() {
        let here = Repository::new("o", "n");
        assert_eq!(here.to_string(), "o/n");
        let mut there = here.clone();
        there.host = "ghe.example.com".into();
        assert_eq!(there.to_string(), "ghe.example.com/o/n");
        assert!(!there.same(&here) && there != here);
        let mut spelled = there.clone();
        spelled.host = "GHE.example.com".into();
        assert!(spelled.same(&there));
        // Kept before hosts were.
        let kept: Repository = serde_json::from_value(json!({"owner": "o", "name": "n"})).unwrap();
        assert_eq!(kept, here);
    }

    #[test]
    fn a_job_s_log_is_read_plain() {
        let log = "\u{feff}2024-05-01T10:00:00.1234567Z ##[group]Run tests\r\n\
                   2024-05-01T10:00:01.0000000Z \u{1b}[36;1mcargo test\u{1b}[0m\r\n\
                   2024-05-01T10:00:02.0000000Z ##[error]Process completed with exit code 1.\r\n\
                   no stamp here\r\n";
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        let client = Client::new(transport(Vec::new(), Arc::default()));
        let mut client = client.with_rest(Box::new(move |method, path| {
            seen.lock().unwrap().push((method, path.to_owned()));
            Ok(log.as_bytes().to_vec())
        }));
        let repository = Repository::new("o", "r");
        let text = client.check_log(&repository, 7).unwrap();
        assert_eq!(
            text,
            "##[group]Run tests\ncargo test\n##[error]Process completed with exit code 1.\n\
             no stamp here\n"
        );
        let sent = asked.lock().unwrap().clone();
        let path = "/repos/o/r/actions/jobs/7/logs".to_owned();
        assert_eq!(sent, [(RestMethod::Get, path)]);
    }
}
