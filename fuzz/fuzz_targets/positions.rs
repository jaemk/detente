//! Line, column, and word positions, search, and suggestions, over any text. The first two
//! numbers are two places; `\0` splits the rest into a text and a search pattern.
#![no_main]

use detente_core::command::{Columns, Lines, parse_location};
use detente_core::{github, navigate, vim};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: (u16, u16, &str)| {
    let (a, b, rest) = input;
    let (text, pattern) = rest.split_once('\0').unwrap_or((rest, ""));
    let (a, b) = (usize::from(a), usize::from(b));

    // Any numbers give a range of the text or none.
    let lines = Lines { start: a, end: b };
    if let Some(range) = lines.byte_range(text) {
        assert!(text.get(range).is_some());
    }
    if let Some(range) = (Columns { start: a, end: b }).byte_range(Lines { start: 1, end: 3 }, text)
    {
        assert!(!range.is_empty() && text.get(range).is_some());
    }

    // The lines and columns of a selection give it back.
    let boundaries: Vec<usize> = (0..=text.len())
        .filter(|&i| text.is_char_boundary(i))
        .collect();
    let (x, y) = (
        boundaries[a % boundaries.len()],
        boundaries[b % boundaries.len()],
    );
    let (x, y) = (x.min(y), x.max(y));
    let lines = Lines::spanning(text, x..y);
    let columns = Columns::spanning(text, x..y);
    assert!(lines.start >= 1 && lines.end >= lines.start);
    if x < text.len() {
        let range = lines.byte_range(text).expect("the lines are in the text");
        assert!(range.start <= x);
    }
    if x < y && !text.contains('\r') {
        // Without the line break it ends after.
        let end = if text.as_bytes()[y - 1] == b'\n' {
            y - 1
        } else {
            y
        };
        assert_eq!(columns.byte_range(lines, text), (x < end).then_some(x..end));
    }

    if let Some((range, word)) = navigate::word_at(text, x) {
        assert_eq!(text.get(range), Some(word));
    }
    if let Some((start, word)) = vim::word_at(text, x) {
        assert!(text[start..].starts_with(word));
    }
    for forward in [false, true] {
        for word in [false, true] {
            if let Some(found) = vim::search(text, x, pattern, forward, word) {
                assert!(text[found..].starts_with(pattern));
            }
        }
    }

    if let (_, Some(lines)) = parse_location(text) {
        assert!(lines.start >= 1 && lines.end >= lines.start);
    }

    let replacement = github::suggestion(pattern).unwrap_or_else(|| pattern.to_owned());
    let count = text.split_inclusive('\n').count();
    let applied = github::apply_suggestion(text, a as u64, b as u64, &replacement);
    assert_eq!(applied.is_ok(), a >= 1 && b >= a && b <= count);
    let _ = github::apply_suggestion(text, u64::MAX - a as u64, u64::MAX, &replacement);
});
