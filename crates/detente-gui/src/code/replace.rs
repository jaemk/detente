//! Replace everywhere (NAVIGA-13): the search everywhere's picker with a second box, listing the
//! lines that would change. What it would do is then shown as a proposed patch is (AGENT-7).

use detente_core::replace::Matching;
use detente_core::within::Within;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::checkbox::Checkbox;
use gpui::component::input::{Input, InputState};
use gpui::component::{ActiveTheme, Sizable, h_flex};
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, Focusable, InteractiveElement, IntoElement,
    ParentElement, Styled, Window, div,
};

use super::CodeView;
use crate::proposals::Patched;
use crate::workspace::Workspace;

/// Asks the window to show what replacing `query` with `with` in the work tree changes.
pub struct Replace {
    pub query: String,
    pub with: String,
    pub matching: Matching,
    /// The files to replace it in, and how they were named.
    pub within: (Within, String),
}

impl EventEmitter<Replace> for CodeView {}

/// The box what replaces the text is typed in.
pub(super) fn replace_box(window: &mut Window, cx: &mut Context<CodeView>) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).placeholder("Replace with"))
}

/// How many lines a replacement was found to change, `limit` being as many as are listed.
pub(super) fn summary(lines: usize, files: usize, limit: usize) -> String {
    let more = if lines >= limit { "+" } else { "" };
    let s = |n: usize| if n == 1 { "" } else { "s" };
    format!(
        "Replace everywhere: {lines}{more} line{} in {files} file{}",
        s(lines),
        s(files)
    )
}

impl CodeView {
    /// Opens the picker to replace text in the work tree's files (`ReplaceEverywhere`): with
    /// text selected, at the box of what replaces it.
    pub fn replace_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only().is_some() {
            self.status = "replacing is for the work tree".into();
            cx.notify();
            return;
        }
        let selected = self.selected_line(cx).is_some();
        self.find_start(window, cx);
        self.replacing = true;
        self.choices_title = "Replace everywhere".into();
        self.find_box.update(cx, |input, cx| {
            input.set_placeholder("Find text", window, cx);
        });
        // Typing there replaces what was typed last.
        self.replace_box.update(cx, |input, cx| {
            input.select_all(window, cx);
            if selected {
                input.focus(window, cx);
            }
        });
        self.find_run(window, cx);
    }

    /// Whether the picker is replacing text.
    pub fn is_replacing(&self) -> bool {
        self.finding && self.replacing
    }

    /// Whether enter shows the changes rather than going to the line chosen: anywhere in the
    /// picker but in the first box and the list.
    pub(super) fn enter_previews(&self, window: &Window, cx: &App) -> bool {
        let listing = self.find_box.focus_handle(cx).is_focused(window);
        self.is_replacing() && !listing && !self.picker.is_focused(window)
    }

    /// Asks the window for the changes, closing the picker.
    pub fn preview_replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.find_box.read(cx).value().trim().to_owned();
        if !self.is_replacing() || query.is_empty() {
            return;
        }
        let with = self.replace_box.read(cx).value().to_string();
        let matching = self.matching;
        let named = self.within_box.read(cx).value().trim().to_owned();
        let within = (self.within(cx), named);
        self.cancel_pick(window, cx);
        cx.emit(Replace {
            query,
            with,
            matching,
            within,
        });
        cx.notify();
    }

    /// The box of what replaces the text, which occurrences count, and the button showing the
    /// changes.
    pub(super) fn replace_row(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let Matching { case, word } = self.matching;
        h_flex()
            .gap_3()
            .px_2()
            .pb_1()
            .child(div().flex_1().child(Input::new(&self.replace_box).small()))
            .child(self.within_part(cx.theme().muted_foreground))
            .child(
                div()
                    .debug_selector(|| "replace-case".into())
                    .text_xs()
                    .child(
                        Checkbox::new("replace-case")
                            .label("Match case")
                            .checked(case)
                            .on_click(cx.listener(|this, on: &bool, window, cx| {
                                this.matching.case = *on;
                                this.find_run(window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .debug_selector(|| "replace-word".into())
                    .text_xs()
                    .child(
                        Checkbox::new("replace-word")
                            .label("Whole word")
                            .checked(word)
                            .on_click(cx.listener(|this, on: &bool, window, cx| {
                                this.matching.word = *on;
                                this.find_run(window, cx);
                            })),
                    ),
            )
            .child(
                Button::new("replace-preview")
                    .primary()
                    .xsmall()
                    .label("Preview")
                    .tooltip("Show the changes, to choose the files to make them in")
                    .debug_selector(|| "replace-preview".into())
                    .on_click(cx.listener(|this, _, window, cx| this.preview_replace(window, cx))),
            )
    }
}

/// `text` in quotes, cut when long.
fn quoted(text: &str) -> String {
    const MOST: usize = 40;
    match text.char_indices().nth(MOST) {
        Some((end, _)) => format!("\"{}...\"", &text[..end]),
        None => format!("\"{text}\""),
    }
}

impl Workspace {
    /// Reads what `asked` changes in `code`'s work tree off the UI thread, and shows it as a
    /// patch to accept.
    pub(crate) fn preview_replace(
        &mut self,
        code: &Entity<CodeView>,
        asked: &Replace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let repo = code.read(cx).repo().clone();
        let Replace {
            query,
            with,
            matching,
            within: (within, named),
        } = asked;
        let mut title = format!("{} with {}", quoted(query), quoted(with));
        if !within.is_everything() {
            title.push_str(&format!(" in {named}"));
        }
        let (query, with, matching) = (query.clone(), with.clone(), *matching);
        let within = within.clone();
        let reading = crate::busy::read("Reading the changes...", cx, async move {
            let made =
                (repo.replacement(&query, &with, matching, &within)).map_err(|e| e.message)?;
            let patched = match made.patch.is_empty() {
                true => None,
                false => Some(Patched::read(&repo, &made.patch)?.replacing(made.places)),
            };
            Ok((repo, made, patched))
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let shown = read.and_then(|(repo, made, patched)| {
                    let left = left_out(&made.skipped);
                    let Some(patched) = patched else {
                        return Err(match left {
                            Some(left) => format!("nothing to replace; {left}"),
                            None => "nothing to replace".into(),
                        });
                    };
                    if let Some(path) = this.unsaved_among(repo.root(), &patched.paths, cx) {
                        return Err(crate::files::unsaved(&path));
                    }
                    this.propose(repo, made.patch, Some(title), patched, window, cx)?;
                    Ok(left)
                });
                match shown {
                    Ok(None) => {}
                    Ok(Some(said)) | Err(said) => this.tell(said, cx),
                }
            });
        })
        .detach();
    }
}

/// Which files a replacement leaves alone, and why.
fn left_out(skipped: &[std::path::PathBuf]) -> Option<String> {
    let first = skipped.first()?.display();
    let files = match skipped.len() {
        1 => first.to_string(),
        n => format!("{first} and {} more", n - 1),
    };
    Some(format!(
        "left out {files}: not UTF-8, or git stores it converted"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_replaced_is_said_briefly() {
        assert_eq!(summary(1, 1, 100), "Replace everywhere: 1 line in 1 file");
        assert_eq!(
            summary(100, 7, 100),
            "Replace everywhere: 100+ lines in 7 files"
        );
        assert_eq!(quoted("a"), "\"a\"");
        assert_eq!(
            quoted(&"é".repeat(41)),
            format!("\"{}...\"", "é".repeat(40))
        );
        assert_eq!(left_out(&[]), None);
        assert_eq!(
            left_out(&["a".into(), "b".into(), "c".into()]).unwrap(),
            "left out a and 2 more: not UTF-8, or git stores it converted"
        );
    }
}
