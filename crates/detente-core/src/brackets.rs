//! A closing bracket typed on a line of its own (WORKSP-3).

use crate::vim::Edit;

/// The bracket that `closer` closes.
fn opener(closer: char) -> Option<char> {
    match closer {
        '}' => Some('{'),
        ')' => Some('('),
        ']' => Some('['),
        _ => None,
    }
}

/// What typing `closer` at byte `at` of `text` does when the line there holds nothing yet: it goes
/// where the line of the bracket it closes starts. When the text has it already, as the next thing
/// after the cursor and with every bracket closed (it came with the opening one, `closed`), the
/// cursor goes behind that one instead, and the lines without text before it go. `None` when it is
/// typed as any other character.
pub fn typed(text: &str, at: usize, closer: char, closed: bool) -> Option<Edit> {
    let opener = opener(closer)?;
    let (before, after) = text.split_at_checked(at)?;
    let start = before.rfind('\n').map_or(0, |newline| newline + 1);
    let end = after.find('\n').unwrap_or(after.len());
    if !before[start..].trim().is_empty() || !after[..end].trim().is_empty() {
        return None;
    }
    let count = |c| text.chars().filter(|other| *other == c).count();
    let next = after.len() - after.trim_start().len();
    if closed && after[next..].starts_with(closer) && next > end && count(opener) == count(closer) {
        let line = after[..next].rfind('\n').map_or(0, |newline| newline + 1);
        return Some(Edit {
            range: start..at + line,
            text: String::new(),
            cursor: start + (next - line) + closer.len_utf8(),
        });
    }
    let mut open = 0usize;
    let opened = before.char_indices().rev().find(|(_, c)| {
        match *c {
            c if c == closer => open += 1,
            c if c == opener && open == 0 => return true,
            c if c == opener => open -= 1,
            _ => {}
        }
        false
    });
    let line = before[..opened?.0].rfind('\n').map_or(0, |n| n + 1);
    let line = &before[line..];
    let indent = &line[..line.len() - line.trim_start().len()];
    (*indent != before[start..]).then(|| {
        let text = format!("{indent}{closer}");
        Edit {
            range: start..at,
            cursor: start + text.len(),
            text,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text after `closer` is typed at the `|` of `text`, with the cursor as one.
    fn after(text: &str, closer: char, closed: bool) -> Option<String> {
        let at = text.find('|').unwrap();
        let mut text = text.replacen('|', "", 1);
        let edit = typed(&text, at, closer, closed)?;
        text.replace_range(edit.range, &edit.text);
        text.insert(edit.cursor, '|');
        Some(text)
    }

    #[test]
    fn a_closing_bracket_goes_under_the_line_of_its_opening_one() {
        let typed = after("fn a() {\n    if b {\n        c;\n        |\n", '}', false);
        assert_eq!(typed.unwrap(), "fn a() {\n    if b {\n        c;\n    }|\n");
        let nested = after("a(\n\t[1,\n\t\t2],\n\t|", ')', true);
        assert_eq!(nested.unwrap(), "a(\n\t[1,\n\t\t2],\n)|");
        // One that is there already, of a line without one, and of a line with text.
        assert_eq!(after("a {\n|", '}', false), None);
        assert_eq!(after("  |", '}', true), None);
        assert_eq!(after("a {\n  b |", '}', true), None);
        assert_eq!(after("a {\n  | b", '}', true), None);
        assert_eq!(after("a {\n  |", 'x', true), None);
    }

    #[test]
    fn one_put_with_its_opening_one_is_gone_behind() {
        let typed = after("a {\n    b;\n    |\n}\nc\n", '}', true);
        assert_eq!(typed.unwrap(), "a {\n    b;\n}|\nc\n");
        let nested = after("a {\n    b {\n        |\n\n    }\n}\n", '}', true);
        assert_eq!(nested.unwrap(), "a {\n    b {\n    }|\n}\n");
        // The one after it closes another, or none came with it.
        let missing = after("a {\n    b {\n        c;\n        |\n}\n", '}', true);
        assert_eq!(missing.unwrap(), "a {\n    b {\n        c;\n    }|\n}\n");
        let alone = after("a {\n    b;\n    |\n}\n", '}', false);
        assert_eq!(alone.unwrap(), "a {\n    b;\n}|\n}\n");
    }
}
