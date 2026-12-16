//! Asking before a window or the app closes over unsaved edits (NAVIGA-9).

use std::rc::Rc;

use gpui::{AnyWindowHandle, App, Global, PromptLevel, Window};

/// The windows that can hold unsaved edits, with the check that says whether one does.
type Check = Rc<dyn Fn(&App) -> bool>;

#[derive(Default)]
struct Guards(Vec<(AnyWindowHandle, Check)>);

impl Global for Guards {}

/// Asks before `window` closes while `unsaved` says it holds edits that would be lost, and
/// before the app quits (`quit`).
pub fn watch(window: &mut Window, cx: &mut App, unsaved: impl Fn(&App) -> bool + 'static) {
    let unsaved: Check = Rc::new(unsaved);
    let handle = window.window_handle();
    cx.default_global::<Guards>()
        .0
        .push((handle, unsaved.clone()));
    window.on_window_should_close(cx, move |window, cx| {
        if !unsaved(cx) {
            return true;
        }
        confirm_discard(window, cx, |window, _| window.remove_window());
        false
    });
}

/// Quits the app, after asking about each window with unsaved edits in turn. The check waits
/// for the action that called it to finish, which still holds its window.
pub fn quit(cx: &mut App) {
    cx.defer(|cx| quit_asking(Vec::new(), cx));
}

/// Quits, after asking about the next window with unsaved edits that is not in `discarded`.
fn quit_asking(mut discarded: Vec<AnyWindowHandle>, cx: &mut App) {
    let open = cx.windows();
    let guards = cx
        .try_global::<Guards>()
        .map(|g| g.0.clone())
        .unwrap_or_default();
    let unsaved = guards
        .into_iter()
        .filter(|(handle, _)| open.contains(handle) && !discarded.contains(handle))
        .find(|(_, check)| check(cx));
    let Some((handle, _)) = unsaved else {
        cx.quit();
        return;
    };
    let asked = handle.update(cx, |_, window, cx| {
        window.activate_window();
        confirm_discard(window, cx, move |_, cx| {
            discarded.push(handle);
            cx.defer(|cx| quit_asking(discarded, cx));
        });
    });
    if asked.is_err() {
        cx.quit();
    }
}

/// Asks whether to discard unsaved edits, and runs `then` on Discard.
pub(crate) fn confirm_discard(
    window: &mut Window,
    cx: &mut App,
    then: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let handle = window.window_handle();
    let answer = window.prompt(
        PromptLevel::Warning,
        "Discard unsaved edits?",
        Some("Closing loses the changes that were not saved."),
        &["Discard", "Cancel"],
        cx,
    );
    cx.spawn(async move |cx| {
        if matches!(answer.await, Ok(0)) {
            handle
                .update(cx, move |_, window, cx| then(window, cx))
                .ok();
        }
    })
    .detach();
}
