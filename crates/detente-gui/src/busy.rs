//! What the app is waiting on from GitHub or git's network, shown as a spinner with a label
//! so that a wait never looks like a freeze (WORKSP-15). A call says it is under way with
//! [`spawn`] in place of `background_spawn`, or with [`read`] when it may be cancelled; the
//! window shows the newest of them, how far it is, and once it is slow, for how long.

use std::future::poll_fn;
use std::pin::pin;
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::Duration;

use detente_core::wait::{CANCELLED, Wait};
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::skeleton::Skeleton;
use gpui::component::spinner::Spinner;
use gpui::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui::{
    App, AppContext as _, Global, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Task, px, relative,
};

/// How often the waits are looked at.
const TICK: Duration = Duration::from_millis(50);
/// How long a wait lasts before it shows (150 ms), so a quick call does not flicker.
const SHOW_AFTER: u32 = 3;
/// How long the label stays once shown (300 ms), so it can be read.
const HOLD: u32 = 6;
/// How long a wait lasts before it says for how long, and can be cancelled (5 s).
const SLOW: u32 = 100;
/// How long nothing is heard of a wait before it says so (30 s).
const SILENT: u32 = 600;

/// What of a wait's work [`cancel`] ends.
#[derive(Clone)]
enum Ends {
    /// Nothing: what was sent may have been done.
    Nothing,
    /// The git command to a remote it runs, if any; the work then fails of itself.
    Git,
    /// All of it: whoever listens gives up on it.
    All(async_channel::Sender<()>),
}

/// Which wait it is, for what began it to say and to end that one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Id(u64);

/// What a work leaves when the app ends before it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Left {
    /// The user's changes, in the stash.
    Stashed,
    /// What GitHub was not sent yet.
    Unsent,
}

struct Job {
    id: Id,
    label: SharedString,
    /// How many ticks it has lasted, and since it last got further.
    age: u32,
    silent: u32,
    wait: Wait,
    progress: Option<String>,
    ends: Ends,
    /// What it would leave if it was not let finish ([`steps`], [`change`]).
    finishes: Option<Left>,
}

impl Job {
    /// Whether it lasts long enough to be offered to be cancelled, and can be.
    fn can_end(&self) -> bool {
        self.age >= SLOW && !matches!(self.ends, Ends::Nothing) && !self.wait.is_cancelled()
    }

    fn shown(&self) -> Shown {
        Shown {
            id: self.id,
            text: self.text(),
            can_end: self.can_end(),
        }
    }

    /// `Fetching the commits of #7... 45%, 12 MiB, 8 s`
    fn text(&self) -> SharedString {
        let mut said: Vec<String> = match self.wait.is_cancelled() {
            // What it started may put things back first.
            true => vec!["stopping".into()],
            false => self.progress.iter().cloned().collect(),
        };
        if self.age >= SLOW {
            said.push(format!("{} s", self.age / 20));
        }
        if self.silent >= SILENT {
            said.push("no answer, the connection may be down".into());
        }
        match said.is_empty() {
            true => self.label.clone(),
            false => format!("{} {}", self.label, said.join(", ")).into(),
        }
    }
}

/// What a window shows of the waits.
#[derive(Debug, Clone, PartialEq)]
struct Shown {
    /// The [`Job`] it is of.
    id: Id,
    text: SharedString,
    /// Whether [`cancel`] would end it.
    can_end: bool,
}

#[derive(Default)]
struct State {
    next: u64,
    jobs: Vec<Job>,
    /// What is shown, and for how many ticks something has been.
    shown: Option<(Shown, u32)>,
    /// Whether a task is ticking.
    ticking: bool,
    /// How many of the waits that are let finish came to something else than was asked for.
    fell_short: u64,
}

impl State {
    fn add(&mut self, label: SharedString, wait: Wait, ends: Ends) -> Id {
        self.next += 1;
        let id = Id(self.next);
        self.jobs.push(Job {
            id,
            label,
            age: 0,
            silent: 0,
            wait,
            progress: None,
            ends,
            finishes: None,
        });
        id
    }

    fn job(&self, id: Id) -> Option<&Job> {
        self.jobs.iter().find(|job| job.id == id)
    }

    /// The wait to say: the one said, or the newest, that is slow and can be ended, for others not
    /// to come over its button, or else the newest.
    fn due(&self) -> Option<Shown> {
        let said = self
            .shown
            .as_ref()
            .and_then(|(shown, _)| self.job(shown.id));
        let slow = (said.filter(|job| job.can_end()))
            .or_else(|| self.jobs.iter().rfind(|job| job.can_end()));
        let job = slow.or_else(|| self.jobs.iter().rfind(|job| job.age >= SHOW_AFTER))?;
        Some(job.shown())
    }

    /// The newest wait other than `said` that is slow and can be ended, or else the newest.
    fn beside(&self, said: Id) -> Option<Shown> {
        let others = || self.jobs.iter().filter(|job| job.id != said);
        let slow = others().rfind(|job| job.can_end());
        let job = slow.or_else(|| others().rfind(|job| job.age >= SHOW_AFTER))?;
        Some(job.shown())
    }

    /// The newest wait whose label starts with `label`.
    fn labelled(&self, label: &str) -> Option<&Job> {
        self.jobs.iter().rfind(|job| job.label.starts_with(label))
    }

    /// One tick later: whether what is shown changed, and whether there is more to wait for.
    fn tick(&mut self) -> (bool, bool) {
        for job in &mut self.jobs {
            job.age += 1;
            job.silent += 1;
            let progress = job.wait.progress();
            if progress != job.progress {
                (job.progress, job.silent) = (progress, 0);
            }
        }
        let was = self.shown.as_ref().map(|(shown, _)| shown.clone());
        self.shown = match (self.due(), self.shown.take()) {
            (Some(due), Some((_, held))) => Some((due, held + 1)),
            (Some(due), None) => Some((due, 0)),
            (None, Some((mut last, held))) if held + 1 < HOLD => {
                last.can_end = false;
                Some((last, held + 1))
            }
            (None, _) => None,
        };
        let now = self.shown.as_ref().map(|(shown, _)| shown.clone());
        let more = !self.jobs.is_empty() || self.shown.is_some();
        self.ticking = more;
        (was != now, more)
    }
}

/// The waits under way, shared with the threads that end them.
#[derive(Clone, Default)]
struct Busy(Arc<Mutex<State>>);

impl Global for Busy {}

impl Busy {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A wait under way, until it is dropped.
pub struct Waiting {
    busy: Option<Busy>,
    id: Id,
    wait: Wait,
    /// Whether what it is for was done, of one that is let finish ([`steps`], [`change`]).
    went: bool,
}

impl Waiting {
    /// Says whether what was asked for is what it `went` to, before it ends.
    pub(crate) fn came_to(&mut self, went: bool) {
        self.went = went;
    }

    /// Has quitting wait for it ([`once_finished`]), as `left` says what it would leave.
    fn finishes(self, left: Left) -> Waiting {
        if let Some(busy) = &self.busy
            && let Some(job) = (busy.state().jobs.iter_mut()).find(|job| job.id == self.id)
        {
            job.finishes = Some(left);
        }
        self
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        if let Some(busy) = &self.busy {
            let mut state = busy.state();
            let falls_short =
                !self.went && state.job(self.id).is_some_and(|job| job.finishes.is_some());
            state.fell_short += u64::from(falls_short);
            state.jobs.retain(|job| job.id != self.id);
        }
    }
}

/// Keeps the waits, from when the app starts.
pub fn init(cx: &mut App) {
    cx.set_global(Busy::default());
}

/// Says `label` is being waited for ("Posting comment...") until what is returned is dropped.
pub fn start(label: impl Into<SharedString>, cx: &App) -> Waiting {
    begin(label.into(), Ends::Nothing, cx)
}

fn begin(label: SharedString, ends: Ends, cx: &App) -> Waiting {
    let wait = Wait::default();
    let Some(busy) = cx.try_global::<Busy>().cloned() else {
        return Waiting {
            busy: None,
            id: Id(0),
            wait,
            went: false,
        };
    };
    let (id, ticking) = {
        let mut state = busy.state();
        let id = state.add(label, wait.clone(), ends);
        (id, std::mem::replace(&mut state.ticking, true))
    };
    if !ticking {
        let ticked = busy.clone();
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let (changed, more) = ticked.state().tick();
                if changed {
                    cx.update(|cx| cx.refresh_windows());
                }
                if !more {
                    break;
                }
            }
        })
        .detach();
    }
    Waiting {
        busy: Some(busy),
        id,
        wait,
        went: false,
    }
}

/// `work` as part of `waiting`.
async fn part_of<R>(waiting: &Waiting, work: impl Future<Output = R>) -> R {
    let mut work = pin!(work);
    poll_fn(|cx| waiting.wait.during(|| work.as_mut().poll(cx))).await
}

/// [`part_of`] `waiting`, which ends with it.
async fn work_on<R>(waiting: Waiting, work: impl Future<Output = R>) -> R {
    part_of(&waiting, work).await
}

/// `work` on a background thread, as `background_spawn` runs it, with `label` shown while it
/// lasts: what every call to GitHub and every git command that uses the network goes through.
pub fn spawn<R: Send + 'static>(
    label: impl Into<SharedString>,
    cx: &App,
    work: impl Future<Output = R> + Send + 'static,
) -> Task<R> {
    cx.background_spawn(work_on(start(label, cx), work))
}

/// [`spawn`] for work of which only its git command to a remote can be cancelled (a push, a
/// merge of a branch it fetches): the work then fails of itself.
pub fn transfer<R: Send + 'static>(
    label: impl Into<SharedString>,
    cx: &App,
    work: impl Future<Output = R> + Send + 'static,
) -> Task<R> {
    transfer_as(label, cx, work).1
}

/// [`transfer`], with which wait it is.
pub fn transfer_as<R: Send + 'static>(
    label: impl Into<SharedString>,
    cx: &App,
    work: impl Future<Output = R> + Send + 'static,
) -> (Id, Task<R>) {
    let waiting = begin(label.into(), Ends::Git, cx);
    (waiting.id, cx.background_spawn(work_on(waiting, work)))
}

/// [`spawn`] for work of several steps that would leave the user's changes set aside if it did not
/// come to the last: quitting waits for it ([`once_finished`]). `went` says whether what it made is
/// what was asked for. Only of one that is a `transfer` can its git command be cancelled.
pub fn steps<R: Send + 'static>(
    label: impl Into<SharedString>,
    transfer: bool,
    cx: &App,
    work: impl Future<Output = R> + Send + 'static,
    went: fn(&R) -> bool,
) -> Task<R> {
    let ends = match transfer {
        true => Ends::Git,
        false => Ends::Nothing,
    };
    let waiting = begin(label.into(), ends, cx).finishes(Left::Stashed);
    let_finish(waiting, cx, work, went)
}

/// [`spawn`] for a change on GitHub that is more than one request, or has text of the user's:
/// quitting waits for it as for [`steps`].
pub(crate) fn change<R: Went + Send + 'static>(
    label: impl Into<SharedString>,
    cx: &App,
    work: impl Future<Output = R> + Send + 'static,
) -> Task<R> {
    let_finish(changing(label, cx), cx, work, R::went)
}

/// What comes of a [`change`].
pub(crate) trait Went {
    /// Whether it is what was asked for.
    fn went(&self) -> bool;
}

impl<T> Went for Result<T, String> {
    fn went(&self) -> bool {
        self.is_ok()
    }
}

/// With the pending review as it is by then.
impl<A, T> Went for (A, Result<T, String>) {
    fn went(&self) -> bool {
        self.1.is_ok()
    }
}

/// [`start`] for several of [`change`] that follow each other, which have quitting wait for the
/// next: they say how they went, so this one did unless it is told otherwise.
pub(crate) fn changing(label: impl Into<SharedString>, cx: &App) -> Waiting {
    let mut waiting = start(label, cx).finishes(Left::Unsent);
    waiting.came_to(true);
    waiting
}

/// `work` as `waiting`, which quitting waits for, and which came to what was asked for if it `went`.
pub(crate) fn let_finish<R: Send + 'static>(
    mut waiting: Waiting,
    cx: &App,
    work: impl Future<Output = R> + Send + 'static,
    went: fn(&R) -> bool,
) -> Task<R> {
    waiting.came_to(false);
    cx.background_spawn(async move {
        let made = part_of(&waiting, work).await;
        waiting.came_to(went(&made));
        made
    })
}

/// What is under way that has to finish before the app ends ([`steps`], [`change`]), if anything,
/// and what it leaves if it does not.
pub fn unfinished(cx: &App) -> Option<(SharedString, Left)> {
    let state = cx.try_global::<Busy>()?.state();
    let mut jobs = state.jobs.iter().rev();
    jobs.find_map(|job| Some((job.label.clone(), job.finishes?)))
}

/// How many of those came to something else than was asked for, for [`once_finished`].
pub(crate) fn fell_short(cx: &App) -> u64 {
    (cx.try_global::<Busy>()).map_or(0, |busy| busy.state().fell_short)
}

/// Runs `then` once nothing is [`unfinished`], with whether all of it came to what was asked for
/// since [`fell_short`] was `before`.
pub(crate) fn once_finished(
    before: u64,
    cx: &mut App,
    then: impl FnOnce(bool, &mut App) + 'static,
) {
    cx.spawn(async move |cx| {
        while cx.update(|cx| unfinished(cx).is_some()) {
            cx.background_executor().timer(TICK).await;
        }
        cx.update(|cx| then(fell_short(cx) == before, cx));
    })
    .detach();
}

/// [`spawn`] for work that changes nothing, so that it can be given up on: cancelled, it fails
/// at once, a git command it runs is killed, and an answer that still comes is dropped.
pub fn read<R: Send + 'static>(
    label: impl Into<SharedString>,
    cx: &App,
    work: impl Future<Output = Result<R, String>> + Send + 'static,
) -> Task<Result<R, String>> {
    let (end, ended) = async_channel::bounded(1);
    let waiting = begin(label.into(), Ends::All(end), cx);
    let wait = waiting.wait.clone();
    let work = cx.background_spawn(async move {
        let mut work = pin!(work);
        poll_fn(|cx| wait.during(|| work.as_mut().poll(cx))).await
    });
    cx.background_spawn(async move {
        let _waiting = waiting;
        let mut work = pin!(work);
        let mut ended = pin!(ended.recv());
        poll_fn(|cx| {
            // `recv` fails when the wait is kept nowhere, which cancels nothing.
            if let Poll::Ready(Ok(())) = ended.as_mut().poll(cx) {
                return Poll::Ready(Err(CANCELLED.into()));
            }
            work.as_mut().poll(cx)
        })
        .await
    })
}

/// Ends the wait that is said, when it is slow and can be cancelled.
pub fn cancel(cx: &App) {
    if let Some(busy) = cx.try_global::<Busy>() {
        let state = busy.state();
        let shown = state.shown.as_ref().map(|(shown, _)| shown.id);
        end(&state, shown);
    }
}

fn end(state: &State, id: Option<Id>) {
    let job = id.and_then(|id| state.job(id));
    let Some(job) = job.filter(|job| job.can_end()) else {
        return;
    };
    job.wait.cancel();
    if let Ends::All(end) = &job.ends {
        let _ = end.try_send(());
    }
}

/// [`read`] when the wait is to be `shown`; else as `background_spawn` runs it: for reads the
/// app makes of itself, which say nothing unless they find something.
pub fn read_when<R: Send + 'static>(
    shown: bool,
    label: impl Into<SharedString>,
    cx: &App,
    work: impl Future<Output = Result<R, String>> + Send + 'static,
) -> Task<Result<R, String>> {
    match shown {
        true => read(label, cx, work),
        false => cx.background_spawn(work),
    }
}

/// What is being waited for, once it has lasted long enough to say.
pub fn label(cx: &App) -> Option<SharedString> {
    shown(cx).map(|shown| shown.text)
}

fn shown(cx: &App) -> Option<Shown> {
    let busy = cx.try_global::<Busy>()?;
    let state = busy.state();
    state.shown.as_ref().map(|(shown, _)| shown.clone())
}

/// Whether the wait that is said is slow and can be cancelled ([`cancel`]).
pub fn can_cancel(cx: &App) -> bool {
    shown(cx).is_some_and(|shown| shown.can_end)
}

/// What is said of the wait `id`, whatever else is waited for, once it has lasted long enough to.
pub fn text_of(id: Id, cx: &App) -> Option<SharedString> {
    let state = cx.try_global::<Busy>()?.state();
    let job = state.job(id).filter(|job| job.age >= SHOW_AFTER)?;
    Some(job.text())
}

/// How far the wait labelled `label` is, once known.
pub fn progress(label: &str, cx: &App) -> Option<String> {
    let busy = cx.try_global::<Busy>()?;
    let state = busy.state();
    (state.jobs.iter().find(|job| job.label == label)).and_then(|job| job.progress.clone())
}

/// The button that cancels the newest wait whose label starts with one of `labels`, once it is
/// slow.
pub fn cancel_labelled(name: &'static str, labels: &[String], cx: &App) -> Option<Button> {
    let id = {
        let state = cx.try_global::<Busy>()?.state();
        labels.iter().find_map(|label| state.labelled(label))?.id
    };
    cancel_button(name, id, cx)
}

/// The button that cancels the wait `id`, once it is slow.
pub fn cancel_button(name: &'static str, id: Id, cx: &App) -> Option<Button> {
    let state = cx.try_global::<Busy>()?.state();
    let can = state.job(id).is_some_and(Job::can_end);
    // One of its own for each wait: a click is not begun on the button of one and ended on another's.
    can.then(|| {
        Button::new((name, id.0))
            .ghost()
            .xsmall()
            .label("Cancel")
            .debug_selector(move || name.into())
            .on_click(move |_, _, cx| {
                if let Some(busy) = cx.try_global::<Busy>() {
                    end(&busy.state(), Some(id));
                }
            })
    })
}

/// The spinner and label at the foot of a window, at its left over its views, while there is
/// a wait that is not `said` elsewhere in it.
pub fn indicator(said: Option<Id>, cx: &App) -> Option<impl IntoElement> {
    let shown = shown(cx).and_then(|shown| match said {
        Some(said) if shown.id == said => cx.try_global::<Busy>()?.state().beside(said),
        _ => Some(shown),
    })?;
    let theme = cx.theme();
    // Over what the views draw, whichever came first.
    Some(gpui::deferred(
        h_flex()
            .id("busy")
            .absolute()
            // Over the foot of the file tree, clear of the code and of what is being written.
            .left(px(12.))
            .bottom(px(36.))
            .gap_2()
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .text_sm()
            .text_color(theme.muted_foreground)
            .debug_selector(|| "busy".into())
            .child(Spinner::new().xsmall().color(theme.muted_foreground))
            .child(shown.text)
            .children(cancel_button("busy-cancel", shown.id, cx)),
    ))
}

/// Grey rows where what is being read will be: `rows` of a title over a line of details, or of
/// a paragraph's lines.
pub fn placeholder(name: &'static str, rows: usize) -> impl IntoElement {
    let row = |at: usize| {
        v_flex()
            .id((name, at))
            .w_full()
            .gap_2()
            // Of lengths that differ, as titles do.
            .child(
                Skeleton::new()
                    .h(px(12.))
                    .w(relative(0.9 - 0.15 * (at % 3) as f32)),
            )
            .child(Skeleton::new().secondary().h(px(8.)).w(relative(0.5)))
    };
    v_flex()
        .debug_selector(move || name.into())
        .w_full()
        .gap_4()
        .py_2()
        .children((0..rows).map(row))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(state: &State) -> Option<&str> {
        state.shown.as_ref().map(|(shown, _)| shown.text.as_ref())
    }

    fn add(state: &mut State, label: &'static str) -> Id {
        state.add(label.into(), Wait::default(), Ends::Nothing)
    }

    #[test]
    fn a_wait_beside_the_one_said_elsewhere_is_said() {
        let mut state = State::default();
        let commit = state.add("Committing...".into(), Wait::default(), Ends::Git);
        for _ in 0..SLOW {
            state.tick();
        }
        assert_eq!(state.beside(commit), None);
        add(&mut state, "Fetching...");
        assert_eq!(state.beside(commit), None, "not at once");
        for _ in 0..SHOW_AFTER {
            state.tick();
        }
        assert_eq!(shown(&state), Some("Committing... 5 s"));
        let beside = state.beside(commit).expect("the fetch");
        assert_eq!(beside.text, "Fetching...");
    }

    #[test]
    fn a_wait_shows_after_a_moment_and_stays_long_enough_to_read() {
        let mut state = State::default();
        let id = add(&mut state, "Reading #7 from GitHub...");
        assert_eq!(state.tick(), (false, true));
        assert_eq!(state.tick(), (false, true));
        assert_eq!(shown(&state), None, "100 ms in");
        assert_eq!(state.tick(), (true, true));
        assert_eq!(shown(&state), Some("Reading #7 from GitHub..."));
        // It ends at once: the label stays until it has shown for 300 ms.
        state.jobs.retain(|job| job.id != id);
        for _ in 0..5 {
            assert_eq!(state.tick(), (false, true));
        }
        assert_eq!(shown(&state), Some("Reading #7 from GitHub..."));
        assert_eq!(state.tick(), (true, false));
        assert_eq!(shown(&state), None);
        assert!(!state.ticking);
    }

    #[test]
    fn a_quick_call_never_shows_and_the_newest_wait_is_the_one_said() {
        let mut state = State::default();
        let quick = add(&mut state, "Marking viewed...");
        assert_eq!(state.tick(), (false, true));
        state.jobs.retain(|job| job.id != quick);
        assert_eq!(state.tick(), (false, false));
        assert_eq!(shown(&state), None);

        let first = add(&mut state, "Fetching commits...");
        for _ in 0..3 {
            state.tick();
        }
        assert_eq!(shown(&state), Some("Fetching commits..."));
        let second = add(&mut state, "Posting comment...");
        state.tick();
        state.tick();
        assert_eq!(shown(&state), Some("Fetching commits..."));
        assert_eq!(state.tick(), (true, true));
        assert_eq!(shown(&state), Some("Posting comment..."));
        // The newer one done, the older is said again while it lasts.
        state.jobs.retain(|job| job.id != second);
        assert_eq!(state.tick(), (true, true));
        assert_eq!(shown(&state), Some("Fetching commits..."));
        state.jobs.retain(|job| job.id != first);
        assert_eq!(
            state.tick(),
            (false, true),
            "250 ms since something first showed"
        );
        assert_eq!(state.tick(), (true, false));
        assert_eq!(shown(&state), None);
    }
}
