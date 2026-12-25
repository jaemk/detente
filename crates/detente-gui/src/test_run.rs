//! The tab that runs a repository's tests (REVIEW-12): in the work tree, or in a pull request's
//! code, checked out in a hidden one. Its output shows as it is written, and the places it names
//! open.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use detente_core::git::Repo;
use detente_core::navigate::Location;
use detente_core::results::{self, Results, Tally, Tone};
use detente_core::runs::{self, End, Files, Place, Run};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Global, Hsla,
    ListHorizontalSizingBehavior, PromptLevel, ScrollStrategy, SharedString,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};

use crate::workspace::{View, Workspace};
use crate::{Confirm, RunFailedTests, SelectNext, SelectPrevious, TEST_RUN_CONTEXT};

/// How often the output is read.
const EVERY: Duration = Duration::from_millis(100);

/// The commands typed in runs' tabs, by repository: the next run of it starts with its own.
#[derive(Default)]
struct Typed(BTreeMap<PathBuf, String>);

impl Global for Typed {}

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

/// Asks the window to open a place that a run's output names.
pub struct OpenPlace {
    pub rev: Option<String>,
    pub to: Location,
}

/// Tells the window that a run ended by itself.
pub struct Finished;

pub struct TestRun {
    repo: Repo,
    pub of: Of,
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
    /// The command of the box when the run started, which `results` are of.
    ran: String,
    /// Whether it runs only the tests that failed in the one before.
    pub only_failed: bool,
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
            only_failed: false,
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

    /// Runs the command in the box, or when it is empty the one known for the repository, of
    /// what is tested as it is now. What runs already runs on.
    pub fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_command(None, window, cx);
    }

    /// The command that runs only the tests that failed, once a run ended with some.
    pub fn again(&self) -> Option<String> {
        let ended = matches!(self.state, State::Ended(_));
        ended.then(|| self.results.again(&self.ran)).flatten()
    }

    /// Runs only the tests that failed again (`RunFailedTests`). The box keeps its command.
    pub fn start_failed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(command) = self.again() {
            self.run_command(Some(command), window, cx);
        }
    }

    /// Runs `failed`, which is of the tests that failed, else as [`TestRun::start`] does.
    fn run_command(&mut self, failed: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.running() {
            return;
        }
        self.state = State::Preparing;
        self.count += 1;
        self.run = None;
        self.only_failed = failed.is_some();
        self.lines.clear();
        self.results = Results::default();
        self.places.clear();
        (self.seen, self.longest) = (0, 0);
        (self.selected, self.failure) = (None, None);
        cx.notify();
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
            let _ = this.update_in(cx, |this, window, cx| {
                this.prepare(count, failed, window, cx)
            });
        })
        .detach();
    }

    /// Lists the files where the tests run, finds the command unless it is `failed`, and starts
    /// it.
    fn prepare(
        &mut self,
        count: u64,
        failed: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Stopped while the code was checked out.
        if self.count != count || self.state != State::Preparing {
            return;
        }
        let Some(root) = crate::hidden::root(&self.repo, self.of.commit(), cx) else {
            return self.refuse("the code is not checked out".into(), cx);
        };
        let typed = self.command.read(cx).value().trim().to_owned();
        let typed = Some(typed).filter(|typed| failed.is_none() && !typed.is_empty());
        if let Some(typed) = &typed {
            let known = &mut cx.default_global::<Typed>().0;
            known.insert(self.repo.root().to_owned(), typed.clone());
        }
        let known = failed.or(typed).or_else(|| {
            let known = &cx.try_global::<Typed>()?.0;
            known.get(self.repo.root()).cloned()
        });
        let settings = crate::settings::settings(cx).tests.clone();
        let (repo, rev, github) = (
            self.repo.clone(),
            self.of.commit().map(str::to_owned),
            self.github.clone(),
        );
        let starting = cx.background_spawn(async move {
            let command = known.or_else(|| {
                let github = github.or_else(|| {
                    let (_, repository) = repo.github().ok()?;
                    Some(format!("{}/{}", repository.owner, repository.name))
                });
                let dir = repo.root().file_name();
                let names: Vec<String> = (github.into_iter())
                    .chain(dir.map(|name| name.to_string_lossy().into_owned()))
                    .collect();
                runs::command(&settings, &names, &root)
            });
            let Some(command) = command else {
                return Ok(None);
            };
            let files = repo.files(rev.as_deref()).map_err(|e| e.to_string())?;
            let files = Files::new(&root, files);
            let run = Run::start(&command, &root)?;
            Ok::<_, String>(Some((command, run, files)))
        });
        cx.spawn_in(window, async move |this, cx| {
            let started = starting.await;
            let run = match &started {
                Ok(Some((_, run, _))) => Some(run.clone()),
                _ => None,
            };
            let shown = this.update_in(cx, |this, window, cx| {
                if this.count != count || this.state != State::Preparing {
                    return false;
                }
                match started {
                    Ok(Some((command, run, files))) => {
                        this.state = State::Running;
                        this.started = Instant::now();
                        this.run = Some(run);
                        this.command.update(cx, |input, cx| {
                            if input.value().is_empty() {
                                input.set_value(command.clone(), window, cx);
                            }
                        });
                        if !this.only_failed {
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

    fn ended(&mut self, end: End, cx: &mut Context<Self>) {
        self.took = self.started.elapsed();
        if matches!(end, End::Failed(_)) && !self.go_to_failure(0, cx) {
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

    /// Goes to why the failed test `index` did, the first place that the output names about it,
    /// and says whether there is one.
    pub fn go_to_failure(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let failures = self.results.failures();
        let Some(from) = failures.get(index).map(|failure| failure.line) else {
            return false;
        };
        let others = failures.iter().map(|failure| failure.line);
        let next = others.filter(|at| *at > from).min();
        let to = next.unwrap_or(self.lines.len());
        let end = (from + 1..to).find(|at| results::ends_failure(&self.lines[*at]));
        let named = self.places.range(from..end.unwrap_or(to)).next();
        self.select(named.map_or(from, |(at, _)| *at), cx);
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

    /// The color that says how the tests do, once some failed or the run ended.
    pub(crate) fn color(&self, cx: &App) -> Option<Hsla> {
        let theme = cx.theme();
        match &self.state {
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

/// `time` as it is said: `12 s`, `3 min 5 s`.
pub(crate) fn seconds(time: Duration) -> String {
    match time.as_secs() {
        s @ ..60 => format!("{s} s"),
        s => format!("{} min {} s", s / 60, s % 60),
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
        let run = match running {
            true => Button::new("stop-tests")
                .label("Stop")
                .icon(IconName::Square)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.stop(cx);
                    cx.notify();
                })),
            false => Button::new("start-tests")
                .label("Run")
                .icon(IconName::Play)
                .primary()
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
            .children(failed)
            .child(run.small())
            .child(steps)
            .child(copy);
        let of = match &self.of {
            Of::WorkTree => "in the work tree".to_owned(),
            Of::Pull { number, head } => format!("#{number} at {}", crate::short_rev(head)),
        };
        let of = match self.only_failed {
            true => format!("{of}, only the tests that failed"),
            false => of,
        };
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
            .child(div().flex_none().text_color(muted).child(of));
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
        if let Some(View::TestRun(run)) = self.active_view() {
            return run.clone().update(cx, |run, cx| run.start(window, cx));
        }
        let front = match self.active_view() {
            Some(View::Diff(diff)) => Some(diff.clone()),
            _ => None,
        };
        let pull = front.as_ref().and_then(|diff| {
            let diff = diff.read(cx);
            let pull = diff.pull.as_ref()?;
            let name = format!("{}/{}", pull.repository.owner, pull.repository.name);
            let of = Of::Pull {
                number: pull.number,
                head: pull.head_oid.clone(),
            };
            let trusted = pull.viewer_is_author || diff.pr.server.wanted();
            let ready = !diff.commits_awaited();
            let author = pull.author.clone();
            Some((diff.repo().clone(), of, name, trusted, ready, author))
        });
        let Some((repo, of, name, trusted, ready, author)) = pull else {
            if let Some(repo) = self.git_repo(cx) {
                self.show_tests(repo, Of::WorkTree, None, window, cx);
            }
            return;
        };
        if !ready {
            return self.tell("the pull request's commits are not here yet", cx);
        }
        let Of::Pull { number, .. } = of else {
            return;
        };
        if trusted {
            self.show_tests(repo, of, Some(name), window, cx);
            return;
        }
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
                    this.show_tests(repo, of, Some(name), window, cx)
                });
            }
        })
        .detach();
    }

    /// Shows the tab that tests `of`, and starts it unless it runs.
    fn show_tests(
        &mut self,
        repo: Repo,
        of: Of,
        github: Option<String>,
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
                match self.add_tab(self.focused, View::TestRun(run.clone())) {
                    Ok((pane, index, _)) => (pane, index, run),
                    Err(error) => return self.tell(error, cx),
                }
            }
        };
        self.activate(pane, index, window, cx);
        run.update(cx, |run, cx| {
            if !run.running() {
                run.of = of;
                run.start(window, cx);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_said_in_minutes_past_one() {
        assert_eq!(seconds(Duration::from_millis(1900)), "1 s");
        assert_eq!(seconds(Duration::from_secs(185)), "3 min 5 s");
    }
}
