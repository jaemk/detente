//! Find and replace in the shown file (NAVIGA-9): a bar over the text takes what to find, every
//! match is filled, and enter and F3 take the cursor to the next.

use std::ops::Range;

use detente_core::matching::{Matcher, Matching};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{
    IndentInline, Input, InputEvent, InputState, OutdentInline, RangeDecoration,
    RangeDecorationStyle, RopeExt,
};
use gpui::component::{ActiveTheme, Disableable, Selectable, Sizable, h_flex, v_flex};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement,
    ParentElement, Styled, Window, div, prelude::FluentBuilder, px,
};

use super::CodeView;
use super::place::Landing;
use crate::diff::{find_bar, found_fill};
use crate::vim::{LARGE_TEXT, MATCH_MARGIN};

/// Key context of the bar.
pub const FIND_CONTEXT: &str = "CodeFind";

/// The width of the boxes.
const BOX_WIDTH: f32 = 280.;

/// What a [`CodeView`] keeps for finding text in its file.
pub struct InFile {
    /// The box of what to find.
    pub input: Entity<InputState>,
    /// The box of what replaces it.
    pub with: Entity<InputState>,
    /// Whether the bar shows.
    pub open: bool,
    /// Whether it has the row to replace what is found.
    pub replacing: bool,
    pub matching: Matching,
    /// The matches, in bytes of the text.
    pub found: Vec<Range<usize>>,
    /// What found them. `None` with nothing to find, or for `error`.
    matcher: Option<Matcher>,
    /// Why what is typed finds nothing: it is no regular expression.
    error: Option<String>,
    /// What `found` are the matches of. `None` once the text is another.
    of: Option<(String, Matching)>,
    /// Where the first match is looked for as one types.
    from: usize,
    /// What was selected for the match gone to last.
    gone_to: Range<usize>,
    /// Which matches are filled, and the one the cursor is on.
    filled: Option<(Range<usize>, Option<usize>)>,
}

impl InFile {
    pub(super) fn new(window: &mut Window, cx: &mut Context<CodeView>) -> InFile {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
        cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::Change => this.find_typed(window, cx),
                // shift-enter is bound to the previous.
                InputEvent::PressEnter { .. } => this.find_step(1, window, cx),
                _ => {}
            }
        })
        .detach();
        let with = cx.new(|cx| InputState::new(window, cx).placeholder("Replace with"));
        cx.subscribe_in(
            &with,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { secondary, .. } if *secondary => {
                    this.replace_all_found(window, cx)
                }
                InputEvent::PressEnter { .. } => this.replace_found(window, cx),
                _ => {}
            },
        )
        .detach();
        InFile {
            input,
            with,
            open: false,
            replacing: false,
            matching: Matching::default(),
            found: Vec::new(),
            matcher: None,
            error: None,
            of: None,
            from: 0,
            gone_to: 0..0,
            filled: None,
        }
    }

    /// Notes that the text changed.
    pub(crate) fn text_changed(&mut self) {
        self.of = None;
    }
}

impl CodeView {
    /// Shows the bar to find text in the shown file, or to replace it, starting with the selected
    /// text, else what was found last.
    pub fn open_find_bar(&mut self, replacing: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shows_text() || self.picking() {
            return cx.propagate();
        }
        let refused = self.read_only().filter(|_| replacing);
        if let Some(why) = refused {
            self.status = why.into();
        }
        let find = self.in_file.input.focus_handle(cx);
        let in_box = self.in_file.open && find.is_focused(window);
        let selected = (self.selected_line(cx)).filter(|_| self.types_text(window, cx));
        let seeded = selected.is_some();
        if let Some(selected) = selected {
            self.in_file.matching = Matching::default();
            (self.in_file.input).update(cx, |input, cx| input.set_value(selected, window, cx));
        }
        self.in_file.open = true;
        self.in_file.replacing |= replacing && refused.is_none();
        self.in_file.from = self.editor.read(cx).selected_range().start;
        self.find_again(cx);
        // With the text known, what replaces it is next.
        let known = (seeded || in_box) && self.in_file.matcher.is_some();
        let next = match replacing && self.in_file.replacing && known {
            true => &self.in_file.with,
            false => &self.in_file.input,
        };
        focus_box(next, window, cx);
        cx.notify();
    }

    /// Hides the bar and its fills, leaving the cursor on the match gone to. False when it does not
    /// show.
    pub fn close_find_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !std::mem::take(&mut self.in_file.open) {
            return false;
        }
        self.in_file.replacing = false;
        let editor = self.editor.focus_handle(cx);
        window.focus(&editor, cx);
        cx.notify();
        true
    }

    /// Whether a box of the bar has the focus.
    pub(crate) fn find_bar_focused(&self, window: &Window, cx: &App) -> bool {
        [&self.in_file.input, &self.in_file.with]
            .into_iter()
            .any(|input| input.focus_handle(cx).is_focused(window))
    }

    /// Finds what the bar has again when it or the text changed.
    fn find_again(&mut self, cx: &App) {
        let query = self.in_file.input.read(cx).value().to_string();
        let of = (query, self.in_file.matching);
        if self.in_file.of.as_ref() == Some(&of) {
            return;
        }
        let read = Matcher::new(&of.0, of.1.smart(&of.0));
        (self.in_file.matcher, self.in_file.error) = match read {
            Ok(matcher) => (matcher, None),
            Err(error) => (None, Some(error.to_string())),
        };
        self.in_file.found = match &self.in_file.matcher {
            Some(matcher) => matcher.places(&self.editor.read(cx).text().to_string()),
            None => Vec::new(),
        };
        self.in_file.of = Some(of);
        self.in_file.filled = None;
    }

    /// The match the cursor is on: the one selected, or in vim's normal mode the one it is at the
    /// start of.
    fn match_at_cursor(&self, cx: &App) -> Option<usize> {
        let here = self.editor.read(cx).selected_range();
        let i = (self.in_file.found).partition_point(|found| found.start < here.start);
        let found = self.in_file.found.get(i)?;
        let on = match self.vim_normal(cx) {
            true => found.start == here.start,
            false => *found == here,
        };
        on.then_some(i)
    }

    /// Goes to the first match from where the cursor was before, for what is typed.
    fn find_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.editor.read(cx).selected_range();
        if here != self.in_file.gone_to {
            self.in_file.from = here.start;
        }
        self.find_again(cx);
        let from = self.in_file.from;
        match self.in_file.matcher.is_some() {
            true => self.find_from(from, window, cx),
            false => self.go_to_found(from..from, window, cx),
        }
    }

    /// Goes to the first match at the byte `from` or after it, else the file's first. Without one,
    /// back to `from`.
    fn find_from(&mut self, from: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.find_again(cx);
        let found = &self.in_file.found;
        let next = found.partition_point(|found| found.start < from);
        let to = found.get(next).or(found.first()).cloned();
        let missing = to.is_none();
        self.go_to_found(to.unwrap_or(from..from), window, cx);
        if missing {
            self.say_not_found(cx);
        }
    }

    /// Goes to the match after the cursor (`by` 1) or before it (-1), wrapping at the file's ends.
    /// Says when there is none.
    pub fn find_step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shows_text() {
            return cx.propagate();
        }
        self.find_again(cx);
        let found = &self.in_file.found;
        let here = self.editor.read(cx).selected_range();
        let to = match by < 0 {
            true => {
                let before = found.partition_point(|found| found.start < here.start);
                before.checked_sub(1).map(|i| &found[i]).or(found.last())
            }
            false => {
                // Vim's cursor is on the match, not after it.
                let on = usize::from(here.is_empty() && self.vim_normal(cx));
                let next = found.partition_point(|found| found.start < here.end + on);
                found.get(next).or(found.first())
            }
        };
        match to.cloned() {
            Some(to) => {
                self.in_file.from = to.start;
                self.go_to_found(to, window, cx);
            }
            None => self.say_not_found(cx),
        }
    }

    fn say_not_found(&mut self, cx: &mut Context<Self>) {
        let query = self.in_file.input.read(cx).value();
        self.status = match (&self.in_file.error, query.is_empty()) {
            (Some(error), _) => error.clone(),
            (None, true) => "nothing to find".into(),
            (None, false) => format!("\"{query}\" is not in this file"),
        };
        cx.notify();
    }

    /// Selects the bytes `to`, or in vim's normal mode puts the cursor at their start, opening a
    /// fold they are in. The focus stays where it is.
    fn go_to_found(&mut self, to: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let focused = window.focused(cx);
        let text = self.editor.read(cx).text();
        let at = text.offset_to_position(to.start);
        let last = text.offset_to_position(to.end).line as usize;
        self.place(at, Landing::Through(last), false, window, cx);
        if !self.vim_normal(cx) {
            (self.editor).update(cx, |state, cx| state.set_selected_range(to, cx));
        }
        if let Some(focused) = focused {
            window.focus(&focused, cx);
        }
        self.in_file.gone_to = self.editor.read(cx).selected_range();
        self.status.clear();
        cx.notify();
    }

    /// Replaces the match the cursor is on, as one edit, and goes to the next. Goes to one first
    /// when it is on none.
    pub fn replace_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuses_replacing(cx) {
            return;
        }
        self.find_again(cx);
        let on = self.match_at_cursor(cx);
        let (Some(i), Some(matcher)) = (on, self.in_file.matcher.clone()) else {
            return self.find_step(1, window, cx);
        };
        let at = self.in_file.found[i].clone();
        let before = self.editor.read(cx).text().to_string();
        let with = matcher.replacement(&before, &at, &self.in_file.with.read(cx).value());
        let end = at.start + with.len();
        self.vim_settle(cx);
        self.replace_span(&before, at, &with, window, cx);
        self.vim_edited(cx);
        self.in_file.text_changed();
        self.in_file.from = end;
        self.find_from(end, window, cx);
    }

    /// Replaces every match, as one edit. The cursor stays.
    pub fn replace_all_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuses_replacing(cx) {
            return;
        }
        self.find_again(cx);
        let Some(matcher) = self.in_file.matcher.clone() else {
            return self.say_not_found(cx);
        };
        let before = self.editor.read(cx).text().to_string();
        let with = self.in_file.with.read(cx).value();
        let (mut after, mut copied) = (String::with_capacity(before.len()), 0);
        let mut moves = Vec::with_capacity(self.in_file.found.len());
        for at in &self.in_file.found {
            let with = matcher.replacement(&before, at, &with);
            after.push_str(&before[copied..at.start]);
            after.push_str(&with);
            copied = at.end;
            moves.push((at.clone(), with.len()));
        }
        after.push_str(&before[copied..]);
        if moves.is_empty() {
            return self.say_not_found(cx);
        }
        if after != before {
            self.vim_settle(cx);
            self.replace_changed(&before, &after, &moves, window, cx);
            self.vim_edited(cx);
            self.in_file.text_changed();
        }
        self.status = match moves.len() {
            1 => "replaced 1 match".into(),
            count => format!("replaced {count} matches"),
        };
        cx.notify();
    }

    /// Whether the shown file cannot be edited, saying why.
    fn refuses_replacing(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(why) = self.read_only() else {
            return false;
        };
        self.status = why.into();
        cx.notify();
        true
    }

    /// Changes what counts as a match, and finds again.
    fn find_as(
        &mut self,
        change: impl FnOnce(&mut Matching),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        change(&mut self.in_file.matching);
        self.find_typed(window, cx);
    }

    /// Fills the matches while the bar shows, or in a large file those around the rows in view.
    /// Called as the view renders.
    pub(super) fn paint_found(&mut self, cx: &mut Context<Self>) {
        if !self.in_file.open {
            if self.in_file.filled.take().is_some() {
                self.decorations.found.set(Vec::new(), cx);
            }
            return;
        }
        self.find_again(cx);
        let found = &self.in_file.found;
        let editor = self.editor.read(cx);
        let text = editor.text();
        let shown = match text.len() > LARGE_TEXT {
            false => 0..found.len(),
            true => {
                let line = editor.cursor_position().line as usize;
                let rows = editor.visible_row_range().unwrap_or(line..line + 1);
                let byte = |line: usize| {
                    let line = line.min(text.len_lines(ropey::LineType::LF));
                    text.line_to_byte_idx(line, ropey::LineType::LF)
                };
                let start = byte(rows.start.saturating_sub(MATCH_MARGIN));
                let end = byte(rows.end.saturating_add(MATCH_MARGIN));
                let first = found.partition_point(|found| found.end <= start);
                first..found.partition_point(|found| found.start < end).max(first)
            }
        };
        let filled = (shown, self.match_at_cursor(cx));
        if self.in_file.filled.as_ref() == Some(&filled) {
            return;
        }
        let fills = (filled.0.clone())
            .map(|i| {
                RangeDecoration::new(found[i].clone())
                    .with_style(RangeDecorationStyle::Fill)
                    .with_color(found_fill(filled.1 == Some(i), cx.theme()))
            })
            .collect();
        self.in_file.filled = Some(filled);
        self.decorations.found.set(fills, cx);
    }

    /// The bytes filled as matches of what the bar has.
    pub fn found_in_file(&self, cx: &App) -> Vec<Range<usize>> {
        self.decorations.found.get_ranges(cx)
    }

    /// Which match the cursor is on and how many there are, or why there are none.
    pub fn find_place(&self, cx: &App) -> String {
        let find = &self.in_file;
        match (&find.error, find.found.len(), self.match_at_cursor(cx)) {
            (Some(error), ..) => error.clone(),
            _ if find.matcher.is_none() => String::new(),
            (_, 0, _) => "no matches".into(),
            (_, count, Some(i)) => format!("{} of {count}", i + 1),
            (_, 1, None) => "1 match".into(),
            (_, count, None) => format!("{count} matches"),
        }
    }

    /// The bar: the box, what counts as a match, the place among the matches, and buttons to step
    /// and close, with a row to replace what is found.
    pub(super) fn find_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.in_file.open || !self.shows_text() {
            return None;
        }
        let replacing = self.in_file.replacing;
        let matching = super::choices::matching_part(
            self.in_file.matching,
            FIND_CONTEXT,
            |this, part, window, cx| {
                this.find_as(|matching| *part(matching) ^= true, window, cx);
            },
            cx,
        );
        let replace = self.read_only().is_none().then(|| {
            Button::new("find-replace")
                .debug_selector(|| "find-replace".into())
                .ghost()
                .xsmall()
                .icon(IconName::Replace)
                .selected(replacing)
                .tooltip("Replace")
                .on_click(cx.listener(move |this, _, window, cx| match replacing {
                    true => {
                        this.in_file.replacing = false;
                        this.open_find_bar(false, window, cx);
                    }
                    false => this.open_find_bar(true, window, cx),
                }))
        });
        let more = h_flex().gap_1().child(matching).children(replace);
        let (view, close) = (cx.entity().downgrade(), cx.entity().downgrade());
        let bar = find_bar(
            &self.in_file.input,
            self.find_place(cx),
            crate::CODE_CONTEXT,
            move |by, window, cx| {
                let _ = view.update(cx, |view, cx| view.find_step(by, window, cx));
            },
            move |window, cx| {
                let _ = close.update(cx, |view, cx| view.close_find_bar(window, cx));
            },
            Some(more.into_any_element()),
            cx,
        );
        let bar = v_flex()
            .key_context(FIND_CONTEXT)
            .debug_selector(|| "find-in-file".into())
            .flex_none()
            .child(bar)
            .when(replacing, |d| d.child(self.replacing_row(cx)))
            .on_action(cx.listener(|this, _: &crate::Cancel, window, cx| {
                this.close_find_bar(window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::MatchCase, window, cx| {
                this.find_as(|matching| matching.case ^= true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::MatchWholeWord, window, cx| {
                this.find_as(|matching| matching.word ^= true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::MatchExpression, window, cx| {
                this.find_as(|matching| matching.regex ^= true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &IndentInline, window, cx| {
                this.next_find_box(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OutdentInline, window, cx| {
                this.next_find_box(window, cx);
            }));
        Some(bar.into_any_element())
    }

    /// Goes from the box of what to find to that of what replaces it, or back.
    fn next_find_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.in_file.replacing {
            return cx.propagate();
        }
        let next = match self.in_file.input.focus_handle(cx).is_focused(window) {
            true => &self.in_file.with,
            false => &self.in_file.input,
        };
        focus_box(next, window, cx);
    }

    /// The box of what replaces the matches, and buttons to replace one or all.
    fn replacing_row(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let none = self.in_file.found.is_empty();
        h_flex()
            .h(px(32.))
            .gap_1()
            .px_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .w(px(BOX_WIDTH))
                    .child(Input::new(&self.in_file.with).small().cleanable(true)),
            )
            .child(
                Button::new("replace-found")
                    .debug_selector(|| "replace-found".into())
                    .ghost()
                    .xsmall()
                    .label("Replace")
                    .disabled(none)
                    .tooltip("Replace this match and go to the next (enter)")
                    .on_click(cx.listener(|this, _, window, cx| this.replace_found(window, cx))),
            )
            .child(
                Button::new("replace-all-found")
                    .debug_selector(|| "replace-all-found".into())
                    .ghost()
                    .xsmall()
                    .label("Replace All")
                    .disabled(none)
                    .tooltip("Replace every match in the file")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.replace_all_found(window, cx)),
                    ),
            )
    }
}

/// Puts the focus in `input` with its text selected, for typing to replace it.
fn focus_box(input: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    input.update(cx, |input, cx| {
        input.select_all(window, cx);
        input.focus(window, cx);
    });
}
