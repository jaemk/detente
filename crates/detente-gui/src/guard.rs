//! Asking before a window or the app closes over unsaved edits (NAVIGA-9).

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{AnyWindowHandle, App, Global, PromptLevel, Window};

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
    /// Findings the user accepted or noted that neither the agent nor a review was sent.
    pub findings: bool,
}

impl Loss {
    pub fn any(&self) -> bool {
        !self.files.is_empty() || !self.conflicts.is_empty() || self.text || self.findings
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
    let asked = guard.map(|guard| {
        (guard.leave)(window, cx);
        ((guard.loss)(cx), guard)
    });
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
            let _ = handle.update(cx, |_, window, cx| (guard.leave)(window, cx));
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
/// succeeds.
pub(crate) fn confirm_discard(
    window: &mut Window,
    cx: &mut App,
    save: Option<Save>,
    loss: Loss,
    then: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let handle = window.window_handle();
    let discard: &[&str] = &["Discard", "Cancel"];
    let (title, buttons): (_, &[&str]) = match (&save, loss.text, loss.conflicts.is_empty()) {
        (Some(_), ..) => ("Save unsaved edits?", &["Save", "Discard", "Cancel"]),
        (None, true, _) => ("Discard text not sent?", discard),
        (None, false, false) => ("Discard the settled conflicts?", discard),
        (None, false, true) => ("Discard the findings you chose?", discard),
    };
    let files = format!("{} unsaved edits, which closing loses.", have(&loss.files));
    let conflicts = not_written(&loss.conflicts);
    let lost = [
        (!loss.files.is_empty(), files.as_str()),
        (!loss.conflicts.is_empty(), conflicts.as_str()),
        (loss.text, "Text not sent is lost."),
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
