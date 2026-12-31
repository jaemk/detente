//! The commit graph tab (GITOPS-8): a repository's commits, newest first, with lanes joining each
//! to its parents and what points at it. Its rows show what a commit changed, and their menu
//! starts what git does with one (GITOPS-4, GITOPS-5).

mod labels;
mod rebase;

use std::collections::HashSet;
use std::ops::Range;
use std::time::Duration;

use detente_core::branches::Branch;
use detente_core::git::Repo;
use detente_core::graph::{Commit, Label, Lanes, branch_of, lanes};
use detente_core::operation::{Operation, Started};
use detente_core::wait::Wait;
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::checkbox::Checkbox;
use gpui::component::input::{Input, InputEvent, InputState, Search, SelectAll};
use gpui::component::native_menu::NativeMenu;
use gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Hsla, MouseButton, MouseDownEvent, PathBuilder,
    PromptLevel, ScrollStrategy, Task, UniformListScrollHandle, WeakEntity, Window, div, point,
    prelude::*, px, uniform_list,
};

pub use rebase::{Planning, Rebased};

use crate::branches::{Choice, GitChoice, On};
use crate::workspace::{View, Workspace};
use crate::{Cancel, Confirm, GRAPH_CONTEXT, SearchCommits, SelectNext, SelectPrevious};

/// How many commits are read at first, and how many more each time the end is reached.
const PAGE: usize = 500;
/// How often the repository is looked at for commits made and branches moved.
const EVERY: Duration = Duration::from_secs(2);
/// How long after a key in the search box git is asked.
const SEARCH_DELAY: Duration = Duration::from_millis(250);
/// The most commits read to show one that a search found where it is in the graph.
const FAR: usize = 20 * PAGE;
/// A row's height, a lane's width, and the most lanes drawn: what is further right is cut off.
const ROW: f32 = 24.;
const LANE: f32 = 14.;
const MOST_LANES: usize = 16;
/// A view narrower than this leaves out the authors' names and the hashes.
const NARROW: f32 = 640.;

pub struct GraphView {
    repo: Repo,
    pub(crate) focus: FocusHandle,
    /// Whether every branch's commits are listed, not only those of the one checked out.
    pub all: bool,
    pub commits: Vec<Commit>,
    lanes: Vec<Lanes>,
    /// Those of them in what is checked out, when its commit is one.
    in_branch: Option<HashSet<String>>,
    /// Whether the view was last drawn narrower than [`NARROW`].
    narrow: bool,
    /// The box to search the commits, which lists those found in place of the graph.
    pub search: Entity<InputState>,
    /// What was asked for last in it, trimmed, and what the commits listed were found by.
    searched: String,
    found: String,
    /// Whether to go to the selected commit once the graph is read.
    reveal: bool,
    typing: Task<()>,
    /// The commits being edited to rebase, shown in place of the graph.
    pub planning: Option<Planning>,
    /// How many commits are asked for, and whether there are more.
    count: usize,
    more: bool,
    /// The hash of the commit the keys act on.
    pub selected: Option<String>,
    /// How many files are changed in the work tree, told by the workspace as it reads them.
    pub changed: usize,
    /// What the graph was read from ([`Repo::graph_state`]).
    state: Option<String>,
    reading: bool,
    /// What ends the git command that reads them.
    wait: Wait,
    /// Whether to read again once what is being read is.
    again: bool,
    pub error: Option<String>,
    /// Whether the last read failed: only the next look reads again.
    failed: bool,
    scroll: UniformListScrollHandle,
    pub(crate) in_front: std::cell::Cell<bool>,
}

impl GraphView {
    pub(crate) fn new(repo: Repo, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search messages and hashes, author:name, path:src/")
        });
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.search_soon(cx);
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                let alive = this.update(cx, |this, cx| {
                    if this.in_front.get() {
                        this.check(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut view = GraphView {
            repo,
            focus: cx.focus_handle(),
            all: true,
            commits: Vec::new(),
            lanes: Vec::new(),
            in_branch: None,
            narrow: false,
            search,
            searched: String::new(),
            found: String::new(),
            reveal: false,
            typing: Task::ready(()),
            planning: None,
            count: PAGE,
            more: false,
            selected: None,
            changed: 0,
            state: None,
            reading: false,
            wait: Wait::default(),
            again: false,
            error: None,
            failed: false,
            scroll: UniformListScrollHandle::new(),
            in_front: std::cell::Cell::new(true),
        };
        view.read(cx);
        view
    }

    pub fn repo(&self) -> &Repo {
        &self.repo
    }

    pub fn title(&self) -> String {
        let name = self.repo.root().file_name().map(|n| n.to_string_lossy());
        format!("{} commits", name.unwrap_or_default())
    }

    /// Reads the graph again when a branch moved or another is checked out.
    pub(crate) fn check(&mut self, cx: &mut Context<Self>) {
        if self.reading {
            return;
        }
        let repo = self.repo.clone();
        let state = cx.background_spawn(async move { repo.graph_state().ok() });
        cx.spawn(async move |this, cx| {
            let state = state.await;
            let _ = this.update(cx, |this, cx| {
                if state.is_some() && (state != this.state || this.failed) {
                    this.read(cx);
                }
            });
        })
        .detach();
    }

    /// Reads the graph off the UI thread, keeping the one shown until then.
    pub(crate) fn read(&mut self, cx: &mut Context<Self>) {
        if self.reading {
            self.again = true;
            return;
        }
        self.reading = true;
        self.wait = Wait::default();
        let wait = self.wait.clone();
        let (repo, all, count) = (self.repo.clone(), self.all, self.count);
        let searched = self.searched.clone();
        let reading = cx.background_spawn(async move {
            // Before the commits: one made meanwhile is found by the next look.
            let state = repo.graph_state().map_err(|e| e.to_string())?;
            // One more than listed says whether there are older ones.
            let commits = wait.during(|| match searched.is_empty() {
                true => repo.graph(all, count + 1),
                false => repo.search_commits(&searched, all, count + 1),
            });
            let mut commits = commits.map_err(|e| e.to_string())?;
            let more = commits.len() > count;
            commits.truncate(count);
            // Those found are not each other's parents, so nothing joins them, and which are in
            // the branch is not known.
            let (lanes, in_branch) = match searched.is_empty() {
                true => (lanes(&commits), in_branch(&commits)),
                false => (vec![Lanes::default(); commits.len()], None),
            };
            Ok::<_, String>((state, commits, lanes, in_branch, more, searched))
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = false;
                match read {
                    // Another search was typed meanwhile, and is read next.
                    Ok((.., searched)) if searched != this.searched => {}
                    Err(_) if this.wait.is_cancelled() => {}
                    Ok((state, commits, lanes, in_branch, more, found)) => {
                        this.state = Some(state);
                        this.found = found;
                        this.in_branch = in_branch;
                        (this.commits, this.lanes, this.more) = (commits, lanes, more);
                        this.error = None;
                        this.failed = false;
                        if let Some(at) = this.selected_row() {
                            if std::mem::take(&mut this.reveal) {
                                this.scroll.scroll_to_item(at, ScrollStrategy::Center);
                            }
                        } else if this.reveal && this.more && this.count < FAR {
                            this.count *= 2;
                            this.again = true;
                        } else {
                            this.reveal = false;
                            this.selected = this.commits.first().map(|c| c.hash.clone());
                        }
                    }
                    Err(error) => {
                        this.error = Some(error);
                        this.failed = true;
                    }
                }
                if std::mem::take(&mut this.again) {
                    this.read(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Asks for what the search box says once it is not typed in for a moment.
    fn search_soon(&mut self, cx: &mut Context<Self>) {
        self.typing = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                let text = this.search.read(cx).value().trim().to_owned();
                if text == this.searched {
                    return;
                }
                // The graph is back at the commit selected among those found.
                this.reveal = text.is_empty();
                this.searched = text;
                this.count = PAGE;
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                // What is read for the search before is not waited for.
                this.wait.cancel();
                this.read(cx);
            });
        });
    }

    /// Searches the commits for `text`, as if it was typed in the search box.
    pub fn search_for(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        (self.search).update(cx, |search, cx| {
            search.set_value(text.to_owned(), window, cx)
        });
        self.search_soon(cx);
    }

    /// Escape: empties the search box, and gives the keys back to the rows.
    fn leave_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| {
            if !search.value().is_empty() {
                search.set_value("", window, cx);
            }
        });
        self.search_soon(cx);
        window.focus(&self.focus, cx);
    }

    fn selected_row(&self) -> Option<usize> {
        let hash = self.selected.as_ref()?;
        self.commits.iter().position(|c| c.hash == *hash)
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(last) = self.commits.len().checked_sub(1) else {
            return;
        };
        let at = self
            .selected_row()
            .unwrap_or(0)
            .saturating_add_signed(by)
            .min(last);
        self.selected = Some(self.commits[at].hash.clone());
        self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// The commit chosen in the list to rebase from: none that another branch has alone.
    pub(crate) fn rebased_from(&self) -> Option<String> {
        let has = |hash: &String| (self.in_branch.as_ref()).is_none_or(|all| all.contains(hash));
        self.selected.clone().filter(has)
    }

    fn go_to_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |search, cx| search.focus(window, cx));
        window.dispatch_action(Box::new(SelectAll), cx);
    }

    fn show_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(rev) = self.selected.clone() {
            let root = self.repo.root().to_path_buf();
            window.dispatch_action(Box::new(crate::ShowCommitDiff { root, rev }), cx);
        }
    }

    /// The branch checked out as the graph was read, also when its commit is not listed.
    fn branch(&self) -> Option<&str> {
        self.state.as_deref().and_then(branch_of)
    }

    /// Whether there was a ref of this full name as the graph was read, also when its commit is not
    /// listed.
    fn has_ref(&self, name: &str) -> bool {
        let refs = self.state.as_deref().unwrap_or_default().lines();
        refs.skip(1)
            .any(|line| line.split(' ').any(|word| word == name))
    }

    /// What a right click on `commit` offers: `(title, action)`, with `None` between groups.
    pub fn menu(&self, commit: &Commit) -> Vec<Option<(String, Box<dyn gpui::Action>)>> {
        let choice = |title: String, choice| -> Option<(String, Box<dyn gpui::Action>)> {
            Some((title, Box::new(GitChoice(choice, self.repo.clone()))))
        };
        let hash = commit.hash.clone();
        let of = || (self.repo.root().to_path_buf(), hash.clone());
        let (root, rev) = of();
        let show = crate::ShowCommitDiff { root, rev };
        let (root, rev) = of();
        let pull = crate::PullOfCommit { root, rev };
        let copy = crate::CopyText { text: hash.clone() };
        let (root, rev) = of();
        let compare = crate::CompareWithRevision { root, rev };
        let mut items = vec![
            Some((
                "Show Changes".to_owned(),
                Box::new(show) as Box<dyn gpui::Action>,
            )),
            Some((
                "Compare with Work Tree".to_owned(),
                Box::new(compare) as Box<dyn gpui::Action>,
            )),
            Some((
                "Open Pull Request".to_owned(),
                Box::new(pull) as Box<dyn gpui::Action>,
            )),
            Some((
                "Copy Hash".to_owned(),
                Box::new(copy) as Box<dyn gpui::Action>,
            )),
            None,
        ];
        let current = commit.labels.iter().any(checked_out);
        // Not known when what is checked out is further back than the commits listed.
        let has = self.in_branch.as_ref().map(|all| all.contains(&hash));
        // A branch here, which git names the commit by in what it says of a merge.
        let mut named = None;
        for label in &commit.labels {
            let (name, remote) = match label {
                Label::Branch(name, false) => (name.clone(), None),
                Label::Remote(full) => match full.split_once('/') {
                    Some((remote, name)) => (name.to_owned(), Some(remote.to_owned())),
                    None => continue,
                },
                _ => continue,
            };
            if remote.is_some() && self.has_ref(&format!("refs/heads/{name}")) {
                continue;
            }
            let (kind, short) = match &remote {
                Some(remote) => ("remotes", format!("{remote}/{name}")),
                None => ("heads", name.clone()),
            };
            let short = match self.has_ref(&format!("refs/tags/{short}")) {
                true => format!("{kind}/{short}"),
                false => short,
            };
            let branch = Branch {
                name,
                remote,
                short,
                current: false,
                folder: None,
                twin: false,
                subject: String::new(),
                age: String::new(),
            };
            named.get_or_insert(branch.short.clone());
            items.push(choice(
                format!("Switch to {}", branch.rev()),
                Choice::Switch(branch),
            ));
        }
        if !current {
            let detach = Choice::Detach(hash.clone());
            items.push(choice("Check Out Commit".into(), detach));
        }
        items.push(choice(
            "New Branch Here...".into(),
            Choice::NameAt(hash.clone()),
        ));
        items.push(choice(
            "New Tag Here...".into(),
            Choice::TagAt(hash.clone()),
        ));
        for label in &commit.labels {
            if let Label::Tag(name) = label {
                let delete = Choice::DeleteTag(name.clone());
                items.push(choice(format!("Delete Tag {name}"), delete));
            }
        }
        items.push(None);
        // The menu names it, or shows its commits.
        let on = On {
            still: Some(self.branch().map(str::to_owned)),
            ..On::default()
        };
        if let (Some(branch), Some(false)) = (self.branch(), has) {
            let rev = named.unwrap_or_else(|| hash.clone());
            let shown = crate::short_rev(&rev);
            items.push(choice(
                format!("Merge {shown} into {branch}"),
                Choice::Start(Operation::Merge, rev.clone(), on.clone()),
            ));
            items.push(choice(
                format!("Rebase {branch} onto {shown}"),
                Choice::Start(Operation::Rebase, rev, on.clone()),
            ));
        }
        if has != Some(true) {
            let pick = Choice::Start(Operation::CherryPick, hash.clone(), on.clone());
            items.push(choice("Cherry-Pick".into(), pick));
        }
        if has != Some(false) {
            let revert = Choice::Start(Operation::Revert, hash.clone(), on.clone());
            items.push(choice("Revert".into(), revert));
            let edit = Choice::Edit(hash.clone());
            items.push(choice("Interactive Rebase from Here...".into(), edit));
        }
        if let (Some(branch), false) = (self.branch(), current) {
            let reset = Choice::AskReset(branch.to_owned(), hash);
            items.push(choice(format!("Reset {branch} to Here..."), reset));
        }
        items
    }

    /// The chosen commit's menu, under its row.
    fn open_menu_at_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_row().is_none() {
            self.step(0, cx);
        }
        let Some(at) = self.selected_row() else {
            return;
        };
        self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        let (list, scrolled) = {
            let scroll = self.scroll.0.borrow();
            (scroll.base_handle.bounds(), scroll.base_handle.offset())
        };
        let under = px(ROW * (at + 1) as f32) + scrolled.y;
        let under = under.clamp(px(0.), list.size.height);
        self.open_menu(
            at,
            point(list.left() + px(ROW), list.top() + under),
            window,
            cx,
        );
    }

    fn open_menu(
        &mut self,
        at: usize,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(commit) = self.commits.get(at) else {
            return;
        };
        let mut menu = NativeMenu::new();
        for item in self.menu(commit) {
            menu = match item {
                Some((title, action)) => menu.menu(title, action),
                None => menu.separator(),
            };
        }
        self.selected = Some(commit.hash.clone());
        window.focus(&self.focus, cx);
        menu.show(position, window, cx);
        // Else the view around takes the focus back from the menu, and the keys with it.
        cx.stop_propagation();
        cx.notify();
    }

    /// The row over the commits for what is changed in the work tree and not in one yet.
    fn changed_row(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.list_hover);
        // With commits found in place of the graph, it is above nothing.
        (self.changed > 0 && self.found.is_empty()).then(|| {
            h_flex()
                .id("graph-changed")
                .debug_selector(|| "graph-changed".into())
                .flex_none()
                .h(px(ROW))
                .pl(px(LANE * 0.75 - 6.))
                .pr_3()
                .gap_2()
                .cursor_pointer()
                .hover(|d| d.bg(hover))
                .child(
                    Icon::new(IconName::CircleDashed)
                        .xsmall()
                        .text_color(theme.warning),
                )
                .child("Uncommitted changes")
                .child(div().text_xs().text_color(muted).child(match self.changed {
                    1 => "1 file".to_owned(),
                    n => format!("{n} files"),
                }))
                .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::ShowChanges), cx))
        })
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (commit, lanes) = (self.commits.get(at)?, self.lanes.get(at)?);
        let merge = commit.parents.len() > 1;
        let narrow = self.narrow;
        let theme = cx.theme();
        let (muted, active, hover) = (theme.muted_foreground, theme.list_active, theme.list_hover);
        let when = jiff::Timestamp::from_second(commit.time);
        let when = when.map(|at| at.to_string()).unwrap_or_default();
        let row = h_flex()
            .id(("commit", at))
            .debug_selector(move || format!("commit-{at}"))
            .h(px(ROW))
            .w_full()
            .pr_3()
            .gap_2()
            .cursor_pointer()
            .hover(|d| d.bg(hover))
            .when(self.selected.as_ref() == Some(&commit.hash), |d| {
                d.bg(active)
            })
            .child(drawn(lanes.clone(), colors(cx)))
            .children(labels::drawn(at, &commit.labels, narrow, cx))
            .children(commit.cut.then(|| cut_chip(muted)))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .when(merge, |d| d.text_color(muted))
                    .child(crate::chrome::title_line(&commit.subject, cx)),
            )
            .child(
                h_flex()
                    .flex_none()
                    .when(!narrow, |d| d.w(px(150.)))
                    .gap_1()
                    .text_xs()
                    .text_color(muted)
                    .child(crate::avatars::badge(&commit.author))
                    .when(!narrow, |d| {
                        d.child(div().min_w_0().truncate().child(commit.author.clone()))
                    }),
            )
            .child(
                h_flex()
                    .flex_none()
                    .when(!narrow, |d| d.w(px(80.)))
                    .justify_end()
                    .text_xs()
                    .text_color(muted)
                    .child(crate::chrome::ago(&when)),
            )
            .children((!narrow).then(|| {
                div()
                    .flex_none()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .text_color(muted)
                    .child(crate::short_rev(&commit.hash))
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(at, event.position, window, cx)
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.selected = this.commits.get(at).map(|c| c.hash.clone());
                window.focus(&this.focus, cx);
                this.show_selected(window, cx);
                cx.notify();
            }));
        Some(row.into_any_element())
    }
}

/// What is by a commit that a shallow clone's history starts at.
pub(crate) fn cut_chip(color: gpui::Hsla) -> impl IntoElement {
    crate::chrome::chip("shallow", color)
        .id("shallow")
        .debug_selector(|| "shallow".into())
        .tooltip(|window, cx| {
            let why = "This shallow clone's history starts here: every file of it is as added";
            gpui::component::tooltip::Tooltip::new(why).build(window, cx)
        })
}

/// Whether `label` says that its commit is the one checked out.
fn checked_out(label: &Label) -> bool {
    matches!(label, Label::Head | Label::Branch(_, true))
}

/// The hashes of those of `commits`, each before its parents, in what is checked out.
fn in_branch(commits: &[Commit]) -> Option<HashSet<String>> {
    let head = commits.iter().find(|c| c.labels.iter().any(checked_out))?;
    let mut all = HashSet::from([head.hash.clone()]);
    for commit in commits {
        if all.contains(&commit.hash) {
            all.extend(commit.parents.iter().cloned());
        }
    }
    Some(all)
}

/// The lanes' colors, by turns.
fn colors(cx: &gpui::App) -> [Hsla; 6] {
    let theme = cx.theme();
    [
        theme.blue,
        theme.green,
        theme.magenta,
        theme.yellow,
        theme.cyan,
        theme.red,
    ]
}

/// The part of the graph in one row.
fn drawn(lanes: Lanes, colors: [Hsla; 6]) -> impl IntoElement {
    let width = LANE * (lanes.width().clamp(1, MOST_LANES) as f32 + 0.5);
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let x = |lane: usize| bounds.left() + px(LANE * (lane as f32 + 0.75));
            let (top, foot) = (bounds.top(), bounds.bottom());
            let middle = top + (foot - top) / 2.;
            let color = |lane: usize| colors[lane % colors.len()];
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                let above = lanes.above.iter().map(|&line| (line, top, middle));
                let below = lanes.below.iter().map(|&line| (line, middle, foot));
                for ((from, to), start, end) in above.chain(below) {
                    let mut path = PathBuilder::stroke(px(1.5));
                    path.move_to(point(x(from), start));
                    match from == to {
                        true => path.line_to(point(x(to), end)),
                        // Out of the row's edge straight, and into the commit from its side.
                        false if start == top => {
                            path.curve_to(point(x(to), end), point(x(from), end))
                        }
                        false => path.curve_to(point(x(to), end), point(x(to), start)),
                    }
                    if let Ok(path) = path.build() {
                        // As the lane it leads to or comes from beside the commit's own.
                        let lane = if from == lanes.commit { to } else { from };
                        window.paint_path(path, color(lane));
                    }
                }
                let radius = px(4.);
                let at = point(x(lanes.commit) - radius, middle - radius);
                let dot = gpui::Bounds::new(at, gpui::size(radius * 2., radius * 2.));
                window.paint_quad(gpui::fill(dot, color(lanes.commit)).corner_radii(radius));
            });
        },
    )
    .flex_none()
    .h_full()
    .w(px(width))
}

impl gpui::Focusable for GraphView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for GraphView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(planning) = self.planning_view(cx) {
            return planning;
        }
        let (muted, danger, border) = {
            let theme = cx.theme();
            (theme.muted_foreground, theme.danger, theme.border)
        };
        let found = !self.found.is_empty();
        let shown = match self.commits.len() {
            // Those of the search before stay listed until the ones asked for are read.
            _ if self.reading && self.found != self.searched && !self.searched.is_empty() => {
                "searching...".to_owned()
            }
            _ if self.reading && self.found != self.searched => "reading...".into(),
            0 if self.reading => "reading...".into(),
            0 if found => "no commit found".into(),
            1 if found => "1 commit found".into(),
            n if found && self.more => format!("the newest {n} found"),
            n if found => format!("{n} commits found"),
            0 => "no commits yet".into(),
            1 => "1 commit".into(),
            n if self.more => format!("the newest {n} commits"),
            n => format!("{n} commits"),
        };
        let cut = !found && self.commits.iter().any(|commit| commit.cut);
        let shown = match cut {
            true => format!("{shown}, older ones not fetched"),
            false => shown,
        };
        let header = h_flex()
            .flex_none()
            .gap_3()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(border)
            .text_sm()
            .child(
                Checkbox::new("graph-all")
                    .label("All branches")
                    .small()
                    .checked(self.all)
                    .debug_selector(|| "graph-all".into())
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        this.all = *on;
                        this.count = PAGE;
                        this.read(cx);
                    })),
            )
            .child(
                div().w(px(420.)).min_w(px(120.)).child(
                    Input::new(&self.search)
                        .small()
                        .cleanable(true)
                        .prefix(Icon::from(IconName::Search).xsmall().text_color(muted)),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(muted)
                    .child(shown),
            )
            .child(
                Button::new("graph-fetch")
                    .outline()
                    .xsmall()
                    .label("Fetch")
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(crate::FetchBranch), cx)
                    }),
            );
        let rows = uniform_list(
            "graph",
            self.commits.len(),
            cx.processor(|this, range: Range<usize>, _, cx| {
                let idle = !this.reading && !this.failed;
                if this.more && idle && range.end + 50 > this.commits.len() {
                    this.count += PAGE;
                    this.read(cx);
                }
                range.filter_map(|at| this.row(at, cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .flex_1()
        .min_h_0();
        v_flex()
            .id("graph-view")
            .debug_selector(|| "graph-view".into())
            .track_focus(&self.focus)
            .key_context({
                let mut keys = gpui::KeyContext::default();
                keys.add(GRAPH_CONTEXT);
                // Letters are keys only while the search box is not typed in.
                if crate::settings::settings(cx).vim && self.focus.is_focused(window) {
                    keys.add(crate::vim::LIST_CONTEXT);
                }
                keys
            })
            .size_full()
            .relative()
            .child(crate::chrome::measured(cx, |this, width| {
                let was = std::mem::replace(&mut this.narrow, width < px(NARROW));
                was != this.narrow
            }))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.step(-1, cx)))
            .on_action(
                cx.listener(|this, _: &crate::vim::FileStart, _, cx| this.step(isize::MIN, cx)),
            )
            .on_action(
                cx.listener(|this, _: &crate::vim::FileEnd, _, cx| this.step(isize::MAX, cx)),
            )
            .on_action(cx.listener(|this, _: &crate::PageDown, _, cx| {
                this.step(
                    crate::chrome::half_page(&this.scroll, this.commits.len()),
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &crate::PageUp, _, cx| {
                this.step(
                    -crate::chrome::half_page(&this.scroll, this.commits.len()),
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &crate::OpenCommitMenu, window, cx| {
                this.open_menu_at_keys(window, cx)
            }))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| {
                if crate::chrome::on_button(&this.focus, window) {
                    return cx.propagate();
                }
                this.show_selected(window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &SearchCommits, window, cx| this.go_to_search(window, cx)),
            )
            // Edit > Find in File.
            .on_action(cx.listener(|this, _: &Search, window, cx| this.go_to_search(window, cx)))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| this.leave_search(window, cx)))
            .child(header)
            .children(
                (self.error.clone())
                    .map(|error| div().px_3().py_1().text_color(danger).child(error)),
            )
            .children(self.changed_row(cx))
            .child(rows)
            .into_any_element()
    }
}

/// Asks whether to set aside the changes in the way of the rebase listed in `graph`, and starts
/// it again then.
fn ask_stash_and_rebase(
    graph: WeakEntity<GraphView>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let (title, detail, yes) = crate::branches::stash_first("rebase", "Stash and Rebase");
    let answers = [yes, "Cancel"];
    let answer = window.prompt(PromptLevel::Warning, &title, Some(&detail), &answers, cx);
    cx.spawn(async move |_, cx| {
        if answer.await == Ok(0) {
            let _ = graph.update(cx, |graph, cx| graph.rebase(true, cx));
        }
    })
    .detach();
}

impl Workspace {
    /// Shows the shown repository's commit graph, in its tab when it has one.
    pub fn show_graph(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<GraphView>> {
        let repo = self.git_repo(cx)?;
        let found = self.panes().into_iter().find_map(|pane| {
            pane.tabs.iter().enumerate().find_map(|(index, tab)| {
                let graph = tab.view.graph()?;
                let same = graph.read(cx).repo().root() == repo.root();
                same.then(|| (pane.id, index, graph.clone()))
            })
        });
        let (pane, index, graph) = match found {
            Some(at) => at,
            None => {
                let graph = cx.new(|cx| GraphView::new(repo, window, cx));
                cx.subscribe_in(&graph, window, |this, graph, done: &Rebased, window, cx| {
                    if done.0 == Started::WouldLose {
                        return ask_stash_and_rebase(graph.downgrade(), window, cx);
                    }
                    let repo = graph.read(cx).repo().clone();
                    this.started(done.0.clone(), repo, window, cx)
                })
                .detach();
                match self.add_tab(self.focused, View::Graph(graph.clone())) {
                    Ok((pane, index, _)) => (pane, index, graph),
                    Err(error) => {
                        self.tell(error, cx);
                        return None;
                    }
                }
            }
        };
        self.activate(pane, index, window, cx);
        self.tell_graphs(cx);
        Some(graph)
    }

    /// Tells the graph of the listed work tree how many files are changed there.
    pub(crate) fn tell_graphs(&self, cx: &mut Context<Self>) {
        let Some(repo) = self.tree_repo() else {
            return;
        };
        let changed = self.tree.marks.len();
        for tab in self.panes().iter().flat_map(|pane| &pane.tabs) {
            if let Some(graph) = tab.view.graph().cloned() {
                graph.update(cx, |graph, cx| {
                    if graph.repo.root() == repo.root() && graph.changed != changed {
                        graph.changed = changed;
                        cx.notify();
                    }
                })
            }
        }
    }

    /// Lists the commits from `from` on, or those the branch's upstream does not have, in the
    /// commit graph's tab, to rebase them as they are edited there.
    pub fn edit_commits(
        &mut self,
        from: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(graph) = self.show_graph(window, cx) {
            graph.update(cx, |graph, cx| graph.plan_from(from, cx));
        }
    }
}
