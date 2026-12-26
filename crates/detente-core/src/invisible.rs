//! Characters in code that draw nothing or have the text around them drawn in another order, so that
//! it reads as other code than it is ("Trojan Source").

use std::borrow::Cow;
use std::ops::Range;

/// What is drawn in place of each such character, which it is as long as.
pub const MARK: char = '\u{25a1}';

/// The bytes of each such character of `line`. A mark that joins or orders the letters of a script
/// that has them counts only between ASCII ones, and a byte order mark not at the start.
pub fn in_line(line: &str) -> Vec<Range<usize>> {
    // Each starts with one of these bytes, as few other characters of code do.
    if !line.bytes().any(|b| b == 0xe2 || b == 0xef) {
        return Vec::new();
    }
    let ascii = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    let hides = |at: usize, c: char| match c {
        '\u{200b}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' => true,
        '\u{feff}' => at > 0,
        '\u{200c}'..='\u{200f}' => {
            let after = line[at + c.len_utf8()..].chars().next();
            ascii(line[..at].chars().next_back()) && ascii(after)
        }
        _ => false,
    };
    (line.char_indices())
        .filter(|&(at, c)| hides(at, c))
        .map(|(at, c)| at..at + c.len_utf8())
        .collect()
}

/// `line` with a [`MARK`] in place of each such character: every byte stays where it was.
pub fn marked(line: &str) -> Cow<'_, str> {
    let hidden = in_line(line);
    if hidden.is_empty() {
        return Cow::Borrowed(line);
    }
    let mut text = line.to_owned();
    for range in hidden {
        text.replace_range(range, MARK.encode_utf8(&mut [0; 4]));
    }
    Cow::Owned(text)
}

/// The lines of `text` that have such characters, from 0, each with the column of its first, in
/// characters from 0.
pub fn lines(text: &str) -> Vec<(usize, usize)> {
    (text.lines().enumerate())
        .filter_map(|(line, text)| {
            let first = in_line(text).first()?.start;
            Some((line, text[..first].chars().count()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_that_hide_or_reorder_code_are_found_and_marked_in_place() {
        let line = "if a \u{202e}/* b */ {\u{2066}";
        assert_eq!(in_line(line), [5..8, 17..20]);
        let shown = marked(line);
        assert_eq!(shown, "if a \u{25a1}/* b */ {\u{25a1}");
        assert_eq!(shown.len(), line.len());
        assert_eq!(marked("a\u{200b}b"), "a\u{25a1}b");
        assert_eq!(
            marked("a\u{200d}b"),
            "a\u{25a1}b",
            "a name that is not `ab`"
        );
        assert_eq!(marked("a\u{feff}"), "a\u{25a1}");

        // Emoji of several, other scripts, a byte order mark, and other marks from the same block.
        for plain in [
            "\"\u{1f469}\u{200d}\u{1f52c}\"",
            "\"\u{645}\u{200c}\u{647}\"",
            "\u{feff}fn main() {}",
            "\u{201c}a\u{201d} \u{2026} \u{2192}",
            "plain",
        ] {
            assert!(in_line(plain).is_empty(), "{plain}");
            assert!(matches!(marked(plain), Cow::Borrowed(_)));
        }

        let text = "a\nb \u{202e}c\r\n\n\u{e9}d\u{200b}\n";
        assert_eq!(lines(text), [(1, 2), (3, 2)]);
    }
}
