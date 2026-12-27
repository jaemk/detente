//! A title, a description, or a comment edited in boxes while the one on GitHub may change
//! (REVIEW-5).

use detente_core::github::{Texts, join, same_text};
use gpui::component::input::{InputState, TextareaState};
use gpui::{App, Entity, Window};

/// Why an edit is not sent, while its box has the marks [`take_in`] put there.
pub(crate) const MARKED: &str =
    "both versions are in the box, between marks: leave what it is to say, then save";

/// Whether `written`, an edit of `from`, says anything new, with GitHub having `now`.
pub(crate) fn changed(written: &str, from: &str, now: &str) -> bool {
    !same_text(written, from) && !same_text(written, now)
}

/// Puts what `now`, the texts GitHub has, changed of `from` in the boxes editing `from`, beside
/// what is written there. Returns what to say of that, `what` being the text's name.
pub(crate) fn take_in(
    title: Option<&Entity<InputState>>,
    body: &Entity<TextareaState>,
    (from, now): (&Texts, &Texts),
    what: &str,
    window: &mut Window,
    cx: &mut App,
) -> String {
    let mut said = Vec::new();
    if let Some(title) = title.filter(|_| !same_text(&now.title, &from.title)) {
        let written = title.read(cx).value();
        if same_text(&written, &from.title) {
            title.update(cx, |state, cx| {
                state.set_value(now.title.clone(), window, cx)
            });
        } else if !same_text(&written, &now.title) {
            said.push(format!(
                "the title was changed to \"{}\" on GitHub meanwhile: save again to replace that",
                now.title
            ));
        }
    }
    if !same_text(&now.body, &from.body) {
        let written = body.read(cx).value();
        let (text, overlaps) = join(&from.body, &written, &now.body);
        if changed(&written, &from.body, &now.body) {
            let how = match overlaps {
                true => {
                    "in the same place as here: both versions are in the box, between marks. \
                     Leave what it is to say"
                }
                false => "too: both changes are in the box. Look at them",
            };
            said.push(format!(
                "the {what} was changed on GitHub meanwhile, {how}, then save again"
            ));
        }
        body.update(cx, |state, cx| state.set_value(text, window, cx));
    }
    match said.is_empty() {
        true => format!("the {what} was changed on GitHub meanwhile: save again"),
        false => said.join(". "),
    }
}
