//! The bar to find text with in a file (NAVIGA-9), a diff (WORKSP-8), and the conflict view
//! (CONFLI-6): what it looks for, how it draws, and the buttons choosing what counts as a match,
//! which the finder has too (NAVIGA-5).

use std::ops::Range;

use detente_core::matching::{Matcher, Matching};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{Input, InputState};
use gpui::component::{ActiveTheme, Selectable, Sizable, h_flex};
use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement, IntoElement, ParentElement, Styled,
    Window, div, px,
};

/// Key context of a find bar.
pub const FIND_CONTEXT: &str = "DiffFind";

/// What a bar looks for: its text, and what counts as a match of it. The case counts once the text
/// has an uppercase letter.
#[derive(Debug, Clone, Default)]
pub struct Sought {
    of: (String, Matching),
    /// `None` with nothing to find, or for `error`.
    matcher: Option<Matcher>,
    /// Why the text finds nothing: it is no regular expression.
    error: Option<String>,
}

impl PartialEq for Sought {
    fn eq(&self, other: &Sought) -> bool {
        self.of == other.of
    }
}

impl Sought {
    pub(crate) fn new(text: &str, matching: Matching) -> Sought {
        let (matcher, error) = match Matcher::new(text, matching.smart(text)) {
            Ok(matcher) => (matcher, None),
            Err(error) => (None, Some(error.to_string())),
        };
        Sought {
            of: (text.to_owned(), matching),
            matcher,
            error,
        }
    }

    pub(crate) fn is(&self, text: &str, matching: Matching) -> bool {
        self.of.0 == text && self.of.1 == matching
    }

    /// What finds the matches, when there is something to find.
    pub(crate) fn matcher(&self) -> Option<&Matcher> {
        self.matcher.as_ref()
    }

    /// The bytes of `text` that match.
    pub(crate) fn places(&self, text: &str) -> Vec<Range<usize>> {
        (self.matcher.as_ref()).map_or_else(Vec::new, |matcher| matcher.places(text))
    }

    /// Says why nothing is found in `within` ("this file").
    pub(crate) fn not_found(&self, within: &str) -> String {
        match (&self.error, self.of.0.as_str()) {
            (Some(error), _) => error.clone(),
            (None, "") => "nothing to find".into(),
            (None, text) => format!("\"{text}\" is not in {within}"),
        }
    }

    /// Says which of `count` matches the one gone to, `at`, is, or why there are none.
    pub(crate) fn place(&self, at: Option<usize>, count: usize) -> String {
        match (&self.error, count, at) {
            (Some(error), ..) => error.clone(),
            _ if self.matcher.is_none() => String::new(),
            (_, 0, _) => "no matches".into(),
            (_, count, Some(i)) => format!("{} of {count}", i + 1),
            (_, 1, None) => "1 match".into(),
            (_, count, None) => format!("{count} matches"),
        }
    }
}

/// What a match is filled with: the one gone to (`current`) in the selection's color.
pub(crate) fn found_fill(current: bool, theme: &gpui::component::Theme) -> gpui::Hsla {
    match current {
        true => theme.selection,
        false => gpui::Hsla {
            s: 0.1,
            ..theme.selection
        },
    }
}

/// A find bar: the box, buttons to `step` and `close`, whose keys are `context`'s, what `more` the
/// view has, and `place`, where the match gone to is: after the buttons, which so stay in place.
pub(crate) fn find_bar(
    input: &Entity<InputState>,
    place: String,
    context: &'static str,
    step: impl Fn(isize, &mut Window, &mut App) + Clone + 'static,
    close: impl Fn(&mut Window, &mut App) + Clone + 'static,
    more: AnyElement,
    cx: &App,
) -> gpui::Div {
    let theme = cx.theme();
    let (border, muted) = (theme.border, theme.muted_foreground);
    let context = Some(context);
    let (back, cancel) = (step.clone(), close.clone());
    h_flex()
        .key_context(FIND_CONTEXT)
        .h(px(32.))
        .gap_1()
        .px_2()
        .border_b_1()
        .border_color(border)
        .child(
            div()
                .w(px(280.))
                .child(Input::new(input).small().cleanable(true)),
        )
        .child(
            Button::new("find-previous")
                .ghost()
                .xsmall()
                .icon(IconName::ChevronUp)
                .tooltip_with_action("Previous match", &crate::FindPrevious, context)
                .on_click(move |_, window, cx| back(-1, window, cx)),
        )
        .child(
            Button::new("find-next")
                .ghost()
                .xsmall()
                .icon(IconName::ChevronDown)
                .tooltip_with_action("Next match", &crate::FindNext, context)
                .on_click(move |_, window, cx| step(1, window, cx)),
        )
        .child(more)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .px_1()
                .truncate()
                .text_xs()
                .text_color(muted)
                .child(place),
        )
        .child(
            Button::new("find-close")
                .ghost()
                .xsmall()
                .icon(IconName::X)
                .tooltip("Close")
                .on_click(move |_, window, cx| close(window, cx)),
        )
        .on_action(move |_: &crate::Cancel, window, cx| cancel(window, cx))
}

/// The part of a [`Matching`] that a button turns on and off.
pub(crate) type Part = fn(&mut Matching) -> &mut bool;

/// The buttons choosing what counts as a match, `now`, each with its key in `context`. `change` is
/// given the part to turn on or off.
pub(crate) fn matching_part<V: 'static>(
    mut now: Matching,
    context: &'static str,
    change: fn(&mut V, Part, &mut Window, &mut Context<V>),
    cx: &mut Context<V>,
) -> impl IntoElement + use<V> {
    let mut part = |id: &'static str, icon: IconName, says, action: &dyn gpui::Action, of: Part| {
        let button = Button::new(id).debug_selector(move || id.into());
        (match *of(&mut now) {
            true => button.outline().selected(true),
            false => button.ghost(),
        })
        .small()
        .icon(icon)
        // Tab goes from box to box.
        .tab_stop(false)
        .tooltip_with_action(says, action, Some(context))
        .on_click(cx.listener(move |this, _, window, cx| change(this, of, window, cx)))
    };
    let (case, word) = (IconName::CaseSensitive, IconName::WholeWord);
    h_flex()
        .flex_none()
        .gap_0p5()
        .child(part(
            "match-case",
            case,
            "Match Case",
            &crate::MatchCase,
            |m| &mut m.case,
        ))
        .child(part(
            "match-word",
            word,
            "Match Whole Word",
            &crate::MatchWholeWord,
            |m| &mut m.word,
        ))
        .child(part(
            "match-expression",
            IconName::Regex,
            "Regular Expression",
            &crate::MatchExpression,
            |m| &mut m.regex,
        ))
}

/// Has `element` take the keys of those buttons, giving `change` the part to turn on or off.
pub(crate) fn matching_keys<V: 'static, E: InteractiveElement>(
    element: E,
    change: fn(&mut V, Part, &mut Window, &mut Context<V>),
    cx: &mut Context<V>,
) -> E {
    element
        .on_action(cx.listener(move |this, _: &crate::MatchCase, window, cx| {
            change(this, |m| &mut m.case, window, cx);
        }))
        .on_action(
            cx.listener(move |this, _: &crate::MatchWholeWord, window, cx| {
                change(this, |m| &mut m.word, window, cx);
            }),
        )
        .on_action(
            cx.listener(move |this, _: &crate::MatchExpression, window, cx| {
                change(this, |m| &mut m.regex, window, cx);
            }),
        )
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    #[test]
    fn case_counts_from_an_uppercase_letter_on() {
        let found = |text, query| Sought::new(query, Matching::default()).places(text);
        assert_eq!(found("Foo foo FOO", "foo"), [0..3, 4..7, 8..11]);
        assert_eq!(found("Foo foo FOO", "Foo"), [0..3]);
        assert_eq!(found("aaaa", "aa"), [0..2, 2..4]);
        assert!(found("x", "").is_empty());
        // A line whose lowercase has another length.
        assert_eq!(found("\u{130}x ix", "ix"), [4..6]);
    }

    #[test]
    fn what_is_not_found_is_said() {
        let regex = Matching {
            regex: true,
            ..Matching::default()
        };
        let said = |text, matching, count| {
            let sought = Sought::new(text, matching);
            (sought.not_found("this file"), sought.place(None, count))
        };
        let is = |status: &str, place: &str| (status.to_owned(), place.to_owned());
        assert_eq!(
            said("", regex, 0),
            is("nothing to find", ""),
            "nothing is asked for"
        );
        assert_eq!(
            said("(a", Matching::default(), 0),
            is("\"(a\" is not in this file", "no matches")
        );
        let error = "not a regular expression: unclosed group";
        assert_eq!(said("(a", regex, 0), is(error, error));
        assert_eq!(Sought::new("a", regex).place(Some(1), 3), "2 of 3");
        assert_eq!(Sought::new("a", regex).place(None, 1), "1 match");
    }
}
