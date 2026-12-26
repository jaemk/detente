//! Asking before a window or the app closes over unsaved edits (NAVIGA-9).

use std::rc::Rc;

use gpui::{AnyWindowHandle, App, Global, PromptLevel, Window};

/// What closing would lose.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Loss {
    /// Files with unsaved edits, which Save writes.
    pub files: bool,
    /// Text written and not sent, and choices not written, which nothing saves.
    pub text: bool,
}

impl Loss {
    pub fn any(self) -> bool {
        self.files || self.text
    }
}

/// Writes the unsaved files. An error says why one was not written.
pub(crate) type Save = Box<dyn FnOnce(&mut Window, &mut App) -> Result<(), String>>;

/// A window's [`Save`], which each close asked about may run.
type SaveWindow = Rc<dyn Fn(&mut Window, &mut App) -> Result<(), String>>;

/// A window that can hold work a close would lose: what that is, and how to save its files.
#[derive(Clone)]
struct Guard {
    loss: Rc<dyn Fn(&App) -> Loss>,
    save: SaveWindow,
}

impl Guard {
    /// Asks what to do about `loss`, and runs `then` once the window may close.
    fn ask(
        &self,
        loss: Loss,
        window: &mut Window,
        cx: &mut App,
        then: impl FnOnce(&mut Window, &mut App) + 'static,
    ) {
        let save = self.save.clone();
        let save = loss
            .files
            .then(|| Box::new(move |window: &mut Window, cx: &mut App| save(window, cx)) as Save);
        confirm_discard(window, cx, save, loss.text, then);
    }
}

#[derive(Default)]
struct Guards(Vec<(AnyWindowHandle, Guard)>);

impl Global for Guards {}

/// Asks before `window` closes while `loss` says it holds work that would be lost, and before
/// the app quits (`quit`). `save` writes its unsaved files.
pub fn watch(
    window: &mut Window,
    cx: &mut App,
    loss: impl Fn(&App) -> Loss + 'static,
    save: impl Fn(&mut Window, &mut App) -> Result<(), String> + 'static,
) {
    let guard = Guard {
        loss: Rc::new(loss),
        save: Rc::new(save),
    };
    let handle = window.window_handle();
    cx.default_global::<Guards>()
        .0
        .push((handle, guard.clone()));
    window.on_window_should_close(cx, move |window, cx| {
        let loss = (guard.loss)(cx);
        if !loss.any() {
            return true;
        }
        guard.ask(loss, window, cx, |window, _| window.remove_window());
        false
    });
}

/// Closes `window`, after asking as its close button does.
pub(crate) fn close(window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    let guard = (cx.try_global::<Guards>())
        .and_then(|guards| guards.0.iter().find(|(watched, _)| *watched == handle))
        .map(|(_, guard)| guard.clone());
    let asked = guard.map(|guard| ((guard.loss)(cx), guard));
    match asked.filter(|(loss, _)| loss.any()) {
        Some((loss, guard)) => guard.ask(loss, window, cx, |window, _| window.remove_window()),
        None => window.remove_window(),
    }
}

/// Quits the app, after asking about each window with work to lose in turn.
pub fn quit(cx: &mut App) {
    quit_then(cx, |cx| cx.quit());
}

/// Runs `end`, which quits, after asking as [`quit`] does. The check waits for the action that
/// called it to finish, which still holds its window.
pub fn quit_then(cx: &mut App, end: impl Fn(&mut App) + 'static) {
    cx.defer(|cx| quit_asking(Vec::new(), Rc::new(end), cx));
}

/// Runs `end`, after asking about the next window with work to lose that is not in `done`.
fn quit_asking(mut done: Vec<AnyWindowHandle>, end: Rc<dyn Fn(&mut App)>, cx: &mut App) {
    let open = cx.windows();
    let guards = cx
        .try_global::<Guards>()
        .map(|g| g.0.clone())
        .unwrap_or_default();
    let next = guards
        .into_iter()
        .filter(|(handle, _)| open.contains(handle) && !done.contains(handle))
        .find_map(|(handle, guard)| {
            let loss = (guard.loss)(cx);
            loss.any().then_some((handle, guard, loss))
        });
    let Some((handle, guard, loss)) = next else {
        return end(cx);
    };
    let then = end.clone();
    let asked = handle.update(cx, |_, window, cx| {
        window.activate_window();
        guard.ask(loss, window, cx, move |_, cx| {
            done.push(handle);
            cx.defer(|cx| quit_asking(done, then, cx));
        });
    });
    if asked.is_err() {
        end(cx);
    }
}

/// Asks whether to discard what closing would lose, and runs `then` on Discard. With `save`,
/// which writes the unsaved files, Save is offered first and `then` follows when it succeeds.
/// `text` says that text not sent would be lost.
pub(crate) fn confirm_discard(
    window: &mut Window,
    cx: &mut App,
    save: Option<Save>,
    text: bool,
    then: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let handle = window.window_handle();
    let (title, detail, buttons): (_, _, &[&str]) = match (&save, text) {
        (Some(_), false) => (
            "Save unsaved edits?",
            "Closing loses the changes that were not saved.",
            &["Save", "Discard", "Cancel"],
        ),
        (Some(_), true) => (
            "Save unsaved edits?",
            "Closing loses the changes that were not saved. Text not sent is lost.",
            &["Save", "Discard", "Cancel"],
        ),
        (None, false) => (
            "Discard unsaved edits?",
            "Closing loses the changes that were not saved.",
            &["Discard", "Cancel"],
        ),
        (None, true) => (
            "Discard text not sent?",
            "Text not sent is lost.",
            &["Discard", "Cancel"],
        ),
    };
    let answer = window.prompt(PromptLevel::Warning, title, Some(detail), buttons, cx);
    let chosen = buttons.to_vec();
    cx.spawn(async move |cx| {
        let Ok(index) = answer.await else {
            return;
        };
        let proceed = chosen.get(index).copied();
        handle
            .update(cx, move |_, window, cx| match (proceed, save) {
                (Some("Discard"), _) => then(window, cx),
                (Some("Save"), Some(save)) => {
                    // A refusal is said by `save`, and the window stays.
                    if save(window, cx).is_ok() {
                        then(window, cx);
                    }
                }
                _ => {}
            })
            .ok();
    })
    .detach();
}
