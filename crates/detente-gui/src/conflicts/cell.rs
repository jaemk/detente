//! A region's text in one column: numbered, highlighted lines whose identifiers are clicked to
//! navigate from (CONFLI-6).

use std::cell::Cell as Slot;
use std::ops::Range;
use std::rc::Rc;

use detente_core::navigate::{is_word, word_at};
use gpui::component::{h_flex, v_flex};
use gpui::{
    Bounds, Div, HighlightStyle, Hsla, InteractiveText, MouseButton, MouseDownEvent, Pixels,
    StyledText, WeakEntity, canvas, div, prelude::*,
};

use super::{ConflictView, Side, Word};
use crate::tab_stops;

/// The byte ranges of the identifiers in `text`.
pub fn identifiers(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match (start, is_word(c)) {
            (None, true) => start = Some(i),
            (Some(s), false) => {
                if !text[s..i].starts_with(|c: char| c.is_numeric()) {
                    found.push(s..i);
                }
                start = None;
            }
            _ => {}
        }
    }
    found
}

/// A line number gutter for a cell: each line's number (none for a line that is not the
/// file's), as wide as `digits` digits.
pub struct Gutter {
    pub numbers: Vec<Option<usize>>,
    pub digits: usize,
    pub color: Hsla,
    /// The number of the region's first line.
    pub first: usize,
}

/// Where a line was drawn last, in the window.
pub(super) type Spot = Rc<Slot<Option<Bounds<Pixels>>>>;

/// One cell of a row: `text` with its `styles`, each line beside its number. Without a gutter
/// the text is not the file's, and has no identifiers to click.
pub(super) struct Cell {
    pub side: Side,
    pub region: usize,
    pub text: String,
    /// How wide its tabs show.
    pub tab_width: usize,
    pub styles: Vec<(Range<usize>, HighlightStyle)>,
    pub bg: Option<Hsla>,
    /// The fill of a mark of what would hide or reorder code.
    pub hidden: Hsla,
    pub gutter: Option<Gutter>,
    /// The lines of the region (from 0) to note the places of.
    pub spots: Vec<(usize, Spot)>,
    /// How many lines of the region are in the rows above.
    pub before: usize,
}

impl Cell {
    pub fn element(self, view: &WeakEntity<ConflictView>) -> Div {
        let cell = div()
            .flex_1()
            .min_w_0()
            .px_2()
            .overflow_hidden()
            .when_some(self.bg, |d, bg| d.bg(bg));
        let Some(gutter) = &self.gutter else {
            return cell.child(StyledText::new(self.text).with_highlights(self.styles));
        };
        // Line by line, so a wrapped line keeps its number at its top.
        let mut start = 0;
        let rows = self.text.split('\n').enumerate().map(|(n, part)| {
            let range = start..start + part.len();
            start = range.end + 1;
            // Sorted, and not overlapping.
            let first = self.styles.partition_point(|(r, _)| r.end <= range.start);
            let styles = (self.styles[first..].iter())
                .take_while(|(r, _)| r.start < range.end)
                .map(|(r, style)| {
                    let from = r.start.max(range.start) - range.start;
                    let to = r.end.min(range.end) - range.start;
                    (from..to, *style)
                })
                .collect();
            let number = gutter.numbers.get(n).copied().flatten();
            // The region's line, none for the count of those hidden.
            let line = number.map(|number| number - gutter.first);
            let spot = (self.spots.iter()).find(|(at, _)| Some(*at) == line);
            h_flex()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .flex_none()
                        .min_w(gpui::rems(0.6 * gutter.digits as f32))
                        .text_right()
                        .text_color(gutter.color)
                        .child(number.map(|n| n.to_string()).unwrap_or_default()),
                )
                .child(
                    self.line(self.before + n, line, part, styles, view)
                        .when_some(spot.cloned(), |d, (_, spot)| {
                            let note =
                                canvas(move |bounds, _, _| spot.set(Some(bounds)), |_, _, _, _| {});
                            d.relative().child(note.absolute().size_full())
                        }),
                )
        });
        cell.child(v_flex().children(rows))
    }

    /// Displayed line `n` of the region, which is its line `line`: a click on an identifier chooses
    /// it, a `secondary-click` opens its definition, and a right-click opens the menu.
    fn line(
        &self,
        n: usize,
        line: Option<usize>,
        text: &str,
        styles: Vec<(Range<usize>, HighlightStyle)>,
        view: &WeakEntity<ConflictView>,
    ) -> Div {
        // An empty text has no height; a space keeps the line's.
        let text = if text.is_empty() { " " } else { text }.to_owned();
        let (side, region) = (self.side, self.region);
        let word = move |columns: Range<usize>, text: &str| {
            line.map(|line| Word {
                side,
                region,
                line,
                name: text[columns.clone()].to_owned(),
                columns,
            })
        };
        let ranges = match line {
            Some(_) => identifiers(&text),
            None => Vec::new(),
        };
        let words: Vec<Option<Word>> = ranges.iter().map(|r| word(r.clone(), &text)).collect();
        // Columns are of the line itself, and are drawn where its tabs, as spaces, put them.
        let width = self.tab_width;
        let shown = |r: Range<usize>| {
            tab_stops::shown(&text, r.start, width)..tab_stops::shown(&text, r.end, width)
        };
        let ranges = ranges.into_iter().map(shown).collect();
        let styles: Vec<_> = (styles.into_iter())
            .map(|(r, style)| (shown(r), style))
            .collect();
        let hidden = detente_core::invisible::in_line(&text).into_iter();
        let hidden = hidden.map(|r| (shown(r), self.hidden)).collect();
        let styles = crate::chrome::fill_over(styles, hidden);
        let styled = StyledText::new(tab_stops::expand(&text, width)).with_highlights(styles);
        let layout = styled.layout().clone();
        let id = gpui::ElementId::Name(format!("{side:?}-{region}-{n}").into());
        let clicked = view.clone();
        let code = InteractiveText::new(id, styled).on_click(ranges, move |ix, window, cx| {
            let Some(word) = words.get(ix).cloned().flatten() else {
                return;
            };
            let _ = clicked.update(cx, |view, cx| match window.modifiers().secondary(cx) {
                true => view.open_definition(word.side, word.name, cx),
                false => view.choose_word(Some(word), cx),
            });
        });
        let view = view.clone();
        let menu = move |event: &MouseDownEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
            let at = layout.index_for_position(event.position).ok();
            let named = at.and_then(|at| word_at(&text, tab_stops::source(&text, at, width)));
            let word = named.and_then(|(columns, _)| word(columns, &text));
            let _ = view.update(cx, |view, cx| {
                view.open_menu(region, word, event.position, window, cx);
            });
            cx.stop_propagation();
        };
        div()
            .debug_selector(move || format!("{side:?}-{region}-{n}"))
            .min_w_0()
            .flex_1()
            .on_mouse_down(MouseButton::Right, menu)
            .child(code)
    }
}
