//! What the app is waiting on from GitHub or git's network, shown as a spinner with a label
//! so that a wait never looks like a freeze (WORKSP-15). A call says it is under way with
//! [`spawn`] in place of `background_spawn`; the window shows the newest of them.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::component::spinner::Spinner;
use gpui::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui::{
    App, AppContext as _, Global, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Task, px,
};

/// How often the waits are looked at.
const TICK: Duration = Duration::from_millis(50);
/// How long a wait lasts before it shows (150 ms), so a quick call does not flicker.
const SHOW_AFTER: u32 = 3;
/// How long the label stays once shown (300 ms), so it can be read.
const HOLD: u32 = 6;

struct Job {
    id: u64,
    label: SharedString,
    /// How many ticks it has lasted.
    age: u32,
}

#[derive(Default)]
struct State {
    next: u64,
    jobs: Vec<Job>,
    /// The label shown, and for how many ticks it has been.
    shown: Option<(SharedString, u32)>,
    /// Whether a task is ticking.
    ticking: bool,
}

impl State {
    fn add(&mut self, label: SharedString) -> u64 {
        self.next += 1;
        let (id, age) = (self.next, 0);
        self.jobs.push(Job { id, label, age });
        id
    }

    /// One tick later: whether what is shown changed, and whether there is more to wait for.
    fn tick(&mut self) -> (bool, bool) {
        for job in &mut self.jobs {
            job.age += 1;
        }
        let was = self.shown.as_ref().map(|(label, _)| label.clone());
        let due = self.jobs.iter().rfind(|job| job.age >= SHOW_AFTER);
        self.shown = match (due, self.shown.take()) {
            (Some(job), Some((_, held))) => Some((job.label.clone(), held + 1)),
            (Some(job), None) => Some((job.label.clone(), 0)),
            (None, Some((label, held))) if held + 1 < HOLD => Some((label, held + 1)),
            (None, _) => None,
        };
        let now = self.shown.as_ref().map(|(label, _)| label.clone());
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
    let Some(busy) = cx.try_global::<Busy>().cloned() else {
        return Waiting { busy: None, id: 0 };
    };
    let (id, ticking) = {
        let mut state = busy.state();
        let id = state.add(label.into());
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
    }
}

/// `work` on a background thread, as `background_spawn` runs it, with `label` shown while it
/// lasts: what every call to GitHub and every git command that uses the network goes through.
pub fn spawn<R: Send + 'static>(
    label: impl Into<SharedString>,
    cx: &App,
    work: impl Future<Output = R> + Send + 'static,
) -> Task<R> {
    let waiting = start(label, cx);
    cx.background_spawn(async move {
        let done = work.await;
        drop(waiting);
        done
    })
}

/// [`spawn`] when the wait is to be `shown`; else as `background_spawn` runs it: for reads the
/// app makes of itself, which say nothing unless they find something.
pub fn spawn_when<R: Send + 'static>(
    shown: bool,
    label: impl Into<SharedString>,
    cx: &App,
    work: impl Future<Output = R> + Send + 'static,
) -> Task<R> {
    match shown {
        true => spawn(label, cx, work),
        false => cx.background_spawn(work),
    }
}

/// What is being waited for, once it has lasted long enough to say.
pub fn label(cx: &App) -> Option<SharedString> {
    let busy = cx.try_global::<Busy>()?;
    let state = busy.state();
    state.shown.as_ref().map(|(label, _)| label.clone())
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
            .child(label),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(state: &State) -> Option<&str> {
        state.shown.as_ref().map(|(label, _)| label.as_ref())
    }

    #[test]
    fn a_wait_shows_after_a_moment_and_stays_long_enough_to_read() {
        let mut state = State::default();
        let id = state.add("Reading #7 from GitHub...".into());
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
        let quick = state.add("Marking viewed...".into());
        assert_eq!(state.tick(), (false, true));
        state.jobs.retain(|job| job.id != quick);
        assert_eq!(state.tick(), (false, false));
        assert_eq!(shown(&state), None);

        let first = state.add("Fetching commits...".into());
        for _ in 0..3 {
            state.tick();
        }
        assert_eq!(shown(&state), Some("Fetching commits..."));
        let second = state.add("Posting comment...".into());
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
