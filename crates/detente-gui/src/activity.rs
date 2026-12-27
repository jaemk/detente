//! The side panel listing what was done in a workspace window by command (WORKSP-10): each
//! open, diff, pull request, and highlight, oldest first, to go back to or step through.

use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use detente_core::command::{AskedKind, Lines, Owner, Place, Style};
use detente_core::navigate::Location;
use gpui::assets::IconName;
use gpui::component::Icon;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::tooltip::Tooltip;
use gpui::component::{ActiveTheme, Sizable, StyledExt, h_flex, v_flex};
use gpui::{AnyElement, App, Context, Window, div, prelude::*, px, uniform_list};

use crate::code::style_color;
use crate::reopen::Reopen;
use crate::workspace::{SideTab, Workspace};
use crate::{NextActivity, PreviousActivity};

/// The most entries the activity list keeps.
pub const ACTIVITY_LIMIT: usize = 1000;

/// How often the activity list is drawn again for its ages.
const AGE_EVERY: Duration = Duration::from_secs(30);

/// What a command did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Did {
    /// Opened a file, at `lines`.
    Opened { lines: Option<Lines> },
    /// Opened the changes from `base` to `rev` (the work tree when `None`).
    Diffed { base: String, rev: Option<String> },
    /// Opened pull request `number`.
    OpenedPull { number: u64, title: String },
    /// Opened what a link is to, as `title` names it (AGENT-12).
    Followed { title: String },
    /// Added `comments` comments to the pending review of pull request `number` (AGENT-8).
    Reviewed { number: u64, comments: usize },
    /// Removed a comment on `lines` of the file from the pending review of pull request `number`
    /// (AGENT-8).
    Removed { number: u64, lines: Option<Lines> },
    /// Submitted the pending review of pull request `number` as `event` (AGENT-8).
    Submitted {
        number: u64,
        event: detente_core::github::ReviewEvent,
    },
    /// Recorded the work tree as reviewed, as `commit` (WORKSP-9).
    Marked { commit: String },
    /// Committed `commit`, which changed `base` and whose message starts with `subject`
    /// (AGENT-8, GITOPS-2).
    Committed {
        base: String,
        commit: String,
        subject: String,
    },
    /// Highlighted `lines`, annotated with `note` when there is one.
    Highlighted {
        highlight: u64,
        lines: Lines,
        style: Style,
        note: Option<String>,
    },
    /// Commented on pull request `number`: on `lines` of the file, or in its conversation
    /// when `None`; in the pending review when `pending`, else at once.
    Commented {
        number: u64,
        lines: Option<Lines>,
        pending: bool,
        /// The node id of the thread it started, when on lines.
        thread: Option<String>,
    },
    /// Replied to the thread with node id `thread`, on `lines` of pull request `number`.
    Replied {
        number: u64,
        lines: Option<Lines>,
        thread: String,
    },
    /// Resolved the thread with node id `thread`, on `lines` of pull request `number`, or
    /// unresolved it.
    Resolved {
        number: u64,
        lines: Option<Lines>,
        resolved: bool,
        thread: String,
    },
    /// Marked a file of pull request `number` viewed, or unviewed.
    Viewed { number: u64, viewed: bool },
    /// Marked `count` files of pull request `number` viewed at once.
    ViewedFiles { number: u64, count: usize },
    /// Resolved `count` outdated threads of pull request `number` at once.
    ResolvedOutdated { number: u64, count: usize },
    /// Discarded the pending review of pull request `number`.
    Discarded { number: u64 },
    /// Settled the agent's question, tour, or patch `id` named `title`, as `said`: answered it,
    /// say, or withdrew it (AGENT-4, AGENT-5, AGENT-7).
    Settled {
        kind: AskedKind,
        id: u64,
        title: String,
        said: String,
        /// The code it was about.
        place: Option<Place>,
    },
    /// Added findings `ids` to the list, or sent, fixed, or removed them, as `said` (AGENT-6).
    /// `what` names them.
    Findings {
        ids: Vec<u64>,
        what: String,
        said: &'static str,
    },
}

/// What the user did in a view, to list in the activity list (WORKSP-10).
#[derive(Debug, Clone)]
pub struct UserDid {
    /// The file, when it was in one.
    pub path: Option<PathBuf>,
    pub did: Did,
}

/// One entry of the activity list: what was done, in which view, by whom, and when.
#[derive(Debug, Clone)]
pub struct Activity {
    pub view: u64,
    /// The file, or the diff's scope.
    pub path: Option<PathBuf>,
    pub did: Did,
    /// The agent, by a command, or the user, in the window.
    pub owner: Owner,
    pub at: Instant,
    /// What the view showed, to show it again once it is closed.
    pub reopen: Option<Reopen>,
}

/// A line of Markdown as plain text: without heading, quote, and list marks, emphasis and
/// code marks, or links' targets (`[text](url)` is `text`).
pub(crate) fn plain_markdown(line: &str) -> String {
    let mut line = line.trim_start();
    line = line.trim_start_matches('#').trim_start();
    line = line.trim_start_matches('>').trim_start();
    if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|m| line.strip_prefix(m)) {
        line = rest;
    }
    let mut out = String::new();
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        // A link: its text, without the target.
        if c == '['
            && let Some(close) = rest.find("](")
            && let Some(end) = rest[close..].find(')')
        {
            out.push_str(&plain_markdown(&rest[1..close]));
            rest = &rest[close + end + 1..];
            continue;
        }
        // Emphasis: `*` and `**`, and `_`/`__` not inside a word, as in snake_case.
        let inside_word = |rest: &str| {
            out.chars().next_back().is_some_and(char::is_alphanumeric)
                && rest
                    .trim_start_matches('_')
                    .starts_with(char::is_alphanumeric)
        };
        // A `*` with spaces around it is not emphasis: `2 * 3`.
        let spaced = out.ends_with(' ') && rest[c.len_utf8()..].starts_with(' ');
        if (c == '*' && !spaced) || c == '`' || (c == '_' && !inside_word(rest)) {
            rest = &rest[1..];
            continue;
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out.trim_end().to_owned()
}

impl Activity {
    /// The entry as one line, e.g. `highlight src/lib.rs:3-4`.
    pub fn summary(&self) -> String {
        let path = self.path.as_ref().map(|p| p.display().to_string());
        let at = |lines: Option<Lines>| lines.map_or(String::new(), |lines| format!(":{lines}"));
        match &self.did {
            Did::Opened { lines } => format!("open {}{}", path.unwrap_or_default(), at(*lines)),
            Did::Diffed { base, rev } => {
                let rev = rev.as_deref().map_or("work tree".into(), crate::short_rev);
                let range = format!("{}..{rev}", crate::short_rev(base));
                match path {
                    Some(path) => format!("diff {path} {range}"),
                    None => format!("diff {range}"),
                }
            }
            Did::OpenedPull { number, title } => format!("pull request #{number} {title}"),
            Did::Followed { title } => title.clone(),
            Did::Reviewed {
                number,
                comments: 1,
            } => format!("review #{number}: 1 comment"),
            Did::Reviewed { number, comments } => format!("review #{number}: {comments} comments"),
            Did::Removed { number, lines } => {
                let place = path.unwrap_or_default() + &at(*lines);
                format!("remove from review #{number} {place}")
            }
            Did::Submitted { number, event } => {
                let event = match event {
                    detente_core::github::ReviewEvent::Comment => "comment",
                    detente_core::github::ReviewEvent::Approve => "approve",
                    detente_core::github::ReviewEvent::RequestChanges => "request changes",
                };
                format!("submit review #{number}: {event}")
            }
            Did::Marked { commit } => format!("mark reviewed {}", crate::short_rev(commit)),
            Did::Committed {
                commit, subject, ..
            } => {
                format!("commit {} {subject}", crate::short_rev(commit))
            }
            Did::Highlighted {
                lines, note: None, ..
            } => format!("highlight {}{}", path.unwrap_or_default(), at(Some(*lines))),
            Did::Highlighted {
                lines,
                note: Some(note),
                ..
            } => format!(
                "annotate {}{} {}",
                path.unwrap_or_default(),
                at(Some(*lines)),
                plain_markdown(
                    note.lines()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or_default()
                )
            ),
            Did::Commented {
                number,
                lines,
                pending,
                ..
            } => {
                let verb = if *pending { "add to review" } else { "comment" };
                match path {
                    Some(path) => format!("{verb} #{number} {path}{}", at(*lines)),
                    None => format!("{verb} #{number}"),
                }
            }
            Did::Replied { number, lines, .. } => {
                format!("reply #{number} {}{}", path.unwrap_or_default(), at(*lines))
            }
            Did::Resolved {
                number,
                lines,
                resolved,
                ..
            } => format!(
                "{} #{number} {}{}",
                if *resolved { "resolve" } else { "unresolve" },
                path.unwrap_or_default(),
                at(*lines)
            ),
            Did::Viewed { number, viewed } => format!(
                "{} #{number} {}",
                if *viewed { "viewed" } else { "unviewed" },
                path.unwrap_or_default()
            ),
            Did::ViewedFiles { number, count } => {
                format!("viewed #{number} {}", counted(*count, "file"))
            }
            Did::ResolvedOutdated { number, count } => {
                format!("resolve #{number} {}", counted(*count, "outdated thread"))
            }
            Did::Discarded { number } => format!("discard review #{number}"),
            Did::Settled {
                kind, title, said, ..
            } => {
                let kind = match kind {
                    AskedKind::Question => "question",
                    AskedKind::Tour => "tour",
                    AskedKind::Patch => "patch",
                };
                format!("{kind} {title}: {said}")
            }
            Did::Findings { ids, what, said } => match ids.len() {
                1 => format!("finding {what}: {said}"),
                _ => format!("{what}: {said}"),
            },
        }
    }
}

/// An entry as its row shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    icon: IconName,
    /// What it was done to: a file by its name, so that it stays in view.
    what: String,
    /// The rest of it: the file's folder, or what was done.
    detail: String,
}

impl Activity {
    fn shown(&self) -> Shown {
        let part = |part: Option<&std::ffi::OsStr>| {
            part.map_or_else(String::new, |part| part.to_string_lossy().into_owned())
        };
        let path = self.path.as_deref();
        let place = |lines: Option<Lines>| {
            let name = part(path.and_then(|path| path.file_name()));
            lines.map_or(name.clone(), |lines| format!("{name}:{lines}"))
        };
        let folder = part(
            path.and_then(|path| path.parent())
                .map(|dir| dir.as_os_str()),
        );
        let (icon, what, detail) = match &self.did {
            Did::Opened { lines } => {
                let what = place(*lines);
                (crate::tree::file_icon(&place(None)), what, folder)
            }
            Did::Diffed { base, rev } => {
                let rev = rev.as_deref().map_or("work tree".into(), crate::short_rev);
                let range = format!("{}..{rev}", crate::short_rev(base));
                match path {
                    Some(_) => (IconName::GitCompare, place(None), range),
                    None => (IconName::GitCompare, range, String::new()),
                }
            }
            Did::OpenedPull { number, title } => (
                IconName::GitPullRequest,
                format!("#{number}"),
                title.clone(),
            ),
            Did::Followed { title } => (IconName::Link, title.clone(), String::new()),
            Did::Reviewed { number, comments } => (
                IconName::MessageSquarePlus,
                counted(*comments, "comment"),
                format!("to the review of #{number}"),
            ),
            Did::Removed { number, lines } => {
                let detail = format!("removed from the review of #{number}");
                (IconName::Eraser, place(*lines), detail)
            }
            Did::Submitted { number, event } => {
                use detente_core::github::ReviewEvent::*;
                let (icon, what) = match event {
                    Comment => (IconName::MessageSquare, "Reviewed"),
                    Approve => (IconName::CircleCheck, "Approved"),
                    RequestChanges => (IconName::MessageSquareWarning, "Requested changes"),
                };
                (icon, format!("{what} #{number}"), String::new())
            }
            Did::Marked { commit } => {
                let detail = format!("at {}", crate::short_rev(commit));
                (IconName::CheckCheck, "Marked reviewed".into(), detail)
            }
            Did::Committed {
                commit, subject, ..
            } => {
                let icon = IconName::GitCommitHorizontal;
                (icon, crate::short_rev(commit), subject.clone())
            }
            Did::Highlighted {
                lines, note: None, ..
            } => (IconName::Highlighter, place(Some(*lines)), folder),
            Did::Highlighted {
                lines,
                note: Some(note),
                ..
            } => {
                let first = note.lines().find(|l| !l.trim().is_empty());
                let detail = plain_markdown(first.unwrap_or_default());
                (IconName::MessageSquare, place(Some(*lines)), detail)
            }
            Did::Commented {
                number,
                lines,
                pending,
                ..
            } => {
                let (icon, detail) = match pending {
                    true => (
                        IconName::MessageSquarePlus,
                        format!("to the review of #{number}"),
                    ),
                    false => (IconName::MessageSquare, format!("commented on #{number}")),
                };
                match path {
                    Some(_) => (icon, place(*lines), detail),
                    None => (icon, format!("#{number}"), "commented".into()),
                }
            }
            Did::Replied { number, lines, .. } => {
                let detail = format!("replied on #{number}");
                (IconName::Reply, place(*lines), detail)
            }
            Did::Resolved {
                number,
                lines,
                resolved,
                ..
            } => {
                let (icon, did) = match resolved {
                    true => (IconName::CircleCheck, "resolved"),
                    false => (IconName::CircleDot, "unresolved"),
                };
                (icon, place(*lines), format!("{did} on #{number}"))
            }
            Did::Viewed { number, viewed } => {
                let did = if *viewed { "viewed" } else { "not viewed" };
                (IconName::Eye, place(None), format!("{did} in #{number}"))
            }
            Did::ViewedFiles { number, count } => {
                let detail = format!("viewed in #{number}");
                (IconName::Eye, counted(*count, "file"), detail)
            }
            Did::ResolvedOutdated { number, count } => (
                IconName::CircleCheck,
                counted(*count, "outdated thread"),
                format!("resolved on #{number}"),
            ),
            Did::Discarded { number } => (
                IconName::Eraser,
                format!("#{number}"),
                "discarded the review".into(),
            ),
            Did::Settled {
                kind, title, said, ..
            } => {
                let icon = match kind {
                    AskedKind::Question => IconName::MessagesSquare,
                    AskedKind::Tour => IconName::Play,
                    AskedKind::Patch => IconName::Pencil,
                };
                (icon, said.clone(), title.clone())
            }
            Did::Findings { what, said, .. } => {
                (IconName::TriangleAlert, what.clone(), (*said).into())
            }
        };
        Shown { icon, what, detail }
    }
}

/// `count` of `noun`: `1 file`, `3 files`.
pub(crate) fn counted(count: usize, noun: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{plural}")
}

/// `elapsed` in its largest unit: `now`, `12s`, `3m`, `2h`, `1d`, `5mo`, `2y`.
pub fn age(elapsed: Duration) -> String {
    let s = elapsed.as_secs();
    match s {
        0..5 => "now".into(),
        5..60 => format!("{s}s"),
        60..3600 => format!("{}m", s / 60),
        3600..86400 => format!("{}h", s / 3600),
        _ => match s / 86400 {
            days @ 0..30 => format!("{days}d"),
            days @ 30..365 => format!("{}mo", days / 30),
            days => format!("{}y", days / 365),
        },
    }
}

impl Workspace {
    /// Adds an entry an agent's command made to the activity list.
    pub fn record(&mut self, view: u64, path: Option<PathBuf>, did: Did, cx: &mut Context<Self>) {
        self.record_by(view, path, did, Owner::Agent, cx);
    }

    /// Adds an entry the user made in view `view` to the activity list.
    pub fn record_user(&mut self, view: u64, done: UserDid, cx: &mut Context<Self>) {
        self.record_by(view, done.path, done.did, Owner::User, cx);
    }

    /// Adds an entry by `owner`. Past [`ACTIVITY_LIMIT`] entries the oldest goes. While the
    /// list has entries, it is drawn again every [`AGE_EVERY`] so their ages move.
    fn record_by(
        &mut self,
        view: u64,
        path: Option<PathBuf>,
        did: Did,
        owner: Owner,
        cx: &mut Context<Self>,
    ) {
        let reopen = (self.tabs().find(|tab| tab.id == view))
            .and_then(|tab| crate::reopen::of(&tab.view, cx));
        self.add_entry(view, path, did, owner, reopen, cx);
    }

    /// Lists commit `did` in the activity list, which shows what it changed in the
    /// repository at `root`: in a view of its own, opened when the entry is first chosen. The file
    /// tree's marks are read again.
    pub(crate) fn record_commit(
        &mut self,
        root: PathBuf,
        did: Did,
        owner: Owner,
        cx: &mut Context<Self>,
    ) {
        let Did::Committed { base, commit, .. } = &did else {
            return;
        };
        let reopen = Reopen::Diff {
            root,
            scope: None,
            base: base.clone(),
            rev: Some(commit.clone()),
        };
        let view = self.take_view_id();
        self.add_entry(view, None, did, owner, Some(reopen), cx);
        self.read_marks_now(cx);
    }

    /// Lists `did`, which was done in no view, in the activity list.
    pub(crate) fn record_apart(&mut self, did: Did, owner: Owner, cx: &mut Context<Self>) {
        self.add_entry(0, None, did, owner, None, cx);
    }

    /// Whether the agent has yet to read how `entry` was settled.
    fn unread(&self, entry: &Activity) -> bool {
        matches!(entry.did, Did::Settled { kind, id, .. } if !self.told.contains(&(kind, id)))
    }

    fn add_entry(
        &mut self,
        view: u64,
        path: Option<PathBuf>,
        did: Did,
        owner: Owner,
        reopen: Option<Reopen>,
        cx: &mut Context<Self>,
    ) {
        // Scrolled up, the list stays where it is being read.
        if self.activity_scroll.is_scrolled_to_end().unwrap_or(true) {
            self.activity_scroll.scroll_to_bottom();
        }
        self.activity.push(Activity {
            view,
            path,
            did,
            owner,
            at: Instant::now(),
            reopen,
        });
        if self.activity.len() > ACTIVITY_LIMIT {
            let over = self.activity.len() - ACTIVITY_LIMIT;
            self.activity.drain(..over);
            self.activity_at = self.activity_at.and_then(|at| at.checked_sub(over));
        }
        if !self.ageing {
            self.ageing = true;
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(AGE_EVERY).await;
                    let more = this.update(cx, |this, cx| {
                        this.ageing = !this.activity.is_empty();
                        if this.ageing && !this.activity_collapsed {
                            cx.notify();
                        }
                        this.ageing
                    });
                    if !more.unwrap_or(false) {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.notify();
    }

    /// Records the work tree of the shown view's repository as reviewed (WORKSP-9), off the UI
    /// thread, then lists that in the activity list; a snapshot that fails says why.
    pub fn mark_reviewed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let repo = self.shown_repo(cx).ok_or("no repository is shown")?;
        let root = repo.root().to_path_buf();
        let marking = cx.background_spawn(async move { repo.mark_reviewed() });
        cx.spawn_in(window, async move |this, cx| {
            let marked = marking.await;
            let _ = this.update_in(cx, |this, window, cx| match marked {
                Ok(commit) => {
                    this.marked_reviewed(commit, cx);
                    let since = "Changes Since Reviewed shows what changes from here on";
                    this.tell_done(format!("Marked the work tree reviewed. {since}."), cx);
                    // The diffs from the last review start over now, not when next polled.
                    let views = this.tabs().filter_map(|tab| tab.view.diff().cloned());
                    for view in views.collect::<Vec<_>>() {
                        view.update(cx, |view, cx| {
                            if view.since_reviewed && view.repo().root() == root {
                                view.check_work_tree(window, cx);
                            }
                        });
                    }
                }
                Err(error) => this.tell(error, cx),
            });
        })
        .detach();
        Ok(())
    }

    /// Lists snapshot `commit`, the user's, in the activity list.
    fn marked_reviewed(&mut self, commit: String, cx: &mut Context<Self>) {
        let shown = self
            .panes()
            .into_iter()
            .find(|pane| pane.id == self.focused)
            .and_then(|pane| pane.tabs.get(pane.active))
            .map(|tab| tab.id);
        let view = shown.or(self.tabs().next().map(|tab| tab.id)).unwrap_or(0);
        let did = Did::Marked { commit };
        self.record_user(view, UserDid { path: None, did }, cx);
    }

    /// Whether entry `entry` can still be shown: its view is open or can be opened again, and
    /// for a highlight, the highlight is still there.
    pub fn activity_live(&self, entry: &Activity, cx: &App) -> bool {
        self.live_check(cx)(entry)
    }

    /// [`Self::activity_live`] for many entries: the open views and highlights are read once.
    fn live_check(&self, cx: &App) -> impl Fn(&Activity) -> bool + use<> {
        let views: HashSet<u64> = self.tabs().map(|t| t.id).collect();
        let highlights: HashSet<u64> = self.listed_highlights(cx).iter().map(|h| h.id).collect();
        let findings: HashSet<u64> = self.findings.iter().map(|f| f.id).collect();
        move |entry| match &entry.did {
            // One goes with its view, so a closed view has none to show.
            Did::Highlighted { highlight, .. } => {
                views.contains(&entry.view) && highlights.contains(highlight)
            }
            Did::Settled { place, .. } => place.is_some(),
            Did::Findings { ids, .. } => ids.iter().any(|id| findings.contains(id)),
            _ => views.contains(&entry.view) || entry.reopen.is_some(),
        }
    }

    /// Shows entry `index` of the activity list: its view, at its lines, opening a closed view
    /// again first.
    pub fn show_activity(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let entry = self
            .activity
            .get(index)
            .cloned()
            .ok_or(format!("no activity {index}"))?;
        if !self.activity_live(&entry, cx) {
            return Err(format!("{} is gone", entry.summary()));
        }
        self.activity_at = Some(index);
        (self.activity_scroll).scroll_to_item(index, gpui::ScrollStrategy::Nearest);
        match entry.did {
            Did::Highlighted { highlight, .. } => {
                return self.show_highlight(highlight, window, cx);
            }
            Did::Settled {
                place: Some(place), ..
            } => {
                self.show_place(place, window, cx, |this, shown, _, cx| {
                    if let Err(error) = shown {
                        this.tell(error, cx);
                    }
                });
                cx.notify();
                return Ok(());
            }
            Did::Findings { ids, .. } => {
                let listed = |id: &u64| self.findings.iter().any(|f| f.id == *id);
                let first = ids.into_iter().find(listed);
                self.show_side_tab(SideTab::Findings, cx);
                return match first.filter(|id| self.selected_finding != Some(*id)) {
                    Some(id) => self.select_finding(id, window, cx),
                    None => Ok(()),
                };
            }
            _ => {}
        }
        if !self.tabs().any(|tab| tab.id == entry.view) {
            let what = entry.reopen.ok_or("the view is gone")?;
            let (closed, when) = (entry.view, entry.at);
            // Its entries are the new view's, then it is shown as an open one's is.
            let shown =
                move |this: &mut Self, view: u64, window: &mut Window, cx: &mut Context<Self>| {
                    for entry in this.activity.iter_mut().filter(|e| e.view == closed) {
                        entry.view = view;
                    }
                    let index = this
                        .activity
                        .iter()
                        .position(|e| e.at == when && e.view == view);
                    if let Some(Err(error)) = index.map(|i| this.show_activity(i, window, cx)) {
                        this.tell(error, cx);
                    }
                };
            self.reopen_then(what, None, shown, window, cx);
            return Ok(());
        }
        let (pane, tab) = self
            .panes()
            .into_iter()
            .find_map(|p| Some((p.id, p.tabs.iter().position(|t| t.id == entry.view)?)))
            .ok_or(format!("no view {}", entry.view))?;
        self.activate(pane, tab, window, cx);
        // The thread, or the file, of what was done in a pull request.
        let thread = match &entry.did {
            Did::Commented { thread, .. } => Some(thread.as_deref()),
            Did::Replied { thread, .. } | Did::Resolved { thread, .. } => Some(Some(&thread[..])),
            Did::Viewed { .. } => Some(None),
            _ => None,
        };
        if let (Some(thread), Some(path), Some(diff)) =
            (thread, &entry.path, self.diff(entry.view).cloned())
        {
            let path = path.clone();
            diff.update(cx, |diff, cx| diff.go_to_place(thread, path, window, cx));
        }
        if let (Did::Opened { lines: Some(lines) }, Some(path), Some(code)) =
            (&entry.did, entry.path, self.view(entry.view).cloned())
        {
            let to = Location {
                path,
                line: lines.start.saturating_sub(1),
                column: 0,
            };
            code.update(cx, |code, cx| code.navigate(to, window, cx));
        }
        cx.notify();
        Ok(())
    }

    /// Shows the next (`forward`) or previous entry of the activity list that can still be
    /// shown, from the one shown last (from either end when none was).
    pub fn step_activity(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let count = self.activity.len();
        let candidates: Vec<usize> = match (self.activity_at, forward) {
            (Some(at), true) => (at + 1..count).collect(),
            (Some(at), false) => (0..at.min(count)).rev().collect(),
            (None, true) => (0..count).collect(),
            (None, false) => (0..count).rev().collect(),
        };
        let live = self.live_check(cx);
        let next = candidates
            .into_iter()
            .find(|&i| live(&self.activity[i]))
            .ok_or("no more activity")?;
        self.show_activity(next, window, cx)
    }

    /// Empties the activity list.
    pub fn clear_activity(&mut self, cx: &mut Context<Self>) {
        self.activity.clear();
        self.activity_at = None;
        cx.notify();
    }

    /// The activity panel, when the list has entries: collapsed to its header, or each entry
    /// with its age, dimmed when it can no longer be shown.
    pub(crate) fn activity_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bookmarks = self.bookmarks_section(cx);
        if self.activity.is_empty() {
            return bookmarks;
        }
        let collapsed = self.activity_collapsed;
        let theme = cx.theme();
        let (muted, fg) = (theme.muted_foreground, theme.foreground);
        // Only the entries in view are built.
        let rows = (!collapsed).then(|| {
            uniform_list(
                "activity-list",
                self.activity.len(),
                cx.processor(|this, range: Range<usize>, _window, cx| {
                    let is_live = this.live_check(cx);
                    let now = Instant::now();
                    let theme = cx.theme();
                    let (muted, active, fg) =
                        (theme.muted_foreground, theme.list_active, theme.foreground);
                    range
                        .filter_map(|i| Some((i, this.activity.get(i)?)))
                        .map(|(i, entry)| {
                            let live = is_live(entry);
                            let color = match entry.did {
                                Did::Highlighted { style, .. } => style_color(style, cx.theme()),
                                _ => muted,
                            };
                            let Shown { icon, what, detail } = entry.shown();
                            let whole = entry.summary();
                            let unread = this.unread(entry);
                            h_flex()
                                .id(("activity", i))
                                .debug_selector(move || format!("activity-{i}"))
                                .w_full()
                                .gap_2()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .text_sm()
                                .text_color(if live { fg } else { muted })
                                .when(!live, |d| d.opacity(0.6))
                                .when(this.activity_at == Some(i), |d| d.bg(active))
                                .hover(|d| d.bg(active))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(whole.clone()).build(window, cx)
                                })
                                .child(Icon::from(icon).small().text_color(color))
                                .when(entry.owner == Owner::User, |d| {
                                    d.child(
                                        div().flex_none().text_xs().text_color(muted).child("you"),
                                    )
                                })
                                .child(div().min_w_0().truncate().child(what))
                                .child(
                                    div()
                                        .min_w(px(40.))
                                        .flex_1()
                                        .truncate()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(detail),
                                )
                                .when(unread, |d| {
                                    d.child(
                                        div()
                                            .debug_selector(move || format!("activity-unread-{i}"))
                                            .flex_none()
                                            .text_xs()
                                            .text_color(muted)
                                            .child("not read yet"),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_none()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(age(now.saturating_duration_since(entry.at))),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Err(error) = this.show_activity(i, window, cx) {
                                        this.tell(error, cx);
                                    }
                                }))
                                .into_any_element()
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.activity_scroll)
            .flex_1()
            .min_h_0()
        });
        let button = |id: &'static str, icon: IconName| Button::new(id).ghost().xsmall().icon(icon);
        let context = Some(crate::WORKSPACE_CONTEXT);
        let header = h_flex()
            .gap_1()
            .text_sm()
            .text_color(muted)
            .child(
                div()
                    .id("activity-toggle")
                    .flex_1()
                    .cursor_pointer()
                    .font_semibold()
                    .text_color(fg)
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        Icon::from(if collapsed {
                            IconName::ChevronRight
                        } else {
                            IconName::ChevronDown
                        })
                        .xsmall()
                        .text_color(muted),
                    )
                    .child("Activity")
                    .child(
                        div()
                            .font_normal()
                            .text_xs()
                            .text_color(muted)
                            .child(self.activity.len().to_string()),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.activity_collapsed = !this.activity_collapsed;
                        cx.notify();
                    })),
            )
            .child(
                button("activity-previous", IconName::ChevronUp)
                    .tooltip_with_action("Show the previous entry", &PreviousActivity, context)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Err(error) = this.step_activity(false, window, cx) {
                            this.tell(error, cx);
                        }
                    })),
            )
            .child(
                button("activity-next", IconName::ChevronDown)
                    .tooltip_with_action("Show the next entry", &NextActivity, context)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Err(error) = this.step_activity(true, window, cx) {
                            this.tell(error, cx);
                        }
                    })),
            )
            .child(
                button("activity-clear", IconName::Eraser)
                    .tooltip("Clear the list")
                    .on_click(cx.listener(|this, _, _, cx| this.clear_activity(cx))),
            );
        let activity = v_flex()
            .id("activity")
            .when(!collapsed, |d| d.flex_1())
            .min_h_0()
            .gap_1()
            .p_3()
            .child(header)
            .children(rows);
        Some(
            v_flex()
                .when(!collapsed, |d| d.flex_1())
                .min_h_0()
                .children(bookmarks)
                .child(activity)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_are_in_their_largest_unit() {
        let s = Duration::from_secs;
        assert_eq!(age(s(2)), "now");
        assert_eq!(age(s(12)), "12s");
        assert_eq!(age(s(125)), "2m");
        assert_eq!(age(s(7300)), "2h");
        assert_eq!(age(s(200_000)), "2d");
    }

    #[test]
    fn entries_are_summarized_in_a_line() {
        let entry = |path: Option<&str>, did| Activity {
            reopen: None,
            view: 1,
            path: path.map(PathBuf::from),
            did,
            owner: Owner::Agent,
            at: Instant::now(),
        };
        let lines = |start, end| Lines { start, end };
        let oid = "0123456789abcdef0123456789abcdef01234567";
        let cases = [
            (
                entry(Some("a.rs"), Did::Opened { lines: None }),
                "open a.rs",
            ),
            (
                entry(
                    Some("a.rs"),
                    Did::Opened {
                        lines: Some(lines(3, 3)),
                    },
                ),
                "open a.rs:3",
            ),
            (
                entry(
                    None,
                    Did::Diffed {
                        base: "HEAD".into(),
                        rev: None,
                    },
                ),
                "diff HEAD..work tree",
            ),
            (
                entry(
                    Some("src"),
                    Did::Diffed {
                        base: oid.into(),
                        rev: Some("main".into()),
                    },
                ),
                "diff src 0123456..main",
            ),
            (
                entry(
                    None,
                    Did::OpenedPull {
                        number: 12,
                        title: "Fix".into(),
                    },
                ),
                "pull request #12 Fix",
            ),
            (
                entry(
                    None,
                    Did::Reviewed {
                        number: 12,
                        comments: 1,
                    },
                ),
                "review #12: 1 comment",
            ),
            (
                entry(
                    None,
                    Did::Reviewed {
                        number: 12,
                        comments: 3,
                    },
                ),
                "review #12: 3 comments",
            ),
            (
                entry(
                    Some("a.rs"),
                    Did::Removed {
                        number: 12,
                        lines: Some(lines(3, 5)),
                    },
                ),
                "remove from review #12 a.rs:3-5",
            ),
            (
                entry(None, Did::Marked { commit: oid.into() }),
                "mark reviewed 0123456",
            ),
            (
                entry(
                    Some("a.rs"),
                    Did::Highlighted {
                        highlight: 4,
                        lines: lines(3, 5),
                        style: Style::Warning,
                        note: None,
                    },
                ),
                "highlight a.rs:3-5",
            ),
            (
                entry(
                    Some("a.rs"),
                    Did::Highlighted {
                        highlight: 5,
                        lines: lines(7, 7),
                        style: Style::Info,
                        note: Some("Checks the cache\nthen the disk".into()),
                    },
                ),
                "annotate a.rs:7 Checks the cache",
            ),
            (
                entry(
                    Some("a.rs"),
                    Did::Commented {
                        number: 12,
                        lines: Some(lines(2, 4)),
                        pending: true,
                        thread: Some("T_1".into()),
                    },
                ),
                "add to review #12 a.rs:2-4",
            ),
            (
                entry(
                    None,
                    Did::Commented {
                        number: 12,
                        lines: None,
                        pending: false,
                        thread: None,
                    },
                ),
                "comment #12",
            ),
            (
                entry(
                    Some("a.rs"),
                    Did::Resolved {
                        number: 12,
                        lines: Some(lines(3, 3)),
                        resolved: false,
                        thread: "T_1".into(),
                    },
                ),
                "unresolve #12 a.rs:3",
            ),
            (
                entry(
                    Some("a.rs"),
                    Did::Viewed {
                        number: 12,
                        viewed: true,
                    },
                ),
                "viewed #12 a.rs",
            ),
            (
                entry(
                    None,
                    Did::ViewedFiles {
                        number: 12,
                        count: 3,
                    },
                ),
                "viewed #12 3 files",
            ),
            (
                entry(
                    None,
                    Did::ResolvedOutdated {
                        number: 12,
                        count: 1,
                    },
                ),
                "resolve #12 1 outdated thread",
            ),
            (
                entry(None, Did::Discarded { number: 12 }),
                "discard review #12",
            ),
            (
                entry(
                    None,
                    Did::Settled {
                        kind: AskedKind::Question,
                        id: 1,
                        title: "Which name?".into(),
                        said: "visibility_timeout".into(),
                        place: None,
                    },
                ),
                "question Which name?: visibility_timeout",
            ),
            (
                entry(
                    None,
                    Did::Findings {
                        ids: vec![1, 2],
                        what: "2 findings".into(),
                        said: "added",
                    },
                ),
                "2 findings: added",
            ),
        ];
        for (entry, summary) in cases {
            assert_eq!(entry.summary(), summary);
        }
    }

    #[test]
    fn a_row_names_the_file_before_its_folder() {
        let row = |path: Option<&str>, did| {
            let entry = Activity {
                reopen: None,
                view: 1,
                path: path.map(PathBuf::from),
                did,
                owner: Owner::Agent,
                at: Instant::now(),
            };
            let Shown { icon, what, detail } = entry.shown();
            (icon.path().to_string(), what, detail)
        };
        let icon = |icon: IconName| icon.path().to_string();
        let lines = Lines { start: 3, end: 4 };
        assert_eq!(
            row(Some("a/b/c.rs"), Did::Opened { lines: Some(lines) }),
            (icon(IconName::FileCode), "c.rs:3-4".into(), "a/b".into())
        );
        let diffed = |rev: &str| Did::Diffed {
            base: "main".into(),
            rev: Some(rev.into()),
        };
        assert_eq!(
            row(None, diffed("fix")),
            (
                icon(IconName::GitCompare),
                "main..fix".into(),
                String::new()
            )
        );
        assert_eq!(
            row(Some("a/b"), diffed("fix")),
            (icon(IconName::GitCompare), "b".into(), "main..fix".into())
        );
        let noted = Did::Highlighted {
            highlight: 1,
            lines,
            style: Style::Info,
            note: Some("\n**Checks** the cache\nthen the disk".into()),
        };
        assert_eq!(
            row(Some("a/b/c.rs"), noted),
            (
                icon(IconName::MessageSquare),
                "c.rs:3-4".into(),
                "Checks the cache".into()
            )
        );
        let commented = |lines, pending| Did::Commented {
            number: 12,
            lines,
            pending,
            thread: None,
        };
        assert_eq!(
            row(Some("a.rs"), commented(Some(lines), true)),
            (
                icon(IconName::MessageSquarePlus),
                "a.rs:3-4".into(),
                "to the review of #12".into()
            )
        );
        assert_eq!(
            row(None, commented(None, false)),
            (
                icon(IconName::MessageSquare),
                "#12".into(),
                "commented".into()
            )
        );
    }

    #[test]
    fn notes_are_summarized_as_plain_text() {
        let cases = [
            ("Returns the **sum** of `f19`", "Returns the sum of f19"),
            ("\n## Why _this_?", "Why this?"),
            (
                "- see [the docs](https://x.y/z) and `snake_case`",
                "see the docs and snake_case",
            ),
            ("> a __big__ change", "a big change"),
            ("2 * 3 is_not_emphasis", "2 * 3 is_not_emphasis"),
            (
                "calls foo \u{2192} bar, LGTM \u{1F44D}",
                "calls foo \u{2192} bar, LGTM \u{1F44D}",
            ),
        ];
        for (note, summary) in cases {
            let entry = Activity {
                reopen: None,
                view: 1,
                path: Some(PathBuf::from("a.rs")),
                did: Did::Highlighted {
                    highlight: 1,
                    lines: Lines { start: 1, end: 1 },
                    style: Style::Info,
                    note: Some(note.into()),
                },
                owner: Owner::Agent,
                at: Instant::now(),
            };
            assert_eq!(
                entry.summary(),
                format!("annotate a.rs:1 {summary}"),
                "{note:?}"
            );
        }
    }
}
