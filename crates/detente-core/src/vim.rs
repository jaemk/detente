//! Vim motions over text (WORKSP-12): where a motion takes the cursor, as byte offsets.

/// A normal mode motion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    /// `h`
    Left,
    /// `l`
    Right,
    /// `k`
    Up,
    /// `j`
    Down,
    /// `w`
    NextWord,
    /// `b`
    PreviousWord,
    /// `e`
    WordEnd,
    /// `0`
    LineStart,
    /// `^`
    FirstNonBlank,
    /// `$`
    LineEnd,
    /// `gg`: the first line, or with a count that line.
    FileStart,
    /// `G`: the last line, or with a count that line.
    FileEnd,
}

/// What a word motion counts a character as: runs of one kind are a word.
#[derive(PartialEq, Eq, Clone, Copy)]
enum Kind {
    Space,
    Word,
    Punctuation,
}

fn kind(c: char) -> Kind {
    match c {
        c if c.is_whitespace() => Kind::Space,
        c if c.is_alphanumeric() || c == '_' => Kind::Word,
        _ => Kind::Punctuation,
    }
}

/// The text as characters with their byte offsets, and the cursor as an index into them.
struct Cursor {
    chars: Vec<(usize, char)>,
    at: usize,
}

impl Cursor {
    fn new(text: &str, at: usize) -> Cursor {
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let at = chars.partition_point(|(byte, _)| *byte < at);
        Cursor { chars, at }
    }

    fn char(&self, i: usize) -> Option<char> {
        self.chars.get(i).map(|(_, c)| *c)
    }

    fn kind(&self, i: usize) -> Option<Kind> {
        self.char(i).map(kind)
    }

    /// Whether `i` is an empty line's line break, which word motions stop at.
    fn empty_line(&self, i: usize) -> bool {
        self.char(i) == Some('\n') && (i == 0 || self.char(i - 1) == Some('\n'))
    }

    /// The first character of the line `i` is in.
    fn line_start(&self, i: usize) -> usize {
        let i = i.min(self.chars.len());
        (0..i)
            .rev()
            .find(|&j| self.char(j) == Some('\n'))
            .map_or(0, |j| j + 1)
    }

    /// The line break ending the line `i` is in, or the text's end.
    fn line_break(&self, i: usize) -> usize {
        (i..self.chars.len())
            .find(|&j| self.char(j) == Some('\n'))
            .unwrap_or(self.chars.len())
    }

    /// The last place the cursor rests in the line `i` is in: its last character, or its
    /// start when it is empty.
    fn line_last(&self, i: usize) -> usize {
        let (start, end) = (self.line_start(i), self.line_break(i));
        end.saturating_sub(1).max(start)
    }

    /// Where the cursor rests when a word motion ends at `i`: on a character, so not past
    /// the text nor on the line break ending the last line.
    fn rest(&self, i: usize) -> usize {
        let i = i.min(self.chars.len().saturating_sub(1));
        match self.char(i) == Some('\n') && !self.empty_line(i) {
            true => i - 1,
            false => i,
        }
    }

    /// The first character of the line `i` is in that is not a space or tab.
    fn first_non_blank(&self, i: usize) -> usize {
        let (start, end) = (self.line_start(i), self.line_break(i));
        (start..end)
            .find(|&j| !matches!(self.char(j), Some(' ' | '\t')))
            .unwrap_or(self.line_last(i))
    }

    /// The start of line `line` (from 0), the last line when past it.
    fn line(&self, line: usize) -> usize {
        let mut start = 0;
        for _ in 0..line {
            let end = self.line_break(start);
            // A line break ending the text does not start another line.
            if end + 1 >= self.chars.len() {
                break;
            }
            start = end + 1;
        }
        start
    }

    fn last_line(&self) -> usize {
        self.line(usize::MAX)
    }

    /// The place in the line starting at `start` at the column `self.at` has in its line.
    fn same_column(&self, start: usize) -> usize {
        let column = self.at - self.line_start(self.at);
        (start + column).min(self.line_last(start))
    }

    fn step(&self, motion: Motion) -> usize {
        let (at, len) = (self.at, self.chars.len());
        match motion {
            Motion::Left => at.saturating_sub(1).max(self.line_start(at)),
            Motion::Right => (at + 1).min(self.line_last(at)),
            Motion::Up => match self.line_start(at) {
                0 => at,
                start => self.same_column(self.line_start(start - 1)),
            },
            Motion::Down => match self.line_break(at) {
                end if end + 1 >= len => at,
                end => self.same_column(end + 1),
            },
            Motion::NextWord => {
                let mut i = at;
                if let Some(first) = self.kind(i).filter(|k| *k != Kind::Space) {
                    while self.kind(i) == Some(first) {
                        i += 1;
                    }
                }
                while self.kind(i) == Some(Kind::Space) && !(i != at && self.empty_line(i)) {
                    i += 1;
                }
                self.rest(i)
            }
            Motion::PreviousWord => {
                let Some(mut i) = at.checked_sub(1) else {
                    return 0;
                };
                while i > 0 && self.kind(i) == Some(Kind::Space) && !self.empty_line(i) {
                    i -= 1;
                }
                let run = self.kind(i);
                while i > 0 && run != Some(Kind::Space) && self.kind(i - 1) == run {
                    i -= 1;
                }
                i
            }
            Motion::WordEnd => {
                let mut i = at + 1;
                while self.kind(i) == Some(Kind::Space) {
                    i += 1;
                }
                let run = self.kind(i);
                while run.is_some() && self.kind(i + 1) == run {
                    i += 1;
                }
                self.rest(i)
            }
            Motion::LineStart => self.line_start(at),
            Motion::FirstNonBlank => self.first_non_blank(at),
            Motion::LineEnd => self.line_last(at),
            Motion::FileStart => self.first_non_blank(0),
            Motion::FileEnd => self.first_non_blank(self.last_line()),
        }
    }

    /// The byte offset of character `i`, the text's length past its end.
    fn byte(&self, i: usize, text: &str) -> usize {
        self.chars.get(i).map_or(text.len(), |(byte, _)| *byte)
    }
}

/// Where `motion` takes a cursor at byte `at` of `text`, done `count` times (once when
/// `None`). `gg` and `G` with a count go to that line (from 1) instead. The cursor rests on a
/// character, not after a line's last one, as in vim's normal mode.
pub fn apply(text: &str, at: usize, motion: Motion, count: Option<usize>) -> usize {
    let mut cursor = Cursor::new(text, at);
    if let (Motion::FileStart | Motion::FileEnd, Some(line)) = (motion, count) {
        let start = cursor.line(line.saturating_sub(1));
        return cursor.byte(cursor.first_non_blank(start), text);
    }
    for _ in 0..count.unwrap_or(1).max(1) {
        let next = cursor.step(motion);
        if next == cursor.at {
            break;
        }
        cursor.at = next;
    }
    cursor.byte(cursor.at, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "fn main() {\n    let x = a_b + 10;\n\n}\n";

    fn go(at: usize, motion: Motion, count: Option<usize>) -> usize {
        apply(TEXT, at, motion, count)
    }

    #[test]
    fn characters_and_lines() {
        assert_eq!(go(0, Motion::Left, None), 0);
        assert_eq!(go(3, Motion::Left, Some(2)), 1);
        assert_eq!(go(0, Motion::Right, Some(3)), 3);
        assert_eq!(
            go(9, Motion::Right, Some(9)),
            10,
            "stops on the line's last character"
        );
        assert_eq!(go(12, Motion::Left, None), 12, "stays in its line");
        // Down and up keep the column, or the line's last character.
        assert_eq!(go(3, Motion::Down, None), 15);
        assert_eq!(go(28, Motion::Up, None), 10);
        assert_eq!(go(15, Motion::Down, None), 34, "an empty line");
        assert_eq!(go(0, Motion::Up, None), 0);
        assert_eq!(go(35, Motion::Down, Some(5)), 35, "the last line");
        assert_eq!(go(0, Motion::Down, Some(3)), 35);
    }

    #[test]
    fn words() {
        // fn main() {
        let starts: Vec<usize> = std::iter::successors(Some(0), |&at| {
            Some(go(at, Motion::NextWord, None)).filter(|next| *next != at)
        })
        .collect();
        assert_eq!(
            starts,
            [0, 3, 7, 10, 16, 20, 22, 24, 28, 30, 32, 34, 35],
            "words, punctuation, and the empty line"
        );
        assert_eq!(go(24, Motion::NextWord, Some(2)), 30);
        assert_eq!(go(7, Motion::PreviousWord, None), 3);
        assert_eq!(go(16, Motion::PreviousWord, None), 10);
        assert_eq!(
            go(35, Motion::PreviousWord, None),
            34,
            "stops at the empty line"
        );
        assert_eq!(go(34, Motion::PreviousWord, None), 32);
        assert_eq!(go(26, Motion::PreviousWord, Some(2)), 22);
        assert_eq!(go(0, Motion::PreviousWord, None), 0);
        assert_eq!(go(0, Motion::WordEnd, None), 1);
        assert_eq!(go(1, Motion::WordEnd, None), 6);
        assert_eq!(
            go(10, Motion::WordEnd, None),
            18,
            "over the line break and indent"
        );
        assert_eq!(go(24, Motion::WordEnd, None), 26);
    }

    #[test]
    fn line_and_file_ends() {
        assert_eq!(go(20, Motion::LineStart, None), 12);
        assert_eq!(go(20, Motion::FirstNonBlank, None), 16);
        assert_eq!(go(20, Motion::LineEnd, None), 32);
        assert_eq!(go(34, Motion::LineEnd, None), 34);
        assert_eq!(go(20, Motion::FileStart, None), 0);
        assert_eq!(go(0, Motion::FileEnd, None), 35);
        assert_eq!(go(0, Motion::FileEnd, Some(2)), 16);
        assert_eq!(go(35, Motion::FileStart, Some(2)), 16);
        assert_eq!(go(0, Motion::FileEnd, Some(99)), 35);
        assert_eq!(apply("", 0, Motion::FileEnd, None), 0);
        assert_eq!(apply("a\nb", 0, Motion::FileEnd, None), 2);
    }

    #[test]
    fn offsets_are_of_whole_characters() {
        let text = "h\u{e9}llo w\u{f6}rld";
        assert_eq!(apply(text, 1, Motion::Right, None), 3);
        assert_eq!(apply(text, 0, Motion::NextWord, None), 7);
        assert_eq!(apply(text, 0, Motion::LineEnd, None), 12);
    }
}
