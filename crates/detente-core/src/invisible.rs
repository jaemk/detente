//! Characters in code that draw nothing or have the text around them drawn in another order, so that
//! it reads as other code than it is ("Trojan Source"), and as another name than a file has.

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

/// `name`, of a file or its path, as it is shown: a character that hides or reorders text, breaks
/// the line, or is a blank at an end of a name is its number (`[U+202E]`). Two names that differ
/// look different, and each is on one line.
pub fn name(name: &str) -> Cow<'_, str> {
    if name.bytes().all(|b| (b'!'..=b'~').contains(&b)) {
        return Cow::Borrowed(name);
    }
    let hidden = in_line(name);
    let ends = |c: Option<char>| c.is_none_or(|c| c == '/');
    let marked = |at: usize, c: char| {
        let blank = || {
            let after = name[at + c.len_utf8()..].chars().next();
            ends(name[..at].chars().next_back()) || ends(after)
        };
        hides(c) || hidden.iter().any(|range| range.start == at) || (c.is_whitespace() && blank())
    };
    if !name.char_indices().any(|(at, c)| marked(at, c)) {
        return Cow::Borrowed(name);
    }
    let mut shown = String::new();
    for (at, c) in name.char_indices() {
        match marked(at, c) {
            true => shown.push_str(&format!("[U+{:04X}]", u32::from(c))),
            false => shown.push(c),
        }
    }
    Cow::Owned(shown)
}

/// Whether `c` is shown by its number wherever a name has it: it ends a line, is a control
/// character, or draws nothing in any script.
fn hides(c: char) -> bool {
    let blank = matches!(
        c,
        '\u{ad}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}'
    );
    blank || c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

/// The name that [`name`] shows as `shown`. The number of any other character stays as it is.
pub fn name_shown_as(shown: &str) -> String {
    let mut name = String::new();
    let mut rest = shown;
    while let Some(at) = rest.find("[U+") {
        let (before, code) = rest.split_at(at);
        name.push_str(before);
        let end = code.find(']').map_or(code.len(), |end| end + 1);
        let c = (code[..end].strip_prefix("[U+"))
            .and_then(|code| code.strip_suffix(']'))
            .and_then(|code| u32::from_str_radix(code, 16).ok())
            .and_then(char::from_u32);
        let is_shown_so =
            |c: &char| hides(*c) || c.is_whitespace() || !in_line(&format!("a{c}a")).is_empty();
        match c.filter(is_shown_so) {
            Some(c) => name.push(c),
            None => name.push_str(&code[..end]),
        }
        rest = &code[end..];
    }
    name + rest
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

    #[test]
    fn a_name_shows_what_would_hide_in_it() {
        for (real, shown) in [
            ("a\nb.rs", "a[U+000A]b.rs"),
            ("tab\t.rs", "tab[U+0009].rs"),
            ("a\u{202e}sr.txt", "a[U+202E]sr.txt"),
            ("a\u{200b}.rs", "a[U+200B].rs"),
            ("\u{feff}a.rs", "[U+FEFF]a.rs"),
            ("a\u{ad}b.rs", "a[U+00AD]b.rs"),
            ("a.rs ", "a.rs[U+0020]"),
            ("dir / a.rs", "dir[U+0020]/[U+0020]a.rs"),
            ("a\u{a0}", "a[U+00A0]"),
        ] {
            assert_eq!(name(real), shown);
            assert_eq!(name_shown_as(shown), real);
        }
        // Blanks between words, other scripts, and signs of several characters.
        for plain in [
            "src/a.rs",
            "my file.rs",
            "\u{e9}t\u{e9}.rs",
            "\u{645}\u{200c}\u{647}.md",
            "\u{1f469}\u{200d}\u{1f52c}.md",
        ] {
            assert!(matches!(name(plain), Cow::Borrowed(_)), "{plain}");
        }
        // Not a character shown so, or no number at all.
        for plain in ["a[U+0041]", "[U+002F]", "a[U+zz]", "a[U+", "[U+D800]", "a]"] {
            assert_eq!(name_shown_as(plain), plain);
        }
    }
}
