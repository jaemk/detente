//! A file with unsaved edits that is no longer on disk the text they were made to (NAVIGA-9): the
//! bar that says so, and what its buttons do.

use detente_core::command::Unsaved;
use detente_core::merge::Merge;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, Sizable, h_flex};
use gpui::{AnyElement, App, Context, EventEmitter, PromptLevel, Window, div, prelude::*};

use super::{CodeView, keep_crlf};

/// Asks the window to show how the unsaved edits differ from the file on disk.
pub(crate) struct CompareWithDisk;

impl EventEmitter<CompareWithDisk> for CodeView {}

/// The text on disk that unsaved edits were not made to.
pub(super) struct Stale {
    pub(super) text: String,
    /// Whether merging found that it and the edits change the same lines.
    overlaps: bool,
}

impl Stale {
    pub(super) fn new(text: String) -> Self {
        Self {
            text,
            overlaps: false,
        }
    }

    /// The edits are others now, so that merging may do.
    pub(super) fn edited(&mut self) {
        self.overlaps = false;
    }
}

impl CodeView {
    /// How the shown text stands to the file, for an agent.
    pub(crate) fn edits(&self, cx: &App) -> Unsaved {
        let unsaved = self.modified(cx);
        Unsaved {
            unsaved,
            changed_on_disk: self.gone || unsaved && self.differs_on_disk(&self.location.path),
        }
    }

    /// Whether the file at `path`, which has unsaved edits, is not on disk the text they were
    /// made to.
    pub(crate) fn differs_on_disk(&self, path: &std::path::Path) -> bool {
        let read = (self.unsaved.get(path)).map_or(&self.saved, |(read, _)| read);
        self.repo.read(None, path).ok().as_ref() != Some(read)
    }

    /// The shown text, as saving would write it.
    pub(crate) fn text_to_save(&self, cx: &App) -> String {
        keep_crlf(&self.saved, self.editor.read(cx).text().to_string())
    }

    /// The shown file's text on disk, or none, saying why it cannot be read.
    fn read_disk(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let read = self.repo.read(None, &self.location.path);
        cx.notify();
        read.map_err(|error| self.status = error.to_string()).ok()
    }

    /// Puts what changed on disk into the edited text, as one edit, which stays unsaved. Where
    /// both changed the same lines nothing is done, and the bar says so.
    pub fn merge_with_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(disk) = self.read_disk(cx) else {
            return;
        };
        match Merge::lines(&self.saved, &self.text_to_save(cx), &disk).text() {
            Some(merged) => {
                self.reload_as(disk, merged, window, cx);
                self.status = match self.modified(cx) {
                    true => "merged with the file on disk; not saved yet".into(),
                    false => "the file on disk has your edits".into(),
                };
            }
            None => {
                self.stale = Some(Stale {
                    text: disk,
                    overlaps: true,
                });
            }
        }
    }

    /// Asks whether to drop the edits for the file on disk, and does.
    fn ask_reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = format!("Drop your edits of {}?", self.location.path.display());
        let detail = "The file on disk is shown in their place. Undo brings them back.";
        let answers = ["Reload", "Cancel"];
        let answer = window.prompt(PromptLevel::Info, &title, Some(detail), &answers, cx);
        let asked = self.location.path.clone();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                // Another file may be shown by now.
                if this.location.path == asked
                    && let Some(disk) = this.read_disk(cx)
                {
                    this.reload_text(disk, window, cx);
                    this.status = "reloaded from disk".into();
                }
            });
        })
        .detach();
    }

    /// The bar shown while the file has unsaved edits (`modified`) and is another text on disk.
    pub(super) fn disk_bar(&self, modified: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let stale = (self.stale.as_ref()).filter(|_| modified && !self.gone)?;
        let button = |id: &'static str, label: &'static str, tip: &'static str| {
            Button::new(id)
                .ghost()
                .xsmall()
                .label(label)
                .tooltip(tip)
                .debug_selector(move || id.into())
        };
        let said = match stale.overlaps {
            true => "Your edits and the change on disk are of the same lines, so not merged.",
            false => "This file changed on disk, and you have unsaved edits.",
        };
        Some(
            h_flex()
                .debug_selector(|| "changed-on-disk".into())
                .flex_none()
                .flex_wrap()
                .gap_x_2()
                .px_3()
                .py_1()
                .text_sm()
                .bg(crate::chrome::tint(cx.theme().warning, 0.15))
                .child(div().min_w_0().child(said))
                .child(
                    h_flex()
                        .flex_none()
                        .gap_1()
                        .when(!stale.overlaps, |row| {
                            let tip = "Put what changed on disk into your text";
                            row.child(button("disk-merge", "Merge", tip).on_click(
                                cx.listener(|this, _, window, cx| this.merge_with_disk(window, cx)),
                            ))
                        })
                        .child(
                            button("disk-compare", "Compare", "Show how they differ")
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(CompareWithDisk))),
                        )
                        .child(button("disk-reload", "Reload", "Drop your edits").on_click(
                            cx.listener(|this, _, window, cx| this.ask_reload(window, cx)),
                        ))
                        .child(
                            button("disk-keep", "Keep Mine", "Save over the file on disk")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.save_over(window, cx);
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element(),
        )
    }
}
