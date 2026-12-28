//! A file's history in the code view (NAVIGA-12): blame beside the text, and the commits that
//! changed the file, each opening what it changed.

use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;

use detente_core::history::Blamed;
use gpui::component::ActiveTheme;
use gpui::component::tooltip::Tooltip;
use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use super::CodeView;

/// How wide the blame column is.
pub const BLAME_WIDTH: f32 = 230.;

/// How wide the bar is that says how recent a line's commit is.
const BAR: f32 = 3.;

/// The blame of the shown file, and the text it is of.
pub struct Blame {
    pub path: PathBuf,
    /// A hash of the text blamed.
    text: u64,
    pub lines: Vec<Blamed>,
    marks: Rc<Vec<Mark>>,
}

/// A hash of `text`, to tell whether it changed.
fn hashed(text: &str) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// What the blame column draws beside a line besides what its commit says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    /// The first of the lines in a row that are from its commit.
    pub start: usize,
    /// How recent the commit is among those of the file, from 0 for the oldest to 1; `None` for a
    /// line not committed.
    pub recent: Option<f32>,
}

/// The marks of `lines`.
pub fn marks(lines: &[Blamed]) -> Vec<Mark> {
    let mut times: Vec<i64> = (lines.iter().filter(|l| l.committed()))
        .map(|line| line.time)
        .collect();
    times.sort_unstable();
    times.dedup();
    let newest = times.len().saturating_sub(1).max(1) as f32;
    let mut start = 0;
    let mark = |(i, line): (usize, &Blamed)| {
        if i > 0 && lines[i - 1].hash != line.hash {
            start = i;
        }
        let rank = times.binary_search(&line.time).ok();
        let recent = rank
            .filter(|_| line.committed())
            .map(|rank| match times.len() {
                1 => 1.,
                _ => rank as f32 / newest,
            });
        Mark { start, recent }
    };
    lines.iter().enumerate().map(mark).collect()
}

/// What of a line's commit the column says beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Says {
    /// When it was made, and by whom.
    Who,
    /// The first line of its message.
    What,
}

/// What the column says beside `row`: who made the commit at the first of its lines in a row, or
/// the first in view, `top`, and what it is at the next.
pub fn says(marks: &[Mark], row: usize, top: usize) -> Option<Says> {
    let start = marks.get(row)?.start;
    // A line cut by the top is over the first in view.
    let from = if row < top { start } else { start.max(top) };
    match row - from {
        0 => Some(Says::Who),
        1 => Some(Says::What),
        _ => None,
    }
}

/// A commit's date and author, as the column has them.
fn who(line: &Blamed) -> String {
    match line.committed() {
        true if line.or_earlier => format!("{} or earlier", date(line.time)),
        true => format!("{} {}", date(line.time), line.author),
        false => "not committed".to_owned(),
    }
}

/// Why a line that a shallow clone blames on `hash` may be from an earlier commit.
pub(crate) fn cut_at(hash: &str) -> String {
    let short = crate::short_rev(hash);
    format!("from {short} or earlier: the history of this shallow clone starts there")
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
        if self.outside().is_some() {
            self.status = "a file outside the repository has no blame".into();
            cx.notify();
            return;
        }
        self.blaming = !self.blaming;
        match self.blaming {
            true => self.refresh_blame(cx),
            false => (self.blame, self.blame_hover) = (None, None),
        }
        cx.notify();
    }

    /// Blames the shown text again, off the UI thread, when blame is shown and the text or
    /// file changed since it was last blamed.
    pub(super) fn refresh_blame(&mut self, cx: &mut Context<Self>) {
        if !self.blaming || self.blame_running || self.scratch || self.outside().is_some() {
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
                            marks: Rc::new(marks(&lines)),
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

    /// Blames the shown text again, as another commit is checked out now.
    pub(super) fn blame_again(&mut self, cx: &mut Context<Self>) {
        if let Some(blame) = &mut self.blame {
            blame.text = !blame.text;
        }
        self.refresh_blame(cx);
    }

    /// The blame of 0-based `line` of the shown file, when it is shown and current.
    pub fn blame_of(&self, line: usize) -> Option<&Blamed> {
        let blame = self.blame.as_ref()?;
        (blame.path == *self.shown.borrow())
            .then(|| blame.lines.get(line))
            .flatten()
    }

    /// The commit of the line under the mouse in the blame column: its subject, then its short
    /// hash, author, and date.
    pub fn blame_tip(&self) -> Option<(String, Option<String>)> {
        let blamed = self.blame_of(self.blame_hover?)?;
        Some(match blamed.committed() {
            true if blamed.or_earlier => (cut_at(&blamed.hash), None),
            true => {
                let short = crate::short_rev(&blamed.hash);
                let (author, date) = (&blamed.author, date(blamed.time));
                let made = format!("{short} {author}, {date}");
                (blamed.summary.clone(), Some(made))
            }
            false => ("not committed".to_owned(), None),
        })
    }

    /// The blame column, beside the editor's rows: at the first line of each run of lines from
    /// one commit, and at the first line in view, the commit's date and author, and its subject
    /// beside the next. A bar beside each line is the stronger the more recent its commit is.
    /// Hovering a line fills those of its commit, and names it; clicking shows what that commit
    /// changed in the file.
    pub(super) fn blame_column(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let blame = self.blame.as_ref()?;
        if blame.path != *self.shown.borrow() {
            return None;
        }
        let theme = cx.theme();
        let (font, size) = (
            gpui::font(theme.mono_font_family.clone()),
            theme.mono_font_size * 0.85,
        );
        let (muted, border) = (theme.muted_foreground, theme.border);
        let (who_color, hover) = (theme.foreground.opacity(0.75), theme.list_hover);
        let (committed, uncommitted) = (theme.info, theme.warning);
        let view = cx.entity().downgrade();
        let shown = view.clone();
        let hovered = self.blame_hover;
        let canvas = gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let Some(view) = shown.upgrade() else {
                    return;
                };
                let view = view.read(cx);
                let (Some(blame), state) = (&view.blame, view.editor.read(cx)) else {
                    return;
                };
                let (Some(height), Some(rows)) = (state.line_height(), state.visible_row_range())
                else {
                    return;
                };
                let (marks, lines) = (&blame.marks, &blame.lines);
                let hovered = hovered.and_then(|row| lines.get(row)).map(|l| &l.hash);
                let rows: Vec<_> = rows
                    .filter_map(|row| Some((row, state.row_bounds(row)?, lines.get(row)?)))
                    .collect();
                let top = rows.iter().find(|(_, at, _)| at.origin.y >= bounds.top());
                let Some(top) = top.map(|(row, ..)| *row) else {
                    return;
                };
                // Read before anything is painted, which takes the app.
                let mut drawn = Vec::new();
                for (row, at, line) in rows {
                    let mark = marks[row];
                    let text = says(marks, row, top).map(|says| match says {
                        Says::Who => (who(line), who_color),
                        Says::What => (line.summary.clone(), muted),
                    });
                    let bar = match mark.recent {
                        Some(recent) => committed.opacity(0.15 + 0.85 * recent),
                        None => uncommitted,
                    };
                    let starts = mark.start == row && row > 0;
                    drawn.push((at, text, bar, starts, hovered == Some(&line.hash)));
                }
                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                    for (at, text, bar, starts, filled) in drawn {
                        let origin = gpui::point(bounds.left(), at.origin.y);
                        let part =
                            |width| gpui::Bounds::new(origin, gpui::size(width, at.size.height));
                        if filled {
                            window.paint_quad(gpui::fill(part(bounds.size.width), hover));
                        }
                        if starts {
                            let line = gpui::size(bounds.size.width, px(1.));
                            window.paint_quad(gpui::fill(gpui::Bounds::new(origin, line), border));
                        }
                        window.paint_quad(gpui::fill(part(px(BAR)), bar));
                        let Some((text, color)) = text else {
                            continue;
                        };
                        let shape = |text: String, window: &Window| {
                            let run = gpui::TextRun {
                                len: text.len(),
                                font: font.clone(),
                                color,
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            };
                            (window.text_system()).shape_line(text.into(), size, &[run], None)
                        };
                        let left = px(BAR + 6.);
                        let room = bounds.size.width - left - px(4.);
                        let mut line = shape(text.clone(), window);
                        if line.width > room {
                            let each = line.width / text.chars().count() as f32;
                            let fit = (room / each) as usize;
                            let cut = text.chars().take(fit.saturating_sub(1));
                            line = shape(cut.chain(['\u{2026}']).collect(), window);
                        }
                        let origin = origin + gpui::point(left, px(0.));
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
                .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                    let row = this.row_at(event.position.y, cx);
                    this.hover_blame(row, cx);
                }))
                .on_hover(cx.listener(|this, over: &bool, _, cx| {
                    if !over {
                        this.hover_blame(None, cx);
                    }
                }))
                .tooltip(move |window, cx| {
                    let view = view.clone();
                    Tooltip::element(move |_, cx| {
                        let tip = view.upgrade().and_then(|v| v.read(cx).blame_tip());
                        let muted = cx.theme().muted_foreground;
                        gpui::component::v_flex().children(tip.map(|(subject, made)| {
                            gpui::component::v_flex()
                                .child(crate::chrome::title(&subject, cx))
                                .children(made.map(|made| div().text_color(muted).child(made)))
                        }))
                    })
                    .build(window, cx)
                })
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

    fn hover_blame(&mut self, row: Option<usize>, cx: &mut Context<Self>) {
        if row != self.blame_hover {
            self.blame_hover = row;
            cx.notify();
        }
    }

    /// The editor's row at window position `y`, among those shown.
    fn row_at(&self, y: gpui::Pixels, cx: &App) -> Option<usize> {
        let state = self.editor.read(cx);
        state.visible_row_range()?.find(|row| {
            // With the lines it is wrapped to.
            (state.row_bounds(*row)).is_some_and(|at| y >= at.top() && y < at.bottom())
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
            root: self.repo().root().to_path_buf(),
            rev: blamed.hash.clone(),
            path: blamed.path.clone(),
        };
        window.dispatch_action(Box::new(action), cx);
    }
}
