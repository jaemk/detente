//! The commit graph (GITOPS-8): the commits of a repository's branches, what points at them, and
//! the lanes that join each to its parents.

use crate::git::{Error, Repo};

/// What points at a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Label {
    /// `HEAD`, when no branch is checked out.
    Head,
    /// A local branch, and whether it is checked out.
    Branch(String, bool),
    /// A remote's branch: `origin/main`.
    Remote(String),
    Tag(String),
}

/// A commit of the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    /// The full hash, and the parents'.
    pub hash: String,
    pub parents: Vec<String>,
    pub author: String,
    /// When it was authored, in seconds since the Unix epoch.
    pub time: i64,
    pub subject: String,
    pub labels: Vec<Label>,
    /// Whether the history of a shallow clone starts at it: its parents were not fetched.
    pub cut: bool,
}

/// How a commit's row is drawn: its own lane, and the lines from the lanes at the top of the
/// row to those at its middle, and from there to those at its foot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lanes {
    pub commit: usize,
    pub above: Vec<(usize, usize)>,
    pub below: Vec<(usize, usize)>,
}

impl Lanes {
    /// How many lanes the row has.
    pub fn width(&self) -> usize {
        let lines = self.above.iter().chain(&self.below);
        lines
            .map(|(from, to)| *from.max(to))
            .chain([self.commit])
            .max()
            .map_or(0, |last| last + 1)
    }
}

/// The lanes of `commits`, each listed before its parents.
pub fn lanes(commits: &[Commit]) -> Vec<Lanes> {
    // The commit each lane leads down to.
    let mut open: Vec<Option<&str>> = Vec::new();
    let free = |open: &mut Vec<Option<&str>>| match open.iter().position(Option::is_none) {
        Some(lane) => lane,
        None => {
            open.push(None);
            open.len() - 1
        }
    };
    commits
        .iter()
        .map(|commit| {
            let leads = |to: &Option<&str>| *to == Some(commit.hash.as_str());
            let at = match open.iter().position(leads) {
                Some(lane) => lane,
                None => free(&mut open),
            };
            let mut row = Lanes {
                commit: at,
                ..Lanes::default()
            };
            for (lane, to) in open.iter_mut().enumerate() {
                if leads(to) {
                    row.above.push((lane, at));
                    *to = None;
                } else if to.is_some() {
                    row.above.push((lane, lane));
                    row.below.push((lane, lane));
                }
            }
            for (nth, parent) in commit.parents.iter().enumerate() {
                let parent = parent.as_str();
                let lane = match open.iter().position(|to| *to == Some(parent)) {
                    Some(lane) => lane,
                    // The first parent goes on in the commit's own lane.
                    None if nth == 0 => at,
                    None => free(&mut open),
                };
                open[lane] = Some(parent);
                row.below.push((at, lane));
            }
            while open.last().is_some_and(Option::is_none) {
                open.pop();
            }
            row
        })
        .collect()
}

/// What `git log` prints of a commit, for [`commits`].
const FORMAT: &str = "%H%x00%P%x00%an%x00%at%x00%D%x00%s";

/// The commits `git log` printed in [`FORMAT`].
fn commits(out: &[u8]) -> Vec<Commit> {
    String::from_utf8_lossy(out)
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(6, '\0');
            Some(Commit {
                hash: fields.next()?.to_owned(),
                parents: (fields.next()?.split_whitespace())
                    .map(str::to_owned)
                    .collect(),
                author: fields.next()?.to_owned(),
                time: fields.next()?.parse().unwrap_or(0),
                labels: labels(fields.next()?),
                subject: fields.next()?.to_owned(),
                cut: false,
            })
        })
        .collect()
}

/// The labels of git's `%D`, with full names.
fn labels(refs: &str) -> Vec<Label> {
    let mut labels: Vec<Label> = (refs.split(", "))
        .filter_map(|name| {
            let (name, current) = match name.strip_prefix("HEAD -> ") {
                Some(name) => (name, true),
                None => (name, false),
            };
            if name == "HEAD" {
                return Some(Label::Head);
            }
            if let Some(tag) = name.strip_prefix("tag: refs/tags/") {
                return Some(Label::Tag(tag.into()));
            }
            if let Some(branch) = name.strip_prefix("refs/heads/") {
                return Some(Label::Branch(branch.into(), current));
            }
            // A remote's `HEAD` names another of its branches.
            let remote = name.strip_prefix("refs/remotes/")?;
            (!remote.ends_with("/HEAD")).then(|| Label::Remote(remote.into()))
        })
        .collect();
    labels.sort_by_key(|label| match label {
        Label::Head | Label::Branch(_, true) => 0,
        Label::Branch(..) => 1,
        Label::Remote(_) => 2,
        Label::Tag(_) => 3,
    });
    labels
}

/// What commits are searched for: every part of it is in a commit found.
#[derive(Debug, Default, PartialEq, Eq)]
struct Search {
    /// In its message, or its hash's start when that is all there is.
    words: Vec<String>,
    /// In its author's name or address; any of them.
    authors: Vec<String>,
    /// In the path of a file it changed; any of them.
    paths: Vec<String>,
}

impl Search {
    /// Reads `text`: words, `author:NAME`, and `path:PART`, with what has spaces in it in double
    /// quotes.
    fn parse(text: &str) -> Search {
        let mut search = Search::default();
        let (mut part, mut quoted) = (String::new(), false);
        for c in text.chars().chain([' ']) {
            match c {
                '"' => quoted = !quoted,
                c if c.is_whitespace() && !quoted => search.add(&std::mem::take(&mut part)),
                c => part.push(c),
            }
        }
        // One whose quote is not closed yet.
        search.add(part.trim_end());
        search
    }

    fn add(&mut self, part: &str) {
        let (list, part) = match part.split_once(':') {
            Some(("author", name)) => (&mut self.authors, name),
            Some(("path", path)) => (&mut self.paths, path),
            _ => (&mut self.words, part),
        };
        if !part.is_empty() {
            list.push(part.to_owned());
        }
    }

    /// The start of a hash, when that is what is searched for.
    fn hash(&self) -> Option<&str> {
        let [word] = &self.words[..] else {
            return None;
        };
        let hash = (4..=64).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_hexdigit());
        (hash && self.authors.is_empty() && self.paths.is_empty()).then_some(word)
    }
}

/// The branch checked out when `state` ([`Repo::graph_state`]) was read; `None` with none.
pub fn branch_of(state: &str) -> Option<&str> {
    let (branch, _) = state.lines().next()?.rsplit_once(' ')?;
    branch.strip_prefix("refs/heads/")
}

impl Repo {
    /// The newest `count` commits of what is checked out, and with `all` of every branch and
    /// tag, each before its parents.
    pub fn graph(&self, all: bool, count: usize) -> Result<Vec<Commit>, Error> {
        self.listed(all, count, &["--topo-order"], &[])
    }

    /// The newest `count` of the commits [`Self::graph`] lists that `text` finds: words of their
    /// messages, `author:NAME`, and `path:PART` of a file they changed, whatever the case. The
    /// start of a hash finds its commit too, first.
    pub fn search_commits(
        &self,
        text: &str,
        all: bool,
        count: usize,
    ) -> Result<Vec<Commit>, Error> {
        let search = Search::parse(text);
        let mut args = vec!["-i".to_owned(), "-F".into(), "--all-match".into()];
        args.extend(search.words.iter().map(|word| format!("--grep={word}")));
        args.extend((search.authors.iter()).map(|name| format!("--author={name}")));
        // Its `*` goes over folders too.
        let paths: Vec<String> = (search.paths.iter())
            .map(|path| format!(":(top,icase)*{path}*"))
            .collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let mut found = self.listed(all, count, &args, &paths)?;
        if let Some(hash) = search.hash().filter(|hash| self.has_commit(hash)) {
            let format = format!("--format={FORMAT}");
            let args = ["log", "-1", "--no-show-signature", "--decorate=full"];
            let out = self.git(&[&args[..], &[&format, hash, "--"]].concat())?;
            let named = commits(&out);
            found.retain(|commit| named.iter().all(|n| n.hash != commit.hash));
            found.splice(0..0, named);
            found.truncate(count);
        }
        Ok(found)
    }

    /// The newest `count` commits `git log` lists with `options` and `paths`, of what is checked
    /// out, and with `all` of every branch and tag.
    fn listed(
        &self,
        all: bool,
        count: usize,
        options: &[&str],
        paths: &[&str],
    ) -> Result<Vec<Commit>, Error> {
        if !self.has_commit("HEAD") && !all {
            return Ok(Vec::new());
        }
        let (count, format) = (format!("-n{count}"), format!("--format={FORMAT}"));
        let mut args = vec![
            "log",
            "--no-show-signature",
            "--decorate=full",
            &format,
            &count,
        ];
        args.extend(options);
        if all {
            args.extend(["--branches", "--remotes", "--tags"]);
        }
        if self.has_commit("HEAD") {
            args.push("HEAD");
        }
        args.push("--");
        args.extend(paths);
        let mut commits = commits(&self.git_long(&args)?);
        // As a repository's first commit, one whose parents were not fetched is without any.
        if commits.iter().any(|commit| commit.parents.is_empty()) {
            let cut = self.shallow();
            for commit in &mut commits {
                commit.cut = cut.contains(&commit.hash);
            }
        }
        Ok(commits)
    }

    /// What the graph is drawn from: it is another when a branch or tag moved, or another is
    /// checked out ([`branch_of`]).
    pub fn graph_state(&self) -> Result<String, Error> {
        let refs = self.git(&["for-each-ref", "--format=%(objectname) %(refname)"])?;
        let branch = self
            .git(&["symbolic-ref", "-q", "HEAD"])
            .unwrap_or_default();
        let branch = String::from_utf8_lossy(&branch).trim().to_owned();
        let head = self.head_id().unwrap_or_default();
        Ok(format!(
            "{branch} {head}\n{}",
            String::from_utf8_lossy(&refs)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn commit(hash: &str, parents: &[&str]) -> Commit {
        Commit {
            hash: hash.into(),
            parents: parents.iter().map(|p| (*p).into()).collect(),
            author: String::new(),
            time: 0,
            subject: String::new(),
            labels: Vec::new(),
            cut: false,
        }
    }

    #[test]
    fn lanes_part_at_merges_and_join_at_forks() {
        // d merges c into b; both were made on a.
        let commits = [
            commit("d", &["b", "c"]),
            commit("c", &["a"]),
            commit("b", &["a"]),
            commit("a", &[]),
        ];
        let rows = lanes(&commits);
        let expected = [
            (0, vec![], vec![(0, 0), (0, 1)]),
            (1, vec![(0, 0), (1, 1)], vec![(0, 0), (1, 1)]),
            // Its parent has a lane already, which it joins.
            (0, vec![(0, 0), (1, 1)], vec![(1, 1), (0, 1)]),
            (1, vec![(1, 1)], vec![]),
        ];
        for (row, (at, above, below)) in rows.iter().zip(expected) {
            assert_eq!((row.commit, &row.above, &row.below), (at, &above, &below));
        }
        let widths: Vec<usize> = rows.iter().map(Lanes::width).collect();
        assert_eq!(widths, [2, 2, 2, 2]);
    }

    #[test]
    fn a_lane_that_ended_is_used_again() {
        // Two histories that share nothing, and a branch made on the first commit of one.
        let commits = [
            commit("x", &[]),
            commit("c", &["a"]),
            commit("b", &["a"]),
            commit("a", &[]),
        ];
        let at: Vec<usize> = lanes(&commits).iter().map(|row| row.commit).collect();
        assert_eq!(at, [0, 0, 1, 0]);
        let last = lanes(&commits).pop().unwrap();
        assert_eq!(last.above, [(0, 0)]);
    }

    #[test]
    fn labels_are_told_apart() {
        let refs = "HEAD -> refs/heads/main, tag: refs/tags/v1, refs/remotes/origin/main, \
                    refs/remotes/origin/HEAD, refs/heads/a/b, refs/stash";
        assert_eq!(
            labels(refs),
            [
                Label::Branch("main".into(), true),
                Label::Branch("a/b".into(), false),
                Label::Remote("origin/main".into()),
                Label::Tag("v1".into()),
            ]
        );
        assert_eq!(labels("HEAD"), [Label::Head]);
        assert_eq!(labels(""), []);
    }

    #[test]
    fn a_search_is_words_authors_and_paths() {
        let search = |words: &[&str], authors: &[&str], paths: &[&str]| {
            let all = |of: &[&str]| of.iter().map(|s| (*s).to_owned()).collect();
            Search {
                words: all(words),
                authors: all(authors),
                paths: all(paths),
            }
        };
        for (text, expected) in [
            ("", search(&[], &[], &[])),
            ("fix  login author:", search(&["fix", "login"], &[], &[])),
            (
                "author:\"Jane Doe\" path:src/ \"a b\"",
                search(&["a b"], &["Jane Doe"], &["src/"]),
            ),
            // Being typed.
            ("author:\"Jane D", search(&[], &["Jane D"], &[])),
            ("feat: x", search(&["feat:", "x"], &[], &[])),
        ] {
            assert_eq!(Search::parse(text), expected, "{text}");
        }
        let hash = |text: &str| Search::parse(text).hash().map(str::to_owned);
        assert_eq!(hash("0a1b2c3").as_deref(), Some("0a1b2c3"));
        for text in ["0a1", "0a1b2c3 x", "0a1b2c3 author:me", "login"] {
            assert_eq!(hash(text), None, "{text}");
        }
    }

    #[test]
    fn commits_are_found_by_message_author_path_and_hash() {
        let dir = tempfile::tempdir().unwrap();
        let d: &Path = dir.path();
        // Each a second after the last, so their order is known.
        let clock = std::cell::Cell::new(1_700_000_000);
        let git = |args: &[&str]| {
            clock.set(clock.get() + 1);
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=Me", "-c", "user.email=me@example.com"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .current_dir(d)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_COMMITTER_DATE", format!("{} +0000", clock.get()))
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-q", "-b", "main"]);
        let repo = Repo::discover(d).unwrap();
        assert_eq!(repo.search_commits("a", false, 10).unwrap(), []);
        let commit = |path: &str, message: &str, author: &str| {
            let path = d.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, message).unwrap();
            git(&["add", "."]);
            git(&["commit", "-qm", message, "--author", author]);
        };
        commit("src/Login.rs", "Fix the login (#12)", "Ann Lee <a@x.org>");
        commit("src/b.rs", "add b\n\nIt has no login.", "Bo <bo@x.org>");
        git(&["switch", "-qc", "side"]);
        commit("docs/c.md", "write c [x]", "Bo <bo@x.org>");
        git(&["switch", "-q", "main"]);
        let found = |text: &str, all: bool| {
            let commits = repo.search_commits(text, all, 10).unwrap();
            commits.into_iter().map(|c| c.subject).collect::<Vec<_>>()
        };
        let (fix, add, write) = ("Fix the login (#12)", "add b", "write c [x]");
        assert_eq!(found("LOGIN", true), [add, fix], "bodies too");
        assert_eq!(found("login fix", true), [fix], "each word");
        assert_eq!(found("[x]", true), [write], "as it is written");
        assert_eq!(found("[x]", false), [""; 0], "not of what is checked out");
        assert_eq!(found("author:bo", true), [write, add]);
        assert_eq!(found("author:\"ann lee\"", true), [fix]);
        assert_eq!(found("author:x.org login", true), [add, fix]);
        assert_eq!(found("path:login.rs", true), [fix]);
        assert_eq!(found("path:src/ author:bo", true), [add]);
        // Its hash finds one, also of another branch.
        let hash = git(&["rev-parse", "--short=8", "side"]);
        assert_eq!(found(&hash, false), [write]);
        assert_eq!(found("deadbeef", true), [""; 0]);
    }

    #[test]
    fn the_graph_is_read_with_what_points_at_it() {
        let dir = tempfile::tempdir().unwrap();
        let d: &Path = dir.path();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(d)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {out:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "Me"]);
        git(&["config", "user.email", "me@example.com"]);
        git(&["config", "commit.gpgsign", "false"]);
        let repo = Repo::discover(d).unwrap();
        for all in [false, true] {
            assert_eq!(repo.graph(all, 10).unwrap(), []);
        }
        let empty = |subject: &str| git(&["commit", "-q", "--allow-empty", "-m", subject]);
        empty("one");
        git(&["switch", "-qc", "side"]);
        empty("two");
        git(&["switch", "-q", "main"]);
        let subjects = |all| {
            let commits = repo.graph(all, 10).unwrap();
            commits.into_iter().map(|c| c.subject).collect::<Vec<_>>()
        };
        assert_eq!(subjects(false), ["one"]);
        assert_eq!(subjects(true), ["two", "one"]);
        let commits = repo.graph(true, 10).unwrap();
        assert_eq!(commits[0].parents, [commits[1].hash.clone()]);
        assert_eq!(commits[0].labels, [Label::Branch("side".into(), false)]);
        assert_eq!(commits[1].labels, [Label::Branch("main".into(), true)]);

        let state = repo.graph_state().unwrap();
        assert_eq!(repo.graph_state().unwrap(), state);
        assert_eq!(branch_of(&state), repo.checked_out().ok().as_deref());
        git(&["switch", "-q", "side"]);
        assert_ne!(repo.graph_state().unwrap(), state);
    }
}
