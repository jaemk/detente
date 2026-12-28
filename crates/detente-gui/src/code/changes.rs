//! The lines of a work tree file changed since `HEAD`, marked beside its line numbers
//! (WORKSP-3).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use detente_core::diff::{Diff, LineMark, MarkKind};
use detente_core::navigate::Location;
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::input::{OverviewRulerDecoration, OverviewRulerLane, RopeExt as _};
use gpui::component::{ActiveTheme, Sizable as _, Theme, h_flex, v_flex};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext as _, Context, CursorStyle, HitboxBehavior, Hsla, InteractiveElement,
    IntoElement, MouseButton, ParentElement, Pixels, Point, StatefulInteractiveElement, Styled,
    Window, div, px,
};

use super::{CodeView, GUTTER_WIDTH};
use crate::{Cancel, diff::LARGE_BYTES};

/// How long after the last edit the lines are compared again.
const SETTLE: Duration = Duration::from_millis(300);

/// The width of a mark beside the line numbers.
const MARK_WIDTH: f32 = 3.;

/// What the shown file's changes are marked from.
#[derive(Default)]
pub(super) struct Changes {
    /// The file and `HEAD`'s text of it: none for a file not in `HEAD`.
    base: Option<(PathBuf, Option<Arc<str>>)>,
    /// The log `HEAD` moves are written to, and its size and time when `base` was read.
    log: Option<PathBuf>,
    stamp: Option<(u64, SystemTime)>,
    marks: Vec<LineMark>,
    /// Which comparison is the latest.
    epoch: u64,
    /// The mark whose removed lines show below it.
    peek: Option<usize>,
}

fn stamp(log: Option<&PathBuf>) -> Option<(u64, SystemTime)> {
    let meta = std::fs::metadata(log?).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

/// The color a change is marked in.
fn mark_color(kind: MarkKind, theme: &Theme) -> Hsla {
    match kind {
        MarkKind::Added => theme.success,
        MarkKind::Changed => theme.info,
        MarkKind::Removed => theme.danger,
    }
}

impl CodeView {
    /// The shown file's changes from `HEAD`, in order.
    pub fn line_marks(&self) -> &[LineMark] {
        &self.changes.marks
    }

    /// The change whose removed lines show below it, among [`CodeView::line_marks`].
    pub fn change_peek(&self) -> Option<usize> {
        self.changes.peek
    }

    /// Whether the shown file is one whose changes from `HEAD` are marked: a work tree file.
    pub(super) fn marks_changes(&self) -> bool {
        !self.scratch && self.read_only().is_none() && self.unreadable.is_none()
    }

    /// Reads `HEAD`'s text of the shown file off the UI thread, then marks what changed.
    pub(super) fn read_head(&mut self, cx: &mut Context<Self>) {
        let path = self.shown.borrow().clone();
        let same = (self.changes.base.as_ref()).is_some_and(|(of, _)| *of == path);
        if !same {
            self.changes = Changes {
                epoch: self.changes.epoch + 1,
                ..Changes::default()
            };
            self.mark_scrollbar(cx);
        }
        if !self.marks_changes() {
            return;
        }
        let (repo, asked) = (self.repo.clone(), path.clone());
        let reading = cx.background_spawn(async move {
            let log = repo.head_log_path().ok();
            let at = stamp(log.as_ref());
            let text = repo.read(Some("HEAD"), &asked).ok();
            (log, at, text)
        });
        cx.spawn(async move |this, cx| {
            let (log, at, text) = reading.await;
            let _ = this.update(cx, |this, cx| {
                if *this.shown.borrow() != path {
                    return;
                }
                this.changes.log = log;
                this.changes.stamp = at;
                this.changes.base = Some((path, text.map(Arc::from)));
                this.compare_head(Duration::ZERO, cx);
            });
        })
        .detach();
    }

    /// Reads `HEAD`'s text again once `HEAD` has moved.
    pub(super) fn check_head(&mut self, cx: &mut Context<Self>) {
        if self.changes.base.is_some() && stamp(self.changes.log.as_ref()) != self.changes.stamp {
            self.read_head(cx);
            self.blame_again(cx);
        }
    }

    /// Compares the text with `HEAD`'s off the UI thread, `after` the last call for it.
    pub(super) fn compare_head(&mut self, after: Duration, cx: &mut Context<Self>) {
        self.changes.epoch += 1;
        let epoch = self.changes.epoch;
        cx.spawn(async move |this, cx| {
            if !after.is_zero() {
                cx.background_executor().timer(after).await;
            }
            let texts = this.update(cx, |this, cx| {
                let base = this.changes.base.as_ref()?.1.clone()?;
                let text = this.editor.read(cx).text();
                (this.changes.epoch == epoch && base.len().max(text.len()) <= LARGE_BYTES)
                    .then(|| (base, text.to_string()))
            });
            let marks = match texts {
                Ok(Some((base, text))) => {
                    cx.background_spawn(async move {
                        detente_core::diff::marks(&Diff::lines(&base, &text))
                    })
                    .await
                }
                Ok(None) => Vec::new(),
                Err(_) => return,
            };
            let _ = this.update(cx, |this, cx| {
                if this.changes.epoch == epoch && this.changes.marks != marks {
                    this.changes.marks = marks;
                    this.changes.peek = None;
                    this.mark_scrollbar(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Marks the changes beside the scrollbar, in their colors beside the line numbers.
    pub(super) fn mark_scrollbar(&self, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).text();
        let marks = (self.changes.marks.iter())
            .map(|mark| {
                let start = text.line_start_offset(mark.lines.start);
                let end = match mark.lines.is_empty() {
                    true => start,
                    false => text.line_end_offset(mark.lines.end - 1),
                };
                OverviewRulerDecoration::new(start..end)
                    .with_lane(OverviewRulerLane::Center)
                    .with_color(mark_color(mark.kind, cx.theme()))
            })
            .collect();
        self.decorations.changes.set(marks, cx);
    }

    /// The bytes the marks of changes beside the scrollbar are at.
    pub fn changes_marked(&self, cx: &App) -> Vec<std::ops::Range<usize>> {
        self.decorations.changes.get_ranges(cx)
    }

    /// Compares again once the edits settle.
    pub(super) fn text_edited(&mut self, cx: &mut Context<Self>) {
        if self.changes.base.is_some() {
            self.compare_head(SETTLE, cx);
        }
    }

    /// Goes to the next change below the cursor's line, or the one above it, without adding to
    /// the history.
    pub fn step_change(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let line = self.editor.read(cx).cursor_position().line as usize;
        let last = crate::vim::last_line(&self.editor.read(cx).text().to_string());
        // Lines removed at the end are marked on the last line.
        let at = |mark: &LineMark| mark.lines.start.min(last);
        let marks = &self.changes.marks;
        let to = match forward {
            true => marks.iter().map(at).find(|&at| at > line),
            false => marks.iter().rev().map(at).find(|&at| at < line),
        };
        let Some(to) = to else {
            self.status = match (marks.is_empty(), forward) {
                (true, _) => "no changes from HEAD".into(),
                (_, true) => "no next change".into(),
                (_, false) => "no previous change".into(),
            };
            cx.notify();
            return;
        };
        let to = Location {
            path: self.location.path.clone(),
            line: to,
            column: 0,
        };
        self.show(to, window, cx);
        cx.notify();
    }

    /// Shows the lines change `index` removed below it.
    pub fn peek_change(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index < self.changes.marks.len() {
            self.peek = None;
            self.changes.peek = Some(index);
            window.focus(&self.peek_focus, cx);
            cx.notify();
        }
    }

    fn close_change_peek(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.changes.peek.take().is_some() {
            let editor = gpui::Focusable::focus_handle(self.editor.read(cx), cx);
            window.focus(&editor, cx);
            cx.notify();
        }
    }

    /// Where change `mark` is drawn, a rectangle for each line in view; for removed lines, one
    /// between the lines they were between.
    fn mark_rects(&self, mark: &LineMark, cx: &App) -> Vec<gpui::Bounds<Pixels>> {
        let editor = self.editor.read(cx);
        let (Some(height), Some(rows)) = (editor.line_height(), editor.visible_row_range()) else {
            return Vec::new();
        };
        let viewport = editor.input_bounds();
        let text = editor.text();
        let lines = text.len_lines(ropey::LineType::LF);
        let top_of = |line: usize| {
            let at = text.line_to_byte_idx(line, ropey::LineType::LF);
            editor.range_to_bounds(&(at..at)).map(|b| b.top())
        };
        let x = viewport.left() + px(GUTTER_WIDTH);
        if mark.kind == MarkKind::Removed {
            let y = match mark.lines.start < lines {
                true => top_of(mark.lines.start),
                false => top_of(lines - 1).map(|top| top + height),
            };
            let size = gpui::size(px(MARK_WIDTH * 2.), px(8.));
            return y
                .filter(|&y| y >= viewport.top() && y <= viewport.bottom())
                .map(|y| gpui::Bounds::new(Point::new(x, y - px(4.)), size))
                .into_iter()
                .collect();
        }
        (mark.lines.start.max(rows.start)..mark.lines.end.min(rows.end).min(lines))
            .filter_map(|line| {
                let top = top_of(line)?;
                // A wrapped line's marks run beside all its rows.
                let next = (line + 1 < lines).then(|| top_of(line + 1)).flatten();
                let bottom = next.unwrap_or(top + height).min(viewport.bottom());
                let top = top.max(viewport.top());
                let size = gpui::size(px(MARK_WIDTH), bottom - top);
                (top < bottom).then(|| gpui::Bounds::new(Point::new(x, top), size))
            })
            .collect()
    }

    /// Where change `index` is drawn and can be clicked, as last drawn.
    pub fn mark_bounds(&self, index: usize, cx: &App) -> Option<gpui::Bounds<Pixels>> {
        let rects = self.mark_rects(self.changes.marks.get(index)?, cx);
        rects.into_iter().reduce(|a, b| a.union(&b))
    }

    /// Paints the marks beside the line numbers; clicking one peeks at it.
    pub(super) fn paint_changes(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        let color = |kind| mark_color(kind, cx.theme());
        let colors = (
            color(MarkKind::Added),
            color(MarkKind::Changed),
            color(MarkKind::Removed),
        );
        let marks = self.changes.marks.clone();
        gpui::canvas(
            {
                let view = view.clone();
                move |_, window, cx| {
                    let drawn: Vec<_> = marks
                        .iter()
                        .enumerate()
                        .flat_map(|(index, mark)| {
                            let rects = view.read(cx).mark_rects(mark, cx);
                            rects.into_iter().map(move |rect| (index, mark.kind, rect))
                        })
                        .collect();
                    (drawn.into_iter())
                        .map(|(index, kind, rect)| {
                            // Wider than it is drawn, to be easy to click.
                            let hit =
                                window.insert_hitbox(rect.dilate(px(2.)), HitboxBehavior::Normal);
                            (index, kind, rect, hit)
                        })
                        .collect::<Vec<_>>()
                }
            },
            move |_, drawn, window, _| {
                for (index, kind, rect, hit) in drawn {
                    match kind {
                        MarkKind::Added => window.paint_quad(gpui::fill(rect, colors.0)),
                        MarkKind::Changed => window.paint_quad(gpui::fill(rect, colors.1)),
                        MarkKind::Removed => {
                            // A wedge pointing at the text, between the lines it was between.
                            let mut path = gpui::PathBuilder::fill();
                            path.move_to(rect.origin);
                            path.line_to(Point::new(rect.right(), rect.center().y));
                            path.line_to(Point::new(rect.left(), rect.bottom()));
                            path.close();
                            if let Ok(path) = path.build() {
                                window.paint_path(path, colors.2);
                            }
                        }
                    }
                    window.set_cursor_style(CursorStyle::PointingHand, &hit);
                    let view = view.clone();
                    window.on_mouse_event(
                        move |event: &gpui::MouseDownEvent, phase, window, cx| {
                            if phase == gpui::DispatchPhase::Bubble
                                && event.button == MouseButton::Left
                                && hit.is_hovered(window)
                            {
                                cx.stop_propagation();
                                view.update(cx, |view, cx| view.peek_change(index, window, cx));
                            }
                        },
                    );
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// The removed lines of the peeked change, below it.
    pub(super) fn change_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let index = self.changes.peek?;
        let mark = self.changes.marks.get(index)?;
        let base = self.changes.base.as_ref()?.1.clone()?;
        let theme = cx.theme();
        let (border, muted, bg, mono) = (
            theme.border,
            theme.muted_foreground,
            theme.popover,
            theme.mono_font_family.clone(),
        );
        let count = |n: usize| match n {
            1 => "1 line".to_owned(),
            n => format!("{n} lines"),
        };
        let title = match mark.kind {
            MarkKind::Added => format!("{} added since HEAD", count(mark.lines.len())),
            MarkKind::Changed => format!("changed since HEAD, from {}", count(mark.old.len())),
            MarkKind::Removed => format!("{} removed since HEAD", count(mark.old.len())),
        };
        let removed: Vec<(usize, String)> = (base.lines().enumerate())
            .skip(mark.old.start)
            .take(mark.old.len())
            .map(|(n, line)| (n + 1, line.to_owned()))
            .collect();
        let (root, path) = (self.repo().root().to_path_buf(), self.location.path.clone());
        let viewport = self.editor.read(cx).input_bounds();
        let under = self
            .mark_bounds(index, cx)
            .map_or(viewport.top(), |bounds| bounds.bottom());
        let header = h_flex()
            .gap_2()
            .px_2()
            .py_1()
            .text_xs()
            .text_color(muted)
            .border_b_1()
            .border_color(border)
            .child(div().flex_1().truncate().child(title))
            .child(
                Button::new("change-diff")
                    .ghost()
                    .xsmall()
                    .label("Show Diff")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_change_peek(window, cx);
                        let (root, path) = (root.clone(), path.clone());
                        let shown = crate::ShowFileChanges { root, path };
                        window.dispatch_action(Box::new(shown), cx);
                    })),
            )
            .child(
                Button::new("change-close")
                    .ghost()
                    .xsmall()
                    .label("Close")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.close_change_peek(window, cx)),
                    ),
            );
        let body = v_flex()
            .id("change-lines")
            .px_2()
            .py_1()
            .text_xs()
            .font_family(mono)
            .max_h(px(240.))
            .overflow_y_scroll()
            .children(removed.into_iter().map(|(n, text)| {
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .w(px(32.))
                            .flex_none()
                            .text_color(muted)
                            .child(n.to_string()),
                    )
                    .child(div().whitespace_nowrap().child(text))
            }));
        let panel = v_flex()
            .id("change-peek")
            .debug_selector(|| "change-peek".into())
            .key_context(crate::PICKER_CONTEXT)
            .track_focus(&self.peek_focus)
            .w((viewport.size.width - px(GUTTER_WIDTH) - px(16.)).max(px(240.)))
            .bg(bg)
            .border_1()
            .border_color(border)
            .rounded_md()
            .shadow_md()
            .overflow_hidden()
            .on_action(
                cx.listener(|this, _: &Cancel, window, cx| this.close_change_peek(window, cx)),
            )
            .on_mouse_down_out(
                cx.listener(|this, _, window, cx| this.close_change_peek(window, cx)),
            )
            .child(header)
            .when(mark.kind != MarkKind::Added, |panel| panel.child(body));
        Some(gpui::deferred(
            gpui::anchored()
                .position(Point::new(viewport.left() + px(GUTTER_WIDTH), under))
                .snap_to_window()
                .child(panel),
        ))
    }
}
