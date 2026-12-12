//! The code view's reading view (WORKSP-4): while the shown file has notes, it is drawn as rows,
//! as a diff is, with each note below its last line, until the user goes to the editor to edit.
//! The editor cannot make room between its lines.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::PathBuf;

use detente_core::command::{Columns, Lines, Style};
use gpui::component::ActiveTheme;
use gpui::component::highlighter::SyntaxHighlighter;
use gpui::component::input::Position;
use gpui::component::text::TextView;
use gpui::component::{h_flex, v_flex};
use gpui::{AnyElement, Context, ListOffset, StyledText, Window, div, list, prelude::*, px};

use super::{CodeView, style_color};

/// The key context of a code view drawn as rows, beside [`crate::CODE_CONTEXT`].
pub const READING_CONTEXT: &str = "CodeReading";

/// The lines a page key scrolls.
const PAGE: usize = 20;

/// The lines kept above a line the rows go to.
const CONTEXT_ABOVE: usize = 3;

/// A row of the reading view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadRow {
    /// A line of the file, from 0.
    Line(usize),
    /// The notes ending on the line before, by highlight id.
    Notes(Vec<u64>),
}

/// What the rows were made from: a highlight of the shown file, as it is drawn.
type Mark = (u64, Lines, Option<Columns>, Style, bool);

/// The rows of the shown file, and what they were made from.
pub(super) struct Reading {
    path: PathBuf,
    text: String,
    marks: Vec<Mark>,
    /// Each line's bytes, without its line break.
    spans: Vec<Range<usize>>,
    rows: Vec<ReadRow>,
    highlighter: Option<SyntaxHighlighter>,
}

impl CodeView {
    /// Whether the shown file is drawn as rows with its notes inline: it has notes, and the
    /// user has not gone to the editor since the last one came.
    pub fn reading(&self) -> bool {
        self.read_notes && !self.notes().is_empty()
    }

    /// The rows of the reading view, as last drawn.
    pub fn reading_rows(&self) -> Vec<ReadRow> {
        self.reading
            .as_ref()
            .map(|r| r.rows.clone())
            .unwrap_or_default()
    }

    /// Draws the file as rows with its notes inline, or goes to the editor at the first line in
    /// view (`ReadNotes`).
    pub fn toggle_reading(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reading() {
            let top = self.reading_list.logical_scroll_top().item_ix;
            let line = self.reading_line_at(top);
            self.edit_at(line, window, cx);
            return;
        }
        if self.notes().is_empty() {
            self.status = "the file has no notes".into();
            cx.notify();
            return;
        }
        self.read_notes = true;
        self.sync_reading(cx);
        window.focus(&self.reading_focus, cx);
        cx.notify();
    }

    /// Leaves the reading view for the editor, with the cursor at the start of `line` (from 0).
    pub fn edit_at(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.read_notes = false;
        // Reading again starts from where the editor is then.
        self.reading = None;
        self.editor.update(cx, |state, cx| {
            state.set_cursor_position(Position::new(line as u32, 0), window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    /// The file line row `ix` is, or the line a note row follows.
    fn reading_line_at(&self, ix: usize) -> usize {
        let rows = self
            .reading
            .as_ref()
            .map(|r| r.rows.as_slice())
            .unwrap_or(&[]);
        rows[..(ix + 1).min(rows.len())]
            .iter()
            .rev()
            .find_map(|row| match row {
                ReadRow::Line(line) => Some(*line),
                ReadRow::Notes(_) => None,
            })
            .unwrap_or(0)
    }

    /// Scrolls the rows so line `line` (from 0) is at the top.
    fn reading_scroll_to(&self, line: usize) {
        let rows = self
            .reading
            .as_ref()
            .map(|r| r.rows.as_slice())
            .unwrap_or(&[]);
        let ix = rows
            .iter()
            .position(|row| *row == ReadRow::Line(line))
            .unwrap_or(0);
        self.reading_list.scroll_to(ListOffset {
            item_ix: ix,
            offset_in_item: px(0.),
        });
    }

    /// Scrolls the rows by `lines` lines.
    pub fn reading_scroll(&mut self, lines: isize, cx: &mut Context<Self>) {
        let top = self.reading_list.logical_scroll_top().item_ix;
        let count = self.reading.as_ref().map_or(0, |r| r.rows.len());
        let ix = (top as isize + lines).clamp(0, count.saturating_sub(1) as isize) as usize;
        self.reading_list.scroll_to(ListOffset {
            item_ix: ix,
            offset_in_item: px(0.),
        });
        cx.notify();
    }

    /// The shown file's highlights, as the rows draw them.
    fn marks(&self) -> Vec<Mark> {
        let shown = self.shown.borrow();
        self.highlights
            .iter()
            .filter(|h| h.path == *shown)
            .map(|h| (h.id, h.lines, h.columns, h.style, h.note.is_some()))
            .collect()
    }

    /// Makes the rows again when the text or the highlights changed since they were made.
    /// The syntax is read off the UI thread; until then the lines are plain.
    pub(super) fn sync_reading(&mut self, cx: &mut Context<Self>) {
        if !self.reading() {
            return;
        }
        let shown = self.shown.borrow().clone();
        let marks = self.marks();
        let text = self.editor.read(cx).text().clone();
        let same_text = self
            .reading
            .as_ref()
            .is_some_and(|r| r.path == shown && text == r.text.as_str());
        if same_text && self.reading.as_ref().is_some_and(|r| r.marks == marks) {
            if let Some(line) = self.reading_goto.take() {
                self.reading_scroll_to(line);
            }
            return;
        }
        // Rows made anew start where the editor is: at its top line while the cursor is in
        // view, else a few lines above the cursor.
        let opening = match self.reading.is_none() {
            true => {
                let cursor = self.editor.read(cx).cursor_position().line as usize;
                Some(match self.visible_lines(cx) {
                    Some(l) if (l.start - 1..l.end).contains(&cursor) => l.start - 1,
                    _ => cursor.saturating_sub(CONTEXT_ABOVE),
                })
            }
            false => None,
        };
        let text = text.to_string();
        let mut spans = Vec::new();
        let mut start = 0;
        for line in text.split_inclusive('\n') {
            let body = line.trim_end_matches(['\n', '\r']).len();
            spans.push(start..start + body);
            start += line.len();
        }
        if spans.is_empty() {
            spans.push(0..0);
        }
        // Each note below its last line, those ending on one line together.
        let mut after: BTreeMap<usize, Vec<u64>> = BTreeMap::new();
        for note in self.notes() {
            let last = note.lines.end.clamp(1, spans.len());
            after.entry(last - 1).or_default().push(note.id);
        }
        let mut rows = Vec::with_capacity(spans.len() + after.len());
        for line in 0..spans.len() {
            rows.push(ReadRow::Line(line));
            if let Some(ids) = after.remove(&line) {
                rows.push(ReadRow::Notes(ids));
            }
        }
        let top = self
            .reading
            .is_some()
            .then(|| self.reading_line_at(self.reading_list.logical_scroll_top().item_ix));
        let highlighter = match same_text {
            true => self.reading.take().and_then(|r| r.highlighter),
            false => {
                self.highlight_reading(shown.clone(), text.clone(), cx);
                None
            }
        };
        self.reading_list.reset(rows.len());
        self.reading = Some(Reading {
            path: shown,
            text,
            marks,
            spans,
            rows,
            highlighter,
        });
        if let Some(line) = self.reading_goto.take().or(opening).or(top) {
            self.reading_scroll_to(line);
        }
    }

    /// Scrolls the rows to `line` (from 0) with a few lines above it, when they are drawn: a
    /// location gone to while reading.
    pub(super) fn reading_go(&mut self, line: usize) {
        if self.reading.is_some() {
            self.reading_goto = Some(line.saturating_sub(CONTEXT_ABOVE));
        }
    }

    /// Reads the syntax of `text`, file `path`'s, off the UI thread, for the rows made from it.
    fn highlight_reading(&self, path: PathBuf, text: String, cx: &mut Context<Self>) {
        let language = crate::language_for(&path).unwrap_or("text");
        let read = cx.background_spawn(async move {
            let mut highlighter = SyntaxHighlighter::new(language);
            highlighter.update(None, &ropey::Rope::from_str(&text), None);
            (highlighter, text)
        });
        cx.spawn(async move |this, cx| {
            let (highlighter, text) = read.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(reading) = this.reading.as_mut()
                    && reading.path == path
                    && reading.text == text
                {
                    reading.highlighter = Some(highlighter);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Row `ix` of the reading view.
    fn reading_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(reading) = self.reading.as_ref() else {
            return div().into_any_element();
        };
        match reading.rows.get(ix) {
            Some(ReadRow::Line(line)) => self.reading_line(reading, *line, cx),
            Some(ReadRow::Notes(ids)) => self.reading_notes(ids, cx),
            None => div().into_any_element(),
        }
    }

    /// Line `line` with its number, syntax, and highlights; a click edits it.
    fn reading_line(&self, reading: &Reading, line: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let span = reading.spans[line].clone();
        let body = &reading.text[span.clone()];
        let mut shown = body.replace('\t', "    ");
        // Highlights are of the text as it is; drop them on lines with tabs.
        let exact = shown.len() == body.len();
        let mut styles: Vec<(Range<usize>, gpui::HighlightStyle)> = match &reading.highlighter {
            Some(highlighter) if exact && !span.is_empty() => highlighter
                .styles(&span, &*theme.highlight_theme)
                .into_iter()
                .map(|(r, style)| (r.start - span.start..r.end - span.start, style))
                .filter(|(r, _)| !r.is_empty())
                .collect(),
            _ => Vec::new(),
        };
        // A whole-line highlight fills the row; one of columns fills those characters.
        let number = line + 1;
        let mut fill = None;
        let mut marked = Vec::new();
        for (_, lines, columns, style, _) in &reading.marks {
            if number < lines.start || number > lines.end {
                continue;
            }
            let color = style_color(*style, theme);
            match columns.and_then(|c| c.byte_range(*lines, &reading.text)) {
                Some(range) if exact => {
                    let from = range.start.max(span.start) - span.start;
                    let to = range.end.min(span.end).max(span.start) - span.start;
                    if from < to {
                        let fill = gpui::HighlightStyle {
                            background_color: Some(color.opacity(0.35)),
                            ..Default::default()
                        };
                        marked.push((from..to, fill));
                    }
                }
                Some(_) => {}
                None => fill = Some(color),
            }
        }
        if !marked.is_empty() {
            styles = gpui::combine_highlights(styles, marked).collect();
        }
        if shown.is_empty() {
            // An empty line still takes a line's height.
            shown.push(' ');
        }
        let muted = theme.muted_foreground;
        h_flex()
            .id(("read-line", line))
            .w_full()
            .when_some(fill, |d, color| d.bg(color.opacity(0.18)))
            .child(
                div()
                    .w(px(3.))
                    .h_full()
                    .flex_none()
                    .when_some(fill, |d, color| d.bg(color)),
            )
            .child(
                div()
                    .w(px(48.))
                    .flex_none()
                    .pr_3()
                    .text_right()
                    .text_color(muted)
                    .child(number.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(StyledText::new(shown).with_highlights(styles)),
            )
            .cursor_text()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.edit_at(line, window, cx);
            }))
            .into_any_element()
    }

    /// The notes `ids`, below the line they end on.
    fn reading_notes(&self, ids: &[u64], cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let cards: Vec<_> = self
            .notes()
            .into_iter()
            .filter(|h| ids.contains(&h.id))
            .map(|h| {
                let lines = h.lines;
                let at = match lines.start == lines.end {
                    true => format!("{}", lines.start),
                    false => format!("{}-{}", lines.start, lines.end),
                };
                h_flex()
                    .id(("read-note", h.id as usize))
                    .items_start()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .border_l_2()
                    .border_color(style_color(h.style, theme))
                    .bg(theme.muted.opacity(0.5))
                    .child(div().flex_none().text_sm().text_color(muted).child(at))
                    .child(div().flex_1().min_w_0().child(TextView::markdown(
                        ("read-note-text", h.id as usize),
                        h.note.clone().unwrap_or_default(),
                    )))
            })
            .collect();
        v_flex()
            .w_full()
            .gap_1()
            .py_1()
            .pl(px(51.))
            .pr_4()
            .font_family(theme.font_family.clone())
            .text_size(theme.font_size)
            .children(cards)
            .into_any_element()
    }

    /// The reading view: the rows, taking the keys.
    pub(super) fn reading_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let view = cx.entity().downgrade();
        let rows = list(self.reading_list.clone(), move |i, _, cx| {
            view.upgrade().map_or_else(
                || div().into_any_element(),
                |view| view.update(cx, |this, cx| this.reading_row(i, cx)),
            )
        })
        .size_full();
        // The list passes no text style on, so the font is set on a wrapper.
        v_flex()
            .id("reading")
            .key_context(READING_CONTEXT)
            .track_focus(&self.reading_focus)
            .flex_1()
            .min_h_0()
            .py_1()
            .font_family(theme.mono_font_family.clone())
            .text_size(theme.mono_font_size)
            .on_action(cx.listener(|this, _: &crate::LineDown, _, cx| this.reading_scroll(1, cx)))
            .on_action(cx.listener(|this, _: &crate::LineUp, _, cx| this.reading_scroll(-1, cx)))
            .on_action(cx.listener(|this, _: &crate::PageDown, _, cx| {
                this.reading_scroll(PAGE as isize, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::PageUp, _, cx| {
                this.reading_scroll(-(PAGE as isize), cx)
            }))
            .child(rows)
    }
}
