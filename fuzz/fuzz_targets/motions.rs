//! Vim motions and operators at any place in any text. The first four bytes choose the
//! motion, the count, and the two places.
#![no_main]

use detente_core::vim::{self, Motion, Operator};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: (u8, u8, u8, u8, &str)| {
    use Motion::*;
    let (motion, count, at, anchor, text) = input;
    let motions = [
        Left,
        Right,
        Up,
        Down,
        NextWord,
        PreviousWord,
        WordEnd,
        LineStart,
        FirstNonBlank,
        LineEnd,
        FileStart,
        FileEnd,
        ParagraphForward,
        ParagraphBack,
        MatchingBracket,
    ];
    let motion = motions[usize::from(motion) % motions.len()];
    let count = (count > 0).then(|| usize::from(count));
    let boundaries: Vec<usize> = (0..=text.len())
        .filter(|&i| text.is_char_boundary(i))
        .collect();
    let at = boundaries[usize::from(at) % boundaries.len()];
    let anchor = boundaries[usize::from(anchor) % boundaries.len()];

    assert!(text.is_char_boundary(vim::apply(text, at, motion, count)));
    for operator in [Operator::Delete, Operator::Change] {
        let (range, line) = vim::motion_range(text, at, motion, count, operator);
        assert!(text.get(range.clone()).is_some());
        let mut left = text.to_owned();
        left.replace_range(range.clone(), "");
        assert!(left.is_char_boundary(vim::after_delete(&left, range.start, line)));
    }
    for line in [false, true] {
        assert!(
            text.get(vim::visual_range(text, anchor, at, line))
                .is_some()
        );
    }
    if let Some((start, word)) = vim::word_at(text, at) {
        for forward in [false, true] {
            let found = vim::search(text, start, word, forward, true);
            assert!(found.is_some_and(|i| text.is_char_boundary(i)));
        }
    }
});
