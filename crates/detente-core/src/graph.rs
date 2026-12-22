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

impl Repo {
    /// The newest `count` commits of what is checked out, and with `all` of every branch and
    /// tag, each before its parents.
    pub fn graph(&self, all: bool, count: usize) -> Result<Vec<Commit>, Error> {
        if !self.has_commit("HEAD") && !all {
            return Ok(Vec::new());
        }
        let count = format!("-n{count}");
        let mut args = vec![
            "log",
            "--topo-order",
            "--no-show-signature",
            "--decorate=full",
            "--format=%H%x00%P%x00%an%x00%at%x00%D%x00%s",
            &count,
        ];
        if all {
            args.extend(["--branches", "--remotes", "--tags"]);
        }
        if self.has_commit("HEAD") {
            args.push("HEAD");
        }
        args.push("--");
        let out = self.git(&args)?;
        let commits = String::from_utf8_lossy(&out)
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
                })
            })
            .collect();
        Ok(commits)
    }

    /// What the graph is drawn from: it is another when a branch or tag moved, or another is
    /// checked out.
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
        git(&["switch", "-q", "side"]);
        assert_ne!(repo.graph_state().unwrap(), state);
    }
}
