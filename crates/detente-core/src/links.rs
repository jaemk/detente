//! Links the app opens (WORKSP-17): its own, `detente://`, and GitHub's to a pull request, an
//! issue, an Actions run, a commit, a comparison, a file, or a repository.

use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use crate::clones::parse_repository;
use crate::command::Lines;
use crate::git::Repo;
use crate::github::{self, Repository};
use crate::markdown::unescape;
use crate::settings::{LinksTo, Settings};
use crate::tickets::Tickets;

/// What a link is to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    Pull {
        /// `None`: of the repository in front (`#12`).
        repository: Option<Repository>,
        number: u64,
        /// The comment or review it is to, as GitHub's addresses name it: `issuecomment-1`,
        /// `pullrequestreview-1`, or `discussion_r1`.
        comment: Option<String>,
    },
    File {
        repository: Repository,
        /// The revision and the path it may be of, the likeliest first: in GitHub's links a
        /// branch's name can have `/` in it, as the path does.
        places: Vec<(Option<String>, PathBuf)>,
        lines: Option<Lines>,
    },
    Issue {
        repository: Repository,
        number: u64,
        /// As a pull request's.
        comment: Option<String>,
    },
    /// A run of a GitHub Actions workflow.
    Run {
        repository: Repository,
        id: u64,
    },
    Commit {
        repository: Repository,
        /// Its hash, or the start of it.
        sha: String,
    },
    /// What changed from one revision to another.
    Compare {
        repository: Repository,
        from: String,
        to: String,
        /// Whether it is from where the two parted (`A...B`), not from `from` itself (`A..B`).
        parted: bool,
    },
    Repository(Repository),
}

/// The scheme of the app's own links.
pub const SCHEME: &str = "detente://";

/// How many parts the name of a branch in a GitHub link is taken to have at most.
const BRANCH_PARTS: usize = 6;

/// Whether `arg` is a link, not a path, on a command line.
pub fn is_url(arg: &str) -> bool {
    [SCHEME, "https://", "http://"]
        .iter()
        .any(|scheme| (arg.get(..scheme.len())).is_some_and(|s| s.eq_ignore_ascii_case(scheme)))
}

/// Parses one of
///
/// - `detente://pr/OWNER/NAME/N`, with `HOST/` before `OWNER` for an Enterprise host
/// - `detente://issue/OWNER/NAME/N`, `detente://run/OWNER/NAME/ID`, and
///   `detente://commit/OWNER/NAME/SHA`, the same way
/// - `detente://open?repo=OWNER/NAME&path=PATH&line=N` (`N-M` for lines, `rev=REV` for a
///   revision; without `path`, the repository)
/// - `detente://open?repo=OWNER/NAME&compare=A...B`, or `A..B`
/// - one of a pull request or an issue with a comment's place after it (`#issuecomment-1`)
/// - a GitHub URL of a pull request, an issue, an Actions run or a job of one, a commit, a
///   comparison, a file (`/blob/REV/PATH#L1-L9`), or a repository
/// - what [`github::parse_pull`] takes, e.g. `OWNER/NAME#N`
pub fn parse(text: &str) -> Option<Link> {
    let text = text.trim();
    match (text.get(..SCHEME.len())).filter(|s| s.eq_ignore_ascii_case(SCHEME)) {
        Some(scheme) => own(&text[scheme.len()..]),
        None => github(text),
    }
}

/// The comment that `anchor`, the part of a page's address after `#`, is of. In a pull request's
/// files a comment is `r1` in place of `discussion_r1`.
pub fn comment_at(anchor: &str) -> Option<String> {
    let of = |kind: &str| {
        (anchor.strip_prefix(kind))
            .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
    };
    if let Some(id) = of("discussion_r").or_else(|| of("r")) {
        return Some(format!("discussion_r{id}"));
    }
    (["issuecomment-", "pullrequestreview-"].into_iter())
        .any(|kind| of(kind).is_some())
        .then(|| anchor.to_owned())
}

/// Whether `url` is the page of `comment` ([`Link::comment`]).
pub fn is_of_comment(url: &str, comment: &str) -> bool {
    let anchor = url.split_once('#').map(|(_, anchor)| anchor);
    anchor.and_then(comment_at).as_deref() == Some(comment)
}

fn own(rest: &str) -> Option<Link> {
    let (what, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (what, path) = what.split_once('/').unwrap_or((what, ""));
    match what {
        "pr" => {
            let (path, anchor) = path.split_once('#').unwrap_or((path, ""));
            let (repository, number) = path.trim_end_matches('/').rsplit_once('/')?;
            Some(Link::Pull {
                repository: Some(parse_repository(repository)?),
                number: number.parse().ok().filter(|n| *n > 0)?,
                comment: comment_at(anchor),
            })
        }
        "issue" | "run" | "commit" => {
            let (path, anchor) = path.split_once('#').unwrap_or((path, ""));
            let (repository, which) = path.trim_end_matches('/').rsplit_once('/')?;
            numbered(what, parse_repository(repository)?, which, anchor)
        }
        "open" => {
            let value = |name: &str| {
                (query.split('&'))
                    .find_map(|pair| pair.split_once('=').filter(|(key, _)| *key == name))
                    .map(|(_, value)| unescape(value))
                    .filter(|value| !value.is_empty())
            };
            let repository = parse_repository(&value("repo")?)?;
            if let Some(range) = value("compare") {
                return compared(repository, &range);
            }
            let Some(path) = value("path") else {
                return Some(Link::Repository(repository));
            };
            let lines = value("line").and_then(|lines| parse_lines(&lines));
            Some(Link::File {
                repository,
                places: vec![(value("rev").filter(|rev| is_rev(rev)), inside(&path)?)],
                lines,
            })
        }
        _ => None,
    }
}

/// The link to `which` issue, run, or commit, as `what` says, of `repository`, at `anchor` of its
/// page.
fn numbered(what: &str, repository: Repository, which: &str, anchor: &str) -> Option<Link> {
    let number = || which.parse().ok().filter(|n| *n > 0);
    let sha = || (4..=64).contains(&which.len()) && which.bytes().all(|b| b.is_ascii_hexdigit());
    match what {
        "issue" => number().map(|number| Link::Issue {
            repository,
            number,
            comment: comment_at(anchor),
        }),
        "run" => number().map(|id| Link::Run { repository, id }),
        "commit" => sha().then(|| Link::Commit {
            repository,
            sha: which.to_ascii_lowercase(),
        }),
        _ => None,
    }
}

/// The link to what changed over `range`, `A...B` or `A..B`, in `repository`.
fn compared(repository: Repository, range: &str) -> Option<Link> {
    let (from, to, parted) = match range.split_once("...") {
        Some((from, to)) => (from, to, true),
        None => {
            let (from, to) = range.split_once("..")?;
            (from, to, false)
        }
    };
    let named = |rev: &str| !rev.is_empty() && is_rev(rev);
    (named(from) && named(to)).then(|| Link::Compare {
        repository,
        from: from.to_owned(),
        to: to.to_owned(),
        parted,
    })
}

fn github(text: &str) -> Option<Link> {
    let (url, anchor) = text.split_once('#').unwrap_or((text, ""));
    if let Some(pull) = github::parse_pull(text) {
        let known = |r: &Repository| parse_repository(&r.to_string()).is_some();
        return (pull.repository.as_ref().is_none_or(known)).then_some(Link::Pull {
            repository: pull.repository,
            number: pull.number,
            comment: comment_at(anchor),
        });
    }
    let repository = parse_repository(text).filter(|_| is_url(text))?;
    let url = url.split('?').next().unwrap_or(url).trim_end_matches('/');
    // `https:`, ``, HOST, OWNER, NAME, then what of it.
    let parts: Vec<String> = url.split('/').skip(5).map(unescape).collect();
    let named: Vec<&str> = parts.iter().map(String::as_str).collect();
    match named[..] {
        [] => Some(Link::Repository(repository)),
        ["issues", number] => numbered("issue", repository, number, anchor),
        // With `/job/ID` or `/attempts/N` after it.
        ["actions", "runs", id, ..] => numbered("run", repository, id, anchor),
        ["commit", sha] => numbered("commit", repository, sha, anchor),
        ["compare", ..] => compared(repository, &parts[1..].join("/")),
        ["blob", ..] => {
            let parts = &parts[1..];
            let places: Vec<_> = (1..parts.len().min(BRANCH_PARTS + 1))
                .filter_map(|at| {
                    let rev = parts[..at].join("/");
                    Some((
                        Some(rev).filter(|rev| is_rev(rev)),
                        inside(&parts[at..].join("/"))?,
                    ))
                })
                .filter(|(rev, _)| rev.is_some())
                .collect();
            (!places.is_empty()).then(|| Link::File {
                repository,
                places,
                lines: parse_lines(anchor),
            })
        }
        _ => None,
    }
}

/// `path` when it is one of a file in a repository, from its root.
fn inside(path: &str) -> Option<PathBuf> {
    let path = Path::new(path.trim_start_matches('/'));
    let plain = |part: Component| matches!(part, Component::Normal(name) if name != ".git");
    (path.components().next().is_some() && path.components().all(plain)).then(|| path.to_path_buf())
}

/// Whether `rev` can be given to git as a revision: not an option, a range, or a path of one.
fn is_rev(rev: &str) -> bool {
    // `@` can be in a tag's name, as in `package@1.2.0`.
    !rev.starts_with('-')
        && rev != "@"
        && !rev.contains("..")
        && !(rev.chars()).any(|c| c.is_whitespace() || c.is_control() || ":^~?*[\\{".contains(c))
}

/// Whether `rev`, the start of the path that an address at GitHub has after `blob/`, is surely all
/// of the revision: a branch's name can go on after a `/`, where the file's path is too.
pub(crate) fn is_whole_rev(rev: &str) -> bool {
    let commit = rev.len() == 40 && rev.bytes().all(|b| b.is_ascii_hexdigit());
    commit || ["main", "master", "HEAD"].contains(&rev)
}

/// Lines `12`, `12-20`, or GitHub's `L12`, `L12-L20`, `L12C3-L20C8`.
fn parse_lines(text: &str) -> Option<Lines> {
    let line = |text: &str| {
        let digits = text.strip_prefix('L').unwrap_or(text);
        let digits = digits.split('C').next().unwrap_or(digits);
        digits.parse::<usize>().ok().filter(|line| *line > 0)
    };
    let (start, end) = text.split_once('-').unwrap_or((text, text));
    let (start, end) = (line(start)?, line(end)?);
    Some(Lines {
        start: start.min(end),
        end: start.max(end),
    })
}

impl Link {
    pub fn repository(&self) -> Option<&Repository> {
        match self {
            Link::Pull { repository, .. } => repository.as_ref(),
            Link::File { repository, .. }
            | Link::Issue { repository, .. }
            | Link::Run { repository, .. }
            | Link::Commit { repository, .. }
            | Link::Compare { repository, .. }
            | Link::Repository(repository) => Some(repository),
        }
    }

    /// The comment of a pull request or an issue that it is to.
    pub fn comment(&self) -> Option<&str> {
        match self {
            Link::Pull { comment, .. } | Link::Issue { comment, .. } => comment.as_deref(),
            _ => None,
        }
    }

    /// What names its comment at the end of an address.
    fn anchor(&self) -> String {
        (self.comment()).map_or(String::new(), |comment| format!("#{comment}"))
    }

    /// The revisions of a comparison, `A...B`.
    fn range(&self) -> Option<String> {
        let Link::Compare {
            from, to, parted, ..
        } = self
        else {
            return None;
        };
        let dots = if *parted { "..." } else { ".." };
        Some(format!("{from}{dots}{to}"))
    }

    /// Its page on GitHub.
    pub fn page(&self) -> Option<String> {
        let url = self.repository()?.url();
        Some(match self {
            Link::Pull { number, .. } => format!("{url}/pull/{number}{}", self.anchor()),
            Link::Issue { number, .. } => format!("{url}/issues/{number}{}", self.anchor()),
            Link::Run { id, .. } => format!("{url}/actions/runs/{id}"),
            Link::Commit { sha, .. } => format!("{url}/commit/{sha}"),
            Link::Compare { .. } => {
                let range = github::percent_encoded(self.range()?.as_bytes());
                format!("{url}/compare/{range}")
            }
            Link::Repository(_) => url,
            Link::File {
                repository,
                places,
                lines,
            } => {
                let (rev, path) = places.first()?;
                let rev = rev.as_deref().unwrap_or("HEAD");
                let lines = lines.map(|lines| (lines.start, lines.end));
                github::permalink(repository, rev, path, lines)
            }
        })
    }

    /// The app's own link to it (`detente://`). `None` for a pull request of no named
    /// repository, and for a file at a branch whose name may go on in the path.
    pub fn own(&self) -> Option<String> {
        let repository = self.repository()?;
        Some(match self {
            Link::Pull { number, .. } => {
                format!("{SCHEME}pr/{repository}/{number}{}", self.anchor())
            }
            Link::Issue { number, .. } => {
                format!("{SCHEME}issue/{repository}/{number}{}", self.anchor())
            }
            Link::Run { id, .. } => format!("{SCHEME}run/{repository}/{id}"),
            Link::Commit { sha, .. } => format!("{SCHEME}commit/{repository}/{sha}"),
            Link::Compare { .. } => {
                let range = github::percent_encoded(self.range()?.as_bytes());
                format!("{SCHEME}open?repo={repository}&compare={range}")
            }
            Link::Repository(_) => format!("{SCHEME}open?repo={repository}"),
            Link::File { places, lines, .. } => {
                let (rev, path) = places.first()?;
                if places.len() > 1 && !rev.as_deref().is_some_and(is_whole_rev) {
                    return None;
                }
                let path = github::percent_encoded(path.as_os_str().as_encoded_bytes());
                let rev = (rev.as_ref())
                    .map(|rev| format!("&rev={}", github::percent_encoded(rev.as_bytes())));
                let lines = lines.map(|lines| format!("&line={lines}"));
                format!(
                    "{SCHEME}open?repo={repository}&path={path}{}{}",
                    rev.unwrap_or_default(),
                    lines.unwrap_or_default()
                )
            }
        })
    }

    /// What it opens, in a few words: `o/n#12`, `src/a.rs in o/n`, `o/n`.
    pub fn title(&self) -> String {
        match self {
            Link::Pull {
                repository: Some(repository),
                number,
                ..
            } => format!("{repository}#{number}"),
            Link::Pull { number, .. } => format!("#{number}"),
            Link::Issue {
                repository, number, ..
            } => format!("issue {repository}#{number}"),
            Link::Run { repository, id } => format!("run {id} of {repository}"),
            Link::Commit { repository, sha } => {
                format!("{} in {repository}", &sha[..sha.len().min(7)])
            }
            Link::Compare { repository, .. } => {
                format!("{} in {repository}", self.range().unwrap_or_default())
            }
            Link::Repository(repository) => repository.to_string(),
            Link::File {
                repository, places, ..
            } => {
                let path = places.first().map(|(_, path)| path.display().to_string());
                format!("{} in {repository}", path.unwrap_or_default())
            }
        }
    }
}

/// Whether the app shows all that the page `url` does: a pull request, an issue, an Actions run,
/// a comment on one of the first two, a commit, a comparison, or a file, and not a page within one
/// of these.
pub fn shown_here(url: &str) -> bool {
    let link = parse(url);
    let url = match link.as_ref().and_then(Link::comment) {
        Some(_) => url.split('#').next().unwrap_or(url),
        None => url,
    };
    let whole = !url.contains(['#', '?']);
    match link {
        Some(Link::Pull { number, .. }) => {
            whole
                && ["", "/files", "/changes", "/checks"].iter().any(|tab| {
                    url.trim_end_matches('/')
                        .ends_with(&format!("/{number}{tab}"))
                })
        }
        Some(
            Link::Issue { .. } | Link::Run { .. } | Link::Commit { .. } | Link::Compare { .. },
        ) => whole,
        Some(Link::File { .. }) => true,
        Some(Link::Repository(_)) | None => false,
    }
}

/// Where web addresses are in plain `text`: code, a log, or a commit's message. What ends the
/// sentence one is in, or shuts the brackets, is not of it.
pub fn addresses(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(colon) = text[from..].find("://").map(|at| from + at) {
        from = colon + 3;
        let start = match &text[..colon] {
            before if before.ends_with("https") => colon - 5,
            before if before.ends_with("http") => colon - 4,
            _ => continue,
        };
        if (text[..start].chars().next_back()).is_some_and(char::is_alphanumeric)
            || !text[from..].starts_with(|c: char| c.is_alphanumeric() || c == '[')
        {
            continue;
        }
        let ends = |c: char| c.is_whitespace() || c.is_control() || "<>\"'`|\\{}^".contains(c);
        let rest = &text[from..];
        let mut address = &text[start..from + rest.find(ends).unwrap_or(rest.len())];
        // How many brackets more are shut in it than opened.
        let over = |open: char, close: char| {
            (address.matches(close).count()).saturating_sub(address.matches(open).count())
        };
        let (mut round, mut square) = (over('(', ')'), over('[', ']'));
        while let Some(last) = address.chars().next_back() {
            match last {
                '.' | ',' | ';' | ':' | '!' | '?' | '*' => {}
                ')' if round > 0 => round -= 1,
                ']' if square > 0 => square -= 1,
                _ => break,
            }
            address = &address[..address.len() - 1];
        }
        from = start + address.len();
        found.push(start..from);
    }
    found
}

/// Where `text` has the web address, or names the one of `tickets`, that the byte at `offset` is in
/// or right after, and its page.
pub fn page_at(text: &str, offset: usize, tickets: &Tickets) -> Option<(Range<usize>, String)> {
    let before = text.get(..offset)?;
    let start = before.rfind('\n').map_or(0, |at| at + 1);
    let end = text[offset..].find('\n').map_or(text.len(), |n| offset + n);
    crate::github::plain_links(&text[start..end], None, tickets)
        .into_iter()
        .map(|(range, page)| (start + range.start..start + range.end, page))
        .find(|(range, _)| range.start <= offset && offset <= range.end)
}

/// The link to give the user for `url`, a page on GitHub, as they chose (AGENT-12): `url`
/// itself when neither the site nor the app shows such a page.
pub fn given(url: &str, settings: &Settings) -> String {
    let url = url.trim();
    let other = match settings.agent.links {
        LinksTo::GitHub => None,
        LinksTo::Web => settings.web.link(url),
        LinksTo::Desktop => parse(url).and_then(|link| link.own()),
    };
    other.unwrap_or_else(|| url.to_owned())
}

/// Where a link to a file leads in a repository on disk ([`Repo::place_of`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The revision, `None` for the work tree.
    pub rev: Option<String>,
    pub path: PathBuf,
    /// The revision the link names, when it is not here and the work tree's file is shown.
    pub missing: Option<String>,
}

impl Repo {
    /// The first of `places` ([`Link::File`]) whose revision is here: a commit, a tag, a
    /// branch of `repository`'s remote, or a branch here. The one checked out is the work tree.
    /// With none here, the first of them in the work tree.
    pub fn place_of(
        &self,
        repository: &Repository,
        places: &[(Option<String>, PathBuf)],
    ) -> Option<Place> {
        let remote = self.remote_naming(repository);
        let branch = (self.git(&["symbolic-ref", "--short", "-q", "HEAD"]).ok())
            .map(|out| String::from_utf8_lossy(&out).trim().to_owned());
        let found = places.iter().find_map(|(rev, path)| {
            let Some(rev) = rev else {
                return Some((None, path));
            };
            if branch.as_ref() == Some(rev) {
                return Some((None, path));
            }
            self.known(remote.as_deref(), rev)
                .map(|rev| (Some(rev), path))
        });
        match found {
            Some((rev, path)) => Some(Place {
                rev,
                path: path.clone(),
                missing: None,
            }),
            None => places.first().map(|(rev, path)| Place {
                rev: None,
                path: path.clone(),
                missing: rev.clone(),
            }),
        }
    }

    /// What names `rev` of a repository on GitHub here, where its remote is `remote`: a commit, a
    /// tag, a branch of the remote, or a branch here.
    fn known(&self, remote: Option<&str>, rev: &str) -> Option<String> {
        let tracked = remote.map(|remote| format!("refs/remotes/{remote}/{rev}"));
        (tracked.into_iter())
            .chain([rev.to_owned()])
            .find(|rev| self.has_commit(rev))
    }

    /// [`Repo::known`], fetched from `remote` when it is not here.
    fn known_or_fetched(&self, remote: &str, rev: &str) -> Result<String, String> {
        if let Some(known) = self.known(Some(remote), rev) {
            return Ok(known);
        }
        let whole = rev.len() >= 40 && rev.bytes().all(|b| b.is_ascii_hexdigit());
        let fetched = match whole {
            true => self.fetch_commit(remote, rev),
            false => {
                let tag = format!("refs/tags/{rev}:refs/tags/{rev}");
                let branch = format!("+refs/heads/{rev}:refs/remotes/{remote}/{rev}");
                self.fetch_ref(remote, &tag)
                    .or_else(|_| self.fetch_ref(remote, &branch))
            }
        };
        fetched.map_err(|error| format!("{rev} is not here: {error}"))?;
        self.known(Some(remote), rev)
            .ok_or_else(|| format!("{rev} is not here"))
    }

    /// The revisions to show the changes between for a comparison of `repository`
    /// ([`Link::Compare`]), those not here fetched.
    pub fn compared(
        &self,
        repository: &Repository,
        from: &str,
        to: &str,
        parted: bool,
    ) -> Result<(String, String), String> {
        let remote = self
            .remote_naming(repository)
            .ok_or_else(|| format!("no remote here is {repository}"))?;
        let from = self.known_or_fetched(&remote, from)?;
        let to = self.known_or_fetched(&remote, to)?;
        if !parted {
            return Ok((from, to));
        }
        let base = (self.merge_base(&from, &to))
            .map_err(|_| format!("{from} and {to} have no commit in common"))?;
        // One that nothing was added to since keeps its name.
        let same = self.commit_hash(&from)? == base;
        Ok((if same { from } else { base }, to))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull(name: Option<&str>, number: u64) -> Option<Link> {
        Some(Link::Pull {
            repository: name.map(|name| parse_repository(name).unwrap()),
            number,
            comment: None,
        })
    }

    fn file(places: &[(Option<&str>, &str)], lines: Option<(usize, usize)>) -> Option<Link> {
        Some(Link::File {
            repository: Repository::new("o", "n"),
            places: (places.iter())
                .map(|(rev, path)| (rev.map(str::to_owned), path.into()))
                .collect(),
            lines: lines.map(|(start, end)| Lines { start, end }),
        })
    }

    #[test]
    fn pages_the_app_shows_whole_are_told_from_others() {
        let page = |path: &str| shown_here(&format!("https://github.com/o/n{path}"));
        for path in [
            "/pull/12",
            "/pull/12/files",
            "/pull/12/",
            "/pull/12#issuecomment-1",
            "/pull/12/files#r5",
            "/issues/3",
            "/issues/3#issuecomment-1",
            "/actions/runs/5",
            "/commit/0123abcd",
            "/blob/main/src/a.rs#L3",
        ] {
            assert!(page(path), "{path}");
        }
        for path in [
            "",
            "/pull/12#event-1",
            "/pull/12/files#diff-1",
            "/pull/12/commits/0123abcd#r5",
            "/pull/12/commits/0123abcd",
            "/issues?q=x",
            "/releases",
        ] {
            assert!(!page(path), "{path}");
        }
        assert!(!shown_here("mailto:a@b.c"));
    }

    #[test]
    fn links_to_pull_requests() {
        for link in [
            "detente://pr/o/n/12",
            "DETENTE://pr/o/n/12/",
            "detente://pr/github.com/o/n/12",
            "https://github.com/o/n/pull/12",
            " https://github.com/o/n/pull/12/files#diff-1 ",
            "o/n#12",
        ] {
            assert_eq!(parse(link), pull(Some("o/n"), 12), "{link}");
        }
        let on = Some("ghe.example.com/o/n");
        assert_eq!(parse("detente://pr/ghe.example.com/o/n/3"), pull(on, 3));
        assert_eq!(parse("#12"), pull(None, 12));
        for link in [
            "detente://pr/o/n/0",
            "detente://pr/o/n",
            "detente://pr/../n/1",
            "detente://pr/-o/n/1",
            "detente://quit",
            "../n#1",
            "main.rs",
            "",
        ] {
            assert_eq!(parse(link), None, "{link}");
        }
    }

    #[test]
    fn links_to_files_and_repositories() {
        let own = "detente://open?repo=o/n&path=src%2Fa%20b.rs&line=3-9";
        assert_eq!(parse(own), file(&[(None, "src/a b.rs")], Some((3, 9))));
        let at = "detente://open?repo=o/n&path=a.rs&rev=v1";
        assert_eq!(parse(at), file(&[(Some("v1"), "a.rs")], None));
        assert_eq!(
            parse("https://github.com/o/n/blob/fix/x/a.rs?plain=1#L12C1-L10"),
            file(
                &[(Some("fix"), "x/a.rs"), (Some("fix/x"), "a.rs")],
                Some((10, 12))
            )
        );
        let repository = Some(Link::Repository(Repository::new("o", "n")));
        assert_eq!(parse("detente://open?repo=o/n"), repository);
        assert_eq!(parse("https://github.com/o/n/"), repository);
        for link in [
            "detente://open?repo=/etc&path=passwd",
            "detente://open?repo=o/n&path=../x",
            "detente://open?repo=o/n&path=/",
            "detente://open?repo=o/n&path=.git/config",
            "detente://open?path=a.rs",
            "https://github.com/o/n/blob/main",
            "https://github.com/o/n/blob/--help/a.rs",
            "https://github.com/o/n/issues/new",
            "https://github.com/o/n/actions",
            "detente://issue/o/n/0",
            "detente://run/o/n",
            "detente://commit/o/n/--help",
            "https://github.com/o/n/compare/main",
            "https://github.com/o/n/compare/...v1",
            "https://github.com/o/n/compare/v1...me:fix",
            "https://github.com/o/n/compare/--output=x..v1",
            "https://github.com/o/n/compare/v1..@",
            // A path on disk is no link.
            "o/n",
        ] {
            assert_eq!(parse(link), None, "{link}");
        }
    }

    #[test]
    fn links_to_issues_runs_and_commits() {
        let repository = || Repository::new("o", "n");
        let (issue, run, commit) = (
            Link::Issue {
                repository: repository(),
                number: 3,
                comment: None,
            },
            Link::Run {
                repository: repository(),
                id: 987,
            },
            Link::Commit {
                repository: repository(),
                sha: "0123abc".into(),
            },
        );
        for (link, to) in [
            ("detente://issue/o/n/3", &issue),
            ("https://github.com/o/n/issues/3#top", &issue),
            ("detente://run/o/n/987", &run),
            ("https://github.com/o/n/actions/runs/987", &run),
            ("https://github.com/o/n/actions/runs/987/job/65?pr=1", &run),
            ("detente://commit/o/n/0123abc", &commit),
            ("https://github.com/o/n/commit/0123ABC", &commit),
        ] {
            assert_eq!(parse(link).as_ref(), Some(to), "{link}");
        }
        for link in [issue, run, commit] {
            assert_eq!(parse(&link.own().unwrap()).as_ref(), Some(&link));
            assert_eq!(parse(&link.page().unwrap()).as_ref(), Some(&link));
        }
    }

    #[test]
    fn links_to_comparisons() {
        let of = |from: &str, to: &str, parted: bool| Link::Compare {
            repository: Repository::new("o", "n"),
            from: from.into(),
            to: to.into(),
            parted,
        };
        let (own, on) = (
            "detente://open?repo=o/n&compare=",
            "https://github.com/o/n/compare/",
        );
        for (range, to) in [
            ("v1.0...v1.1", of("v1.0", "v1.1", true)),
            ("fix/x..main", of("fix/x", "main", false)),
            ("a%401.0...a%401.1", of("a@1.0", "a@1.1", true)),
        ] {
            assert_eq!(parse(&format!("{on}{range}")).as_ref(), Some(&to));
            assert_eq!(to.page(), Some(format!("{on}{range}")));
            assert_eq!(to.own(), Some(format!("{own}{range}")));
            assert_eq!(parse(&format!("{own}{range}")).as_ref(), Some(&to));
        }
        assert_eq!(of("a", "b", false).title(), "a..b in o/n");
        assert!(shown_here(&format!("{on}v1...v2")));
        // GitHub's page to open a pull request.
        assert!(!shown_here(&format!("{on}main...fix?expand=1")));
    }

    #[test]
    fn a_comparison_is_from_where_its_revisions_parted() {
        let dir = tempfile::tempdir().unwrap();
        let (up, here) = (dir.path().join("up"), dir.path().join("here"));
        let git = |at: &Path, args: &[&str]| {
            std::fs::create_dir_all(at).unwrap();
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .current_dir(at)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {out:?}");
        };
        git(&up, &["init", "-q", "-b", "main"]);
        let commit = |says: &str| git(&up, &["commit", "-q", "--allow-empty", "-m", says]);
        commit("one");
        git(&up, &["tag", "v1"]);
        git(dir.path(), &["clone", "-q", "up", "here"]);
        let on = "https://github.com/o/n";
        git(&here, &["remote", "add", "github", on]);
        let repo = Repo::discover(&here).unwrap();
        // What was added since the clone is fetched, a tag and a branch.
        commit("two");
        git(&up, &["tag", "v2"]);
        git(&up, &["checkout", "-q", "-b", "fix/x", "v1"]);
        commit("fix");
        let fetched = |rev: &str| repo.known_or_fetched("origin", rev);
        assert_eq!(fetched("v2").as_deref(), Ok("v2"));
        assert_eq!(fetched("fix/x").as_deref(), Ok("refs/remotes/origin/fix/x"));
        let error = fetched("gone").unwrap_err();
        assert!(error.starts_with("gone is not here: could not"), "{error}");
        let tip = Repo::discover(&up).unwrap().commit_hash("fix/x").unwrap();
        assert_eq!(fetched(&tip).as_ref(), Ok(&tip));

        let compared = |from: &str, to: &str, parted: bool| {
            let to = to.replace("fix/x", "refs/remotes/origin/fix/x");
            repo.compared(&Repository::new("o", "n"), from, &to, parted)
        };
        let is = |from: &str, to: &str| Ok((from.to_owned(), to.to_owned()));
        assert_eq!(compared("v1", "v2", true), is("v1", "v2"));
        let one = repo.commit_hash("v1").unwrap();
        let fix = "refs/remotes/origin/fix/x";
        assert_eq!(compared("v2", "fix/x", true), is(&one, fix));
        assert_eq!(compared("v2", "fix/x", false), is("v2", fix));
        assert!(
            repo.compared(&Repository::new("o", "m"), "v1", "v2", true)
                .is_err()
        );
    }

    #[test]
    fn links_to_comments_keep_which() {
        for (link, comment) in [
            ("/pull/3#issuecomment-1", "issuecomment-1"),
            ("/pull/3#pullrequestreview-2", "pullrequestreview-2"),
            ("/pull/3#discussion_r4", "discussion_r4"),
            ("/pull/3/files#r4", "discussion_r4"),
            ("/pull/3/changes?w=1#r4", "discussion_r4"),
            ("/issues/3#issuecomment-5", "issuecomment-5"),
        ] {
            let link = parse(&format!("https://github.com/o/n{link}")).unwrap();
            assert_eq!(link.comment(), Some(comment));
            assert_eq!(parse(&link.own().unwrap()).as_ref(), Some(&link));
            let page = link.page().unwrap();
            assert_eq!(parse(&page).as_ref(), Some(&link));
            assert!(is_of_comment(&page, comment));
            assert!(!is_of_comment(&page, "issuecomment-9"));
        }
        for anchor in ["", "issuecomment-", "issuecomment-1x", "r", "event-1"] {
            let link = parse(&format!("https://github.com/o/n/pull/3#{anchor}")).unwrap();
            assert_eq!(link.comment(), None, "{anchor}");
        }
        assert!(!is_of_comment(
            "https://github.com/o/n/pull/3",
            "issuecomment-1"
        ));
    }

    #[test]
    fn addresses_in_plain_text_end_where_they_do() {
        let found = |text: &str| -> Vec<String> {
            (addresses(text)
                .into_iter()
                .map(|range| text[range].to_owned()))
            .collect()
        };
        for (text, is) in [
            ("see https://a.b/c.", vec!["https://a.b/c"]),
            ("(http://a.b/c_(d)), x", vec!["http://a.b/c_(d)"]),
            ("[x](https://a.b?q=1#y)!", vec!["https://a.b?q=1#y"]),
            (
                r#"get("https://a.b/x"); // é https://é.x"#,
                vec!["https://a.b/x", "https://é.x"],
            ),
            (
                "https://a.b https://c.d/",
                vec!["https://a.b", "https://c.d/"],
            ),
            ("http://[::1]:80/", vec!["http://[::1]:80/"]),
            ("https:// https://. xhttps://a.b file:///a ://", vec![]),
            ("(see [https://a.b/(c).].)", vec!["https://a.b/(c)"]),
        ] {
            assert_eq!(found(text), is, "{text}");
        }
        // A long line made to be slow is read once, not once for each of its characters.
        let shut = format!("https://a{}", ")].".repeat(200_000));
        assert_eq!(found(&shut), ["https://a"]);
        assert!(found(&"https://.".repeat(100_000)).is_empty());
        let text = "é\nat https://a.b/c, https://d.e\nhttps://f.g";
        let setting = [("AB-".to_owned(), "https://a.b/<num>".to_owned())];
        let tickets = Tickets::new(&setting.into_iter().collect());
        let at = |offset: usize| page_at(text, offset, &tickets).map(|(range, _)| &text[range]);
        let start = text.find("https").unwrap();
        assert_eq!(at(start), Some("https://a.b/c"));
        assert_eq!(at(start + 13), Some("https://a.b/c"), "right after it");
        assert_eq!((at(start - 1), at(start + 14)), (None, None));
        assert_eq!(at(text.len()), Some("https://f.g"));
        assert_eq!(
            (at(1), at(text.len() + 1)),
            (None, None),
            "not at a character"
        );
        let found = page_at("é\n// see AB-12: https://c.d", 13, &tickets);
        assert_eq!(found, Some((10..15, "https://a.b/12".into())));
    }

    #[test]
    fn links_are_given_as_the_user_chose() {
        let to = |links: &str| Settings::parse(&format!("[agent]\nlinks = \"{links}\"\n")).unwrap();
        let (github, web, desktop) = (to("github"), to("web"), to("desktop"));
        let site = |rest: &str| format!("https://detente.kominick.com/{rest}");
        let on = |rest: &str| format!("https://github.com/o/n{rest}");
        let sha = "0123456789abcdef0123456789abcdef01234567";
        for (url, page, own) in [
            ("/pull/12", Some("pr/o/n/12"), Some("pr/o/n/12".to_owned())),
            (
                "/pull/12/files?w=1",
                Some("pr/o/n/12"),
                Some("pr/o/n/12".into()),
            ),
            (
                "/pull/12#issuecomment-1",
                Some("pr/o/n/12#issuecomment-1"),
                Some("pr/o/n/12#issuecomment-1".into()),
            ),
            ("/pulls", Some("pr/o/n"), None),
            ("/issues/3", Some("issue/o/n/3"), Some("issue/o/n/3".into())),
            (
                "/actions/runs/9/job/8",
                Some("run/o/n/9"),
                Some("run/o/n/9".into()),
            ),
            ("/issues", Some("issues/o/n"), None),
            ("/issues?q=label%3Abug", None, None),
            (
                "/commit/abcd",
                Some("commit/o/n/abcd"),
                Some("commit/o/n/abcd".into()),
            ),
            (
                "/compare/a/b...c",
                Some("compare/o/n/a/b...c"),
                Some("open?repo=o/n&compare=a/b...c".into()),
            ),
            ("", Some("code/o/n"), Some("open?repo=o/n".into())),
            (
                "/blob/main/src/a%20b.rs#L3-L9",
                Some("code/o/n?ref=main&path=src/a%20b.rs#L3-L9"),
                Some("open?repo=o/n&path=src/a%20b.rs&rev=main&line=3-9".into()),
            ),
            (
                &format!("/blob/{sha}/src/a.rs#L3"),
                Some(&format!("code/o/n?ref={sha}&path=src/a.rs#L3")),
                Some(format!("open?repo=o/n&path=src/a.rs&rev={sha}&line=3")),
            ),
            // The branch may be `fix/x`.
            ("/blob/fix/x/a.rs", None, None),
            ("/releases/tag/v1", Some("releases/o/n?tag=v1"), None),
        ] {
            let url = on(url);
            assert_eq!(given(&url, &github), url);
            assert_eq!(given(&url, &web), page.map_or(url.clone(), site), "{url}");
            let own = own.map(|own| format!("{SCHEME}{own}"));
            if let Some(own) = &own {
                let same = parse(own).unwrap();
                assert_eq!(same.repository(), parse(&url).unwrap().repository());
            }
            assert_eq!(given(&url, &desktop), own.unwrap_or(url));
        }
        // A page that only looks like a repository's is neither's.
        for url in [
            "https://github.com/settings/tokens",
            "https://github.com/login/device",
        ] {
            assert_eq!(
                (given(url, &web), given(url, &desktop)),
                (url.into(), url.into())
            );
        }
        // Another host is not on the site, and in the app.
        let other = "https://ghe.example.com/o/n/pull/3";
        assert_eq!(given(other, &web), other);
        assert_eq!(given(other, &desktop), "detente://pr/ghe.example.com/o/n/3");
        // Without a site, GitHub's.
        let none = Settings::parse("[agent]\nlinks = \"web\"\n[web]\nurl = \"\"\n").unwrap();
        assert_eq!(given(&on("/pull/1"), &none), on("/pull/1"));
    }

    #[test]
    fn a_link_has_a_title_and_a_page() {
        let of = |link: &str| {
            let link = parse(link).unwrap();
            (link.title(), link.page())
        };
        let page = |rest: &str| Some(format!("https://github.com/o/n{rest}"));
        assert_eq!(of("o/n#1"), ("o/n#1".into(), page("/pull/1")));
        assert_eq!(of("#1"), ("#1".into(), None));
        assert_eq!(
            of("detente://open?repo=o/n&path=a.rs&line=4"),
            ("a.rs in o/n".into(), page("/blob/HEAD/a.rs#L4"))
        );
        assert_eq!(of("detente://open?repo=o/n"), ("o/n".into(), page("")));
    }

    #[test]
    fn a_file_is_shown_at_the_revision_that_is_here() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .current_dir(dir.path())
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {out:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&["remote", "add", "origin", "https://github.com/o/n"]);
        git(&["update-ref", "refs/remotes/origin/fix/x", "HEAD"]);
        git(&["tag", "v1"]);
        let repo = Repo::discover(dir.path()).unwrap();
        let place = |link: &str| {
            let Some(Link::File {
                repository, places, ..
            }) = parse(&format!("https://github.com/o/n/blob/{link}"))
            else {
                panic!("{link}");
            };
            let place = repo.place_of(&repository, &places).unwrap();
            (place.rev, place.path.display().to_string(), place.missing)
        };
        let at = |rev: Option<&str>, path: &str, missing: Option<&str>| {
            (
                rev.map(str::to_owned),
                path.to_owned(),
                missing.map(str::to_owned),
            )
        };
        assert_eq!(place("main/src/a.rs"), at(None, "src/a.rs", None));
        assert_eq!(
            place("fix/x/src/a.rs"),
            at(Some("refs/remotes/origin/fix/x"), "src/a.rs", None)
        );
        assert_eq!(place("v1/a.rs"), at(Some("v1"), "a.rs", None));
        assert_eq!(place("gone/a.rs"), at(None, "a.rs", Some("gone")));
    }
}
