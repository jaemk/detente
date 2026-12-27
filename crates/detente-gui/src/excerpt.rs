//! Lines of a file shown outside an editor, in their syntax colors: the picker's preview and a
//! peeked definition.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::component::highlighter::SyntaxHighlighter;
use gpui::component::{ActiveTheme, h_flex};
use gpui::{App, Context, Div, HighlightStyle, div, prelude::*};

/// A longer text keeps one color, as reading it for its colors takes long.
const COLORED: usize = 1 << 20;

/// The most of a line that shows, in bytes: a minified file can be one line.
const LINE: usize = 400;

/// The syntax colors of the file last asked for, read off the UI thread.
#[derive(Default)]
pub(crate) struct Colors {
    read: Option<Read>,
    reading: bool,
    /// The file asked for while another was being read.
    next: Option<(PathBuf, Arc<str>)>,
}

/// A text read for its syntax colors.
struct Read {
    path: PathBuf,
    text: Arc<str>,
    language: &'static str,
    highlighter: SyntaxHighlighter,
}

impl Colors {
    /// Reads the colors of `path`, whose text is `text`, unless they are the ones read. `colors`
    /// finds this in the view, which draws again once they are there.
    pub fn read<V: 'static>(
        &mut self,
        path: &Path,
        text: &Arc<str>,
        colors: fn(&mut V) -> Option<&mut Colors>,
        cx: &mut Context<V>,
    ) {
        if self.reading {
            self.next = Some((path.into(), text.clone()));
            return;
        }
        let same = |read: &Read| read.path == path && Arc::ptr_eq(&read.text, text);
        if self.read.as_ref().is_some_and(same) || text.len() > COLORED {
            return;
        }
        let Some(language) = crate::language_for(path, text) else {
            return;
        };
        // Making a highlighter takes longer than reading a file with it.
        let made = (self.read.take()).filter(|read| read.language == language);
        let (path, text) = (path.to_owned(), text.clone());
        let read = cx.background_spawn(async move {
            let mut highlighter =
                made.map_or_else(|| SyntaxHighlighter::new(language), |read| read.highlighter);
            highlighter.update(None, &ropey::Rope::from_str(&text), None);
            Read {
                path,
                text,
                language,
                highlighter,
            }
        });
        self.reading = true;
        cx.spawn(async move |view, cx| {
            let read = read.await;
            let _ = view.update(cx, |view, cx| {
                let Some(found) = colors(view) else {
                    return;
                };
                found.reading = false;
                found.read = Some(read);
                if let Some((path, text)) = found.next.take() {
                    found.read(&path, &text, colors, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The styles of `range` of the text of `path`, in order: none until they are read.
    fn styles(
        &self,
        path: &Path,
        range: Range<usize>,
        cx: &App,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let Some(read) = self.read.as_ref().filter(|read| read.path == path) else {
            return Vec::new();
        };
        if range.end > read.text.len() {
            return Vec::new();
        }
        let theme = &*cx.theme().highlight_theme;
        read.highlighter.styles(&range, theme)
    }
}

/// The lines to show of a text.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Around {
    /// The line they are for, from 0.
    pub line: usize,
    /// How many show before it, unless the text ends too soon after it.
    pub before: usize,
    /// How many show at most.
    pub count: usize,
}

/// The lines `shown` has of `text`: each one's number, from 1, and its bytes in `text`.
pub(crate) fn around(text: &str, shown: Around) -> Vec<(usize, Range<usize>)> {
    let count = shown.count;
    let from = shown.line.saturating_sub(shown.before);
    let mut start = 0;
    let mut lines: Vec<(usize, Range<usize>)> = Vec::with_capacity(count + 1);
    let mut before: std::collections::VecDeque<(usize, Range<usize>)> = Default::default();
    for (at, whole) in text.split_inclusive('\n').enumerate() {
        let shown = whole.trim_end_matches(['\n', '\r']);
        let bytes = start..start + shown.floor_char_boundary(LINE);
        start += whole.len();
        if at < from {
            // Those before, to fill the lines with at the end of the file.
            before.push_back((at + 1, bytes));
            if before.len() > count {
                before.pop_front();
            }
            continue;
        }
        lines.push((at + 1, bytes));
        if lines.len() == count {
            break;
        }
    }
    while lines.len() < count
        && let Some(line) = before.pop_back()
    {
        lines.insert(0, line);
    }
    lines
}

/// Draws the lines `shown` has of `text`, the file `path`'s, the one they are for filled: each
/// with its number, its text in `colors`, and in that one what `fills` finds.
pub(crate) fn draw(
    (path, text): (&Path, &str),
    shown: Around,
    colors: &Colors,
    fills: impl Fn(&str) -> Vec<Range<usize>>,
    cx: &App,
) -> Vec<Div> {
    let theme = cx.theme();
    let tab_width = crate::settings::tab_width(cx);
    let line = shown.line;
    let lines = around(text, shown);
    let (Some(first), Some(last)) = (lines.first(), lines.last()) else {
        return Vec::new();
    };
    let styles = colors.styles(path, first.1.start..last.1.end, cx);
    let digits = last.0.to_string().len();
    let fill = HighlightStyle {
        background_color: Some(crate::chrome::tint(theme.warning, 0.25)),
        ..Default::default()
    };
    (lines.iter())
        .map(|(number, bytes)| {
            let source = &text[bytes.clone()];
            let shown = crate::tab_stops::expand(source, tab_width);
            let at = |byte: usize| {
                let byte = byte.clamp(bytes.start, bytes.end) - bytes.start;
                crate::tab_stops::shown(source, byte, tab_width)
            };
            let syntax = (styles.iter())
                .filter(|(r, _)| r.start < bytes.end && r.end > bytes.start)
                .map(|(r, style)| (at(r.start)..at(r.end), *style))
                .filter(|(r, _)| !r.is_empty());
            let here = *number == line + 1;
            let fills = match here {
                true => fills(&shown),
                false => Vec::new(),
            };
            let styles: Vec<_> =
                gpui::combine_highlights(syntax, fills.into_iter().map(|r| (r, fill))).collect();
            h_flex()
                .gap_2()
                .px_2()
                .when(here, |d| d.bg(theme.list_active))
                .child(
                    div()
                        .w(gpui::rems(0.6 * digits.max(3) as f32))
                        .flex_none()
                        .text_right()
                        .text_color(theme.muted_foreground)
                        .child(number.to_string()),
                )
                .child(
                    div()
                        .whitespace_nowrap()
                        .child(gpui::StyledText::new(shown).with_highlights(styles)),
                )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_has_a_third_of_the_lines_before_it() {
        let text: String = (1..=30).map(|n| format!("line {n}\n")).collect();
        let shown = |line, count| {
            let before = count / 3;
            let lines = around(
                &text,
                Around {
                    line,
                    before,
                    count,
                },
            );
            let (first, last) = (lines[0].clone(), lines[lines.len() - 1].clone());
            assert_eq!(&text[first.1], format!("line {}", first.0));
            assert_eq!(&text[last.1], format!("line {}", last.0));
            (first.0, last.0)
        };
        assert_eq!(shown(14, 9), (12, 20));
        assert_eq!(shown(0, 9), (1, 9), "at the start");
        assert_eq!(shown(29, 9), (22, 30), "as many at the end");
        assert_eq!(shown(3, 90), (1, 30), "all there are");
        assert_eq!(shown(99, 9), (22, 30), "past the end");
        let none = Around {
            line: 0,
            before: 3,
            count: 9,
        };
        assert!(around("", none).is_empty());
    }

    #[test]
    fn a_line_shows_its_first_part_without_its_end() {
        let long = format!("{}\u{e9}\r\nshort", "x".repeat(LINE - 1));
        let first = Around {
            line: 0,
            before: 1,
            count: 5,
        };
        let lines = around(&long, first);
        assert_eq!(lines[0].1, 0..LINE - 1, "cut before the character");
        assert_eq!(&long[lines[1].1.clone()], "short");
    }
}
