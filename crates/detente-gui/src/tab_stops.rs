//! Tabs in code drawn as text (diffs, conflicts, search results): each is shown as the spaces to
//! the next tab stop, as the code view's editor shows it, every `width` characters. A character
//! that would hide or reorder code is shown as a mark ([`invisible`]).

use std::ops::Range;

use detente_core::invisible;

/// Each character of `line` with its byte, and the bytes it is shown at in the line with its tabs
/// as spaces.
fn places(line: &str, width: usize) -> impl Iterator<Item = (usize, char, Range<usize>)> {
    let width = width.max(1);
    let (mut column, mut shown) = (0, 0);
    line.char_indices().map(move |(at, c)| {
        let (columns, bytes) = match c {
            '\t' => (width - column % width, width - column % width),
            c => (1, c.len_utf8()),
        };
        column += columns;
        shown += bytes;
        (at, c, shown - bytes..shown)
    })
}

/// `line` with its tabs as spaces, and what would hide or reorder code marked.
pub fn expand(line: &str, width: usize) -> String {
    let line = &*invisible::marked(line);
    if !line.contains('\t') {
        return line.to_owned();
    }
    let mut text = String::with_capacity(line.len() + 2 * width);
    for (_, c, shown) in places(line, width) {
        match c {
            '\t' => text.extend(shown.map(|_| ' ')),
            c => text.push(c),
        }
    }
    text
}

/// Where byte `at` of `line` is in the line as shown ([`expand`]).
pub fn shown(line: &str, at: usize, width: usize) -> usize {
    let before = line.get(..at).unwrap_or(line);
    if !before.contains('\t') {
        return before.len();
    }
    (places(before, width).last()).map_or(0, |(.., shown)| shown.end)
}

/// The byte of `line` shown at byte `shown` of the line as shown ([`expand`]): the start of the
/// character there, or the line's end when past it.
pub fn source(line: &str, shown: usize, width: usize) -> usize {
    (places(line, width).find(|(.., place)| place.end > shown)).map_or(line.len(), |(at, ..)| at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_go_to_the_next_stop_and_columns_map_both_ways() {
        assert_eq!(expand("\tlet x", 4), "    let x");
        assert_eq!(expand("\ta\u{202e}b", 4), "    a\u{25a1}b", "marked");
        assert_eq!(expand("a\tb\t\tc", 4), "a   b       c");
        assert_eq!(expand("\u{e9}\tb", 4), "\u{e9}   b", "by characters");
        assert_eq!(expand("abcd\te", 4), "abcd    e", "at a stop, a whole one");
        assert_eq!(expand("\ta", 8), "        a");
        assert_eq!(expand("no tab", 4), "no tab");
        assert_eq!(expand("\ta", 0), " a", "never nothing");

        assert_eq!(source("\tlet x", 4, 4), 1);
        assert_eq!(source("\tlet x", 8, 4), 5);
        assert_eq!(source("\tlet x", 2, 4), 0, "within the tab");
        assert_eq!(source("ab", 9, 4), 2, "past the end");
        for line in ["\tlet x", "a\tb\t\tc", "\u{e9}\tb", "ab"] {
            for width in [2, 4, 8] {
                for (at, _) in line.char_indices().chain([(line.len(), ' ')]) {
                    assert_eq!(source(line, shown(line, at, width), width), at, "{line:?}");
                }
                assert_eq!(shown(line, line.len(), width), expand(line, width).len());
            }
        }
    }
}
