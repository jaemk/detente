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

struct Job {
    id: u64,
    label: SharedString,
    /// How many ticks it has lasted, and since it last got further.
    age: u32,
    silent: u32,
    wait: Wait,
    progress: Option<String>,
    ends: Ends,
}

impl Job {
    /// Whether it lasts long enough to be offered to be cancelled, and can be.
    fn can_end(&self) -> bool {
        self.age >= SLOW && !matches!(self.ends, Ends::Nothing) && !self.wait.is_cancelled()
    }

    /// `Fetching the commits of #7... 45%, 12 MiB, 8 s`
    fn text(&self) -> SharedString {
        let mut said: Vec<String> = self.progress.iter().cloned().collect();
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
#[derive(Clone, PartialEq)]
struct Shown {
    text: SharedString,
    /// Whether [`cancel`] would end one.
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
}

impl State {
    fn add(&mut self, label: SharedString, wait: Wait, ends: Ends) -> u64 {
        self.next += 1;
        self.jobs.push(Job {
            id: self.next,
            label,
            age: 0,
            silent: 0,
            wait,
            progress: None,
            ends,
        });
        self.next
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
        let can_end = self.jobs.iter().any(Job::can_end);
        let due = (self.jobs.iter().rfind(|job| job.age >= SHOW_AFTER)).map(|job| Shown {
            text: job.text(),
            can_end,
        });
        self.shown = match (due, self.shown.take()) {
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
    id: u64,
    wait: Wait,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        if let Some(busy) = &self.busy {
            busy.state().jobs.retain(|job| job.id != self.id);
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
            id: 0,
            wait,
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
    }
}

/// `work` as part of `waiting`, which ends with it.
async fn work_on<R>(waiting: Waiting, work: impl Future<Output = R>) -> R {
    let mut work = pin!(work);
    poll_fn(|cx| waiting.wait.during(|| work.as_mut().poll(cx))).await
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
    cx.background_spawn(work_on(begin(label.into(), Ends::Git, cx), work))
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

/// Ends the waits that are slow and can be cancelled.
pub fn cancel(cx: &App) {
    let Some(busy) = cx.try_global::<Busy>() else {
        return;
    };
    for job in busy.state().jobs.iter().filter(|job| job.can_end()) {
        job.wait.cancel();
        if let Ends::All(end) = &job.ends {
            let _ = end.try_send(());
        }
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

/// Whether a wait is slow and can be cancelled ([`cancel`]).
pub fn can_cancel(cx: &App) -> bool {
    shown(cx).is_some_and(|shown| shown.can_end)
}

/// How far the wait labelled `label` is, once known.
pub fn progress(label: &str, cx: &App) -> Option<String> {
    let busy = cx.try_global::<Busy>()?;
    let state = busy.state();
    (state.jobs.iter().find(|job| job.label == label)).and_then(|job| job.progress.clone())
}

/// The button that cancels the slow waits, while there are any.
pub fn cancel_button(id: &'static str, cx: &App) -> Option<Button> {
    can_cancel(cx).then(|| {
        Button::new(id)
            .ghost()
            .xsmall()
            .label("Cancel")
            .debug_selector(move || id.into())
            .on_click(|_, _, cx| cancel(cx))
    })
}

/// The spinner and label at the foot of a window, at its left over its views, while there is
/// a wait.
pub fn indicator(cx: &App) -> Option<impl IntoElement> {
    let label = label(cx)?;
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
            .child(label)
            .children(cancel_button("busy-cancel", cx)),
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

    fn add(state: &mut State, label: &'static str) -> u64 {
        state.add(label.into(), Wait::default(), Ends::Nothing)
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
