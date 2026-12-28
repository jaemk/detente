//! Asking before a window or the app closes over unsaved edits (NAVIGA-9).

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{AnyWindowHandle, App, Global, PromptLevel, SharedString, Window};

use crate::busy::Left;

/// What closing would lose.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Loss {
    /// The files with unsaved edits, which Save writes.
    pub files: Vec<PathBuf>,
    /// The files with conflicts settled and not written, and how many each has: nothing saves
    /// them.
    pub conflicts: Vec<(PathBuf, usize)>,
    /// Text written and not sent, or a result being edited, which nothing saves.
    pub text: bool,
    /// A list of commits to rebase that was edited and not rebased.
    pub commits: bool,
    /// Findings the user accepted or noted that neither the agent nor a review was sent.
    pub findings: bool,
}

impl Loss {
    pub fn any(&self) -> bool {
        !self.files.is_empty()
            || !self.conflicts.is_empty()
            || self.text
            || self.commits
            || self.findings
    }
}

/// `conflicts` as what is not written: `3 settled conflicts in a.rs are not written`.
fn not_written(conflicts: &[(PathBuf, usize)]) -> String {
    let Some(((file, n), rest)) = conflicts.split_first() else {
        return String::new();
    };
    let total: usize = conflicts.iter().map(|(_, n)| n).sum();
    let first = match n {
        1 => format!("1 settled conflict in {}", file.display()),
        n => format!("{n} settled conflicts in {}", file.display()),
    };
    let said = match rest {
        [] => first,
        [(other, m)] => format!("{first} and {m} in {}", other.display()),
        more => format!("{first} and {} more files", more.len()),
    };
    let verb = if total == 1 { "is" } else { "are" };
    format!("{said} {verb} not written.")
}

/// Writes the unsaved files. An error says why one was not written.
pub(crate) type Save = Box<dyn FnOnce(&mut Window, &mut App) -> Result<(), String>>;

/// A window's [`Save`], which each close asked about may run.
type SaveWindow = Rc<dyn Fn(&mut Window, &mut App) -> Result<(), String>>;

/// Writes what needs no asking, before a window closes.
type Leave = Rc<dyn Fn(&mut Window, &mut App)>;

/// A window that can hold work a close would lose: what that is, and how to save its files.
#[derive(Clone)]
struct Guard {
    leave: Leave,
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
        let save = (!loss.files.is_empty())
            .then(|| Box::new(move |window: &mut Window, cx: &mut App| save(window, cx)) as Save);
        confirm_discard(window, cx, save, loss, then);
    }
}

#[derive(Default)]
struct Guards(Vec<(AnyWindowHandle, Guard)>);

impl Global for Guards {}

/// Asks before `window` closes while `loss` says it holds work that would be lost, and before
/// the app quits (`quit`), once `leave` wrote what needs no asking. `save` writes its unsaved
/// files.
pub(crate) fn watch(
    window: &mut Window,
    cx: &mut App,
    leave: impl Fn(&mut Window, &mut App) + 'static,
    loss: impl Fn(&App) -> Loss + 'static,
    save: impl Fn(&mut Window, &mut App) -> Result<(), String> + 'static,
) {
    let guard = Guard {
        leave: Rc::new(leave),
        loss: Rc::new(loss),
        save: Rc::new(save),
    };
    let handle = window.window_handle();
    cx.default_global::<Guards>()
        .0
        .push((handle, guard.clone()));
    window.on_window_should_close(cx, move |window, cx| {
        (guard.leave)(window, cx);
        if finishing(cx).is_some() || (guard.loss)(cx).any() {
            close(window, cx);
            return false;
        }
        leave_last(cx);
        true
    });
}

/// Says that nothing in the boxes is to be kept, when the app ends with the window that closes.
fn leave_last(cx: &mut App) {
    if cx.windows().len() <= 1 {
        crate::unsent::settled(cx);
    }
}

/// What is under way that the app is to finish before it ends, when one window is left, which it
/// ends with.
fn finishing(cx: &App) -> Option<(SharedString, Left)> {
    crate::busy::unfinished(cx).filter(|_| cx.windows().len() <= 1)
}

/// Says what is `left` when the app ends while it is `doing` something, and once that came to what
/// was asked for, or at once, runs `then` with whether that is now. When it came to something
/// else, the window that shows is where that is said.
fn ask_to_finish(
    (doing, left): (SharedString, Left),
    window: &mut Window,
    cx: &mut App,
    then: impl FnOnce(bool, &mut App) + 'static,
) {
    let (title, why) = match left {
        Left::Stashed => (
            "Quit before your changes are put back?",
            "Your changes are in the stash until that is done, and stay there if detente quits now.",
        ),
        Left::Unsent => (
            "Quit before GitHub has it?",
            "GitHub may not get all of it if detente quits now.",
        ),
    };
    let detail = format!("{doing} {why}");
    let answers = ["Quit When Done", "Quit Now", "Cancel"];
    // It may end before the answer.
    let before = crate::busy::fell_short(cx);
    let answer = window.prompt(PromptLevel::Warning, title, Some(&detail), &answers, cx);
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(0) => crate::busy::once_finished(before, cx, |went, cx| {
                if went {
                    then(false, cx)
                }
            }),
            Ok(1) => then(true, cx),
            _ => {}
        });
    })
    .detach();
}

/// Closes `window`, after asking as its close button does.
pub(crate) fn close(window: &mut Window, cx: &mut App) {
    close_asking(false, window, cx)
}

/// [`close`], and `now` when what is under way is not to be waited for.
fn close_asking(now: bool, window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    // Before what it would lose, which may be more by the time that is done.
    if let Some(doing) = finishing(cx).filter(|_| !now) {
        return ask_to_finish(doing, window, cx, move |now, cx| {
            let _ = handle.update(cx, |_, window, cx| close_asking(now, window, cx));
        });
    }
    let guard = (cx.try_global::<Guards>())
        .and_then(|guards| guards.0.iter().find(|(watched, _)| *watched == handle))
        .map(|(_, guard)| guard.clone());
    let asked = guard.map(|guard| {
        (guard.leave)(window, cx);
        ((guard.loss)(cx), guard)
    });
    let end = |window: &mut Window, cx: &mut App| {
        leave_last(cx);
        window.remove_window()
    };
    match asked.filter(|(loss, _)| loss.any()) {
        Some((loss, guard)) => guard.ask(loss, window, cx, end),
        None => end(window, cx),
    }
}

/// Quits the app, after asking about each window with work to lose in turn.
pub fn quit(cx: &mut App) {
    quit_then(cx, |cx| cx.quit());
}

/// Runs `end`, which quits, after asking as [`quit`] does. The check waits for the action that
/// called it to finish, which still holds its window.
pub fn quit_then(cx: &mut App, end: impl Fn(&mut App) + 'static) {
    cx.defer(|cx| quit_asking(false, Rc::new(end), cx));
}

/// Runs `end` once what is under way is finished, unless that is not to be waited for as it is to
/// be `now`, after asking about each window with work to lose.
fn quit_asking(now: bool, end: Rc<dyn Fn(&mut App)>, cx: &mut App) {
    // Before what would be lost, which may be more by the time that is done.
    let Some(doing) = crate::busy::unfinished(cx).filter(|_| !now) else {
        return ask_each(Vec::new(), end, cx);
    };
    let then = move |now: bool, cx: &mut App| quit_asking(now, end, cx);
    match cx.active_window().or_else(|| cx.windows().first().copied()) {
        Some(window) => {
            let _ = window.update(cx, |_, window, cx| ask_to_finish(doing, window, cx, then));
        }
        None => crate::busy::once_finished(crate::busy::fell_short(cx), cx, |went, cx| {
            if went {
                then(false, cx)
            }
        }),
    }
}

/// Runs `end`, after asking about the next window with work to lose that is not in `done`.
fn ask_each(mut done: Vec<AnyWindowHandle>, end: Rc<dyn Fn(&mut App)>, cx: &mut App) {
    let open = cx.windows();
    let guards = cx
        .try_global::<Guards>()
        .map(|g| g.0.clone())
        .unwrap_or_default();
    let next = guards
        .into_iter()
        .filter(|(handle, _)| open.contains(handle) && !done.contains(handle))
        .find_map(|(handle, guard)| {
            let _ = handle.update(cx, |_, window, cx| (guard.leave)(window, cx));
            let loss = (guard.loss)(cx);
            loss.any().then_some((handle, guard, loss))
        });
    let finish = |end: Rc<dyn Fn(&mut App)>, cx: &mut App| {
        crate::unsent::settled(cx);
        end(cx)
    };
    let Some((handle, guard, loss)) = next else {
        return finish(end, cx);
    };
    let then = end.clone();
    let asked = handle.update(cx, |_, window, cx| {
        window.activate_window();
        guard.ask(loss, window, cx, move |_, cx| {
            done.push(handle);
            cx.defer(|cx| ask_each(done, then, cx));
        });
    });
    if asked.is_err() {
        finish(end, cx);
    }
}

/// `files` as what has something: `a.rs and b.rs have`.
fn have(files: &[PathBuf]) -> String {
    match files {
        [file] => format!("{} has", file.display()),
        [file, other] => format!("{} and {} have", file.display(), other.display()),
        [file, rest @ ..] => format!("{} and {} more files have", file.display(), rest.len()),
        [] => String::new(),
    }
}

/// Asks whether to save `files` of the work tree at `root`, which have unsaved edits that `act`
/// (`Commit`) would not take, and runs `then` with whether they were, unless told to go back.
/// One that can not be saved is an error to it.
pub(crate) fn ask_to_save(
    act: &str,
    (root, files): (PathBuf, Vec<PathBuf>),
    also: &str,
    window: &mut Window,
    cx: &mut App,
    then: impl FnOnce(Result<bool, String>, &mut Window, &mut App) + 'static,
) {
    let handle = window.window_handle();
    let what = act.to_lowercase();
    let title = format!("Save unsaved edits before the {what}?");
    let have = have(&files);
    let detail = format!("{have} unsaved edits, which the {what} would not have.{also}");
    let answers = [
        &format!("Save and {act}"),
        &format!("{act} Without Them"),
        "Back",
    ];
    let answer = window.prompt(PromptLevel::Warning, &title, Some(&detail), &answers, cx);
    cx.spawn(async move |cx| {
        let save = match answer.await {
            Ok(0) => true,
            Ok(1) => false,
            _ => return,
        };
        let _ = handle.update(cx, |_, window, cx| {
            let saved = match save {
                true => crate::code::save_work_tree(&root, Some(&files), window, cx),
                false => Ok(()),
            };
            then(saved.map(|()| save), window, cx)
        });
    })
    .detach();
}

/// Asks whether to discard `loss`, which closing would lose, and runs `then` on Discard. With
/// `save`, which writes the unsaved files, Save is offered first and `then` follows when it
/// succeeds. The first answer is enter's, which loses nothing.
pub(crate) fn confirm_discard(
    window: &mut Window,
    cx: &mut App,
    save: Option<Save>,
    loss: Loss,
    then: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let handle = window.window_handle();
    let discard: &[&str] = &["Cancel", "Discard"];
    let (title, buttons): (_, &[&str]) = match (&save, loss.text, loss.conflicts.is_empty()) {
        (Some(_), ..) => ("Save unsaved edits?", &["Save", "Discard", "Cancel"]),
        (None, true, _) => ("Discard text not sent?", discard),
        (None, false, false) => ("Discard the settled conflicts?", discard),
        (None, false, true) if loss.commits => ("Discard the edited list of commits?", discard),
        (None, false, true) => ("Discard the findings you chose?", discard),
    };
    let files = format!("{} unsaved edits, which closing loses.", have(&loss.files));
    let conflicts = not_written(&loss.conflicts);
    let lost = [
        (!loss.files.is_empty(), files.as_str()),
        (!loss.conflicts.is_empty(), conflicts.as_str()),
        (loss.text, "Text not sent is lost."),
        (
            loss.commits,
            "The commits listed were edited and not rebased.",
        ),
        (
            loss.findings,
            "Findings you accepted or noted were not sent to the agent or a review, and are lost.",
        ),
    ];
    let said = lost.into_iter().filter_map(|(is, said)| is.then_some(said));
    let detail = said.collect::<Vec<_>>().join(" ");
    let answer = window.prompt(PromptLevel::Warning, title, Some(&detail), buttons, cx);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settled_conflicts_not_written_are_counted_by_file() {
        let of = |files: &[(&str, usize)]| {
            let files: Vec<_> = files.iter().map(|(f, n)| (PathBuf::from(f), *n)).collect();
            not_written(&files)
        };
        assert_eq!(of(&[]), "");
        assert_eq!(
            of(&[("price.rs", 1)]),
            "1 settled conflict in price.rs is not written."
        );
        assert_eq!(
            of(&[("price.rs", 3)]),
            "3 settled conflicts in price.rs are not written."
        );
        assert_eq!(
            of(&[("price.rs", 3), ("tax.rs", 1)]),
            "3 settled conflicts in price.rs and 1 in tax.rs are not written."
        );
        assert_eq!(
            of(&[("a", 1), ("b", 1), ("c", 1)]),
            "1 settled conflict in a and 2 more files are not written."
        );
    }
}
