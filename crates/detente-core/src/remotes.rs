//! Fetching, pulling, and pushing the branch checked out (GITOPS-3). Each runs git as the user's
//! configuration has it, reports its progress to the [`crate::wait::Wait`] it is part of, and
//! says what it did in a line.

use crate::git::{Error, Head, Repo};
use crate::github::Upstream;
use crate::operation::Started;
use crate::wait::{CANCELLED, Wait};

/// How a pull joins what the branch and its upstream each have over the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    /// By a commit that has both.
    Merge,
    /// The branch's commits go on top of its upstream's.
    Rebase,
}

/// How to push the branch checked out ([`Repo::push_branch`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Push {
    /// What it has over its upstream.
    Plain,
    /// [`Push::Plain`], also for one that may be of a pull request ([`Pushed::OfPull`]).
    New,
    /// Replacing the commits its upstream has, when they were this branch's own.
    Force,
    /// Replacing what its upstream has, as long as it is at this commit ([`Pushed::Replaces`]).
    Over(String),
}

/// What a push came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pushed {
    /// It went through; said in a line.
    Done(String),
    /// It is not pushed: nothing says where to, and `branch` was made at the head of pull request
    /// `pull`, whose branch may be another repository's. [`Push::New`] makes it one of remote `to`.
    OfPull {
        branch: String,
        to: String,
        pull: String,
    },
    /// It is not pushed: `to` was last seen here at `at`, with `commits`, newest first, that
    /// `branch` never had. [`Push::Over`] with `at` replaces them.
    Replaces {
        branch: String,
        to: String,
        at: String,
        commits: Vec<Lost>,
    },
    /// It is not pushed: `to` has commits that would be lost.
    Refused {
        branch: String,
        to: String,
        has: Kept,
        from: From,
    },
}

/// How a branch gets the commits that the one it is pushed to has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum From {
    /// By a pull: that is its upstream.
    Upstream,
    /// By a pull once it follows that one of this remote's ([`Repo::follow`]), as it does once
    /// pushed.
    New(String),
    /// By a fetch from this remote, and a merge: its upstream stays another one.
    Other(String),
}

/// Where a branch is pushed to.
pub(crate) struct Place {
    branch: String,
    /// As it is said (`origin/fix`), and the remote that is of.
    pub(crate) to: String,
    pub(crate) remote: String,
    /// What `git push` is given for that, when git does not know.
    args: Vec<String>,
    /// The branch there by its full name, and the ref here with the commit it was last seen at.
    /// `None` when git decides, and not on one.
    pub(crate) seen: Option<(String, String)>,
    pub(crate) from: From,
    /// Whether git keeps no ref for it.
    pub(crate) of_pull: bool,
}

/// A commit a push would take from the remote's branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lost {
    /// Its short hash.
    pub name: String,
    pub author: String,
    pub subject: String,
}

/// Which commits keep a push from being done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    /// Some the branch does not have: they are pulled first.
    More,
    /// Those the branch had before it was amended, rebased, or reset.
    Older,
    /// Some that were not seen here, so what a push with force would replace is not known: they
    /// are fetched first.
    Unseen,
}

/// What a push with force may replace.
pub(crate) enum Lease {
    /// The options that say so, and the commit the branch there was last seen at.
    Held(Vec<String>, Option<String>),
    /// The branch there has these commits of others, up to this one.
    Others(String, Vec<Lost>),
}

/// `1 commit`, `2 commits`.
pub(crate) fn commits(count: usize) -> String {
    match count {
        1 => "1 commit".into(),
        count => format!("{count} commits"),
    }
}

/// What `error` of a cancelled push to `to` says when something went there: `to` may have it all.
pub(crate) fn cancelled_late(error: &Error, to: &str) -> Option<String> {
    let sent = Wait::current().is_some_and(|wait| wait.sent());
    let maybe = format!("{CANCELLED}, but {to} may have it");
    (error.cancelled() && sent).then(|| error.message.replacen(CANCELLED, &maybe, 1))
}

/// What `error` says of git's, without the lines that are advice, name the remote's URL, or say
/// what git set out to do, and with what to do when git would have asked for a password.
pub(crate) fn said(error: &Error) -> String {
    let noise = ["hint: ", "To ", "Updating "];
    let lines: Vec<&str> = (error.message.lines())
        .filter(|line| *line != "hint:" && !noise.iter().any(|noise| line.starts_with(noise)))
        .collect();
    let message = lines.join("\n");
    let asked = ["terminal prompts disabled", "could not read Username"];
    let refused = [
        "Permission denied (publickey",
        "Host key verification failed",
    ];
    if error.cancelled() {
        message
    } else if asked.iter().any(|asked| message.contains(asked)) {
        format!(
            "{message}\ngit has no credentials for the remote: run `gh auth setup-git`, or the \
             command once in a terminal"
        )
    } else if refused.iter().any(|refused| message.contains(refused)) {
        format!(
            "{message}\nssh can not ask here: run `ssh-add` for a key with a passphrase, or the \
             command once in a terminal"
        )
    } else {
        message
    }
}

impl Repo {
    /// The names of the remotes.
    pub fn remotes(&self) -> Result<Vec<String>, Error> {
        let out = self.git(&["remote"])?;
        let names = String::from_utf8_lossy(&out);
        Ok(names.lines().map(str::to_owned).collect())
    }

    /// The value of configuration `key`, when it has one.
    pub(crate) fn config(&self, key: &str) -> Option<String> {
        let out = self.git(&["config", "--get", key]).ok()?;
        Some(String::from_utf8_lossy(&out).trim_end().to_owned())
    }

    /// What is checked out, with how far it is from its upstream.
    pub fn head(&self) -> Result<Head, String> {
        self.status_and_head()
            .map(|(_, head)| head)
            .map_err(|e| e.to_string())
    }

    /// Fetches the commit with the whole hash `sha` from `remote`, which its host must have on a
    /// branch, a tag, or a pull request.
    pub fn fetch_commit(&self, remote: &str, sha: &str) -> Result<(), String> {
        self.fetch_ref(remote, sha)
    }

    /// Fetches `refspec` from `remote`.
    pub(crate) fn fetch_ref(&self, remote: &str, refspec: &str) -> Result<(), String> {
        self.git_transfer(&["fetch", "--quiet", "--no-tags", "--", remote, refspec])
            .map_err(|e| format!("could not fetch it: {}", said(&e)))
    }

    /// Fetches from the branch's remote (`git fetch`), and says how far the branch is from its
    /// upstream then. A remote's branch that is gone there goes here too.
    pub fn fetch(&self) -> Result<String, String> {
        self.fetching(&["fetch"])
            .map_err(|(e, _)| format!("could not fetch: {}", said(&e)))?;
        let head = self.head()?;
        let (Some(branch), Some(upstream)) = (&head.branch, &head.upstream) else {
            return Ok("fetched".into());
        };
        if head.gone {
            return Ok(format!(
                "fetched: {upstream}, the upstream of {branch}, is gone"
            ));
        }
        Ok(match (head.ahead, head.behind) {
            (0, 0) => format!("fetched: {branch} is up to date with {upstream}"),
            (ahead, 0) => format!(
                "fetched: {branch} is {} ahead of {upstream}",
                commits(ahead)
            ),
            (0, behind) => format!("fetched: {branch} is {} behind {upstream}", commits(behind)),
            (ahead, behind) => format!(
                "fetched: {branch} is {} ahead of {upstream} and {} behind",
                commits(ahead),
                commits(behind)
            ),
        })
    }

    /// Fetches from `remote`, which is not the one [`Self::fetch`] fetches from, `to`
    /// (`origin/fix`), a branch of it, among others.
    pub fn fetch_from(&self, remote: &str, to: &str) -> Result<String, String> {
        let named = to.strip_prefix(&format!("{remote}/")).filter(|name| {
            self.config(&format!("remote.{remote}.url")).is_some()
                && !self.fetches(remote, &format!("refs/heads/{name}"))
        });
        let named = named.map(|name| format!("+refs/heads/{name}:refs/remotes/{remote}/{name}"));
        let mut args = vec!["fetch", "--quiet", "--", remote];
        args.extend(named.as_deref());
        self.git_transfer(&args)
            .map_err(|e| format!("could not fetch from {remote}: {}", said(&e)))?;
        Ok(match named {
            Some(_) => format!("fetched {to}"),
            None => format!("fetched from {remote}"),
        })
    }

    /// Whether git is configured to fetch the branch `full` (`refs/heads/fix`) of `remote`. In a
    /// clone of a single branch it is not to fetch the others.
    fn fetches(&self, remote: &str, full: &str) -> bool {
        let specs = self.git(&["config", "--get-all", &format!("remote.{remote}.fetch")]);
        let specs = String::from_utf8_lossy(&specs.unwrap_or_default()).into_owned();
        specs.lines().any(|spec| {
            let from = spec.trim_start_matches('+').split(':').next();
            let from = from.unwrap_or_default();
            match from.split_once('*') {
                Some((start, end)) => full.starts_with(start) && full.ends_with(end),
                None => from == full,
            }
        })
    }

    /// Runs `git COMMAND`, a `fetch` or `pull` with its options, for the branch checked out: from its
    /// remote, or from where its pull request is. An error is with whether a pull began to join what
    /// it fetched.
    fn fetching(&self, command: &[&str]) -> Result<(), (Error, bool)> {
        let pulls = command[0] == "pull";
        let from = self.checked_out().ok().and_then(|branch| {
            let upstream = self.pull_upstream(&branch)?;
            self.fetch_source(&branch, &upstream)
        });
        let mut args = [command, &["--quiet"]].concat();
        if !pulls && from.is_none() && self.prunes() {
            args.push("--prune");
        }
        if let Some([remote, spec]) = &from {
            args.extend(["--no-tags", "--", remote, spec]);
        }
        match pulls {
            true => self.git_pull(&args),
            false => self.git_transfer(&args).map_err(|error| (error, false)),
        }
    }

    /// Whether a fetch takes away the branches here of a remote that are gone there. Unless git is
    /// configured about that, and only where nothing but what was fetched is kept: a fetch into
    /// `refs/heads`, as of a mirror, would delete branches.
    fn prunes(&self) -> bool {
        let of_any = |key: &str| {
            self.git(&["config", "--get-regexp", key])
                .unwrap_or_default()
        };
        if !of_any(r"^(fetch|remote\..*)\.prune$").is_empty() {
            return false;
        }
        let specs = of_any(r"^remote\..*\.fetch$");
        let specs = String::from_utf8_lossy(&specs);
        (specs.lines().filter_map(|line| line.rsplit_once(':')))
            .all(|(_, to)| to.starts_with("refs/remotes/"))
    }

    /// Brings the branch up to its upstream (`git pull`), by a merge or a rebase as `join` says, or
    /// else as git is configured. A branch that has commits of its own, with neither, is left as it
    /// is ([`Started::Apart`]).
    pub fn pull(&self, join: Option<Join>) -> Result<Started, String> {
        // git begins a merge over a cherry-pick whose conflicts are resolved.
        if let Some(op) = self.operation() {
            return match self.has_unmerged() {
                true => Ok(Started::Conflicts),
                false => Err(format!("could not pull: a {op} is in progress")),
            };
        }
        let head = self.head()?;
        let Some(branch) = head.branch else {
            return Err("could not pull: no branch is checked out".into());
        };
        let Some(upstream) = head.upstream else {
            return Err(format!("could not pull: {branch} has no upstream"));
        };
        let before = self.head_id();
        let pull: &[&str] = match join {
            None => &["pull"],
            Some(Join::Merge) => &["pull", "--no-rebase", "--ff"],
            Some(Join::Rebase) => &["pull", "--rebase"],
        };
        if let Err((error, began)) = self.fetching(pull) {
            if let Some(op) = self.operation() {
                if self.conflicted(op, &error) {
                    return Ok(Started::Conflicts);
                }
                // Not one that kept the pull from beginning.
                if began {
                    let left = self.abort_operation(op);
                    left.map_err(|e| format!("could not pull: {}", said(&e)))?;
                }
            }
            let now = self.head()?;
            if !error.cancelled()
                && join.is_none()
                && now.ahead > 0
                && now.behind > 0
                && !self.joins(&branch)
            {
                return Ok(Started::Apart {
                    branch,
                    upstream,
                    ours: now.ahead,
                    theirs: now.behind,
                });
            }
            if error.of_changes_in_the_way() {
                return Ok(Started::WouldLose);
            }
            return Err(format!("could not pull: {}", said(&error)));
        }
        let new = before.map_or(0, |before| {
            let range = format!("{before}..{}", self.seen(&branch));
            let out = self.git(&["rev-list", "--count", &range]);
            out.ok()
                .and_then(|out| String::from_utf8_lossy(&out).trim().parse().ok())
                .unwrap_or(0)
        });
        Ok(self.went_through(match new {
            0 => format!("{branch} is up to date with {upstream}"),
            new => format!("pulled {} from {upstream} into {branch}", commits(new)),
        }))
    }

    /// Whether git is configured to join what `branch` and its upstream each have, by a merge or a
    /// rebase.
    fn joins(&self, branch: &str) -> bool {
        match self.config("pull.ff") {
            Some(ff) => ff != "only",
            None => ["pull.rebase", &format!("branch.{branch}.rebase")]
                .iter()
                .any(|key| self.config(key).is_some()),
        }
    }

    /// The remote a branch without an upstream is pushed to: the one configured, `origin`, or
    /// the only one.
    fn push_remote(&self, branch: &str) -> Result<String, String> {
        let configured = [
            format!("branch.{branch}.pushRemote"),
            "remote.pushDefault".into(),
            format!("branch.{branch}.remote"),
        ];
        // `.` is this repository: the branch's upstream is another one here.
        let set = configured.iter().filter_map(|key| self.config(key));
        if let Some(remote) = set.into_iter().find(|remote| remote != ".") {
            return Ok(remote);
        }
        let mut remotes = self.remotes().map_err(|e| e.to_string())?;
        match remotes.iter().position(|r| r == "origin") {
            Some(origin) => Ok(remotes.swap_remove(origin)),
            None if remotes.len() == 1 => Ok(remotes.swap_remove(0)),
            None if remotes.is_empty() => Err("there is no remote to push to".into()),
            None => Err(format!(
                "which remote to push {branch} to is not known: set `git config \
                 remote.pushDefault` to one of {}",
                remotes.join(", ")
            )),
        }
    }

    /// Makes the branch of its own name at `remote` the upstream of the one checked out, for
    /// [`Self::pull`] to pull from it.
    pub fn follow(&self, remote: &str) -> Result<(), String> {
        let branch = self.checked_out()?;
        let name = format!("refs/heads/{branch}");
        for (key, value) in [("remote", remote), ("merge", &name)] {
            self.git(&["config", &format!("branch.{branch}.{key}"), value])
                .map_err(|e| format!("could not set the upstream of {branch}: {}", said(&e)))?;
        }
        Ok(())
    }

    /// The branch checked out, and the one it is pushed to as that is said (`origin/fix`).
    pub fn pushes_to(&self) -> Result<(String, String), String> {
        let place = self.place(&self.head()?);
        place
            .map(|place| (place.branch, place.to))
            .map_err(|why| format!("could not push: {why}"))
    }

    /// Where the branch of `head` is pushed to.
    pub(crate) fn place(&self, head: &Head) -> Result<Place, String> {
        let branch = (head.branch.clone()).ok_or("no branch is checked out")?;
        let (full, here) = (format!("refs/heads/{branch}"), branch.clone());
        let at = |remote: &str| Some((full.clone(), format!("refs/remotes/{remote}/{here}")));
        if let Some(upstream) = self.pull_upstream(&branch) {
            if let Some(remote) = upstream.pushed_to {
                let (seen, from) = (at(&remote), From::Other(remote.clone()));
                let name = full.clone();
                let args = vec!["--".into(), remote.clone(), full];
                let to = Upstream {
                    remote: remote.clone(),
                    name,
                    pushed_to: None,
                };
                return Ok(Place {
                    remote,
                    to: to.shown(),
                    branch,
                    args,
                    seen,
                    from,
                    of_pull: false,
                });
            }
            let there = upstream.branch().ok_or_else(|| {
                format!(
                    "{branch} is of {}, whose branch you may not push to. Git > New Branch... \
                     makes one of your own from it",
                    upstream.shown()
                )
            })?;
            let spec = format!("{full}:refs/heads/{there}");
            return Ok(Place {
                remote: upstream.remote.clone(),
                to: upstream.shown(),
                args: vec!["--".into(), upstream.remote.clone(), spec],
                seen: Some((upstream.name.clone(), self.seen(&branch))),
                branch,
                from: From::Upstream,
                of_pull: true,
            });
        }
        let own = head.upstream.clone().filter(|upstream| {
            (upstream.split_once('/')).is_some_and(|(_, name)| name == branch)
                || self.config("push.default").is_some()
        });
        let Some(upstream) = own else {
            let remote = self.push_remote(&branch)?;
            return Ok(Place {
                to: format!("{remote}/{branch}"),
                args: vec!["--set-upstream".into(), remote.clone(), full.clone()],
                seen: at(&remote),
                branch,
                remote: remote.clone(),
                from: From::New(remote),
                of_pull: false,
            });
        };
        let format = "--format=%(upstream:remotename)%00%(push:remotename)%00%(push)";
        let out = self.git(&["for-each-ref", format, &full]);
        let out = String::from_utf8_lossy(&out.unwrap_or_default()).into_owned();
        let mut out = out.trim_end().split('\0');
        let mut next = || out.next().unwrap_or_default();
        let (from, remote, seen) = (next(), next(), next());
        let name = seen.strip_prefix(&format!("refs/remotes/{remote}/"));
        // git does not say which branch it is of a remote other than the upstream's: its own.
        let name = name.or_else(|| (from != remote && !remote.is_empty()).then_some(&*branch));
        let to = name.map_or(upstream.clone(), |name| format!("{remote}/{name}"));
        let seen = name.map(|name| {
            let seen = format!("refs/remotes/{remote}/{name}");
            (format!("refs/heads/{name}"), seen)
        });
        Ok(Place {
            from: match to == upstream {
                true => From::Upstream,
                false => From::Other(remote.to_owned()),
            },
            remote: remote.to_owned(),
            to,
            args: Vec::new(),
            seen,
            branch,
            of_pull: false,
        })
    }

    /// Pushes the branch checked out to its upstream (`git push`). One without an upstream, or
    /// made from another branch's, goes to a branch of its own name, its upstream from then on. A
    /// pull request's goes to the branch that is from. [`Push::Force`] replaces commits there that
    /// were its own, and [`Push::Over`] others too, never ones pushed since they were seen here
    /// (`--force-with-lease`).
    pub fn push_branch(&self, how: Push) -> Result<Pushed, String> {
        let failed = |why: String| format!("could not push: {why}");
        let head = self.head()?;
        let place = self.place(&head).map_err(failed)?;
        let Some(at) = self.head_id() else {
            return Err(failed(format!("{} has no commits", place.branch)));
        };
        if let From::New(remote) = &place.from
            && how != Push::New
            && let Some(pull) = self.made_at_pull(&place.branch)
        {
            return Ok(Pushed::OfPull {
                branch: place.branch,
                to: remote.clone(),
                pull,
            });
        }
        let gone = head.gone && place.from == From::Upstream;
        let mut args = vec!["push".to_owned(), "--quiet".into()];
        let mut was = None;
        // Of one that is gone no commits were seen that a lease could name.
        if matches!(how, Push::Force | Push::Over(_)) && !gone {
            match (self.lease(&place, &how)).map_err(|e| failed(said(&e)))? {
                Lease::Held(options, at) => {
                    args.extend(options);
                    was = at;
                }
                Lease::Others(at, commits) => {
                    return Ok(Pushed::Replaces {
                        branch: place.branch,
                        to: place.to,
                        at,
                        commits,
                    });
                }
            }
        }
        args.extend(place.args.iter().cloned());
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        // The commit pushed is `at`, not one that was made meanwhile.
        let done = self.git_transfer(&args);
        let tracked = self.tracks(&place);
        if let Err(error) = done {
            let has = match error.keeps() {
                // Not of one with commits that were not fetched either.
                Some(Kept::More) if error.message.contains(BEHIND) && self.had_all(&place) => {
                    Kept::Older
                }
                Some(has) => has,
                None => {
                    let maybe = cancelled_late(&error, &place.to);
                    return Err(failed(maybe.unwrap_or_else(|| said(&error))));
                }
            };
            return Ok(Pushed::Refused {
                branch: place.branch,
                to: place.to,
                has,
                from: match place.from {
                    // One git does not fetch can not be followed.
                    From::New(remote) if !tracked => From::Other(remote),
                    from => from,
                },
            });
        }
        if place.of_pull {
            self.pushed(&place.branch, &at);
        }
        if !tracked && let Some((_, seen)) = &place.seen {
            // git says where the others are now, for a push with force to know what it replaces.
            let _ = self.git(&["update-ref", seen, &at]);
        }
        let Place {
            branch, to, from, ..
        } = place;
        Ok(Pushed::Done(match (from, was, head.ahead) {
            (from, Some(was), _) => {
                let new = if matches!(from, From::New(_)) {
                    ", its upstream now"
                } else {
                    ""
                };
                let was = crate::git::short(&was);
                format!("pushed {branch} to {to}{new}, replacing what it had: it was at {was}")
            }
            (From::New(_), ..) => format!("pushed {branch} to {to}, its upstream now"),
            (From::Upstream, ..) if gone => format!("pushed {branch} to {to}, which was gone"),
            (From::Upstream, _, ahead) if how == Push::Plain && !head.uncounted => match ahead {
                0 => format!("{to} is up to date with {branch}"),
                ahead => format!("pushed {} to {to}", commits(ahead)),
            },
            _ => format!("pushed {branch} to {to}"),
        }))
    }

    /// What keeps a push with force to `place` from replacing more than `how` says.
    pub(crate) fn lease(&self, place: &Place, how: &Push) -> Result<Lease, Error> {
        let Some((name, seen)) = &place.seen else {
            let options = ["--force-with-lease", "--force-if-includes"];
            return Ok(Lease::Held(options.map(String::from).to_vec(), None));
        };
        let at = match how {
            Push::Over(at) => at.clone(),
            // Without one there is to be none there.
            _ => self.commit_hash(seen).unwrap_or_default(),
        };
        if *how == Push::Force && !at.is_empty() {
            let others = self.others_in(&place.branch, &at, seen)?;
            if !others.is_empty() {
                return Ok(Lease::Others(at, others));
            }
        }
        let options = vec![format!("--force-with-lease={name}:{at}")];
        Ok(Lease::Held(options, Some(at).filter(|at| !at.is_empty())))
    }

    /// Whether git keeps where the branch there was seen last, as it is pushed and fetched.
    pub(crate) fn tracks(&self, place: &Place) -> bool {
        match (&place.from, &place.seen) {
            (From::New(remote) | From::Other(remote), Some((name, _))) => {
                self.fetches(remote, name)
            }
            _ => true,
        }
    }

    /// Whether every commit `place` has over its branch, as last seen here, is the user's, and was
    /// of the branch once.
    fn had_all(&self, place: &Place) -> bool {
        let others = place.seen.as_ref().and_then(|(_, seen)| {
            let at = self.commit_hash(seen).ok()?;
            self.others_in(&place.branch, &at, seen).ok()
        });
        others.is_some_and(|others| others.is_empty())
    }

    /// [`Self::had_all`] of the branch of `head`, when it is pushed to its upstream.
    pub(crate) fn replaces_its_own(&self, head: &Head) -> bool {
        let place = self.place(head);
        place.is_ok_and(|place| place.from == From::Upstream && self.had_all(&place))
    }

    /// Whether a remote's branch has the commit checked out, as last seen here.
    pub fn is_pushed(&self) -> bool {
        let at = ["for-each-ref", "--count=1", "--contains=HEAD"];
        let seen = ["refs/remotes", crate::github::SEEN];
        (self.git(&[&at[..], &seen].concat())).is_ok_and(|refs| !refs.is_empty())
    }

    /// The commits up to `tip`, newest first, that `branch` does not have and never had, as far
    /// back as its log goes: they are someone else's.
    pub(crate) fn not_once_in(&self, branch: &str, tip: &str) -> Result<Vec<Lost>, Error> {
        let full = format!("refs/heads/{branch}");
        let log = self.git(&["reflog", "show", "--format=%H", &full]);
        let log = String::from_utf8_lossy(&log.unwrap_or_default()).into_owned();
        let known = log.lines().chain([full.as_str()]);
        let input = known.fold(format!("{tip}\n"), |all, rev| all + "^" + rev + "\n");
        let lost = self.lost(&["--ignore-missing", "--stdin"], &input)?;
        Ok(lost.into_iter().map(|(commit, _)| commit).collect())
    }

    /// The commits up to `tip`, where `seen` is, that a push of `branch` with force takes away and
    /// that are not known to be the user's own: [`Self::not_once_in`], and those another made that
    /// it had, as when they were pulled and then reset away. Not those it has as other commits, as
    /// a rebase makes them, or that another branch of a remote has.
    fn others_in(&self, branch: &str, tip: &str, seen: &str) -> Result<Vec<Lost>, Error> {
        let mut lost = self.not_once_in(branch, tip)?;
        let both = format!("refs/heads/{branch}...{tip}");
        let but = seen.strip_prefix("refs/remotes/").unwrap_or(seen);
        let but = format!("--exclude={but}");
        let had = [
            "--cherry-pick",
            "--right-only",
            "--no-merges",
            &both,
            "--not",
            &but,
            "--exclude=*/HEAD",
            "--remotes",
        ];
        let had = self.lost(&had, "")?;
        // `NAME <EMAIL> SECONDS ZONE`
        let me = self.git(&["var", "GIT_AUTHOR_IDENT"]).unwrap_or_default();
        let me = String::from_utf8_lossy(&me).into_owned();
        let me = me.split_once(" <").unwrap_or_default();
        let me = (me.0, me.1.split_once('>').unwrap_or_default().0);
        for (commit, email) in had {
            let mine = commit.author == me.0 || email.eq_ignore_ascii_case(me.1);
            if !mine && !lost.contains(&commit) {
                lost.push(commit);
            }
        }
        Ok(lost)
    }

    /// The commits `git log` lists for `args`, with `input` on its standard input, each with its
    /// author's address.
    fn lost(&self, args: &[&str], input: &str) -> Result<Vec<(Lost, String)>, Error> {
        let log = [
            "log",
            "--no-show-signature",
            "--format=%ae%x00%h%x00%an%x00%s",
        ];
        let out = self.git_with(&[&log[..], args].concat(), &[], input.as_bytes())?;
        let lost = |line: &str| {
            let mut fields = line.splitn(4, '\0').map(str::to_owned);
            let email = fields.next()?;
            let commit = Lost {
                name: fields.next()?,
                author: fields.next()?,
                subject: fields.next()?,
            };
            Some((commit, email))
        };
        Ok(String::from_utf8_lossy(&out)
            .lines()
            .filter_map(lost)
            .collect())
    }
}

/// What git says of a branch with commits that were fetched and are not in the one pushed.
const BEHIND: &str = "(non-fast-forward)";

impl Error {
    /// The commits that kept a push from being done, when it was refused for some.
    fn keeps(&self) -> Option<Kept> {
        let has = |any: [&str; 2]| any.iter().any(|why| self.message.contains(why));
        if has(["(stale info)", "(remote ref updated since checkout)"]) {
            return Some(Kept::Unseen);
        }
        has([BEHIND, "(fetch first)"]).then_some(Kept::More)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::operation::STASH_CONFLICTS;
    use std::path::Path;
    use std::process::Command;

    pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    pub(crate) fn commit(dir: &Path, file: &str, text: &str) {
        std::fs::write(dir.join(file), text).unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", &format!("{file}: {}", text.trim())]);
    }

    /// A bare repository, `ours` cloned from it with a commit on `main`, and `theirs`.
    pub(crate) fn clones() -> (tempfile::TempDir, Repo, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q", "--bare", "-b", "main", "hub"]);
        for name in ["ours", "theirs"] {
            git(d, &["clone", "-q", "hub", name]);
            let clone = d.join(name);
            git(&clone, &["config", "user.name", "Me"]);
            git(&clone, &["config", "user.email", "me@example.com"]);
            // The user's own does not decide what the tests see.
            git(&clone, &["config", "commit.gpgsign", "false"]);
        }
        let (ours, theirs) = (d.join("ours"), d.join("theirs"));
        git(&ours, &["switch", "-qC", "main"]);
        commit(&ours, "a", "one\n");
        git(&ours, &["push", "-q", "-u", "origin", "main"]);
        git(&theirs, &["fetch", "-q"]);
        git(&theirs, &["switch", "-qC", "main", "origin/main"]);
        (dir, Repo::discover(&ours).unwrap(), theirs)
    }

    /// What a push that goes through says.
    fn pushed(repo: &Repo, how: Push) -> String {
        match repo.push_branch(how).unwrap() {
            Pushed::Done(said) => said,
            other => panic!("not pushed: {other:?}"),
        }
    }

    /// Which commits keep a push from going through.
    fn refused(repo: &Repo, how: Push) -> Kept {
        match repo.push_branch(how).unwrap() {
            Pushed::Refused { has, .. } => has,
            other => panic!("not refused: {other:?}"),
        }
    }

    #[test]
    fn fetch_pull_and_push_say_what_they_did() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root().to_owned();
        assert_eq!(
            ours.fetch().unwrap(),
            "fetched: main is up to date with origin/main"
        );
        commit(&theirs, "b", "1\n");
        commit(&theirs, "b", "2\n");
        git(&theirs, &["push", "-q"]);
        assert_eq!(
            ours.fetch().unwrap(),
            "fetched: main is 2 commits behind origin/main"
        );
        let done = |said: &str| Ok(Started::Done(said.into()));
        assert_eq!(
            ours.pull(None),
            done("pulled 2 commits from origin/main into main")
        );
        assert_eq!(std::fs::read_to_string(d.join("b")).unwrap(), "2\n");
        assert_eq!(ours.pull(None), done("main is up to date with origin/main"));

        commit(&d, "a", "two\n");
        assert_eq!(
            ours.fetch().unwrap(),
            "fetched: main is 1 commit ahead of origin/main"
        );
        assert_eq!(pushed(&ours, Push::Plain), "pushed 1 commit to origin/main");
        assert_eq!(
            pushed(&ours, Push::Plain),
            "origin/main is up to date with main"
        );
    }

    #[test]
    fn a_branch_without_an_upstream_gets_one_of_its_name() {
        let (_dir, ours, _) = clones();
        let d = ours.root();
        git(d, &["switch", "-qc", "fix"]);
        assert_eq!(
            ours.pull(None),
            Err("could not pull: fix has no upstream".into())
        );
        let said = "pushed fix to origin/fix, its upstream now";
        assert_eq!(pushed(&ours, Push::Plain), said);
        assert_eq!(
            git(d, &["rev-parse", "--abbrev-ref", "@{upstream}"]),
            "origin/fix"
        );
        // One made from `origin/main` is not pushed there.
        git(d, &["switch", "-qc", "other", "--track", "origin/main"]);
        commit(d, "a", "other\n");
        let said = "pushed other to origin/other, its upstream now";
        assert_eq!(pushed(&ours, Push::Plain), said);

        git(d, &["switch", "-q", "--detach"]);
        let push = ours.push_branch(Push::Plain).map(drop);
        for said in [push, ours.pull(None).map(drop)] {
            assert!(said.unwrap_err().ends_with("no branch is checked out"));
        }
        git(d, &["switch", "-qc", "alone"]);
        git(d, &["remote", "remove", "origin"]);
        assert_eq!(
            ours.push_branch(Push::Plain),
            Err("could not push: there is no remote to push to".into())
        );
    }

    #[test]
    fn a_branch_whose_upstream_is_gone_is_made_there_again() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root();
        git(d, &["tag", "kept"]);
        git(d, &["switch", "-qc", "fix"]);
        commit(d, "a", "fix\n");
        pushed(&ours, Push::Plain);
        for how in [Push::Plain, Push::Force] {
            git(&theirs, &["push", "-q", "origin", ":fix"]);
            assert_eq!(
                ours.fetch().unwrap(),
                "fetched: origin/fix, the upstream of fix, is gone"
            );
            assert!(ours.head().unwrap().gone);
            let said = "pushed fix to origin/fix, which was gone";
            assert_eq!(pushed(&ours, how), said);
            assert!(!ours.head().unwrap().gone);
        }
        assert_eq!(git(d, &["tag"]), "kept");

        // As git is configured, and never where it would delete branches of the user's.
        let prunes_with = |key: &str, value: &str| {
            git(d, &["config", key, value]);
            let prunes = ours.prunes();
            git(d, &["config", "--unset", key]);
            prunes
        };
        assert!(ours.prunes());
        assert!(!prunes_with("fetch.prune", "false"));
        assert!(!prunes_with("remote.origin.prune", "false"));
        assert!(!prunes_with(
            "remote.mirror.fetch",
            "+refs/heads/*:refs/heads/*"
        ));
    }

    #[test]
    fn what_the_remote_has_is_replaced_only_when_it_was_seen() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root();
        commit(&theirs, "b", "theirs\n");
        git(&theirs, &["push", "-q"]);
        commit(d, "b", "ours\n");
        assert_eq!(refused(&ours, Push::Plain), Kept::More);
        assert_eq!(refused(&ours, Push::Force), Kept::Unseen);

        // An amended commit replaces the one pushed.
        git(d, &["reset", "-q", "--hard", "origin/main"]);
        ours.pull(None).unwrap();
        commit(d, "a", "two\n");
        pushed(&ours, Push::Plain);
        let was = git(d, &["rev-parse", "HEAD"])[..7].to_owned();
        git(d, &["commit", "-q", "--amend", "-m", "better"]);
        assert!(ours.head().unwrap().replaced && !ours.is_pushed());
        assert_eq!(refused(&ours, Push::Plain), Kept::Older);
        assert_eq!(
            pushed(&ours, Push::Force),
            format!("pushed main to origin/main, replacing what it had: it was at {was}")
        );
        assert_eq!(
            git(d, &["log", "-1", "--format=%s", "origin/main"]),
            "better"
        );

        // Commits of others are, once they are seen, and only as they were.
        git(&theirs, &["fetch", "-q"]);
        git(&theirs, &["reset", "-q", "--hard", "origin/main"]);
        for text in ["1\n", "2\n"] {
            commit(&theirs, "c", text);
        }
        git(&theirs, &["push", "-q"]);
        ours.fetch().unwrap();
        assert!(ours.is_pushed());
        commit(d, "a", "three\n");
        let head = ours.head().unwrap();
        assert!(!head.replaced && (head.ahead, head.behind) == (1, 2));
        let over = |ours: &Repo| match ours.push_branch(Push::Force).unwrap() {
            Pushed::Replaces {
                to, at, commits, ..
            } => {
                assert!(commits.iter().all(|c| c.author == "Me"));
                let titles: Vec<_> = commits.into_iter().map(|c| c.subject).collect();
                assert_eq!((to.as_str(), titles[0].as_str()), ("origin/main", "c: 2"));
                (at, titles.len())
            }
            other => panic!("{other:?}"),
        };
        let (at, count) = over(&ours);
        assert_eq!((&at, count), (&git(&theirs, &["rev-parse", "HEAD"]), 2));
        commit(&theirs, "c", "3\n");
        git(&theirs, &["push", "-q"]);
        assert_eq!(refused(&ours, Push::Over(at)), Kept::Unseen);
        git(&theirs, &["reset", "-q", "--hard", "HEAD~"]);
        git(&theirs, &["push", "-q", "--force"]);
        let (at, _) = over(&ours);
        let said = pushed(&ours, Push::Over(at.clone()));
        assert!(said.ends_with(&format!("it was at {}", &at[..7])), "{said}");
    }

    #[test]
    fn what_another_made_is_named_before_it_is_replaced_though_it_was_pulled_once() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root();
        commit(d, "a", "mine\n");
        pushed(&ours, Push::Plain);
        git(&theirs, &["pull", "-q"]);
        git(&theirs, &["config", "user.name", "Ada"]);
        git(&theirs, &["config", "user.email", "ada@example.com"]);
        commit(&theirs, "b", "theirs\n");
        git(&theirs, &["push", "-q"]);
        ours.pull(None).unwrap();
        let both = git(d, &["rev-parse", "HEAD"]);

        // Reset away, with one of the user's own.
        git(d, &["reset", "-q", "--hard", "HEAD~2"]);
        commit(d, "c", "1\n");
        let head = ours.head().unwrap();
        assert!(!head.replaced && (head.ahead, head.behind) == (1, 2));
        assert_eq!(refused(&ours, Push::Plain), Kept::More);
        let named = |ours: &Repo| match ours.push_branch(Push::Force).unwrap() {
            Pushed::Replaces { commits, .. } => {
                let named = |c: Lost| format!("{} by {}", c.subject, c.author);
                commits.into_iter().map(named).collect::<Vec<_>>()
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(named(&ours), ["b: theirs by Ada"]);
        // Not when another branch of a remote has it.
        git(d, &["update-ref", "refs/remotes/origin/kept", &both]);
        assert!(ours.head().unwrap().replaced);
        git(d, &["update-ref", "-d", "refs/remotes/origin/kept"]);

        // Rebased it is there still, as another commit.
        git(d, &["cherry-pick", &both]);
        assert!(ours.head().unwrap().replaced);
        assert!(pushed(&ours, Push::Force).contains("replacing what it had"));
    }

    #[test]
    fn a_branch_made_from_another_s_can_be_pulled_from_where_it_is_pushed_to() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root();
        git(&theirs, &["switch", "-qc", "fix"]);
        commit(&theirs, "b", "theirs\n");
        git(&theirs, &["push", "-q", "origin", "fix"]);
        git(d, &["switch", "-qc", "fix", "--track", "origin/main"]);
        commit(d, "a", "ours\n");
        let to = ("fix".to_owned(), "origin/fix".to_owned());
        assert_eq!(ours.pushes_to(), Ok(to.clone()));
        let kept = Pushed::Refused {
            branch: to.0,
            to: to.1,
            has: Kept::More,
            from: From::New("origin".into()),
        };
        assert_eq!(ours.push_branch(Push::Plain), Ok(kept));
        ours.follow("origin").unwrap();
        assert_eq!(
            ours.pull(Some(Join::Merge)),
            Ok(Started::Done(
                "pulled 1 commit from origin/fix into fix".into()
            ))
        );
        assert_eq!(pushed(&ours, Push::Plain), "pushed 2 commits to origin/fix");
        assert!(d.join("b").exists());

        // An upstream of another name is not what is replaced.
        git(d, &["switch", "-qc", "next", "--track", "origin/fix"]);
        git(d, &["commit", "-q", "--amend", "-m", "other"]);
        let head = ours.head().unwrap();
        assert!(head.ahead > 0 && head.behind > 0 && !head.replaced);
    }

    #[test]
    fn a_branch_is_pushed_to_the_remote_set_for_that() {
        let (dir, ours, theirs) = clones();
        let d = ours.root();
        git(dir.path(), &["init", "-q", "--bare", "-b", "main", "mine"]);
        git(d, &["remote", "add", "mine", "../mine"]);
        git(d, &["config", "branch.main.pushRemote", "mine"]);
        commit(d, "a", "two\n");
        // Its upstream says nothing of what is there.
        assert_eq!(pushed(&ours, Push::Plain), "pushed main to mine/main");
        let at = |of: &str| git(&dir.path().join(of), &["rev-parse", "main"]);
        assert_eq!(at("mine"), git(d, &["rev-parse", "HEAD"]));
        assert_eq!(at("hub"), git(&theirs, &["rev-parse", "HEAD"]));
        git(&theirs, &["push", "-q", "../mine", "main:next"]);
        let fetched = ours.fetch_from("mine", "mine/main");
        assert_eq!(fetched.unwrap(), "fetched from mine");
        assert!(ours.has_commit("refs/remotes/mine/next"));
        assert_eq!(
            (ours.fetch_from("none", "none/main").unwrap_err().lines()).next(),
            Some("could not fetch from none: fatal: 'none' does not appear to be a git repository")
        );

        // What it had there before an amend is replaced, whatever its upstream has.
        git(d, &["commit", "-q", "--amend", "-m", "again"]);
        assert!(!ours.head().unwrap().replaced);
        assert_eq!(refused(&ours, Push::Plain), Kept::Older);
        assert!(pushed(&ours, Push::Force).contains("replacing what it had"));
        commit(&theirs, "b", "theirs\n");
        git(&theirs, &["push", "-qf", "../mine", "main"]);
        ours.fetch_from("mine", "mine/main").unwrap();
        assert_eq!(refused(&ours, Push::Plain), Kept::More);
    }

    #[test]
    fn a_clone_of_one_branch_pushes_others() {
        let (dir, _, theirs) = clones();
        git(&theirs, &["switch", "-qc", "fix"]);
        commit(&theirs, "b", "theirs\n");
        git(&theirs, &["push", "-q", "origin", "fix"]);
        git(
            dir.path(),
            &["clone", "-q", "--single-branch", "hub", "one"],
        );
        let d = dir.path().join("one");
        for (key, value) in [("name", "Me"), ("email", "me@example.com")] {
            git(&d, &["config", &format!("user.{key}"), value]);
        }
        let ours = Repo::discover(&d).unwrap();
        git(&d, &["switch", "-qc", "fix"]);
        commit(&d, "c", "ours\n");
        // It could not be pulled from once followed.
        let kept = |has| {
            Ok(Pushed::Refused {
                branch: "fix".into(),
                to: "origin/fix".into(),
                has,
                from: From::Other("origin".into()),
            })
        };
        assert_eq!(ours.push_branch(Push::Plain), kept(Kept::More));
        assert_eq!(ours.push_branch(Push::Force), kept(Kept::Unseen));
        let fetched = ours.fetch_from("origin", "origin/fix");
        assert_eq!(fetched.unwrap(), "fetched origin/fix");
        let at = match ours.push_branch(Push::Force) {
            Ok(Pushed::Replaces { at, commits, .. }) if commits.len() == 1 => at,
            other => panic!("{other:?}"),
        };
        assert!(pushed(&ours, Push::Over(at)).contains("replacing what it had"));
        // Where that is now is known.
        git(&d, &["commit", "-q", "--amend", "-m", "again"]);
        assert_eq!(refused(&ours, Push::Plain), Kept::Older);
        assert!(pushed(&ours, Push::Force).contains("replacing what it had"));
        git(&d, &["switch", "-qc", "new"]);
        let said = "pushed new to origin/new, its upstream now";
        assert_eq!(pushed(&ours, Push::Plain), said);
        assert_eq!(
            git(&d, &["rev-parse", "origin/new"]),
            git(&d, &["rev-parse", "new"])
        );
    }

    #[test]
    fn a_pull_leaves_what_is_in_progress() {
        use crate::operation::Operation;
        let (_dir, ours, theirs) = clones();
        let d = ours.root();
        commit(&theirs, "b", "theirs\n");
        git(&theirs, &["push", "-q"]);
        git(d, &["switch", "-qc", "side"]);
        commit(d, "a", "side\n");
        git(d, &["switch", "-q", "main"]);
        commit(d, "a", "main\n");
        let picked = ours.start_operation(Operation::CherryPick, "side");
        assert_eq!(picked, Ok(Started::Conflicts));
        assert_eq!(ours.pull(None), Ok(Started::Conflicts));
        std::fs::write(d.join("a"), "both\n").unwrap();
        git(d, &["add", "a"]);
        for join in [None, Some(Join::Merge), Some(Join::Rebase)] {
            let refused = "could not pull: a cherry-pick is in progress";
            assert_eq!(ours.pull(join), Err(refused.into()));
        }
        assert_eq!(ours.operation(), Some(Operation::CherryPick));
        assert_eq!(git(d, &["show", ":a"]), "both");
    }

    #[cfg(unix)]
    #[test]
    fn a_push_waits_for_its_hook_but_not_for_what_that_leaves_running() {
        let (dir, ours, _) = clones();
        let d = ours.root();
        let begun = dir.path().join("begun");
        let hook = d.join(".git/hooks/pre-push");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        script(&hook, "sleep 60 &");
        commit(d, "a", "two\n");
        let started = std::time::Instant::now();
        let push = || ours.push_branch(Push::Plain);
        let done = crate::wait::Wait::default().during(push);
        let said = "pushed 1 commit to origin/main";
        assert_eq!(done, Ok(Pushed::Done(said.into())));
        commit(d, "a", "three\n");
        assert_eq!(push(), Ok(Pushed::Done(said.into())));
        assert!(started.elapsed().as_secs() < 30);

        // Cancelled, it says what the hook did.
        commit(d, "a", "four\n");
        let trap = "trap 'echo put it back; exit 1' INT";
        script(
            &hook,
            &format!("{trap}\ntouch '{}'\nsleep 60", begun.display()),
        );
        let (pushed, took) = cancelled(&begun, push);
        assert_eq!(pushed, Err("could not push: cancelled\nput it back".into()));
        assert!(took.as_secs() < 30);

        // Once it was sent, the remote may have it.
        std::fs::remove_file(&hook).unwrap();
        std::fs::remove_file(&begun).unwrap();
        let url = git(d, &["config", "remote.origin.url"]);
        let there = Path::new(&url).join("hooks/post-receive");
        std::fs::create_dir_all(there.parent().unwrap()).unwrap();
        script(&there, &format!("touch '{}'\nsleep 5", begun.display()));
        let (pushed, _) = cancelled(&begun, push);
        let error = pushed.unwrap_err();
        let said = "could not push: cancelled, but origin/main may have it";
        assert!(error.starts_with(said), "{error}");

        // Also when the remote had all of its commits.
        std::fs::remove_file(&begun).unwrap();
        git(d, &["switch", "-q", "-c", "next"]);
        let (pushed, _) = cancelled(&begun, || ours.push_branch(Push::New));
        let error = pushed.unwrap_err();
        let said = "could not push: cancelled, but origin/next may have it";
        assert!(error.starts_with(said), "{error}");
    }

    #[test]
    fn a_hook_that_refuses_a_push_is_heard() {
        use std::os::unix::fs::PermissionsExt as _;
        let (_dir, ours, _) = clones();
        let hook = ours.root().join(".git/hooks/pre-push");
        std::fs::write(
            &hook,
            "#!/bin/sh\necho 2 tests failed\necho so no >&2\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        commit(ours.root(), "a", "two\n");
        let push = || ours.push_branch(Push::Plain).unwrap_err();
        for refused in [push(), crate::wait::Wait::default().during(push)] {
            let said = "could not push: 2 tests failed\nso no\nerror: failed to push some refs";
            assert!(refused.starts_with(said), "{refused}");
        }
    }

    #[test]
    fn a_first_push_with_force_replaces_only_what_was_seen() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root();
        git(&theirs, &["switch", "-qc", "fix"]);
        commit(&theirs, "b", "theirs\n");
        git(&theirs, &["push", "-q", "-u", "origin", "fix"]);
        git(d, &["switch", "-qc", "fix"]);
        commit(d, "b", "ours\n");
        assert_eq!(refused(&ours, Push::Force), Kept::Unseen);
        ours.fetch().unwrap();
        let asked = ours.push_branch(Push::Force);
        assert!(matches!(asked, Ok(Pushed::Replaces { to, .. }) if to == "origin/fix"));
        git(d, &["switch", "-qc", "own", "--track", "origin/main"]);
        let said = "pushed own to origin/own, its upstream now";
        assert_eq!(pushed(&ours, Push::Force), said);
    }

    #[test]
    fn diverged_branches_are_joined_as_configured_and_may_conflict() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root();
        commit(&theirs, "a", "theirs\n");
        git(&theirs, &["push", "-q"]);
        commit(d, "b", "ours\n");
        // Whatever the user's own configuration says.
        if ["pull.rebase", "pull.ff"]
            .iter()
            .all(|key| ours.config(key).is_none())
        {
            assert!(matches!(ours.pull(None), Ok(Started::Apart { .. })));
        }
        git(d, &["config", "pull.ff", "only"]);
        let apart = Started::Apart {
            branch: "main".into(),
            upstream: "origin/main".into(),
            ours: 1,
            theirs: 1,
        };
        assert_eq!(ours.pull(None), Ok(apart));
        let pulled = "pulled 1 commit from origin/main into main";
        for (join, titles) in [
            (Join::Merge, "Merge branch 'main' of"),
            (Join::Rebase, "b: ours\na: theirs\na: one"),
        ] {
            let before = git(d, &["rev-parse", "HEAD"]);
            assert_eq!(ours.pull(Some(join)), Ok(Started::Done(pulled.into())));
            let log = git(d, &["log", "--format=%s"]);
            assert!(log.starts_with(titles), "{log}");
            git(d, &["reset", "-q", "--hard", &before]);
        }
        git(d, &["config", "--unset", "pull.ff"]);
        git(d, &["config", "pull.rebase", "true"]);
        assert_eq!(
            ours.pull(None),
            Ok(Started::Done(
                "pulled 1 commit from origin/main into main".into()
            ))
        );
        assert_eq!(
            git(d, &["log", "--format=%s"]),
            "b: ours\na: theirs\na: one"
        );

        git(d, &["config", "pull.rebase", "false"]);
        git(d, &["config", "pull.ff", "true"]);
        commit(&theirs, "a", "theirs again\n");
        git(&theirs, &["push", "-q"]);
        commit(d, "a", "ours\n");
        assert_eq!(ours.pull(None), Ok(Started::Conflicts));
        assert_eq!(ours.unmerged().unwrap(), [Path::new("a")]);
        // Again, while it is in progress.
        assert_eq!(ours.pull(None), Ok(Started::Conflicts));

        // Resolved by git, as they were before.
        git(d, &["config", "rerere.enabled", "true"]);
        git(d, &["config", "rerere.autoupdate", "true"]);
        git(d, &["merge", "--abort"]);
        assert_eq!(ours.pull(None), Ok(Started::Conflicts));
        commit(d, "a", "both\n");
        git(d, &["reset", "-q", "--hard", "HEAD~"]);
        assert_eq!(ours.pull(None), Ok(Started::Conflicts));
        assert!(ours.unmerged().unwrap().is_empty());
        assert_eq!(ours.operation(), Some(crate::operation::Operation::Merge));
    }

    #[test]
    fn a_pull_says_that_stashed_changes_conflict_with_it() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root();
        git(d, &["config", "pull.rebase", "true"]);
        git(d, &["config", "rebase.autoStash", "true"]);
        commit(&theirs, "a", "theirs\n");
        git(&theirs, &["push", "-q"]);
        std::fs::write(d.join("a"), "mine\n").unwrap();
        let said = format!("pulled 1 commit from origin/main into main, {STASH_CONFLICTS}");
        assert_eq!(ours.pull(None), Ok(Started::StashConflicts(said)));
        assert_eq!(ours.unmerged().unwrap(), [Path::new("a")]);
    }

    /// What `work` comes to when it is cancelled once `begun` is there, and how long it took.
    #[cfg(unix)]
    pub(crate) fn cancelled<R>(begun: &Path, work: impl FnOnce() -> R) -> (R, std::time::Duration) {
        let wait = crate::wait::Wait::default();
        let started = std::time::Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !begun.exists() && started.elapsed().as_secs() < 30 {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                wait.cancel();
            });
            (wait.during(work), started.elapsed())
        })
    }

    #[cfg(unix)]
    pub(crate) fn script(at: &Path, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(at, format!("#!/bin/sh\n{text}\n")).unwrap();
        std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_cancelled_pull_ends_its_fetch_but_not_its_merge() {
        let (dir, ours, theirs) = clones();
        let d = ours.root();
        let begun = dir.path().join("begun");
        // A remote that never answers.
        let ssh = dir.path().join("ssh");
        let write = format!("echo $$ > '{0}.pid'; mv '{0}.pid' '{0}'", begun.display());
        script(&ssh, &format!("{write}; exec sleep 60"));
        git(d, &["config", "core.sshCommand", ssh.to_str().unwrap()]);
        git(d, &["config", "url.git@none:o/n.insteadOf", "nowhere"]);
        let url = git(d, &["config", "remote.origin.url"]);
        git(d, &["config", "remote.origin.url", "nowhere"]);
        let (pulled, took) = cancelled(&begun, || ours.pull(None));
        assert_eq!(pulled, Err("could not pull: cancelled".into()));
        assert!(took.as_secs() < 30);
        let pid = std::fs::read_to_string(&begun).unwrap();
        let pid = rustix::process::Pid::from_raw(pid.trim().parse().unwrap()).unwrap();
        let gone = || rustix::process::test_kill_process(pid).is_err();
        let ended = std::time::Instant::now();
        while !gone() && ended.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(gone(), "ssh went on");

        // Once it merges it goes through.
        git(d, &["config", "remote.origin.url", &url]);
        git(d, &["config", "pull.rebase", "false"]);
        std::fs::remove_file(&begun).unwrap();
        commit(&theirs, "b", "theirs\n");
        git(&theirs, &["push", "-q"]);
        commit(d, "c", "mine\n");
        let hook = d.join(".git/hooks/pre-merge-commit");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        script(&hook, &format!("{write}; sleep 1"));
        let (pulled, _) = cancelled(&begun, || ours.pull(None));
        let said = "pulled 1 commit from origin/main into main";
        assert_eq!(pulled, Ok(Started::Done(said.into())));
        assert_eq!(git(d, &["status", "--porcelain"]), "");
        let steps = std::fs::read_dir(d.join(".git/detente/pulls")).unwrap();
        assert_eq!(steps.count(), 0);
    }

    #[test]
    fn a_pull_with_changes_in_its_way_is_not_begun() {
        let (_dir, ours, theirs) = clones();
        let d = ours.root();
        commit(&theirs, "a", "theirs\n");
        git(&theirs, &["push", "-q"]);
        std::fs::write(d.join("a"), "mine\n").unwrap();
        for rebase in ["false", "true"] {
            git(d, &["config", "pull.rebase", rebase]);
            assert_eq!(ours.pull(None), Ok(Started::WouldLose), "{rebase}");
            assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "mine\n");
        }
        let done = ours.with_changes_aside("pull", |repo| repo.pull(None));
        let said = format!("pulled 1 commit from origin/main into main, {STASH_CONFLICTS}");
        assert_eq!(done, Ok(Started::StashConflicts(said)));

        // A rebase that stops for a file that is not in git yet is taken back.
        git(d, &["checkout", "-q", "HEAD", "--", "a"]);
        commit(&theirs, "b", "theirs\n");
        git(&theirs, &["push", "-q"]);
        commit(d, "b", "ours\n");
        git(d, &["rm", "-q", "b"]);
        git(d, &["commit", "-qm", "no b"]);
        std::fs::write(d.join("b"), "mine\n").unwrap();
        let at = git(d, &["rev-parse", "HEAD"]);
        assert_eq!(ours.pull(None), Ok(Started::WouldLose));
        assert_eq!(ours.operation(), None);
        assert_eq!(git(d, &["rev-parse", "main"]), at);
        assert_eq!(std::fs::read_to_string(d.join("b")).unwrap(), "mine\n");
    }

    #[test]
    fn advice_is_left_out_and_missing_credentials_say_what_to_run() {
        let error = |message: &str| Error {
            command: "push".into(),
            message: message.into(),
        };
        let refused = "To github.com:o/r\n ! [remote rejected] main (protected branch)\n\
                       hint: see\nhint:\nerror: failed to push some refs";
        assert_eq!(
            said(&error(refused)),
            " ! [remote rejected] main (protected branch)\nerror: failed to push some refs"
        );
        let asked = "fatal: could not read Username for 'https://github.com': terminal prompts \
                     disabled";
        assert!(said(&error(asked)).contains("gh auth setup-git"));
        let locked = "git@github.com: Permission denied (publickey).\nfatal: Could not read";
        assert!(said(&error(locked)).contains("ssh-add"));
        assert_eq!(said(&error(CANCELLED)), CANCELLED);
    }

    #[test]
    fn a_branch_on_a_local_one_is_pushed_to_the_remote() {
        let (_dir, ours, _) = clones();
        let d = ours.root().to_owned();
        git(&d, &["switch", "-q", "-c", "next", "--track", "main"]);
        commit(&d, "b", "1\n");
        assert_eq!(
            pushed(&ours, Push::Plain),
            "pushed next to origin/next, its upstream now"
        );
        let hub = d.parent().unwrap().join("hub");
        assert_eq!(
            git(&hub, &["rev-parse", "next"]),
            git(&d, &["rev-parse", "HEAD"])
        );
    }
}
