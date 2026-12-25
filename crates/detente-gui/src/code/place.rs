//! Keeping what is read in place when the lines wrap anew (WORKSP-3).
//!
//! The editor keeps how far it is scrolled in pixels. In a view made narrower the lines above
//! take more rows, so what was read goes down out of view: when it is split, or a panel opens
//! beside it. The editor follows its cursor itself, but only one in view, with the keys.

use std::cell::Cell;
use std::rc::Rc;

use gpui::Pixels;
use gpui::prelude::*;

use super::CodeView;

/// What was in view when the editor was last drawn.
#[derive(Clone, Copy)]
struct Place {
    /// What the rows of the lines depend on: the widths of the editor and of its line numbers,
    /// the height of a row, and whether lines wrap.
    rows: (Pixels, Pixels, Pixels, bool),
    /// The cursor and the text's length: with another, something else is in view on purpose.
    at: (usize, usize),
    /// The byte kept in place, and how far under the top of the view its row is.
    kept: usize,
    under: f64,
}

/// The place kept, from one frame to the next.
#[derive(Clone, Default)]
pub(super) struct Kept(Rc<Cell<Option<Place>>>);

impl CodeView {
    /// Drawn after the editor: remembers the row of the cursor, or the first row when the cursor
    /// is not in view, and scrolls it back to where it was once the lines wrapped anew.
    pub(super) fn keep_place(&self) -> impl IntoElement {
        let (editor, kept, wrapped) = (self.editor.clone(), self.kept.0.clone(), self.wrapped);
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                let state = editor.read(cx);
                let Some(line_height) = state.line_height().filter(|h| *h > gpui::px(0.)) else {
                    return;
                };
                let (bounds, map) = (state.input_bounds(), state.display_map());
                let height = f64::from(f32::from(line_height));
                // The last row's place that is wholly in view.
                let lowest = (f64::from(f32::from(bounds.size.height)) - height).max(0.);
                let scrolled = state.scroll_y_f64();
                let under =
                    |offset| map.offset_to_display_row(offset, false) as f64 * height + scrolled;
                let rows = (
                    bounds.size.width,
                    state.line_number_width(),
                    line_height,
                    wrapped,
                );
                let at = (state.cursor(), state.text().len());
                if let Some(old) = kept.get().filter(|old| old.rows != rows && old.at == at) {
                    kept.set(Some(Place { rows, ..old }));
                    let by = old.under.min(lowest) - under(old.kept);
                    if by.abs() >= 1. {
                        let editor = editor.clone();
                        window.defer(cx, move |_, cx| {
                            editor.update(cx, |state, cx| state.scroll_by_y_f64(by, cx));
                        });
                    }
                    return;
                }
                let (cursor, first) = (under(at.0), (-scrolled / height).floor().max(0.));
                let (offset, under) = match (0. ..=lowest).contains(&cursor) {
                    true => (at.0, cursor),
                    false => (
                        map.display_row_column_to_offset(first as usize, 0),
                        first * height + scrolled,
                    ),
                };
                kept.set(Some(Place {
                    rows,
                    at,
                    kept: offset,
                    under,
                }));
            },
        )
        .absolute()
        .size_0()
    }
}
