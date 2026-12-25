//! A line of code drawn as text: when it wraps, what goes on below is set in as far as the line is
//! (WORKSP-3), as in the code view's editor.

use std::ops::Range;

use gpui::component::h_flex;
use gpui::{
    AnyElement, App, Bounds, ElementId, HighlightStyle, InteractiveText, IntoElement,
    ParentElement, Pixels, Point, Styled, StyledText, TextLayout, Window, div,
};

/// The most spaces wrapped text is set in by, so there is room for it: in a unified diff, and
/// side by side.
pub(super) const DEEPEST: usize = 48;
pub(super) const DEEPEST_HALF: usize = 24;

type Styles = Vec<(Range<usize>, HighlightStyle)>;

/// How many bytes of `text` are drawn apart as its indent: none of a blank line.
fn indent(text: &str, deepest: usize) -> usize {
    let rest = text.trim_start_matches(' ');
    match rest.is_empty() {
        true => 0,
        false => (text.len() - rest.len()).min(deepest),
    }
}

/// The styles of the bytes before `at`, and those of the bytes from it, counted from it.
fn split(styles: Styles, at: usize) -> (Styles, Styles) {
    let (mut before, mut after) = (Styles::new(), Styles::new());
    for (range, style) in styles {
        if range.start < at {
            before.push((range.start..range.end.min(at), style));
        }
        if range.end > at {
            after.push((range.start.max(at) - at..range.end - at, style));
        }
    }
    (before, after)
}

/// Where a line's characters are drawn.
#[derive(Clone)]
pub(super) struct Drawn {
    /// The indent's length in bytes and where it is drawn, when there is one.
    indent: Option<(usize, TextLayout)>,
    /// What follows it.
    rest: TextLayout,
}

impl Drawn {
    /// Draws `text` with `styles`, its indent up to `deepest` spaces apart. A click on one of
    /// `ranges` calls `on_click` with its place among them.
    pub fn new(
        id: impl Into<ElementId>,
        mut text: String,
        styles: Styles,
        deepest: usize,
        ranges: Vec<Range<usize>>,
        on_click: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> (AnyElement, Drawn) {
        let at = indent(&text, deepest);
        let (before, after) = split(styles, at);
        let rest = StyledText::new(text.split_off(at)).with_highlights(after);
        let drawn = rest.layout().clone();
        // Neither a name nor an address starts with a space.
        let ranges = (ranges.into_iter())
            .map(|range| range.start.saturating_sub(at)..range.end.saturating_sub(at))
            .collect();
        let rest = InteractiveText::new(id, rest).on_click(ranges, on_click);
        if at == 0 {
            let drawn = Drawn {
                indent: None,
                rest: drawn,
            };
            return (rest.into_any_element(), drawn);
        }
        let spaces = StyledText::new(text).with_highlights(before);
        let drawn = Drawn {
            indent: Some((at, spaces.layout().clone())),
            rest: drawn,
        };
        let line = h_flex()
            .items_start()
            .child(div().flex_none().whitespace_nowrap().child(spaces))
            .child(div().flex_1().min_w_0().child(rest));
        (line.into_any_element(), drawn)
    }

    pub fn bounds(&self) -> Bounds<Pixels> {
        let rest = self.rest.bounds();
        match &self.indent {
            Some((_, spaces)) => spaces.bounds().union(&rest),
            None => rest,
        }
    }

    pub fn line_height(&self) -> Pixels {
        self.rest.line_height()
    }

    /// The byte drawn at `position`, or else the closest to it.
    pub fn index_for_position(&self, position: Point<Pixels>) -> Result<usize, usize> {
        let Some((at, spaces)) = &self.indent else {
            return self.rest.index_for_position(position);
        };
        let left = position.x < self.rest.bounds().left();
        if left && position.y <= spaces.bounds().bottom() {
            return spaces.index_for_position(position);
        }
        let index = self.rest.index_for_position(position);
        index.map(|i| i + at).map_err(|i| i + at)
    }

    /// Where byte `index` is drawn.
    pub fn position_for_index(&self, index: usize) -> Option<Point<Pixels>> {
        match &self.indent {
            Some((at, spaces)) if index < *at => spaces.position_for_index(index),
            Some((at, _)) => self.rest.position_for_index(index - at),
            None => self.rest.position_for_index(index),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_indent_is_the_spaces_before_the_text() {
        assert_eq!(indent("    let x", 48), 4);
        assert_eq!(indent("let x", 48), 0);
        assert_eq!(indent("      x", 4), 4, "no deeper than there is room for");
        assert_eq!(indent("    ", 48), 0, "a blank line is all text");
        assert_eq!(indent("", 48), 0);
    }

    #[test]
    fn styles_are_split_where_the_text_is() {
        let style = |weight| HighlightStyle {
            fade_out: Some(weight),
            ..Default::default()
        };
        let styles = vec![(0..2, style(0.1)), (3..6, style(0.2)), (6..8, style(0.3))];
        let (before, after) = split(styles.clone(), 4);
        assert_eq!(before, [(0..2, style(0.1)), (3..4, style(0.2))]);
        assert_eq!(after, [(0..2, style(0.2)), (2..4, style(0.3))]);
        assert_eq!(split(styles.clone(), 0), (vec![], styles));
    }
}
