//! The tab that runs a repository's tests (REVIEW-12): in the work tree, or in a pull request's
//! code, checked out in a hidden one. Its output shows as it is written, and the places it names
//! open.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use detente_core::git::Repo;
use detente_core::navigate::Location;
use detente_core::results::{self, Results, Tally, Tone};
use detente_core::runs::{self, End, Files, Place, Run};
use detente_core::test_here::Test;
use detente_core::test_here::outcomes::{Ended, Named, Outcomes};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Global, Hsla,
    ListHorizontalSizingBehavior, PromptLevel, ScrollStrategy, SharedString,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};

use crate::diff::DiffView;
use crate::workspace::{View, Workspace};
use crate::{Confirm, RunFailedTests, SelectNext, SelectPrevious, TEST_RUN_CONTEXT};

/// How often the output is read.
const EVERY: Duration = Duration::from_millis(100);

/// The commands typed in runs' tabs, by repository: the next run of it starts with its own.
#[derive(Default)]
struct Typed(BTreeMap<PathBuf, String>);

impl Global for Typed {}

/// How the tests of each repository's work tree ended when last run.
#[derive(Default)]
struct Known(BTreeMap<PathBuf, Outcomes>);

impl Global for Known {}

/// Whether `test` of the work tree at `root` passed when it was last run, when that is known.
pub(crate) fn passed(root: &Path, test: &Named, cx: &App) -> Option<bool> {
    cx.try_global::<Known>()?.0.get(root)?.passed(test)
}

/// What is tested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Of {
    WorkTree,
    /// A pull request, at its head.
    Pull {
        number: u64,
        head: String,
    },
}

impl Of {
    /// Whether `other` is the same but for a pull request's head.
    fn same(&self, other: &Of) -> bool {
        match (self, other) {
            (Of::WorkTree, Of::WorkTree) => true,
            (Of::Pull { number: a, .. }, Of::Pull { number: b, .. }) => a == b,
            _ => false,
        }
    }

    fn commit(&self) -> Option<&str> {
        match self {
            Of::WorkTree => None,
            Of::Pull { head, .. } => Some(head),
        }
    }
}

/// Where a run is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Not started: no command is known for the repository.
    Waiting,
    /// The code is being checked out and its files listed.
    Preparing,
    Running,
    Ended(End),
    /// It did not start, and why.
    Refused(String),
}

/// Which of the tests are run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Which {
    All,
    /// Those that failed in the run before, by this command.
    Failed(String),
    /// The one a line is in, or the group or file.
    One(Test),
}

/// Asks the window to open a place that a run's output names.
pub struct OpenPlace {
    pub rev: Option<String>,
    pub to: Location,
}

/// Tells the window that a run ended by itself.
pub struct Finished;

/// Asks the window to run these of the tests at the head the pull request has now.
pub struct RunNewest(Which);

pub struct TestRun {
    repo: Repo,
    pub of: Of,
    /// The head the pull request has moved to since, seen where it is open.
    pub newer: Option<String>,
    /// The repository's name on GitHub, when the pull request says it.
    github: Option<String>,
    pub(crate) focus: FocusHandle,
    pub command: Entity<InputState>,
    pub state: State,
    run: Option<Run>,
    /// Counts the runs: what is read of one that another replaced is dropped.
    count: u64,
    pub lines: Vec<String>,
    /// How many lines of the output were read or dropped before the last of `lines`.
    seen: usize,
    /// What the output says of the tests.
    pub results: Results,
    /// The command `results` are of, but for a run of only those that failed: the one before.
    ran: String,
    /// Whether that is the command known to run the repository's tests, not one typed.
    of_all: bool,
    pub which: Which,
    /// The test last run by itself, since all were.
    one: Option<Test>,
    /// The places named, by line.
    pub places: BTreeMap<usize, Vec<Place>>,
    /// The longest line, whose width the list scrolls to.
    longest: usize,
    /// The line of the place last gone to.
    pub selected: Option<usize>,
    /// The failed test that line is about.
    pub failure: Option<usize>,
    started: Instant,
    took: Duration,
    /// The commit held for it (see [`crate::hidden::hold`]).
    held: Option<String>,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<OpenPlace> for TestRun {}
impl EventEmitter<Finished> for TestRun {}
impl EventEmitter<RunNewest> for TestRun {}

impl TestRun {
    fn new(
        repo: Repo,
        of: Of,
        github: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let command =
            cx.new(|cx| InputState::new(window, cx).placeholder("The command that runs the tests"));
        cx.subscribe_in(
            &command,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.start(window, cx);
                }
            },
        )
        .detach();
        cx.on_release(|this: &mut Self, cx| {
            this.stop(cx);
            if let Some(held) = this.held.take() {
                crate::hidden::release(this.repo.root(), &held, cx);
            }
        })
        .detach();
        // Nothing is released when the app quits, and what runs would run on.
        cx.on_app_quit(|this, _| {
            let run = this.run.take().filter(|_| this.state == State::Running);
            async move {
                if let Some(run) = run {
                    run.stop();
                }
            }
        })
        .detach();
        TestRun {
            repo,
            of,
            newer: None,
            github,
            focus: cx.focus_handle(),
            command,
            state: State::Waiting,
            run: None,
            count: 0,
            lines: Vec::new(),
            seen: 0,
            results: Results::default(),
            ran: String::new(),
            of_all: false,
            which: Which::All,
            one: None,
            places: BTreeMap::new(),
            longest: 0,
            selected: None,
            failure: None,
            started: Instant::now(),
            took: Duration::ZERO,
            held: None,
            scroll: UniformListScrollHandle::new(),
        }
    }

    pub fn repo(&self) -> &Repo {
        &self.repo
    }

    pub fn title(&self) -> String {
        match &self.of {
            Of::WorkTree => {
                let name = self.repo.root().file_name().map(|n| n.to_string_lossy());
                format!("Tests: {}", name.unwrap_or_default())
            }
            Of::Pull { number, .. } => format!("Tests: #{number}"),
        }
    }

    /// Whether it runs, or is about to.
    pub fn running(&self) -> bool {
        matches!(self.state, State::Preparing | State::Running)
    }

    /// Which tests it runs, while it does.
    fn going(&self) -> Option<String> {
        self.running().then(|| match &self.which {
            Which::All => "all tests".into(),
            Which::Failed(_) => "the tests that failed".into(),
            Which::One(test) => test.label(),
        })
    }

    /// Runs the command in the box, or when it is empty the one known for the repository, of
    /// what is tested as it is now. What runs already runs on.
    pub fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_which(Which::All, window, cx);
    }

    /// Runs only `test`, by the command in the box or the one known, narrowed to it. The box
    /// keeps its command.
    pub fn start_one(&mut self, test: Test, window: &mut Window, cx: &mut Context<Self>) {
        self.run_which(Which::One(test), window, cx);
    }

    /// The test to run by itself again.
    pub fn one(&self) -> Option<&Test> {
        self.one.as_ref()
    }

    /// The command that runs only the tests that failed, once a run ended with some.
    pub fn again(&self) -> Option<String> {
        let ended = matches!(self.state, State::Ended(_));
        ended.then(|| self.results.again(&self.ran)).flatten()
    }

    /// Runs only the tests that failed again (`RunFailedTests`). The box keeps its command.
    pub fn start_failed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(command) = self.again() {
            self.run_which(Which::Failed(command), window, cx);
        }
    }

    fn run_which(&mut self, which: Which, window: &mut Window, cx: &mut Context<Self>) {
        if self.running() {
            return;
        }
        if self.newer.is_some() {
            return cx.emit(RunNewest(which));
        }
        match &which {
            Which::All => self.one = None,
            Which::Failed(_) => {}
            Which::One(test) => self.one = Some(test.clone()),
        }
        self.which = which;
        self.state = State::Preparing;
        self.count += 1;
        self.run = None;
        self.lines.clear();
        self.results = Results::default();
        self.places.clear();
        (self.seen, self.longest) = (0, 0);
        (self.selected, self.failure) = (None, None);
        cx.notify();
        if self.of == Of::WorkTree
            && let Err(error) = crate::code::save_work_tree(self.repo.root(), None, window, cx)
        {
            return self.refuse(error, cx);
        }
        let count = self.count;
        let commit = self.of.commit().map(str::to_owned);
        let held = match &commit {
            Some(commit) if self.held.as_ref() != Some(commit) => {
                let from = self.held.take();
                Some(crate::hidden::hold(&self.repo, commit, from, cx))
            }
            _ => None,
        };
        let repo = self.repo.clone();
        cx.spawn_in(window, async move |this, cx| {
            if let (Some(held), Some(commit)) = (held, commit) {
                let held = held.await;
                let here = held.is_ok();
                let kept = this.update(cx, |this, cx| match held {
                    Ok(()) => this.held = Some(commit.clone()),
                    Err(error) if this.count == count => this.refuse(error, cx),
                    Err(_) => {}
                });
                if kept.is_err() && here {
                    let _ = cx.update(|_, cx| crate::hidden::release(repo.root(), &commit, cx));
                }
                if kept.is_err() || !here {
                    return;
                }
            }
            let _ = this.update_in(cx, |this, window, cx| this.prepare(count, window, cx));
        })
        .detach();
    }

    /// Lists the files where the tests run, finds the command, and starts it.
    fn prepare(&mut self, count: u64, window: &mut Window, cx: &mut Context<Self>) {
        // Stopped while the code was checked out.
        if self.count != count || self.state != State::Preparing {
            return;
        }
        let Some(root) = crate::hidden::root(&self.repo, self.of.commit(), cx) else {
            return self.refuse("the code is not checked out".into(), cx);
        };
        let typed = self.command.read(cx).value().trim().to_owned();
        let typed = Some(typed).filter(|typed| !typed.is_empty());
        // The box may hold one that was never run.
        let typed = typed.filter(|_| !matches!(self.which, Which::Failed(_)));
        if let Some(typed) = &typed {
            let known = &mut cx.default_global::<Typed>().0;
            known.insert(self.repo.root().to_owned(), typed.clone());
        }
        let known = typed.or_else(|| {
            let known = &cx.try_global::<Typed>()?.0;
            known.get(self.repo.root()).cloned()
        });
        let settings = crate::settings::settings(cx).tests.clone();
        let (repo, rev, github) = (
            self.repo.clone(),
            self.of.commit().map(str::to_owned),
            self.github.clone(),
        );
        let which = self.which.clone();
        let starting = cx.background_spawn(async move {
            let github = github.or_else(|| {
                let (_, repository) = repo.github().ok()?;
                Some(repository.full_name())
            });
            let dir = repo.root().file_name();
            let names: Vec<String> = (github.into_iter())
                .chain(dir.map(|name| name.to_string_lossy().into_owned()))
                .collect();
            let own = runs::command(&settings, &names, &root);
            let of_all = known.is_none() || known == own;
            let usual = known.or(own);
            let command = match (which, &usual) {
                (Which::Failed(command), _) => command,
                (Which::One(test), usual) => test.command(usual.as_deref(), &root)?,
                (Which::All, Some(usual)) => usual.clone(),
                (Which::All, None) => return Ok(None),
            };
            let files = repo.files(rev.as_deref()).map_err(|e| e.to_string())?;
            let files = Files::new(&root, files);
            let run = Run::start(&command, &root)?;
            Ok::<_, String>(Some((command, usual, of_all, run, files)))
        });
        cx.spawn_in(window, async move |this, cx| {
            let started = starting.await;
            let run = match &started {
                Ok(Some((_, _, _, run, _))) => Some(run.clone()),
                _ => None,
            };
            let shown = this.update_in(cx, |this, window, cx| {
                if this.count != count || this.state != State::Preparing {
                    return false;
                }
                match started {
                    Ok(Some((command, usual, of_all, run, files))) => {
                        this.state = State::Running;
                        this.of_all = of_all;
                        this.started = Instant::now();
                        this.run = Some(run);
                        this.command.update(cx, |input, cx| {
                            if let Some(usual) = usual.filter(|_| input.value().is_empty()) {
                                input.set_value(usual, window, cx);
                            }
                        });
                        if !matches!(this.which, Which::Failed(_)) {
                            this.ran = command;
                        }
                        this.follow(count, Arc::new(files), cx);
                    }
                    Ok(None) => this.state = State::Waiting,
                    Err(error) => this.refuse(error, cx),
                }
                cx.notify();
                true
            });
            // Stopped, or its tab closed, as it started.
            if let Some(run) = run.filter(|_| !shown.unwrap_or(false)) {
                cx.background_spawn(async move { run.stop() }).detach();
            }
        })
        .detach();
    }

    fn refuse(&mut self, error: String, cx: &mut Context<Self>) {
        self.state = State::Refused(error);
        cx.notify();
    }

    /// Reads run `count`'s output until it ended and all of it is read.
    fn follow(&self, count: u64, files: Arc<Files>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                let Ok(Some((run, seen))) = this.update(cx, |this, _| {
                    let run = this.run.clone().filter(|_| this.count == count)?;
                    Some((run, this.seen))
                }) else {
                    return;
                };
                let files = files.clone();
                let read = cx.background_spawn(async move {
                    // Before the lines: all are written once it ended.
                    let end = run.end();
                    let (first, lines) = run.lines(seen);
                    let places: Vec<_> = (lines.iter().enumerate())
                        .map(|(at, line)| (at, files.places(line)))
                        .filter(|(_, places)| !places.is_empty())
                        .collect();
                    (end, first, lines, places)
                });
                let (end, first, lines, places) = read.await;
                let ended = end.is_some();
                let shown = this.update(cx, |this, cx| {
                    if this.count == count {
                        this.add(first, lines, places, cx);
                        if let Some(end) = end {
                            this.ended(end, cx);
                        }
                    }
                });
                if ended || shown.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// Adds `lines`, the first of which is the output's number `first`, and the places they
    /// name, keeping the end in view when it is.
    fn add(
        &mut self,
        first: usize,
        lines: Vec<String>,
        places: Vec<(usize, Vec<Place>)>,
        cx: &mut Context<Self>,
    ) {
        if lines.is_empty() {
            // The time it runs for is shown.
            cx.notify();
            return;
        }
        if first > self.seen {
            self.lines.push(format!("... {} lines", first - self.seen));
        }
        let from = self.lines.len();
        self.seen = first + lines.len();
        let longest = (lines.iter().enumerate()).max_by_key(|(_, line)| line.len());
        if let Some((at, line)) = longest
            && line.len() > self.lines.get(self.longest).map_or(0, String::len)
        {
            self.longest = from + at;
        }
        self.places
            .extend(places.into_iter().map(|(at, places)| (from + at, places)));
        for (at, line) in lines.iter().enumerate() {
            self.results.read(from + at, line);
        }
        self.lines.extend(lines);
        // None when it all fits.
        if self.scroll.is_scrolled_to_end().unwrap_or(true) {
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    /// Marks the tests of the work tree that passed or failed, once the files are read again.
    fn know_outcomes(&self, end: &End, cx: &Context<Self>) {
        if self.of != Of::WorkTree || *end == End::Stopped {
            return;
        }
        let tally = self.results.tally();
        let place = |index| {
            let at = self.place_of_failure(index)?;
            let place = self.places.get(&at)?.first()?;
            Some((place.path.clone(), place.line))
        };
        let ended = Ended {
            one: match &self.which {
                Which::One(test) => Some(test.clone()),
                Which::All | Which::Failed(_) => None,
            },
            again: matches!(self.which, Which::Failed(_)),
            usual: self.of_all,
            passed: *end == End::Passed,
            ran: self.results.any_passed(),
            every: tally.passed > 0 && tally.skipped == 0,
            failed: (0..self.results.failures().len()).map(place).collect(),
            named: self.results.named().clone(),
        };
        let root = self.repo.root().to_owned();
        let of = root.clone();
        let reading = cx.background_spawn(async move { ended.change(&root) });
        cx.spawn(async move |_, cx| {
            if let Some(change) = reading.await {
                cx.update(|cx| {
                    let known = &mut cx.default_global::<Known>().0;
                    known.entry(of).or_default().take_in(change);
                    cx.refresh_windows();
                });
            }
        })
        .detach();
    }

    fn ended(&mut self, end: End, cx: &mut Context<Self>) {
        self.took = self.started.elapsed();
        self.know_outcomes(&end, cx);
        // Not when the user went to a line of it meanwhile.
        let goes = matches!(end, End::Failed(_)) && self.selected.is_none();
        if goes && !self.go_to_failure(0, cx) {
            let named: Vec<usize> = self.places.keys().copied().collect();
            if let Some(at) = runs::first_failure(&self.lines, &named) {
                self.select(at, cx);
            }
        }
        self.state = State::Ended(end);
        if self.state != State::Ended(End::Stopped) {
            cx.emit(Finished);
        }
        cx.notify();
    }

    /// Ends the run.
    pub fn stop(&mut self, cx: &mut App) {
        match (&self.state, &self.run) {
            (State::Preparing, _) => {
                self.count += 1;
                self.state = State::Ended(End::Stopped);
            }
            (State::Running, Some(run)) => {
                // It is said to have ended once it did.
                let run = run.clone();
                cx.background_spawn(async move { run.stop() }).detach();
            }
            _ => {}
        }
    }

    fn select(&mut self, at: usize, cx: &mut Context<Self>) {
        self.selected = Some(at);
        let before = self.results.failures().iter().enumerate();
        let before = before.filter(|(_, failure)| failure.line <= at);
        self.failure = before
            .max_by_key(|(_, failure)| failure.line)
            .map(|(index, _)| index);
        self.scroll.scroll_to_item(at, ScrollStrategy::Center);
        cx.notify();
    }

    /// The first line of the output that names a place about the failed test `index`.
    fn place_of_failure(&self, index: usize) -> Option<usize> {
        let failures = self.results.failures();
        let from = failures.get(index)?.line;
        let others = failures.iter().map(|failure| failure.line);
        let next = others.filter(|at| *at > from).min();
        let to = next.unwrap_or(self.lines.len());
        let end = (from + 1..to).find(|at| results::ends_failure(&self.lines[*at]));
        let named = self.places.range(from..end.unwrap_or(to)).next();
        named.map(|(at, _)| *at)
    }

    /// Goes to why the failed test `index` did, the first place that the output names about it,
    /// and says whether there is one.
    pub fn go_to_failure(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let Some(from) = self.results.failures().get(index).map(|f| f.line) else {
            return false;
        };
        self.select(self.place_of_failure(index).unwrap_or(from), cx);
        true
    }

    /// Goes to the next line that names a place, or the one before when `back`, around the ends.
    pub fn step(&mut self, back: bool, cx: &mut Context<Self>) {
        let mut lines = self.places.keys().copied();
        let to = match (self.selected, back) {
            (Some(at), false) => {
                (self.places.range(at + 1..).next().map(|(at, _)| *at)).or_else(|| lines.next())
            }
            (Some(at), true) => (self.places.range(..at).next_back().map(|(at, _)| *at))
                .or_else(|| lines.next_back()),
            (None, false) => lines.next(),
            (None, true) => lines.next_back(),
        };
        if let Some(to) = to {
            self.select(to, cx);
        }
    }

    /// Opens place `index` of line `at`.
    pub fn open(&mut self, at: usize, index: usize, cx: &mut Context<Self>) {
        let Some(place) = self.places.get(&at).and_then(|places| places.get(index)) else {
            return;
        };
        let to = Location {
            path: place.path.clone(),
            line: place.line,
            column: place.column,
        };
        self.selected = Some(at);
        cx.emit(OpenPlace {
            rev: self.of.commit().map(str::to_owned),
            to,
        });
        cx.notify();
    }

    /// What the header says of the run.
    pub fn status(&self) -> String {
        let tests = said(self.results.tally());
        let so_far = tests.as_ref().map(|tests| format!(": {tests}"));
        let so_far = so_far.unwrap_or_default();
        let took = match self.took.as_secs() {
            // Of a short one a second is much.
            ..10 => format!("{:.1} s", self.took.as_secs_f32()),
            _ => seconds(self.took),
        };
        match &self.state {
            State::Waiting => "no command is known for this repository: type one".into(),
            State::Preparing => "starting...".into(),
            State::Running => format!("running, {}{so_far}", seconds(self.started.elapsed())),
            State::Ended(End::Passed) => match tests {
                _ if self.none_ran() => format!("no test ran{so_far} ({took})"),
                Some(tests) => format!("{tests} in {took}"),
                None => format!("passed in {took}"),
            },
            State::Ended(End::Failed(Some(status))) => match tests {
                Some(tests) if self.results.tally().failed > 0 => format!("{tests} in {took}"),
                _ => format!("failed (exit {status}) in {took}{so_far}"),
            },
            State::Ended(End::Failed(None)) => format!("ended by a signal after {took}{so_far}"),
            State::Ended(End::Stopped) => format!("stopped{so_far}"),
            State::Refused(error) => format!("not started: {error}"),
        }
    }

    /// Whether it ended well without running a test, as when a name is no test's any more.
    pub(crate) fn none_ran(&self) -> bool {
        self.state == State::Ended(End::Passed) && self.results.none_ran()
    }

    /// The color that says how the tests do, once some failed or the run ended.
    pub(crate) fn color(&self, cx: &App) -> Option<Hsla> {
        let theme = cx.theme();
        match &self.state {
            State::Ended(End::Passed) if self.none_ran() => Some(theme.warning),
            State::Ended(End::Passed) => Some(theme.success),
            State::Ended(End::Failed(_)) | State::Refused(_) => Some(theme.danger),
            _ => (self.results.tally().failed > 0).then_some(theme.danger),
        }
    }

    /// The tests that failed, a line each: a click goes to why.
    fn failed(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let failures = self.results.failures();
        if failures.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let (danger, over, shown) = (theme.danger, theme.list_hover, theme.list_active);
        let rows = failures.iter().take(MOST_FAILED).enumerate();
        let rows = rows.map(|(index, failure)| {
            let here = self.failure == Some(index);
            h_flex()
                .id(("failed-test", index))
                .debug_selector(move || format!("failed-test-{index}"))
                .flex_none()
                .h(px(ROW))
                .px_3()
                .gap_2()
                .cursor_pointer()
                .when(here, |d| d.bg(shown))
                .hover(|d| d.bg(over))
                .child(Icon::from(IconName::CircleX).xsmall().text_color(danger))
                .child(div().min_w_0().truncate().child(failure.name.clone()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.go_to_failure(index, cx);
                }))
        });
        let more = failures.len().saturating_sub(MOST_FAILED);
        let more = (more > 0).then(|| {
            let muted = theme.muted_foreground;
            div()
                .px_3()
                .text_color(muted)
                .child(format!("and {more} more"))
        });
        Some(
            v_flex()
                .id("failed-tests")
                .flex_none()
                .max_h(px(ROW * 6.5))
                .overflow_y_scroll()
                .pb_1()
                .border_b_1()
                .border_color(theme.border)
                .font_family(theme.mono_font_family.clone())
                .text_sm()
                .children(rows)
                .children(more),
        )
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (link, selected) = (theme.info, theme.list_active);
        let line = &self.lines[at];
        let color = results::tone(line).map(|tone| match tone {
            Tone::Bad => theme.danger,
            Tone::Warning => theme.warning,
            Tone::Good => theme.success,
            Tone::Quiet => theme.muted_foreground,
        });
        let mut parts: Vec<AnyElement> = Vec::new();
        let mut from = 0;
        let text = |range: Range<usize>| SharedString::from(line[range].to_owned());
        for (index, place) in self.places.get(&at).into_iter().flatten().enumerate() {
            parts.push(div().child(text(from..place.at.start)).into_any_element());
            parts.push(
                div()
                    .id(("place", at * 16 + index))
                    .debug_selector(move || format!("place-{at}-{index}"))
                    .text_color(link)
                    .underline()
                    .cursor_pointer()
                    .child(text(place.at.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| this.open(at, index, cx)))
                    .into_any_element(),
            );
            from = place.at.end;
        }
        parts.push(div().child(text(from..line.len())).into_any_element());
        h_flex()
            .h(px(ROW))
            .min_w_full()
            .px_3()
            .whitespace_nowrap()
            .when_some(color, |d, color| d.text_color(color))
            .when(self.selected == Some(at), |d| d.bg(selected))
            .children(parts)
            .into_any_element()
    }
}

/// A row's height.
const ROW: f32 = 20.;
/// The most failed tests that are listed.
const MOST_FAILED: usize = 200;

/// `tally` as it is said, what failed first: `2 failed, 30 passed`. `None` when no test is counted.
fn said(tally: Tally) -> Option<String> {
    let counts = [
        (tally.failed, "failed"),
        (tally.passed, "passed"),
        (tally.skipped, "skipped"),
    ];
    let counts = counts.into_iter().filter(|(n, _)| *n > 0);
    let said: Vec<String> = counts.map(|(n, how)| format!("{n} {how}")).collect();
    (!said.is_empty()).then(|| said.join(", "))
}

/// `time` as it is said: `12 s`, `3 min 5 s`, `2 h 5 min`.
pub(crate) fn seconds(time: Duration) -> String {
    match time.as_secs() {
        s @ ..60 => format!("{s} s"),
        s @ ..3600 => format!("{} min {} s", s / 60, s % 60),
        s => format!("{} h {} min", s / 3600, s / 60 % 60),
    }
}

impl Render for TestRun {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, border, mono) = (
            theme.muted_foreground,
            theme.border,
            theme.mono_font_family.clone(),
        );
        let color = self.color(cx).unwrap_or(muted);
        let running = self.running();
        let narrowed = self.one.is_some();
        let run = match running {
            true => Button::new("stop-tests")
                .label("Stop")
                .icon(IconName::Square)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.stop(cx);
                    cx.notify();
                })),
            false => Button::new("start-tests")
                .label(if narrowed { "Run all" } else { "Run" })
                .when(!narrowed, |button| button.icon(IconName::Play).primary())
                .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
        };
        let step = |id: &'static str, icon, tip: &'static str, back: bool| {
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip(tip)
                .disabled(self.places.is_empty())
                .on_click(cx.listener(move |this, _, _, cx| this.step(back, cx)))
        };
        let steps = h_flex()
            .child(step(
                "place-before",
                IconName::ArrowUp,
                "Previous place named",
                true,
            ))
            .child(step(
                "place-after",
                IconName::ArrowDown,
                "Next place named",
                false,
            ));
        let copy = Button::new("copy-output")
            .ghost()
            .xsmall()
            .label("Copy output")
            .disabled(self.lines.is_empty())
            .on_click(cx.listener(|this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(this.lines.join("\n")));
            }));
        let failed = self.again().map(|command| {
            Button::new("run-failed-tests")
                .label("Run failed")
                .small()
                .tooltip(command)
                .on_click(cx.listener(|this, _, window, cx| this.start_failed(window, cx)))
        });
        let one = self.one.clone().filter(|_| !running).map(|test| {
            Button::new("run-one-test")
                .label("Run again")
                .icon(IconName::Play)
                .primary()
                .small()
                .tooltip(format!("Run only {} again", test.label()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.start_one(test.clone(), window, cx);
                }))
        });
        let header = h_flex()
            .flex_none()
            .gap_2()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(border)
            .text_sm()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(mono.clone())
                    .child(Input::new(&self.command).small()),
            )
            .children(one)
            .children(failed)
            .child(run.small())
            .child(steps)
            .child(copy);
        let of = match &self.of {
            Of::WorkTree => "in the work tree".to_owned(),
            Of::Pull { number, head } => format!("#{number} at {}", crate::short_rev(head)),
        };
        let of = match &self.which {
            Which::All => of,
            Which::Failed(_) => format!("{of}, only the tests that failed"),
            Which::One(test) => format!("{of}, only {}", test.label()),
        };
        let newer = self.newer.as_ref().map(|head| {
            div()
                .debug_selector(|| "test-newer".into())
                .flex_none()
                .text_color(theme.warning)
                .child(format!(
                    "now at {}, which Run tests",
                    crate::short_rev(head)
                ))
        });
        let status = h_flex()
            .flex_none()
            .gap_3()
            .px_3()
            .py_1()
            .text_sm()
            .debug_selector(|| "test-status".into())
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(color)
                    .child(self.status()),
            )
            .child(div().min_w_0().truncate().text_color(muted).child(of))
            .children(newer);
        let rows = uniform_list(
            "test-output",
            self.lines.len(),
            cx.processor(|this, range: Range<usize>, _, cx| {
                range.map(|at| this.row(at, cx)).collect::<Vec<_>>()
            }),
        )
        .with_width_from_item(Some(self.longest))
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(&self.scroll)
        .flex_1()
        .min_h_0()
        .font_family(mono)
        .text_sm();
        v_flex()
            .id("test-run")
            .debug_selector(|| "test-run".into())
            .track_focus(&self.focus)
            .key_context(TEST_RUN_CONTEXT)
            .size_full()
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step(false, cx)))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.step(true, cx)))
            .when(self.again().is_some(), |d| {
                d.on_action(cx.listener(|this, _: &RunFailedTests, window, cx| {
                    this.start_failed(window, cx);
                }))
            })
            .on_action(cx.listener(|this, _: &Confirm, window, cx| {
                if crate::chrome::on_button(&this.focus, window) {
                    return cx.propagate();
                }
                if let Some(at) = this.selected {
                    this.open(at, 0, cx);
                }
            }))
            .child(header)
            .child(status)
            .children(self.failed(cx))
            .child(rows)
    }
}

impl Workspace {
    /// Runs the tests of the pull request in front, else of the shown repository's work tree
    /// (`RunTests`), in their tab. Someone else's code is asked about first.
    pub fn run_tests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_view() {
            Some(View::TestRun(run)) => {
                let run = run.clone();
                self.run_in(&run, Which::All, window, cx);
            }
            Some(View::Diff(diff)) if diff.read(cx).pull.is_some() => {
                let diff = diff.clone();
                self.run_pull_tests(&diff, Which::All, window, cx);
            }
            _ => {
                if let Some(repo) = self.git_repo(cx) {
                    self.show_tests(repo, Of::WorkTree, None, Which::All, window, cx);
                }
            }
        }
    }

    /// Runs the test at the cursor, or at `line` (0-based) of the code in front, else its
    /// file's (`RunTestHere`). In a run's tab, the last one run by itself again.
    pub fn run_test_here(
        &mut self,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut of = None;
        let (repo, rev, path, line, text) = match self.active_view().cloned() {
            Some(View::TestRun(run)) => {
                let one = run.read(cx).one().cloned();
                return self.run_in(&run, one.map_or(Which::All, Which::One), window, cx);
            }
            Some(View::Code(view)) => {
                let view = view.read(cx);
                let text = view.editor.read(cx);
                let line = line.unwrap_or(text.cursor_position().line as usize);
                let (repo, path) = (view.repo().clone(), view.location.path.clone());
                (
                    repo,
                    view.rev.clone(),
                    path,
                    line,
                    Some(text.text().to_string()),
                )
            }
            Some(View::Diff(diff)) => {
                let view = diff.read(cx);
                let Some((path, line)) = view.new_line_at_cursor() else {
                    return self.tell("the line is not in the new version", cx);
                };
                of = view.pull.is_some().then(|| diff.clone());
                (view.repo().clone(), view.rev.clone(), path, line, None)
            }
            _ => return self.tell("no code is shown", cx),
        };
        let pull = match &rev {
            None => None,
            Some(_) if of.is_some() => of,
            // Of a commit, the pull request it is the newest of.
            Some(rev) => {
                let mut views = self.panes().into_iter().flat_map(|pane| pane.tabs.iter());
                let found = views.find_map(|tab| match &tab.view {
                    View::Diff(diff) => {
                        let of = diff.read(cx).pull.as_ref();
                        of.is_some_and(|pull| pull.head_oid == *rev)
                            .then(|| diff.clone())
                    }
                    _ => None,
                });
                let Some(found) = found else {
                    let why = "tests run in the work tree, or in the newest code of a pull \
                               request that is open here";
                    return self.tell(why, cx);
                };
                Some(found)
            }
        };
        let named = path.display().to_string();
        let from = repo.clone();
        let test = cx.background_spawn(async move {
            let text = match text {
                Some(text) => text,
                None => from
                    .read_all(rev.as_deref(), std::slice::from_ref(&path))
                    .ok()?
                    .pop()??,
            };
            Test::at(&path, &text, line)
        });
        cx.spawn_in(window, async move |this, cx| {
            let test = test.await;
            let _ = this.update_in(cx, |this, window, cx| match (test, pull) {
                (None, _) => this.tell(format!("{named} has no tests to run by themselves"), cx),
                (Some(test), Some(diff)) => {
                    this.run_pull_tests(&diff, Which::One(test), window, cx);
                }
                (Some(test), None) => {
                    this.show_tests(repo, Of::WorkTree, None, Which::One(test), window, cx);
                }
            });
        })
        .detach();
    }

    /// Runs `which` of the tests of the pull request `diff` is of.
    fn run_pull_tests(
        &mut self,
        diff: &Entity<DiffView>,
        which: Which,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let diff = diff.read(cx);
        let Some(pull) = &diff.pull else {
            return;
        };
        if diff.commits_awaited() {
            return self.tell("the pull request's commits are not here yet", cx);
        }
        let (repo, number) = (diff.repo().clone(), pull.number);
        let name = pull.repository.full_name();
        let of = Of::Pull {
            number,
            head: pull.head_oid.clone(),
        };
        if pull.viewer_is_author || diff.pr.server.wanted() {
            self.show_tests(repo, of, Some(name), which, window, cx);
            return;
        }
        let author = pull.author.as_ref();
        let whose = author.map_or("the pull request's".into(), |author| format!("{author}'s"));
        let detail = format!(
            "This runs {whose} code on this computer, as you. Run it only when you trust it. It \
             runs in a copy beside your work tree."
        );
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Run the tests of #{number}?"),
            Some(&detail),
            &["Run", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.show_tests(repo, of, Some(name), which, window, cx)
                });
            }
        })
        .detach();
    }

    /// Runs `which` of the tests in the tab of `run`, or says what it still runs.
    fn run_in(
        &mut self,
        run: &Entity<TestRun>,
        which: Which,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match run.read(cx).going() {
            Some(going) => {
                let why = format!("not started: the run of {going} is still going");
                self.tell(why, cx);
            }
            None => run.update(cx, |run, cx| run.run_which(which, window, cx)),
        }
    }

    /// Tells the tab that tests the pull request `diff` is of when that has another head now.
    pub(crate) fn tell_tests_head(&self, diff: &Entity<DiffView>, cx: &mut Context<Self>) {
        let diff = diff.read(cx);
        let Some(pull) = diff.pull.as_ref().filter(|_| !diff.commits_awaited()) else {
            return;
        };
        let (root, now) = (diff.repo().root(), &pull.head_oid);
        let told = self.tabs().find_map(|tab| {
            let View::TestRun(run) = &tab.view else {
                return None;
            };
            let shown = run.read(cx);
            let Of::Pull { number, head } = &shown.of else {
                return None;
            };
            let newer = (head != now).then(|| now.clone());
            (*number == pull.number && shown.repo.root() == root && shown.newer != newer)
                .then(|| (run.clone(), newer))
        });
        if let Some((run, newer)) = told {
            run.update(cx, |run, cx| {
                run.newer = newer;
                cx.notify();
            });
        }
    }

    /// Runs tests of `run`'s pull request at the head it has where it is open, as asked for
    /// there; at the one tested before when it is not open any more.
    fn run_newest(
        &mut self,
        run: &Entity<TestRun>,
        RunNewest(which): &RunNewest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = run.read(cx);
        let open = self.tabs().find_map(|tab| {
            let diff = tab.view.diff()?;
            let view = diff.read(cx);
            let pull = view.pull.as_ref()?;
            let same = matches!(&shown.of, Of::Pull { number, .. } if *number == pull.number);
            (same && view.repo().root() == shown.repo.root()).then(|| diff.clone())
        });
        match open {
            Some(diff) => self.run_pull_tests(&diff, which.clone(), window, cx),
            None => run.update(cx, |run, cx| {
                run.newer = None;
                run.run_which(which.clone(), window, cx);
            }),
        }
    }

    /// Shows the tab that tests `of`, and runs `which` of them in it unless it runs.
    fn show_tests(
        &mut self,
        repo: Repo,
        of: Of,
        github: Option<String>,
        which: Which,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self.panes().into_iter().find_map(|pane| {
            pane.tabs.iter().enumerate().find_map(|(index, tab)| {
                let View::TestRun(run) = &tab.view else {
                    return None;
                };
                let shown = run.read(cx);
                let same = shown.repo.root() == repo.root() && shown.of.same(&of);
                same.then(|| (pane.id, index, run.clone()))
            })
        });
        let (pane, index, run) = match found {
            Some(at) => at,
            None => {
                let new = of.clone();
                let run = cx.new(|cx| TestRun::new(repo, new, github, window, cx));
                cx.subscribe_in(&run, window, |this, run, open: &OpenPlace, window, cx| {
                    let repo = run.read(cx).repo.clone();
                    let (rev, to) = (open.rev.clone(), open.to.clone());
                    if let Err(error) = this.show(repo, rev, to, None, window, cx) {
                        this.tell(error, cx);
                    }
                })
                .detach();
                cx.subscribe_in(&run, window, Self::notify_tests).detach();
                cx.subscribe_in(&run, window, Self::run_newest).detach();
                match self.add_tab(self.focused, View::TestRun(run.clone())) {
                    Ok((pane, index, _)) => (pane, index, run),
                    Err(error) => return self.tell(error, cx),
                }
            }
        };
        self.activate(pane, index, window, cx);
        run.update(cx, |run, _| {
            if !run.running() {
                (run.of, run.newer) = (of, None);
            }
        });
        self.run_in(&run, which, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_said_in_minutes_past_one() {
        assert_eq!(seconds(Duration::from_millis(1900)), "1 s");
        assert_eq!(seconds(Duration::from_secs(185)), "3 min 5 s");
        assert_eq!(seconds(Duration::from_secs(88311)), "24 h 31 min");
    }
}
