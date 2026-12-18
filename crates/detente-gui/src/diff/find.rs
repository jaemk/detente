//! Find in a diff (WORKSP-8): a bar above the rows takes the text, every match in the shown
//! file's rows is filled, and enter, F3, or `n` in vim mode go to the next.

use super::*;

/// What a [`DiffView`] keeps for finding text in its rows.
pub struct FindState {
    /// The box the text is typed in.
    pub(super) input: Entity<InputState>,
    /// Whether the bar shows.
    pub open: bool,
    /// The matches in the shown file: each row with one, and the bytes of the row's line.
    pub found: Vec<(usize, Range<usize>)>,
    /// The index in `found` of the match last gone to.
    pub at: Option<usize>,
}

impl FindState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<DiffView>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in this file"));
        cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::Change => {
                    this.find_matches(cx);
                    // As one types, the first match from the cursor on.
                    this.find_step(0, window, cx);
                }
                // shift-enter is bound to the previous.
                InputEvent::PressEnter { .. } => this.find_step(1, window, cx),
                _ => {}
            }
        })
        .detach();
        FindState {
            input,
            open: false,
            found: Vec::new(),
            at: None,
        }
    }
}

/// The byte ranges of `line` holding `query`, apart: ignoring case unless `query` has an
/// uppercase letter.
pub fn find_in(line: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let exact = |line: &str| {
        line.match_indices(query)
            .map(|(i, m)| i..i + m.len())
            .collect()
    };
    if query.chars().any(char::is_uppercase) {
        return exact(line);
    }
    let (hay, needle) = (line.to_lowercase(), query.to_lowercase());
    // Lowercasing can change lengths; then the bytes would not line up.
    if hay.len() != line.len() || needle.len() != query.len() {
        return exact(line);
    }
    hay.match_indices(&needle)
        .map(|(i, m)| i..i + m.len())
        .filter(|r| line.is_char_boundary(r.start) && line.is_char_boundary(r.end))
        .collect()
}

impl DiffView {
    /// Shows the find bar with its text selected, to type over it.
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = true;
        self.find.input.update(cx, |input, cx| {
            input.select_all(window, cx);
            input.focus(window, cx);
        });
        self.find_matches(cx);
        cx.notify();
    }

    /// Hides the find bar and its fills, giving the rows the keys; F3 and `n` still go to the
    /// text it had.
    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The text the find bar has.
    pub fn find_query(&self, cx: &App) -> String {
        self.find.input.read(cx).value().to_string()
    }

    /// Finds the bar's text in the shown file's rows again.
    pub(super) fn find_matches(&mut self, cx: &App) {
        let query = self.find_query(cx);
        self.find.found = (self.diff.spans.iter().enumerate())
            .flat_map(|(row, span)| {
                let line = &self.diff.text[span.clone()];
                find_in(line, &query).into_iter().map(move |r| (row, r))
            })
            .collect();
        self.find.at = None;
    }

    /// Goes to the match after the cursor's place (`by` 1), before it (-1), or at or after it
    /// (0), wrapping at the file's ends; says when there is none.
    pub fn find_step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.find_query(cx).is_empty() {
            self.status = Some("nothing to find".into());
            cx.notify();
            return;
        }
        if self.find.found.is_empty() {
            self.find.at = None;
            self.status = Some(format!("\"{}\" is not in this file", self.find_query(cx)));
            cx.notify();
            return;
        }
        let here = (self.cursor, self.caret.unwrap_or(0));
        let at = |&(row, ref r): &(usize, Range<usize>)| (row, r.start);
        let count = self.find.found.len();
        let found = &self.find.found;
        let i = match by {
            ..0 => found
                .iter()
                .rposition(|m| at(m) < here)
                .unwrap_or(count - 1),
            0 => found.iter().position(|m| at(m) >= here).unwrap_or(0),
            _ => found.iter().position(|m| at(m) > here).unwrap_or(0),
        };
        let (row, range) = self.find.found[i].clone();
        self.move_to(row, window, cx);
        self.caret = Some(range.start);
        self.find.at = Some(i);
        self.status = None;
        cx.notify();
    }

    /// The matches in row `row`, as shown, and whether each is the one last gone to.
    pub(super) fn found_in_row(&self, row: usize) -> Vec<(Range<usize>, bool)> {
        if !self.find.open {
            return Vec::new();
        }
        let line = &self.diff.text[self.diff.spans[row].clone()];
        let start = self.find.found.partition_point(|(r, _)| *r < row);
        (self.find.found[start..].iter().enumerate())
            .take_while(|(_, (r, _))| *r == row)
            .map(|(i, (_, range))| {
                let shown = shown_offset(line, range.start)..shown_offset(line, range.end);
                (shown, self.find.at == Some(start + i))
            })
            .collect()
    }

    /// The find bar: the box, the place among the matches, and buttons to step and close.
    pub(super) fn find_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.find.open {
            return None;
        }
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let count = self.find.found.len();
        let place = match (self.find.at, count) {
            (_, 0) if self.find_query(cx).is_empty() => String::new(),
            (_, 0) => "no matches".into(),
            (Some(i), count) => format!("{} of {count}", i + 1),
            (None, 1) => "1 match".into(),
            (None, count) => format!("{count} matches"),
        };
        let context = Some(crate::DIFF_CONTEXT);
        Some(
            h_flex()
                .key_context(FIND_CONTEXT)
                .debug_selector(|| "diff-find".into())
                .h(px(32.))
                .gap_1()
                .px_2()
                .border_b_1()
                .border_color(border)
                .child(
                    div()
                        .w(px(280.))
                        .child(Input::new(&self.find.input).small().cleanable(true)),
                )
                .child(div().px_1().text_xs().text_color(muted).child(place))
                .child(
                    Button::new("find-previous")
                        .ghost()
                        .xsmall()
                        .icon(IconName::ChevronUp)
                        .tooltip_with_action("Previous match", &crate::FindPrevious, context)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.find_step(-1, window, cx)),
                        ),
                )
                .child(
                    Button::new("find-next")
                        .ghost()
                        .xsmall()
                        .icon(IconName::ChevronDown)
                        .tooltip_with_action("Next match", &crate::FindNext, context)
                        .on_click(cx.listener(|this, _, window, cx| this.find_step(1, window, cx))),
                )
                .child(div().flex_1())
                .child(
                    Button::new("find-close")
                        .ghost()
                        .xsmall()
                        .icon(IconName::X)
                        .tooltip("Close")
                        .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
                )
                .on_action(
                    cx.listener(|this, _: &crate::Cancel, window, cx| this.close_find(window, cx)),
                )
                .into_any_element(),
        )
    }
}

/// Key context of a diff's find bar.
pub const FIND_CONTEXT: &str = "DiffFind";

#[cfg(test)]
mod tests {
    use super::find_in;

    #[test]
    fn find_ignores_case_until_an_uppercase_letter() {
        assert_eq!(find_in("Foo foo FOO", "foo"), vec![0..3, 4..7, 8..11]);
        assert_eq!(find_in("Foo foo FOO", "Foo"), vec![0..3]);
        assert_eq!(find_in("aaaa", "aa"), vec![0..2, 2..4]);
        assert_eq!(find_in("x", ""), Vec::<std::ops::Range<usize>>::new());
        // Lowercasing the line changes its length: found as typed.
        assert_eq!(find_in("İx ix", "ix"), vec![4..6]);
    }
}
