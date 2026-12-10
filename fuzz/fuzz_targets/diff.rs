//! Diffs of any two texts, given as `old\0new`.
#![no_main]

use detente_core::diff::{Diff, Row};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &str| {
    let (old, new) = input.split_once('\0').unwrap_or((input, ""));
    let diff = Diff::lines(old, new);

    let (mut was, mut now) = (Vec::new(), Vec::new());
    for (row, span) in diff.rows.iter().zip(&diff.spans) {
        let line = &diff.text[span.clone()];
        match *row {
            Row::Same { old, new } => {
                was.push((old, line));
                now.push((new, line));
            }
            Row::Removed { old } => was.push((old, line)),
            Row::Added { new } => now.push((new, line)),
        }
    }
    let numbered = |text| -> Vec<(usize, &str)> {
        str::lines(text)
            .enumerate()
            .map(|(i, line)| (i + 1, line))
            .collect()
    };
    assert_eq!(was, numbered(old));
    assert_eq!(now, numbered(new));

    for (words, span) in diff.words().iter().zip(&diff.spans) {
        let line = &diff.text[span.clone()];
        let mut end = 0;
        for word in words {
            assert!(word.start >= end && line.get(word.clone()).is_some());
            end = word.end;
        }
    }
    diff.hunks();
    diff.counts();
});
