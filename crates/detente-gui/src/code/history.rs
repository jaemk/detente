//! A file's history in the code view (NAVIGA-12): blame beside the text, and the commits that
//! changed the file, each opening what it changed.

use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use detente_core::history::Blamed;
use gpui::component::ActiveTheme;
use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, MouseButton, ParentElement, Styled,
    Window, div, px,
};

use super::CodeView;

/// How wide the blame column is.
pub const BLAME_WIDTH: f32 = 210.;

/// The blame of the shown file, and the text it is of.
pub struct Blame {
    pub path: PathBuf,
    /// A hash of the text blamed.
    text: u64,
    pub lines: Vec<Blamed>,
}

/// A hash of `text`, to tell whether it changed.
fn hashed(text: &str) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// `time` (seconds since the Unix epoch) as a date in the system's time zone.
pub fn date(time: i64) -> String {
    jiff::Timestamp::from_second(time)
        .map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::system()))
        .map(|t| t.date().to_string())
        .unwrap_or_default()
}

impl CodeView {
    /// Shows blame beside the text, or stops showing it (`ToggleBlame`).
    pub fn toggle_blame(&mut self, cx: &mut Context<Self>) {
        self.blaming = !self.blaming;
        match self.blaming {
            true => self.refresh_blame(cx),
            false => self.blame = None,
        }
        cx.notify();
    }

    /// Blames the shown text again, off the UI thread, when blame is shown and the text or
    /// file changed since it was last blamed.
    pub(super) fn refresh_blame(&mut self, cx: &mut Context<Self>) {
        if !self.blaming || self.blame_running || self.scratch {
            return;
        }
        let path = self.shown.borrow().clone();
        let text = self.editor.read(cx).text().to_string();
        let hash = hashed(&text);
        if (self.blame.as_ref()).is_some_and(|b| b.path == path && b.text == hash) {
            return;
        }
        self.blame_running = true;
        let (repo, rev) = (self.repo.clone(), self.rev.clone());
        let asked = path.clone();
        let blaming = cx.background_spawn(async move {
            let text = rev.is_none().then_some(text);
            repo.blame(rev.as_deref(), &asked, text.as_deref())
        });
        cx.spawn(async move |this, cx| {
            let blamed = blaming.await;
            let _ = this.update(cx, |this, cx| {
                this.blame_running = false;
                match blamed {
                    Ok(lines) if this.blaming => {
                        this.blame = Some(Blame {
                            path,
                            text: hash,
                            lines,
                        });
                    }
                    Ok(_) => {}
                    Err(error) => {
                        this.blaming = false;
                        this.blame = None;
                        this.status = format!("no blame: {}", error.message);
                    }
                }
                // The text may have changed while it ran.
                this.refresh_blame(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The blame of 0-based `line` of the shown file, when it is shown and current.
    pub fn blame_of(&self, line: usize) -> Option<&Blamed> {
        let blame = self.blame.as_ref()?;
        (blame.path == *self.shown.borrow())
            .then(|| blame.lines.get(line))
            .flatten()
    }

    /// The blame column, beside the editor's rows: the date and author of each line's commit,
    /// at the first line of each run of lines from one commit. Clicking one shows what that
    /// commit changed in the file.
    pub(super) fn blame_column(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let blame = self.blame.as_ref()?;
        if blame.path != *self.shown.borrow() {
            return None;
        }
        let labels: Vec<Option<String>> = (blame.lines.iter().enumerate())
            .map(|(i, line)| {
                let first = i == 0 || blame.lines[i - 1].hash != line.hash;
                first.then(|| match line.committed() {
                    true => format!("{} {}", date(line.time), line.author),
                    false => "not committed".to_owned(),
                })
            })
            .collect();
        let editor = self.editor.clone();
        let (font, size, muted, border) = (
            cx.theme().mono_font_family.clone(),
            cx.theme().mono_font_size * 0.85,
            cx.theme().muted_foreground,
            cx.theme().border,
        );
        let canvas = gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let state = editor.read(cx);
                let (Some(height), Some(rows)) = (state.line_height(), state.visible_row_range())
                else {
                    return;
                };
                let rows: Vec<_> = rows
                    .filter_map(|row| Some((row, state.row_bounds(row)?)))
                    .collect();
                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                    for (row, at) in rows {
                        let Some(Some(label)) = labels.get(row) else {
                            continue;
                        };
                        let label: gpui::SharedString = label.clone().into();
                        let run = gpui::TextRun {
                            len: label.len(),
                            font: gpui::font(font.clone()),
                            color: muted,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let line = window.text_system().shape_line(label, size, &[run], None);
                        let origin = gpui::point(bounds.left() + px(6.), at.origin.y);
                        let _ = line.paint(origin, height, gpui::TextAlign::Left, None, window, cx);
                    }
                });
            },
        )
        .size_full();
        Some(
            div()
                .id("blame")
                .debug_selector(|| "blame".into())
                .w(px(BLAME_WIDTH))
                .flex_none()
                .h_full()
                .overflow_hidden()
                .border_r_1()
                .border_color(border)
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                        if let Some(line) = this.row_at(event.position.y, cx) {
                            this.show_commit_of(line, window, cx);
                        }
                    }),
                )
                .child(canvas),
        )
    }

    /// The editor's row at window position `y`, among those shown.
    fn row_at(&self, y: gpui::Pixels, cx: &App) -> Option<usize> {
        let state = self.editor.read(cx);
        let height = state.line_height()?;
        state.visible_row_range()?.find(|row| {
            state
                .row_bounds(*row)
                .is_some_and(|at| y >= at.origin.y && y < at.origin.y + height)
        })
    }

    /// Shows what the commit 0-based `line` last changed in changed in the file (`ShowCommit`).
    pub fn show_commit_of(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(blamed) = self.blame_of(line) else {
            return;
        };
        if !blamed.committed() {
            self.status = "the line is not committed yet".into();
            cx.notify();
            return;
        }
        let action = crate::ShowCommit {
            rev: blamed.hash.clone(),
            path: blamed.path.clone(),
        };
        window.dispatch_action(Box::new(action), cx);
    }
}
