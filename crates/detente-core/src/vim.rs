//! Vim motions over text (WORKSP-12): where a motion takes the cursor, as byte offsets.

use std::path::Path;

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
    /// `}`: the next empty line after text, or the text's end.
    ParagraphForward,
    /// `{`: the previous empty line before text, or the text's start.
    ParagraphBack,
    /// `%`: the bracket matching the first one at or after the cursor in its line.
    MatchingBracket,
    /// `W`: the next run of characters that are not blank.
    NextBigWord,
    /// `B`: the start of the previous run of characters that are not blank.
    PreviousBigWord,
    /// `E`: the end of a run of characters that are not blank.
    BigWordEnd,
    /// `ge`: the end of the previous word.
    WordEndBack,
    /// `gE`: the end of the previous run of characters that are not blank.
    BigWordEndBack,
    /// `)`: the start of the next sentence, or an empty line after text.
    SentenceForward,
    /// `(`: the start of the sentence, or of the one before.
    SentenceBack,
    /// `+`: the first character that is not blank of the line below.
    LineBelow,
    /// `-`: the first character that is not blank of the line above.
    LineAbove,
    /// `_`: the first character that is not blank of the line, or with a count of the line that
    /// many lines on, counting this one.
    LineOn,
    /// `|`: the line's first character, or with a count that character.
    Column,
    /// `f` (`forward`) and `F`: `target` in the cursor's line, after or before it; `t` and
    /// `T` (`till`): the character before (or after) it. `again` is a repeat (`;` `,`), which
    /// does not stop where `t` and `T` already are.
    Find {
        target: char,
        forward: bool,
        till: bool,
        again: bool,
    },
}

impl Motion {
    /// Whether vim counts the motion as a jump, one `ctrl-o` goes back from.
    pub fn is_jump(self) -> bool {
        matches!(
            self,
            Motion::FileStart
                | Motion::FileEnd
                | Motion::ParagraphForward
                | Motion::ParagraphBack
                | Motion::MatchingBracket
                | Motion::SentenceForward
                | Motion::SentenceBack
        )
    }
}

/// The bracket pairing with `c`, and whether `c` opens the pair.
fn pair(c: char) -> Option<(char, bool)> {
    Some(match c {
        '(' => (')', true),
        '[' => (']', true),
        '{' => ('}', true),
        ')' => ('(', false),
        ']' => ('[', false),
        '}' => ('{', false),
        _ => return None,
    })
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

/// [`kind`], with punctuation as a word's when `big` (`W`, `B`, `E`, `iW`, `aW`).
fn kind_as(c: char, big: bool) -> Kind {
    match kind(c) {
        Kind::Punctuation if big => Kind::Word,
        kind => kind,
    }
}

/// The text and the cursor, as a byte offset on a character boundary. Positions step by
/// whole characters; the text is never copied or indexed as a whole, so a motion costs as
/// much as the text it passes over.
struct Cursor<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Cursor<'a> {
    fn new(text: &'a str, at: usize) -> Cursor<'a> {
        // Off a character boundary, the cursor is on the next character.
        let mut at = at.min(text.len());
        while !text.is_char_boundary(at) {
            at += 1;
        }
        Cursor { text, at }
    }

    fn len(&self) -> usize {
        self.text.len()
    }

    fn char(&self, i: usize) -> Option<char> {
        self.text.get(i..)?.chars().next()
    }

    fn kind(&self, i: usize) -> Option<Kind> {
        self.char(i).map(kind)
    }

    fn kind_of(&self, i: usize, big: bool) -> Option<Kind> {
        self.char(i).map(|c| kind_as(c, big))
    }

    /// The character after the one at `i`; past the text, one byte further.
    fn next(&self, i: usize) -> usize {
        i + self.char(i).map_or(1, char::len_utf8)
    }

    /// The character before the one at `i`, if there is one.
    fn prev(&self, i: usize) -> Option<usize> {
        let i = i.min(self.len());
        self.text[..i].chars().next_back().map(|c| i - c.len_utf8())
    }

    /// Whether `i` is an empty line's line break (its `\r` before a `\n`), which word motions
    /// stop at.
    fn empty_line(&self, i: usize) -> bool {
        self.on_break(i) && self.line_start(i) == i
    }

    /// Whether `i` is a line break: a `\n`, or a `\r` before one.
    fn on_break(&self, i: usize) -> bool {
        match self.char(i) {
            Some('\n') => true,
            Some('\r') => self.text[i + 1..].starts_with('\n'),
            _ => false,
        }
    }

    /// The first character of the line `i` is in.
    fn line_start(&self, i: usize) -> usize {
        let i = i.min(self.len());
        self.text[..i].rfind('\n').map_or(0, |j| j + 1)
    }

    /// The line break ending the line `i` is in, or the text's end.
    fn line_break(&self, i: usize) -> usize {
        let i = i.min(self.len());
        self.text[i..].find('\n').map_or(self.len(), |j| i + j)
    }

    /// The last place the cursor rests in the line `i` is in: its last character, or its
    /// start when it is empty. A `\r` before its line break is part of the break.
    fn line_last(&self, i: usize) -> usize {
        let start = self.line_start(i);
        let end = before_cr(self.text, self.line_break(i)).max(start);
        match end > start {
            true => self.prev(end).unwrap_or(start),
            false => start,
        }
    }

    /// Where the cursor rests when a word motion ends at `i`: on a character, so not past
    /// the text nor on the line break ending the last line.
    fn rest(&self, i: usize) -> usize {
        let i = match i >= self.len() {
            true => self.prev(self.len()).unwrap_or(0),
            false => i,
        };
        if !self.on_break(i) || self.empty_line(i) {
            return i;
        }
        // Before the line break, `\r\n` as one.
        let at = before_cr(self.text, i);
        match self.empty_line(at) {
            true => at,
            false => self.prev(at).unwrap_or(at),
        }
    }

    /// The first character of the line `i` is in that is not a space or tab.
    fn first_non_blank(&self, i: usize) -> usize {
        let (start, end) = (self.line_start(i), self.line_break(i));
        self.text[start..end]
            .find(|c| c != ' ' && c != '\t')
            .map_or(self.line_last(i), |j| start + j)
    }

    /// The start of line `line` (from 0), the last line when past it.
    fn line(&self, line: usize) -> usize {
        let mut start = 0;
        for _ in 0..line {
            let end = self.line_break(start);
            // A line break ending the text does not start another line.
            if end + 1 >= self.len() {
                break;
            }
            start = end + 1;
        }
        start
    }

    /// Whether the line `i` is in has no characters.
    fn in_empty_line(&self, i: usize) -> bool {
        self.line_start(i) == before_cr(self.text, self.line_break(i))
    }

    /// The bracket matching the first one at or after `at` in its line.
    fn matching_bracket(&self, at: usize) -> Option<usize> {
        let end = self.line_break(at);
        let from = at + self.text.get(at..end)?.find(|c| pair(c).is_some())?;
        let open = self.char(from)?;
        let (close, forward) = pair(open)?;
        let mut depth = 0usize;
        let mut i = from;
        loop {
            match self.char(i)? {
                c if c == open => depth += 1,
                c if c == close => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return Some(i);
            }
            i = match forward {
                true => self.next(i),
                false => self.prev(i)?,
            };
        }
    }

    fn last_line(&self) -> usize {
        self.line(usize::MAX)
    }

    /// The place in the line starting at `start` at the column, in characters, `self.at` has
    /// in its line.
    fn same_column(&self, start: usize) -> usize {
        let column = self.text[self.line_start(self.at)..self.at].chars().count();
        self.at_column(start, column)
    }

    /// The place in the line starting at `start` at `column`, in characters from 0, or its last
    /// one when it has fewer.
    fn at_column(&self, start: usize, column: usize) -> usize {
        let last = self.line_last(start);
        let end = self.line_break(start);
        self.text[start..end]
            .char_indices()
            .nth(column)
            .map_or(last, |(j, _)| (start + j).min(last))
    }

    fn step(&self, motion: Motion) -> usize {
        let (at, len) = (self.at, self.len());
        match motion {
            Motion::Left => match at > self.line_start(at) {
                true => self.prev(at).unwrap_or(at),
                false => at,
            },
            Motion::Right => self.next(at).min(self.line_last(at)),
            Motion::Up => match self.line_start(at) {
                0 => at,
                start => self.same_column(self.line_start(start - 1)),
            },
            Motion::Down => match self.line_break(at) {
                end if end + 1 >= len => at,
                end => self.same_column(end + 1),
            },
            Motion::NextWord | Motion::NextBigWord => {
                let big = motion == Motion::NextBigWord;
                let mut i = at;
                if let Some(first) = self.kind_of(i, big).filter(|k| *k != Kind::Space) {
                    while self.kind_of(i, big) == Some(first) {
                        i = self.next(i);
                    }
                }
                while self.kind(i) == Some(Kind::Space) && !(i != at && self.empty_line(i)) {
                    i = self.next(i);
                }
                self.rest(i)
            }
            Motion::PreviousWord | Motion::PreviousBigWord => {
                let big = motion == Motion::PreviousBigWord;
                let Some(mut i) = self.prev(at) else {
                    return 0;
                };
                while i > 0 && self.kind(i) == Some(Kind::Space) && !self.empty_line(i) {
                    i = self.prev(i).unwrap_or(0);
                }
                let run = self.kind_of(i, big);
                while let Some(before) = self.prev(i)
                    && run != Some(Kind::Space)
                    && self.kind_of(before, big) == run
                {
                    i = before;
                }
                i
            }
            Motion::WordEnd | Motion::BigWordEnd => {
                let big = motion == Motion::BigWordEnd;
                let mut i = self.next(at);
                while self.kind(i) == Some(Kind::Space) {
                    i = self.next(i);
                }
                let run = self.kind_of(i, big);
                while run.is_some() && self.kind_of(self.next(i), big) == run {
                    i = self.next(i);
                }
                self.rest(i)
            }
            Motion::WordEndBack | Motion::BigWordEndBack => {
                let big = motion == Motion::BigWordEndBack;
                // Out of the word the cursor is in, to its start.
                let mut i = at;
                if let Some(run) = self.kind_of(at, big).filter(|k| *k != Kind::Space) {
                    while let Some(before) = self.prev(i)
                        && self.kind_of(before, big) == Some(run)
                    {
                        i = before;
                    }
                }
                let Some(mut i) = self.prev(i) else {
                    return 0;
                };
                // Back over blanks, stopping at an empty line.
                while self.kind(i) == Some(Kind::Space) && !self.empty_line(i) {
                    match self.prev(i) {
                        Some(before) => i = before,
                        None => return 0,
                    }
                }
                i
            }
            // Found with its count in [`apply`].
            Motion::Find { .. } => at,
            Motion::LineStart => self.line_start(at),
            Motion::FirstNonBlank => self.first_non_blank(at),
            Motion::LineEnd => self.line_last(at),
            Motion::FileStart => self.first_non_blank(0),
            Motion::FileEnd => self.first_non_blank(self.last_line()),
            Motion::ParagraphForward | Motion::ParagraphBack => {
                let forward = motion == Motion::ParagraphForward;
                self.paragraph(forward, 1).unwrap_or(at)
            }
            Motion::MatchingBracket => self.matching_bracket(at).unwrap_or(at),
            Motion::LineBelow => match self.line_break(at) {
                end if end + 1 >= len => at,
                end => self.first_non_blank(end + 1),
            },
            Motion::LineAbove => match self.line_start(at) {
                0 => at,
                start => self.first_non_blank(start - 1),
            },
            // Their counts are not repeats: see [`apply`].
            Motion::LineOn => self.first_non_blank(at),
            Motion::Column => self.line_start(at),
            Motion::SentenceForward | Motion::SentenceBack => {
                let forward = motion == Motion::SentenceForward;
                self.sentence(forward, 1).map_or(at, |i| self.rest(i))
            }
        }
    }

    /// Where `}` goes, or `{` when not `forward`, from the cursor, `count` times: the empty line
    /// after the paragraph, or the text's end. `None` when the text ends before the `count`th.
    fn paragraph(&self, forward: bool, count: usize) -> Option<usize> {
        // The start of the line beside the one starting at `start`.
        let beside = |start: usize| match forward {
            true => Some(self.line_break(start) + 1).filter(|&next| next < self.len()),
            false => Some(self.line_start(start.checked_sub(1)?)),
        };
        let mut at = self.line_start(self.at);
        for left in (0..count).rev() {
            let mut text = !self.in_empty_line(at);
            loop {
                let Some(next) = beside(at) else {
                    let end = match forward {
                        true => self.rest(self.len()),
                        false => 0,
                    };
                    return (left == 0).then_some(end);
                };
                at = next;
                match self.in_empty_line(at) {
                    true if text => break,
                    empty => text |= !empty,
                }
            }
        }
        Some(at)
    }

    /// Whether the cursor is in the text's last line.
    fn in_last_line(&self) -> bool {
        self.line_break(self.at) + 1 >= self.len()
    }

    /// Whether `ge`, or `gE` when `big`, fails `count` times from the cursor: a time begins at
    /// the text's start. One that finds no word before goes there, and the rest are not done.
    fn no_word_before(&self, big: bool, count: usize) -> bool {
        let motion = match big {
            true => Motion::BigWordEndBack,
            false => Motion::WordEndBack,
        };
        let mut at = self.at;
        for _ in 0..count {
            if at == 0 {
                return true;
            }
            let next = Cursor::new(self.text, at).step(motion);
            let in_word = self.kind_of(0, big) != Some(Kind::Space) || self.empty_line(0);
            let first = run_after(self.text, 0, big) > at;
            if next == 0 && (first || !in_word) {
                return false;
            }
            at = next;
        }
        false
    }

    /// Whether `i` is the end of the text's last line, before its line break if it has one.
    fn text_end(&self, i: usize) -> bool {
        self.text
            .get(i..)
            .is_none_or(|rest| matches!(rest, "" | "\n" | "\r\n"))
    }

    /// The start of the line after the one ending at `i`, or `i` at the text's end.
    fn over_break(&self, i: usize) -> usize {
        match self.text_end(i) {
            true => i,
            false => self.line_break(i) + 1,
        }
    }

    /// The character or empty line after `i`, or before it when not `forward`. `Err` with where
    /// the text ends (or starts) when there is none.
    fn beside(&self, i: usize, forward: bool) -> Result<usize, usize> {
        if !forward {
            let before = self.prev(i).ok_or(0usize)?;
            if !self.on_break(before) {
                return Ok(before);
            }
            let end = before_cr(self.text, before);
            return Ok(match self.empty_line(end) {
                true => end,
                false => self.prev(end).unwrap_or(end),
            });
        }
        if self.text_end(i) {
            return Err(i);
        }
        let next = match self.on_break(i) {
            true => self.over_break(i),
            false => self.next(i),
        };
        match ends_line(self.text, next) && !starts_line(self.text, next) {
            false => Ok(next),
            true if self.text_end(next) => Err(next),
            true => Ok(self.over_break(next)),
        }
    }

    /// Where `)` goes, or `(` when not `forward`, from the cursor, `count` times: the start of a
    /// sentence, an empty line, or the text's ends. As in vim, a sentence ends with `.`, `!`, or
    /// `?`, any closing brackets and quotes, and a blank or the line's end. `None` when the text
    /// ends before the `count`th.
    fn sentence(&self, forward: bool, count: usize) -> Option<usize> {
        let mut at = self.at;
        let mut left = count;
        while left > 0 {
            left -= 1;
            let to = match self.sentence_from(at, forward) {
                Ok(to) => to,
                Err(end) if left == 0 => end,
                Err(_) => return None,
            };
            at = match to == at {
                false => to,
                // Already there: once more, from the next character.
                true => match self.beside(at, forward) {
                    Ok(next) => {
                        left += 1;
                        next
                    }
                    Err(end) if left == 0 => end,
                    Err(_) => return None,
                },
            };
        }
        Some(at)
    }

    /// The sentence start or empty line [`Cursor::sentence`] finds from `at`, which may be `at`.
    /// `Err` with the text's end when it gets there first.
    fn sentence_from(&self, at: usize, forward: bool) -> Result<usize, usize> {
        let is = |i: usize, chars: &str| self.char(i).is_some_and(|c| chars.contains(c));
        let ends = |i: usize| ends_line(self.text, i);
        let past_blanks = |mut i: usize| {
            while is(i, " \t") {
                match self.beside(i, true) {
                    Ok(next) => i = next,
                    Err(end) => return end,
                }
            }
            i
        };
        let mut i = at;
        if ends(i) {
            // Over the empty lines.
            while ends(i) {
                match self.beside(i, forward) {
                    Ok(next) => i = next,
                    Err(end) => {
                        i = end;
                        break;
                    }
                }
            }
            if forward {
                return Ok(past_blanks(i));
            }
        } else if !forward {
            i = self.beside(i, false).unwrap_or(i);
        }
        // Back to the end of the sentence before the blanks there.
        let mut ended = false;
        while is(i, " \t.!?)]\"'") {
            let Ok(before) = self.beside(i, false) else {
                break;
            };
            let closing = is(i, ")]\"'") && !is(before, ".!?)]\"'");
            if ended || closing || (forward && ends(before)) {
                break;
            }
            ended = is(i, ".!?");
            i = before;
        }
        let line = self.line_start(i);
        while !ends(i) {
            if is(i, ".!?") {
                let mut after = self.next(i);
                while is(after, ")]\"'") {
                    after = self.next(after);
                }
                if ends(after) {
                    return Ok(past_blanks(self.over_break(after)));
                }
                if is(after, " \t") {
                    return Ok(past_blanks(after));
                }
            }
            i = self.beside(i, forward)?;
        }
        // An empty line, which starts a sentence only for `)`.
        if !forward && self.line_start(i) != line {
            i = self.over_break(i);
        }
        Ok(past_blanks(i))
    }

    /// The byte offset of position `i`, the text's length past its end.
    fn byte(&self, i: usize) -> usize {
        i.min(self.len())
    }
}

/// `f F t T`: the `count`th `target` after (`forward`) or before the cursor in its line, or
/// for `till` the character before (or after) it; the cursor when there is none. A repeat
/// (`again`) of `t` or `T` passes a `target` right beside the cursor.
fn find(
    cursor: &Cursor,
    target: char,
    forward: bool,
    till: bool,
    again: bool,
    count: usize,
) -> usize {
    find_at(cursor, target, forward, till, again, count).unwrap_or(cursor.at)
}

/// [`find`], or `None` when the line has no `count`th `target`.
fn find_at(
    cursor: &Cursor,
    target: char,
    forward: bool,
    till: bool,
    again: bool,
    count: usize,
) -> Option<usize> {
    let (text, at) = (cursor.text, cursor.at);
    match forward {
        true => {
            let from = cursor.next(at).min(text.len());
            let end = cursor.line_break(at).max(from);
            text[from..end]
                .char_indices()
                .map(|(i, c)| (from + i, c))
                .filter(|&(i, c)| c == target && !(till && again && i == from))
                .nth(count - 1)
                .map(|(i, _)| match till {
                    true => cursor.prev(i).unwrap_or(i),
                    false => i,
                })
        }
        false => {
            let start = cursor.line_start(at);
            text[start..at]
                .char_indices()
                .rev()
                .map(|(i, c)| (start + i, c))
                .filter(|&(i, c)| c == target && !(till && again && cursor.next(i) == at))
                .nth(count - 1)
                .map(|(i, _)| match till {
                    true => cursor.next(i),
                    false => i,
                })
        }
    }
}

/// Where `motion` takes a cursor at byte `at` of `text`, done `count` times (once when
/// `None`). `gg` and `G` with a count go to that line (from 1) instead. The cursor rests on a
/// character, not after a line's last one, as in vim's normal mode.
pub fn apply(text: &str, at: usize, motion: Motion, count: Option<usize>) -> usize {
    let mut cursor = Cursor::new(text, at);
    if let Motion::Find {
        target,
        forward,
        till,
        again,
    } = motion
    {
        return find(
            &cursor,
            target,
            forward,
            till,
            again,
            count.unwrap_or(1).max(1),
        );
    }
    if let (Motion::FileStart | Motion::FileEnd, Some(line)) = (motion, count) {
        let start = cursor.line(line.saturating_sub(1));
        return cursor.byte(cursor.first_non_blank(start));
    }
    // `2$` is the end of the next line.
    if let (Motion::LineEnd, Some(n @ 2..)) = (motion, count) {
        if cursor.in_last_line() {
            return cursor.byte(cursor.at);
        }
        let line = text[..cursor.at].matches('\n').count();
        let start = cursor.line(line.saturating_add(n - 1));
        return cursor.byte(cursor.line_last(start));
    }
    match (motion, count) {
        (Motion::LineOn, Some(n @ 2..)) => return apply(text, at, Motion::LineBelow, Some(n - 1)),
        (Motion::Column, Some(n)) => {
            let start = cursor.line_start(cursor.at);
            return cursor.byte(cursor.at_column(start, n.saturating_sub(1)));
        }
        (Motion::SentenceForward | Motion::SentenceBack, Some(n)) => {
            let to = cursor.sentence(motion == Motion::SentenceForward, n);
            return cursor.byte(to.map_or(cursor.at, |i| cursor.rest(i)));
        }
        (Motion::ParagraphForward | Motion::ParagraphBack, Some(n)) => {
            let to = cursor.paragraph(motion == Motion::ParagraphForward, n.max(1));
            return cursor.byte(to.unwrap_or(cursor.at));
        }
        _ => {}
    }
    // `%` with a count is not a repeat in vim; it goes to the match once.
    let times = match motion {
        Motion::MatchingBracket => 1,
        _ => count.unwrap_or(1).max(1),
    };
    for _ in 0..times {
        let next = cursor.step(motion);
        if next == cursor.at {
            break;
        }
        cursor.at = next;
    }
    cursor.byte(cursor.at)
}

/// The bytes a visual mode selects with its ends at bytes `anchor` and `head` of `text`: both
/// ends' characters and those between, or their whole lines with the line breaks when `line`.
pub fn visual_range(text: &str, anchor: usize, head: usize, line: bool) -> std::ops::Range<usize> {
    let first = anchor.min(head).min(text.len());
    let last = anchor.max(head).min(text.len());
    if line {
        let start = text[..first].rfind('\n').map_or(0, |i| i + 1);
        let end = text[last..].find('\n').map_or(text.len(), |i| last + i + 1);
        return start..end;
    }
    let end = last + text[last..].chars().next().map_or(0, char::len_utf8);
    first..end
}

/// An operator: what is done to the text a motion, a text object, or a selection covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operator {
    /// `d`: deletes the text.
    Delete,
    /// `c`: deletes the text and enters insert mode, keeping a whole line's line break.
    Change,
    /// `y`: copies the text.
    Yank,
    /// `>`: indents the lines by one level.
    Indent,
    /// `<`: takes one level of indentation from the lines.
    Outdent,
    /// `gu`: lowercases the text.
    Lowercase,
    /// `gU`: uppercases the text.
    Uppercase,
    /// `g~`: swaps the case of each letter.
    ToggleCase,
    /// `gc`: comments the lines out, or back in when all are.
    Comment,
    /// `=`: indents the lines from the line above them and their brackets.
    Reindent,
}

impl Operator {
    /// Whether the operator changes the text.
    pub fn edits(self) -> bool {
        self != Operator::Yank
    }

    /// Whether the operator works on the whole lines of what it covers.
    pub fn linewise(self) -> bool {
        matches!(
            self,
            Operator::Indent | Operator::Outdent | Operator::Comment | Operator::Reindent
        )
    }
}

/// One level of indentation in the file at `path` holding `text`: a tab when more of its lines
/// start with one than with spaces, else as many spaces (from 2 to 8) as most of its lines that
/// are indented further than the one before are indented by. A file with nothing indented has its
/// language's usual one.
pub fn indent_unit(path: &Path, text: &str) -> String {
    /// The lines read, which is enough to tell.
    const READ: usize = 5000;
    let (mut tabs, mut spaces) = (0, 0);
    // The line before's: none for the first, as `text` may be from the middle of a file.
    let mut before = None;
    // How many lines are indented by 2 to 8 more than the one before.
    let mut steps = [0; 7];
    let mut least = usize::MAX;
    for line in text.lines().take(READ) {
        let code = line.trim_start_matches([' ', '\t']);
        // Lines of a block comment are a space further than its start.
        if code.is_empty() || code.starts_with('*') {
            continue;
        }
        if line.starts_with('\t') {
            tabs += 1;
            continue;
        }
        let indent = line.len() - code.len();
        if indent > 0 {
            spaces += 1;
            least = least.min(indent);
        }
        if let Some(step) = indent
            .checked_sub(before.unwrap_or(indent))
            .filter(|step| *step > 0)
        {
            steps[step.clamp(2, 8) - 2] += 1;
        }
        before = Some(indent);
    }
    if tabs > spaces {
        return "\t".into();
    }
    // The least of those as common.
    let step = (0..steps.len()).rev().max_by_key(|step| steps[*step]);
    match step.filter(|step| steps[*step] > 0) {
        // One line is not enough to go against the least indented one.
        Some(step) if steps[step] == 1 && least % (step + 2) != 0 => " ".repeat(least.clamp(2, 8)),
        Some(step) => " ".repeat(step + 2),
        None => usual_indent(path).into(),
    }
}

/// One level of indentation as files named like `path` usually have it.
fn usual_indent(path: &Path) -> &'static str {
    let name = path.file_name().and_then(|name| name.to_str());
    let extension = path.extension().and_then(|extension| extension.to_str());
    match (name.unwrap_or_default(), extension.unwrap_or_default()) {
        ("Makefile" | "makefile" | "GNUmakefile" | "go.mod" | "go.work", _) | (_, "go" | "mk") => {
            "\t"
        }
        (
            _,
            "yml" | "yaml" | "json" | "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "css" | "scss"
            | "html" | "vue" | "svelte" | "rb" | "lua" | "nix" | "tf" | "ex" | "exs" | "dart",
        ) => "  ",
        _ => "    ",
    }
}

/// What `operator` puts in place of `covered` (whole lines for indenting, with their breaks),
/// for the operators that rewrite text: `None` for the others. Indenting adds `unit` to each
/// line that is not empty; outdenting takes up to one `unit` of leading blanks, a tab counting
/// as a whole one.
pub fn rewrite(covered: &str, operator: Operator, unit: &str) -> Option<String> {
    let swap = |c: char| -> String {
        match (c.is_lowercase(), c.is_uppercase()) {
            (true, _) => c.to_uppercase().collect(),
            (_, true) => c.to_lowercase().collect(),
            _ => c.into(),
        }
    };
    Some(match operator {
        Operator::Lowercase => covered.to_lowercase(),
        Operator::Uppercase => covered.to_uppercase(),
        Operator::ToggleCase => covered.chars().map(swap).collect(),
        Operator::Indent => covered
            .split_inclusive('\n')
            .map(
                |line| match line.trim_end_matches(['\n', '\r']).is_empty() {
                    true => line.to_owned(),
                    false => format!("{unit}{line}"),
                },
            )
            .collect(),
        Operator::Outdent => {
            let width = unit.len().max(1);
            covered
                .split_inclusive('\n')
                .map(|line| {
                    let cut = match line.starts_with('\t') {
                        true => 1,
                        false => line.len() - line.trim_start_matches(' ').len(),
                    };
                    &line[cut.min(width)..]
                })
                .collect()
        }
        Operator::Delete
        | Operator::Change
        | Operator::Yank
        | Operator::Comment
        | Operator::Reindent => return None,
    })
}

/// The line (from 0) and character column of byte `at` of `text`.
pub fn line_column(text: &str, at: usize) -> (usize, usize) {
    let before = &text[..at.min(text.len())];
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    (
        before.matches('\n').count(),
        before[start..].chars().count(),
    )
}

/// `end`, a line break's byte in `text`, or the `\r` before it when the line ends with `\r\n`.
/// The line break new lines by the line `at` is in take: `\r\n` when that line ends in one,
/// or, ending the text without one, when the line before does.
fn newline_at(text: &str, at: usize) -> &'static str {
    let at = at.min(text.len());
    let end = text[at..].find('\n').map(|n| at + n);
    let crlf = match end {
        Some(end) => text[..end].ends_with('\r'),
        None => {
            let start = text[..at].rfind('\n');
            start.is_some_and(|i| text[..i].ends_with('\r'))
        }
    };
    match crlf {
        true => "\r\n",
        false => "\n",
    }
}

fn before_cr(text: &str, end: usize) -> usize {
    match end > 0 && text[..end].ends_with('\r') && text[end..].starts_with('\n') {
        true => end - 1,
        false => end,
    }
}

/// The byte of character `column` of line `line` of `text`, or the line's end (before a
/// `\r\n`) when it is shorter; `None` past the last line.
pub fn line_byte(text: &str, line: usize, column: usize) -> Option<usize> {
    let start = match line {
        0 => 0,
        line => text.match_indices('\n').nth(line - 1)?.0 + 1,
    };
    let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
    let end = before_cr(text, end).max(start);
    Some(
        text[start..end]
            .char_indices()
            .nth(column)
            .map_or(end, |(i, _)| start + i),
    )
}

/// Where `j` and `k` put the cursor in line `line` of `text` for the column they keep:
/// character `column`, or the line's last character when it is shorter (`usize::MAX` for the
/// last, as after `$`); `None` past the last line.
pub fn line_place(text: &str, line: usize, column: usize) -> Option<usize> {
    let at = line_byte(text, line, column)?;
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    if at == start || text[at..].chars().next().is_some_and(|c| c != '\n') {
        return Some(at);
    }
    let last = |i: usize| {
        text[..i]
            .char_indices()
            .next_back()
            .map_or(start, |(j, _)| j)
    };
    let at = last(at);
    // Not on the `\r` of a CRLF line break.
    Some(match text[at..].starts_with('\r') && at > start {
        true => last(at),
        false => at,
    })
}

/// A block visual selection from byte `anchor` to byte `head` of `text`: for each line from
/// the first's to the last's, the bytes of its characters between the two columns, both in.
/// A line too short to reach the left column has an empty range at its end. With `to_end`
/// (after `$`), each line's range runs to its own end.
pub fn block_ranges(
    text: &str,
    anchor: usize,
    head: usize,
    to_end: bool,
) -> Vec<std::ops::Range<usize>> {
    let (a, b) = (line_column(text, anchor), line_column(text, head));
    let (left, right) = (a.1.min(b.1), a.1.max(b.1));
    (a.0.min(b.0)..=a.0.max(b.0))
        .filter_map(|line| {
            let start = line_byte(text, line, left)?;
            // After `$`, each line to its own end.
            let end = line_byte(text, line, if to_end { usize::MAX } else { right + 1 })?;
            Some(start..end)
        })
        .collect()
}

/// `=` over the whole lines `range` of `text`: each line not blank gets the indentation of the
/// line not blank above it, a `unit` more when that one ends with an opening bracket, and a
/// `unit` less when it starts with a closing one. Blank lines are emptied. The new text of the
/// lines.
pub fn reindent(text: &str, range: std::ops::Range<usize>, unit: &str) -> String {
    let indent_of = |line: &str| line[..line.len() - line.trim_start().len()].to_owned();
    let mut above = text[..range.start]
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .map(|line| (indent_of(line), line.trim_end().to_owned()));
    let mut out = String::with_capacity(range.len());
    for line in text[range].split_inclusive('\n') {
        let end = &line[line.trim_end_matches(['\n', '\r']).len()..];
        let body = line.trim();
        if body.is_empty() {
            out.push_str(end);
            continue;
        }
        let mut indent = match &above {
            None => String::new(),
            Some((indent, last)) if last.ends_with(['{', '(', '[']) => format!("{indent}{unit}"),
            Some((indent, _)) => indent.clone(),
        };
        if body.starts_with(['}', ')', ']']) {
            match indent.strip_suffix(unit) {
                Some(less) => indent.truncate(less.len()),
                None => indent.clear(),
            }
        }
        out.push_str(&indent);
        out.push_str(body);
        out.push_str(end);
        above = Some((indent, body.to_owned()));
    }
    out
}

/// A text object: what `iw`, `a(`, `i"` and the like cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Object {
    /// `w`: a word, a run of punctuation, or a run of blanks.
    Word,
    /// `W`: a run of characters that are not blank, or a run of blanks.
    BigWord,
    /// A string between two of these quotes, in one line.
    Quote(char),
    /// A block between these brackets, which nest.
    Pair(char, char),
    /// `p`: the lines of the cursor's paragraph (or run of blank lines), whole lines.
    Paragraph,
    /// `t`: the inside of an XML or HTML element, between its tags.
    Tag,
}

impl Object {
    /// Whether the object is whole lines.
    pub fn linewise(self) -> bool {
        self == Object::Paragraph
    }
}

/// The lines of a text, for the runs of them that are all blank or all not.
struct Lines<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    fn new(text: &'a str) -> Self {
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .filter(|&i| i < text.len() || i == 0)
            .collect();
        Self { text, starts }
    }

    fn at(&self, byte: usize) -> usize {
        (self.starts.partition_point(|&start| start <= byte)).saturating_sub(1)
    }

    fn end_of(&self, line: usize) -> usize {
        (self.starts.get(line + 1).copied()).unwrap_or(self.text.len())
    }

    fn blank(&self, line: usize) -> bool {
        self.text[self.starts[line]..self.end_of(line)]
            .trim()
            .is_empty()
    }

    /// The last line of the run `line` is in, or the first with `back`.
    fn run_end(&self, mut line: usize, back: bool) -> usize {
        let kind = self.blank(line);
        while let Some(next) = self.next(line, back).filter(|&n| self.blank(n) == kind) {
            line = next;
        }
        line
    }

    /// The line after `line`, or before it with `back`.
    fn next(&self, line: usize, back: bool) -> Option<usize> {
        match back {
            true => line.checked_sub(1),
            false => Some(line + 1).filter(|&next| next < self.starts.len()),
        }
    }
}

/// `ip` and `ap`: the whole lines of the paragraph (a run of lines that are all blank or all
/// not) the line at `at` is in, then the count's next runs. With `around`, the count's
/// paragraphs each with the blank lines after it, or before it from a blank line; with none
/// after the last, those before the first. `None` when there are fewer.
fn paragraph(text: &str, at: usize, around: bool, count: usize) -> Option<std::ops::Range<usize>> {
    let lines = Lines::new(text);
    let here = lines.at(at);
    let mut first = lines.run_end(here, true);
    let mut last = lines.run_end(here, false);
    let on = |last: usize| Some(lines.run_end(lines.next(last, false)?, false));
    let blanks = around && lines.blank(here);
    for _ in 1..count {
        last = on(last)?;
        if around {
            last = on(last)?;
        }
    }
    if around {
        last = match blanks {
            true => on(last)?,
            false => on(last).unwrap_or(last),
        };
        if !blanks
            && !lines.blank(last)
            && let Some(before) = lines.next(first, true)
        {
            first = lines.run_end(before, true);
        }
    }
    Some(lines.starts[first]..lines.end_of(last))
}

/// `ip` and `ap` in a visual mode with lines selected up to the one at `head`: the byte its
/// moving end goes to, `count` paragraphs further, or before with `back`.
fn more_paragraphs(
    text: &str,
    head: usize,
    back: bool,
    around: bool,
    count: usize,
) -> Option<usize> {
    let lines = Lines::new(text);
    let mut line = lines.at(head);
    for _ in 0..count {
        line = lines.run_end(lines.next(line, back)?, back);
        if around && let Some(next) = lines.next(line, back) {
            line = lines.run_end(next, back);
        }
    }
    Some(lines.starts[line])
}

/// Whether a blank is at byte `at` of `text`, in its line.
fn blank_at(text: &str, at: usize) -> bool {
    let next = text[at..].chars().next();
    !ends_line(text, at) && next.is_some_and(|c| kind(c) == Kind::Space)
}

/// Whether a blank is before byte `at` of `text`, in its line.
fn blank_before(text: &str, at: usize) -> bool {
    let last = text[..at].chars().next_back();
    last.is_some_and(|c| c != '\n' && kind(c) == Kind::Space)
}

/// Whether byte `at` of `text` ends its line: its line break, or the text's end.
fn ends_line(text: &str, at: usize) -> bool {
    let rest = &text[at..];
    rest.is_empty() || rest.starts_with('\n') || rest.starts_with("\r\n")
}

/// Whether the line at byte `at` of `text`, its start, is empty.
fn empty_line(text: &str, at: usize) -> bool {
    starts_line(text, at) && ends_line(text, at)
}

/// The start of the line after byte `at` of `text`, a line's end.
fn line_after(text: &str, at: usize) -> Option<usize> {
    let next = at + text[at..].find('\n')? + 1;
    (next < text.len()).then_some(next)
}

/// The end of the characters like the one at byte `at` of `text`, in its line. Punctuation is
/// like a word's characters when `big`, here and in what follows.
fn run_after(text: &str, at: usize, big: bool) -> usize {
    let mut chars = text[at..].char_indices();
    match chars.next() {
        Some((_, first)) if !ends_line(text, at) => chars
            .find(|&(i, c)| kind_as(c, big) != kind_as(first, big) || ends_line(text, at + i))
            .map_or(text.len(), |(i, _)| at + i),
        _ => at,
    }
}

/// The start of the characters like the one before byte `at` of `text`, in its line.
fn run_before(text: &str, at: usize, big: bool) -> usize {
    let mut chars = text[..at].char_indices().rev();
    match chars.next() {
        Some((start, last)) if last != '\n' => chars
            .take_while(|&(_, c)| c != '\n' && kind_as(c, big) == kind_as(last, big))
            .last()
            .map_or(start, |(i, _)| i),
        _ => at,
    }
}

/// The end of the blanks at byte `at` of `text`, over line ends too, and of the word after them.
/// An empty line past the first one ends them as a word does. `None` when no word follows.
fn blanks_and_word(text: &str, mut at: usize, big: bool) -> Option<usize> {
    loop {
        if blank_at(text, at) {
            at = run_after(text, at, big);
        }
        if !ends_line(text, at) {
            return Some(run_after(text, at, big));
        }
        at = line_after(text, at)?;
        if empty_line(text, at) {
            return Some(at);
        }
    }
}

/// The end of what one more `iw`, or `aw` with `around`, takes after byte `end` of `text`: a
/// run of one kind of character, or a word and the blanks around it. An empty line is one too.
fn word_after(text: &str, end: usize, around: bool, big: bool) -> Option<usize> {
    let from = match ends_line(text, end) {
        true => line_after(text, end)?,
        false => end,
    };
    if !around {
        return Some(run_after(text, from, big));
    }
    if blank_at(text, from) || ends_line(text, from) {
        return blanks_and_word(text, from, big);
    }
    let end = run_after(text, from, big);
    Some(match blank_at(text, end) {
        true => run_after(text, end, big),
        false => end,
    })
}

/// [`word_after`] the other way: the start of what one more takes before byte `start`.
fn word_before(text: &str, start: usize, around: bool, big: bool) -> Option<usize> {
    // Over a line's start to the end of the one before.
    let over = |at: usize| match starts_line(text, at) {
        true => Some(before_cr(text, at.checked_sub(1)?)),
        false => Some(at),
    };
    let from = over(start)?;
    if !around {
        return Some(run_before(text, from, big));
    }
    if !blank_before(text, from) && !starts_line(text, from) {
        let word = run_before(text, from, big);
        return Some(match blank_before(text, word) {
            true => run_before(text, word, big),
            false => word,
        });
    }
    let mut at = from;
    loop {
        if blank_before(text, at) {
            at = run_before(text, at, big);
        }
        if !starts_line(text, at) {
            return Some(run_before(text, at, big));
        }
        at = over(at)?;
        if starts_line(text, at) {
            return Some(at);
        }
    }
}

/// `iw` and `aw`, or `iW` and `aW` when `big`, at byte `at` of `text`: the run of characters of
/// one kind there, then the count's next ones; with `around`, the word there with the blanks
/// after it, else before it, or the blanks there with the word after them, then the count's
/// next. They go on in the lines after. `None` when there are fewer.
fn words(
    text: &str,
    at: usize,
    around: bool,
    count: usize,
    big: bool,
) -> Option<std::ops::Range<usize>> {
    let same = |start: usize| start < at && run_after(text, start, big) > at;
    let start = Some(run_before(text, at, big))
        .filter(|&start| same(start))
        .unwrap_or(at);
    let blanks = blank_at(text, start) || ends_line(text, start);
    let mut end = match (around, blanks) {
        (true, true) => blanks_and_word(text, start, big)?,
        (true, false) => word_after(text, start, true, big)?,
        (false, _) => run_after(text, start, big),
    };
    for _ in 1..count {
        end = word_after(text, end, around, big)?;
    }
    // A line's indentation is not the blanks before its first word.
    let before = run_before(text, start, big);
    let spaced = around && !blanks && !blank_before(text, end);
    match spaced && blank_at(text, before) && !starts_line(text, before) {
        true => Some(before..end),
        false => Some(start..end),
    }
}

/// An XML or HTML tag in `text`: its bytes, name, and whether it closes an element.
struct Tag<'a> {
    range: std::ops::Range<usize>,
    name: &'a str,
    closing: bool,
}

/// The opening and closing tags in `text`; not self-closing ones, comments, or declarations.
fn tags(text: &str) -> Vec<Tag<'_>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(open) = text[from..].find('<').map(|i| from + i) {
        let Some(close) = text[open..].find('>').map(|i| open + i) else {
            break;
        };
        from = open + 1;
        let inside = &text[open + 1..close];
        let (closing, inside) = match inside.strip_prefix('/') {
            Some(rest) => (true, rest),
            None => (false, inside),
        };
        let name_end = inside
            .find(|c: char| !(c.is_alphanumeric() || "-_:.".contains(c)))
            .unwrap_or(inside.len());
        let name = &inside[..name_end];
        let starts_well = name.chars().next().is_some_and(char::is_alphabetic);
        if !starts_well || inside.ends_with('/') {
            continue;
        }
        found.push(Tag {
            range: open..close + 1,
            name,
            closing,
        });
        from = close + 1;
    }
    found
}

/// `it` and `at`: the `count`th element around byte `at` of `text`, inside its tags or with
/// them. An element's tags count as in it.
fn tag_object(text: &str, at: usize, around: bool, count: usize) -> Option<std::ops::Range<usize>> {
    let mut open: Vec<&Tag> = Vec::new();
    let mut elements = Vec::new();
    let all = tags(text);
    for tag in &all {
        if !tag.closing {
            open.push(tag);
            continue;
        }
        // Closes the nearest open tag of its name, and any left open inside it.
        if let Some(i) = open.iter().rposition(|o| o.name == tag.name) {
            let start = open[i];
            open.truncate(i);
            elements.push((start.range.clone(), tag.range.clone()));
        }
    }
    let mut around_cursor: Vec<_> = elements
        .into_iter()
        .filter(|(start, end)| start.start <= at && at < end.end)
        .collect();
    // Innermost first.
    around_cursor.sort_by_key(|(start, end)| end.end - start.start);
    let (start, end) = around_cursor.get(count.max(1) - 1)?;
    Some(match around {
        true => start.start..end.end,
        false => start.end..end.start,
    })
}

/// The bytes of `text` text object `object` covers at byte `at`, inside it or with `around`
/// its delimiters too (for a word, the blanks after it, else before it). The `count` takes as many
/// words or paragraphs, and the `count`th pair around the cursor (or the one it is on), else with
/// no pair around it the next one after it, or the `count`th one in; a quote, the pair around the
/// cursor in its line, else the next one in the line. `None` when there is none, or fewer words.
pub fn object_range(
    text: &str,
    at: usize,
    object: Object,
    around: bool,
    count: Option<usize>,
) -> Option<std::ops::Range<usize>> {
    let at = at.min(text.len());
    let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    match object {
        Object::Word | Object::BigWord => {
            let big = object == Object::BigWord;
            words(text, at, around, count.unwrap_or(1), big)
        }
        Object::Quote(quote) => {
            let line = &text[line_start..line_end];
            let mut quotes = Vec::new();
            let mut escaped = false;
            for (i, c) in line.char_indices() {
                if c == quote && !escaped {
                    quotes.push(line_start + i);
                }
                escaped = c == '\\' && !escaped;
            }
            let (open, close) = quotes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[open, close]| (open, close))
                .find(|&(open, close)| open <= at && at <= close)
                .or_else(|| {
                    // The next string in the line.
                    let first = quotes.iter().position(|&q| q > at)?;
                    Some((*quotes.get(first)?, *quotes.get(first + 1)?))
                })?;
            let quoted = open..close + quote.len_utf8();
            if !around {
                // As in vim, `2i"` is the string with its quotes.
                return Some(match count > Some(1) {
                    true => quoted,
                    false => open + quote.len_utf8()..close,
                });
            }
            let blank = [' ', '\t'];
            let after = &text[quoted.end..line_end];
            let before = text[line_start..open].trim_end_matches(blank);
            Some(match after.starts_with(blank) {
                true => open..line_end - after.trim_start_matches(blank).len(),
                false => line_start + before.len()..quoted.end,
            })
        }
        Object::Paragraph => paragraph(text, at, around, count.unwrap_or(1).max(1)),
        Object::Tag => tag_object(text, at, around, count.unwrap_or(1)),
        Object::Pair(open, close) => {
            // Back to the `count`th unclosed opening bracket, counting one the cursor is on
            // (and on a closing one, its pair: the scan starts before it).
            let count = count.unwrap_or(1).max(1);
            let mut depth = 0;
            let mut found = 0;
            let mut start = None;
            let from = match text[at..].starts_with(open) {
                true => at + open.len_utf8(),
                false => at,
            };
            for (i, c) in text[..from].char_indices().rev() {
                if c == close {
                    depth += 1;
                } else if c == open {
                    if depth == 0 {
                        found += 1;
                        if found == count {
                            start = Some(i);
                            break;
                        }
                    } else {
                        depth -= 1;
                    }
                }
            }
            // With none around the cursor, on to one that opens after it: each one further is
            // inside the last.
            if found == 0 {
                let after = Cursor::new(text, at).next(at).min(text.len());
                depth = 0;
                for (i, c) in text[after..].char_indices() {
                    if c == close {
                        depth += 1;
                    } else if c == open && depth > 0 {
                        depth -= 1;
                    } else if c == open {
                        found += 1;
                        if found == count {
                            start = Some(after + i);
                            break;
                        }
                    }
                }
            }
            let start = start?;
            let mut depth = 0;
            let body = start + open.len_utf8();
            let end = text[body..].char_indices().find_map(|(i, c)| {
                if c == open {
                    depth += 1;
                } else if c == close {
                    if depth == 0 {
                        return Some(body + i);
                    }
                    depth -= 1;
                }
                None
            })?;
            if around {
                return Some(start..end + close.len_utf8());
            }
            // As in vim, a block whose brackets end and start lines is its lines between them:
            // the line break after the opening one and the indent before the closing one are
            // left out.
            let from = match &text[body..end] {
                t if t.starts_with("\r\n") => body + 2,
                t if t.starts_with('\n') => body + 1,
                _ => body,
            };
            let close_line = text[..end].rfind('\n').map_or(0, |i| i + 1);
            let indent = text[close_line..end].chars().all(|c| c == ' ' || c == '\t');
            let to = match close_line > from && indent {
                // The line break before the closing line stays unless whole lines are taken.
                true if starts_line(text, from) => close_line,
                true => close_line - 1 - usize::from(text[..close_line - 1].ends_with('\r')),
                false => end,
            };
            Some(from..to.max(from))
        }
    }
}

/// The last character that `range` of `text`, which `object` gave, covers, where a visual mode's
/// cursor goes: an empty line that words end on is one.
pub fn last_in(text: &str, object: Object, range: &std::ops::Range<usize>) -> usize {
    if matches!(object, Object::Word | Object::BigWord)
        && range.end > range.start
        && empty_line(text, range.end)
        && !text[range.end..].is_empty()
    {
        return range.end;
    }
    text[..range.end]
        .char_indices()
        .next_back()
        .map_or(range.start, |(i, _)| i.max(range.start))
}

/// Whether deleting `range` of `text`, over more than a line, takes its whole lines, as in vim
/// (`:help d-special`): nothing else is in them.
fn takes_lines(text: &str, range: &std::ops::Range<usize>) -> bool {
    let blank = |c: char| c == ' ' || c == '\t';
    let start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let end = text[range.end..]
        .find('\n')
        .map_or(text.len(), |i| range.end + i);
    text[range.clone()].contains('\n')
        && text[start..range.start].chars().all(blank)
        && text[range.end..before_cr(text, end).max(range.end)]
            .chars()
            .all(blank)
}

/// What a visual mode selects, from `anchor` to `head`, once text object `object` is typed in it:
/// the object, or with more than a character (or for paragraphs, a line) selected the count's
/// words or paragraphs further on that way. An object with its delimiters that is selected gives
/// way to the one around it. `None` when there is none.
pub fn select_object(
    text: &str,
    (anchor, head): (usize, usize),
    object: Object,
    around: bool,
    count: Option<usize>,
) -> Option<(usize, usize)> {
    let times = count.unwrap_or(1).max(1);
    let back = head < anchor;
    let lines = text[anchor.min(head)..anchor.max(head)].contains('\n');
    match object {
        Object::Word | Object::BigWord if anchor != head => {
            let big = object == Object::BigWord;
            let mut to = match back {
                true => head,
                false => head + text[head..].chars().next().map_or(0, char::len_utf8),
            };
            // An empty line selected is taken with its line break.
            if !back && ends_line(text, head) {
                to = head;
            }
            for _ in 0..times {
                to = match back {
                    true => word_before(text, to, around, big)?,
                    false => word_after(text, to, around, big)?,
                };
            }
            let head = match back {
                true => to,
                false => last_in(text, object, &(anchor..to)),
            };
            return Some((anchor, head));
        }
        Object::Paragraph if lines => {
            let head = more_paragraphs(text, head, back, around, times)?;
            return Some((anchor, head));
        }
        _ => {}
    }
    let mut range = object_range(text, head, object, around, count)?;
    let selected = anchor.min(head)..anchor.max(head);
    let nests = matches!(object, Object::Pair(..) | Object::Tag);
    let last = last_in(text, object, &range);
    // What is selected already is taken again: on to what is around it. A single character is where
    // the visual mode was begun.
    let grows = range.start == selected.start && last == selected.end;
    if nests && grows && (around || anchor != head) {
        range = object_range(text, head, object, around, Some(times + 1))?;
    }
    (!range.is_empty()).then(|| (range.start, last_in(text, object, &range)))
}

/// Whether byte `at` of `text` starts a line.
fn starts_line(text: &str, at: usize) -> bool {
    at == 0 || text[..at].ends_with('\n')
}

/// Whether `range` of `text` is whole lines: it is not empty, and starts and ends at the starts
/// of lines (or the text's end after a line break).
pub fn whole_lines_in(text: &str, range: &std::ops::Range<usize>) -> bool {
    !range.is_empty() && starts_line(text, range.start) && text[..range.end].ends_with('\n')
}

/// An exclusive range from byte `first` to `end` of `text`, as an operator covers it
/// (`:help exclusive`): one ending at the start of a line after `first`'s ends at the end of
/// the line before instead, and is whole lines when `first` is at or before its line's first
/// character that is not blank.
fn exclusive(
    text: &str,
    first: usize,
    end: usize,
    operator: Operator,
) -> (std::ops::Range<usize>, bool) {
    if end <= first || !starts_line(text, end) {
        return (first..end, false);
    }
    let line_start = text[..first].rfind('\n').map_or(0, |i| i + 1);
    if text[line_start..first]
        .chars()
        .all(|c| c == ' ' || c == '\t')
    {
        return (line_range(text, first, end - 1, operator), true);
    }
    let end = end - 1 - usize::from(text[..end - 1].ends_with('\r'));
    (first..end.max(first), false)
}

/// `range` of `text`, which `operator` covers, and whether it is whole lines: a deletion over
/// more than a line that leaves only blanks takes those lines.
fn with_lines(
    text: &str,
    (range, line): (std::ops::Range<usize>, bool),
    operator: Operator,
) -> (std::ops::Range<usize>, bool) {
    match !line && operator == Operator::Delete && takes_lines(text, &range) {
        true => (line_range(text, range.start, range.end, operator), true),
        false => (range, line),
    }
}

/// The bytes of `text` an operator covers with text object `object` at byte `at`, and whether
/// they are whole lines: a paragraph's, an inner block's that has whole lines, and those a
/// deletion leaves only blanks in. `None` when there is no such object.
pub fn operator_object(
    text: &str,
    at: usize,
    object: Object,
    around: bool,
    count: Option<usize>,
    operator: Operator,
) -> Option<(std::ops::Range<usize>, bool)> {
    let range = object_range(text, at, object, around, count)?;
    let line = match object {
        // As vim's rule for exclusive motions makes it.
        Object::Pair(..) if !around && whole_lines_in(text, &range) => true,
        _ => object.linewise() || operator == Operator::Delete && takes_lines(text, &range),
    };
    Some(match line {
        true => {
            let last = last_in(text, object, &range);
            (line_range(text, range.start, last, operator), true)
        }
        false => (range, false),
    })
}

/// The bytes of `text` an operator covers with `motion` from byte `at`, done `count` times,
/// and whether they are whole lines. Line motions (`j`, `k`, `gg`, `G`, `+`, `-`, `_`) cover
/// whole lines, `e`, `$` and `%` cover the character they end on, and the others stop before it.
/// As in vim, `w` stops at its line's end, `cw` on a word is `ce`, and a deletion over more than
/// a line that leaves only blanks takes those lines.
pub fn motion_range(
    text: &str,
    at: usize,
    motion: Motion,
    count: Option<usize>,
    operator: Operator,
) -> (std::ops::Range<usize>, bool) {
    let covered = motion_covers(text, at, motion, count, operator);
    with_lines(text, covered, operator)
}

/// [`motion_range`] before a deletion's whole lines.
fn motion_covers(
    text: &str,
    at: usize,
    motion: Motion,
    count: Option<usize>,
    operator: Operator,
) -> (std::ops::Range<usize>, bool) {
    let at = at.min(text.len());
    if motion_fails(text, at, motion, count) {
        return (at..at, false);
    }
    let next_char = |i: usize| text[i..].chars().next();
    // A line's end: its line break, `\r\n` as one, or `i` within one.
    let line_end = |i: usize| {
        let end = text[i..].find('\n').map_or(text.len(), |n| i + n);
        before_cr(text, end).max(i)
    };
    match motion {
        Motion::Up
        | Motion::Down
        | Motion::FileStart
        | Motion::FileEnd
        | Motion::LineBelow
        | Motion::LineAbove
        | Motion::LineOn => {
            let to = apply(text, at, motion, count);
            return (line_range(text, at, to, operator), true);
        }
        // `l` does not stop on the line's last character here: `dl` deletes it.
        Motion::Right => {
            let end = text[at..line_end(at)]
                .char_indices()
                .nth(count.unwrap_or(1).max(1))
                .map_or(line_end(at), |(i, _)| at + i);
            return (at..end, false);
        }
        Motion::NextWord | Motion::NextBigWord
            if operator == Operator::Change
                && next_char(at).is_some_and(|c| kind(c) != Kind::Space) =>
        {
            // The end of the word the cursor is in, then of the count's next words.
            let big = motion == Motion::NextBigWord;
            let same = kind_as(next_char(at).unwrap_or(' '), big);
            let mut last = at;
            for (i, c) in text[at..].char_indices() {
                if kind_as(c, big) != same {
                    break;
                }
                last = at + i;
            }
            let more = count.unwrap_or(1).max(1) - 1;
            if more > 0 {
                let end = match big {
                    true => Motion::BigWordEnd,
                    false => Motion::WordEnd,
                };
                last = apply(text, last, end, Some(more));
            }
            return (at..last + next_char(last).map_or(0, char::len_utf8), false);
        }
        // Up to the text's end, not its last character.
        Motion::SentenceForward | Motion::SentenceBack => {
            let forward = motion == Motion::SentenceForward;
            let cursor = Cursor::new(text, at);
            let to = cursor.sentence(forward, count.unwrap_or(1).max(1));
            let to = to.unwrap_or(at);
            return exclusive(text, at.min(to), at.max(to), operator);
        }
        _ => {}
    }
    let to = apply(text, at, motion, count);
    let (first, last) = (at.min(to), at.max(to));
    let inclusive = matches!(
        motion,
        Motion::WordEnd
            | Motion::BigWordEnd
            | Motion::WordEndBack
            | Motion::BigWordEndBack
            | Motion::LineEnd
            | Motion::MatchingBracket
            | Motion::Find { forward: true, .. }
    );
    // A motion that runs into the text's end stops on its last character: `dw` on the last
    // word and `d}` in the last paragraph take that character too.
    let cursor = Cursor::new(text, 0);
    // Where the count's last step begins.
    let before_last = match count.unwrap_or(1) {
        0 | 1 => at,
        n => apply(text, at, motion, Some(n - 1)),
    };
    let ran_out = to == cursor.rest(text.len())
        && match motion {
            Motion::NextWord | Motion::NextBigWord => {
                let big = motion == Motion::NextBigWord;
                let started = cursor.kind_of(to, big).is_some_and(|k| k != Kind::Space)
                    && cursor
                        .prev(to)
                        .is_none_or(|p| cursor.kind_of(p, big) != cursor.kind_of(to, big));
                (to > at && !started) || to == before_last
            }
            Motion::ParagraphForward => !cursor.empty_line(to),
            _ => false,
        };
    let mut end = match next_char(last) {
        Some(c) if (inclusive || ran_out) && c != '\n' && line_end(last) != last => {
            last + c.len_utf8()
        }
        _ => last,
    };
    if matches!(motion, Motion::NextWord | Motion::NextBigWord) {
        // The last word of a line ends there, as far as the count's last step goes: `2dw` from
        // an empty line takes the line break and the next word too.
        // A count that is too large, up to an empty last line, leaves that line.
        if to > at && to == before_last && cursor.empty_line(to) {
            return exclusive(text, at, to, operator);
        }
        end = end.min(line_end(before_last));
        // `dw` on an empty line deletes it, but not on the last one, where it goes nowhere.
        let break_len = match &text[first..] {
            rest if rest.starts_with('\n') => 1,
            rest if rest.starts_with("\r\n") => 2,
            _ => 0,
        };
        let empty = break_len > 0 && (first == 0 || text[..first].ends_with('\n'));
        let last = first + break_len >= text.len();
        if empty && !last && before_last == first && operator == Operator::Delete {
            return (first..first + break_len, true);
        }
        return (first..end, false);
    }
    match inclusive {
        true => (first..end, false),
        false => exclusive(text, first, end, operator),
    }
}

/// Whether `motion` from byte `at` fails, as vim's does, so that an operator with it does
/// nothing: `f` `t` `F` `T` with no such character in the line, `%` with no bracket, `j` or `+`
/// on the last line, `k` or `-` on the first, `(` `)` `{` `}` with fewer sentences or paragraphs,
/// `$` with a count on the last line, and `ge` at the text's start.
pub fn motion_fails(text: &str, at: usize, motion: Motion, count: Option<usize>) -> bool {
    let cursor = Cursor::new(text, at.min(text.len()));
    match motion {
        Motion::Find {
            target,
            forward,
            till,
            again,
        } => {
            let count = count.unwrap_or(1).max(1);
            find_at(&cursor, target, forward, till, again, count).is_none()
        }
        Motion::MatchingBracket | Motion::Up | Motion::Down => {
            apply(text, at, motion, count) == cursor.at
        }
        Motion::LineBelow => cursor.in_last_line(),
        Motion::LineEnd => count > Some(1) && cursor.in_last_line(),
        Motion::LineAbove => cursor.line_start(cursor.at) == 0,
        Motion::LineOn if count > Some(1) => motion_fails(text, at, Motion::LineBelow, None),
        Motion::SentenceForward | Motion::SentenceBack => {
            let forward = motion == Motion::SentenceForward;
            cursor
                .sentence(forward, count.unwrap_or(1).max(1))
                .is_none()
        }
        Motion::ParagraphForward | Motion::ParagraphBack => {
            let forward = motion == Motion::ParagraphForward;
            cursor
                .paragraph(forward, count.unwrap_or(1).max(1))
                .is_none()
        }
        Motion::WordEndBack | Motion::BigWordEndBack => {
            let big = motion == Motion::BigWordEndBack;
            cursor.no_word_before(big, count.unwrap_or(1).max(1))
        }
        // From an empty first line there is nowhere to go, though a word there ends the count.
        Motion::PreviousWord | Motion::PreviousBigWord => {
            let before = count.filter(|&n| n > 1).map(|n| n - 1);
            cursor.empty_line(0) && before.is_some_and(|n| apply(text, at, motion, Some(n)) == 0)
        }
        _ => false,
    }
}

/// The text of whole lines an operator took, as a register keeps it: ending in a line break.
/// The last line of a text that does not end in one is taken with the break before it, which
/// moves to its end.
pub fn whole_lines(taken: &str) -> String {
    if taken.ends_with('\n') {
        return taken.to_owned();
    }
    let (rest, eol) = match taken.strip_prefix("\r\n") {
        Some(rest) => (rest, "\r\n"),
        None => match taken.strip_prefix('\n') {
            Some(rest) => (rest, "\n"),
            None => (taken, "\n"),
        },
    };
    format!("{rest}{eol}")
}

/// What an operator covers from the cursor to a place a jump finds: the characters before it
/// (searches and `` ` `` marks), through it, or the whole lines (`'` marks, `H` `M` `L`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Span {
    Exclusive,
    Inclusive,
    Lines,
}

/// The bytes of `text` `operator` covers from byte `at` to byte `to`, as `span` says, and
/// whether they are whole lines.
pub fn span_range(
    text: &str,
    at: usize,
    to: usize,
    span: Span,
    operator: Operator,
) -> (std::ops::Range<usize>, bool) {
    let (first, last) = (at.min(to).min(text.len()), at.max(to).min(text.len()));
    match span {
        Span::Lines => (line_range(text, first, last, operator), true),
        Span::Exclusive => with_lines(text, exclusive(text, first, last, operator), operator),
        Span::Inclusive => {
            let end = match text[last..].chars().next() {
                Some(c) if c != '\n' => last + c.len_utf8(),
                _ => last,
            };
            with_lines(text, (first..end, false), operator)
        }
    }
}

/// The whole lines from byte `first` to byte `last` of `text`, as an operator covers them:
/// with the last one's line break, or for [`Operator::Delete`] of the text's last line that
/// has none, the line break before. [`Operator::Change`] keeps the last line break.
pub fn line_range(
    text: &str,
    first: usize,
    last: usize,
    operator: Operator,
) -> std::ops::Range<usize> {
    let mut range = visual_range(text, first, last, true);
    let broken = text[range.clone()].ends_with('\n');
    match operator {
        Operator::Change if broken => {
            range.end -= 1;
            if text[..range.end].ends_with('\r') {
                range.end -= 1;
            }
        }
        Operator::Delete if !broken && range.start > 0 => {
            range.start -= 1;
            if text[..range.start].ends_with('\r') {
                range.start -= 1;
            }
        }
        _ => {}
    }
    range
}

/// Where the cursor goes in `text` after deleting at byte `at`: there, on the line's first
/// character that is not blank after deleting whole lines, and never after a line's last
/// character.
pub fn after_delete(text: &str, at: usize, line: bool) -> usize {
    let mut at = at.min(text.len());
    if line {
        if at == text.len() && at > 0 {
            // The last line went: to the start of the one before.
            let last = text[..at].char_indices().next_back().map_or(0, |(i, _)| i);
            at = text[..last].rfind('\n').map_or(0, |i| i + 1);
        }
        return apply(text, at, Motion::FirstNonBlank, None);
    }
    let rest = &text[at..];
    let on_break = rest.is_empty() || rest.starts_with('\n') || rest.starts_with("\r\n");
    match text[..at].chars().next_back() {
        Some(c) if on_break && c != '\n' => at - c.len_utf8(),
        _ => at,
    }
}

/// What a paste does to a text: insert `text` at byte `at`, then put the cursor on byte `cursor`
/// of the result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paste {
    pub at: usize,
    pub text: String,
    pub cursor: usize,
}

/// The edits that put the block `register` (its lines, one per line of text) at byte `at`
/// of `text`, after the cursor's column or at it when `before`, `count` times across: each
/// line goes in the column on the cursor's line and those below, a short line filled with
/// spaces to it, and lines past the end added. A piece followed by text is filled with spaces
/// to the block's width. The edits are by byte of `text`, in order; the cursor goes to the
/// block's top left, as a byte of the text after them.
pub fn paste_block(
    text: &str,
    at: usize,
    register: &str,
    before: bool,
    count: usize,
) -> (Vec<(usize, String)>, usize) {
    let pieces: Vec<&str> = register.split('\n').collect();
    let width = pieces.iter().map(|p| p.chars().count()).max().unwrap_or(0);
    let (line, column) = line_column(text, at.min(text.len()));
    let line_len = |l: usize| text.lines().nth(l).map_or(0, |t| t.chars().count());
    let column = match before || line_len(line) == 0 {
        true => column,
        false => column + 1,
    };
    let lines = text.lines().count();
    let mut edits = Vec::new();
    let mut added = String::new();
    for (i, piece) in pieces.iter().enumerate() {
        let target = line + i;
        let fill = |p: &str| format!("{p}{}", " ".repeat(width - p.chars().count()));
        if target < lines {
            let Some(pos) = line_byte(text, target, column) else {
                continue;
            };
            let short = column.saturating_sub(line_len(target));
            let line_end = text[pos..].find('\n').map_or(text.len(), |e| pos + e);
            let line_end = before_cr(text, line_end).max(pos);
            let mut new = " ".repeat(short) + &fill(piece).repeat(count);
            if pos == line_end {
                new.truncate(new.trim_end_matches(' ').len().max(short));
            }
            edits.push((pos, new));
        } else {
            let pieces = fill(piece).repeat(count);
            let new = " ".repeat(column) + pieces.trim_end_matches(' ');
            added.push_str(&match text.ends_with('\n') || text.is_empty() {
                true => format!("{new}\n"),
                false => format!("\n{new}"),
            });
        }
    }
    if !added.is_empty() {
        edits.push((text.len(), added));
    }
    // The top left: the first edit's start, past the spaces filling a short line.
    let short = column.saturating_sub(line_len(line));
    let cursor = edits.first().map_or(at, |(pos, _)| pos + short);
    (edits, cursor)
}

/// Where `gp` of the block `register`, put `count` times across with its top left at byte
/// `top_left` of `text` (the text after the put), leaves the cursor: just after the block on
/// its last line, or that line's end when it is shorter.
pub fn block_end(text: &str, top_left: usize, register: &str, count: usize) -> usize {
    let pieces = register.split('\n').count();
    let width = register
        .split('\n')
        .map(|p| p.chars().count())
        .max()
        .unwrap_or(0);
    let (line, column) = line_column(text, top_left.min(text.len()));
    let last = line + pieces - 1;
    let column = column + width * count.max(1);
    line_byte(text, last, column).unwrap_or_else(|| {
        let start = text
            .split_inclusive('\n')
            .take(last)
            .map(str::len)
            .sum::<usize>();
        let start = start.min(text.len());
        text[start..]
            .find('\n')
            .map_or(text.len(), |end| start + end)
    })
}

/// `p` (after the cursor, or below its line when `linewise`) or, when `before`, `P`, of `count`
/// copies of `register` in `text` with the cursor at byte `at`. Whole lines go above or below the
/// cursor's line, with the cursor on the first one's first non-blank character; other text
/// goes after or at the cursor, with the cursor on its last character, or its first when it
/// spans lines.
pub fn paste(
    text: &str,
    at: usize,
    register: &str,
    linewise: bool,
    before: bool,
    count: usize,
) -> Paste {
    let at = at.min(text.len());
    let count = count.max(1);
    let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    if linewise {
        // Blank lines at its end are put too.
        let mut lines = register.strip_suffix('\n').unwrap_or(register).to_owned();
        lines.push('\n');
        let lines = lines.repeat(count);
        let (pos, inserted, start) = if before {
            (line_start, lines.clone(), line_start)
        } else if line_end < text.len() {
            (line_end + 1, lines.clone(), line_end + 1)
        } else {
            // Below the last line, which has no line break to go after: one of the lines'
            // kind goes before them.
            let newline = match lines.ends_with("\r\n") {
                true => "\r\n",
                false => "\n",
            };
            let body = &lines[..lines.len() - newline.len()];
            (
                line_end,
                format!("{newline}{body}"),
                line_end + newline.len(),
            )
        };
        let first = lines.len() - lines.trim_start_matches([' ', '\t']).len();
        let blank = lines.starts_with('\n');
        return Paste {
            at: pos,
            text: inserted,
            cursor: if blank { start } else { start + first },
        };
    }
    let inserted = register.repeat(count);
    let on_break = text[at..].starts_with('\n') || text[at..].starts_with("\r\n");
    let pos = match (before, text[at..].chars().next()) {
        (false, Some(c)) if !on_break => at + c.len_utf8(),
        _ => at,
    };
    let cursor = if inserted.contains('\n') {
        pos
    } else {
        let last = inserted.chars().next_back().map_or(0, char::len_utf8);
        pos + inserted.len() - last
    };
    Paste {
        at: pos,
        text: inserted,
        cursor,
    }
}

/// The regular expression of `word` as a whole word, as written.
pub fn whole_word(word: &str) -> String {
    format!(r"\b{}\b", regex::escape(word))
}

/// What a search looks for, as [`search_pattern`] reads it.
pub type Pattern = regex::Regex;

/// What a search looks for: `pattern` as a regular expression (the `regex` crate's syntax,
/// where `^` and `$` match at each line's start and end), or with `word`, the text as written
/// as a whole word, as `*` and `#` search. Case counts. An empty pattern finds nothing; one
/// that is not a regular expression is an error saying why.
pub fn search_pattern(pattern: &str, word: bool) -> Result<Option<Pattern>, String> {
    if pattern.is_empty() {
        return Ok(None);
    }
    let pattern = match word {
        true => whole_word(pattern),
        false => pattern.to_owned(),
    };
    // `$` matches before a `\r\n` too, and `.` does not match its `\r`.
    regex::RegexBuilder::new(&pattern)
        .multi_line(true)
        .crlf(true)
        .build()
        .map(Some)
        .map_err(|e| match e {
            regex::Error::Syntax(why) => why
                .lines()
                .last()
                .unwrap_or_default()
                .trim()
                .trim_start_matches("error: ")
                .to_owned(),
            e => e.to_string(),
        })
}

/// The start of the match of `pattern` (see [`search_pattern`]) that a search from byte `at`
/// of `text` finds: the next one after `at`, or the one before it when not `forward`, going
/// around the text's ends. A pattern that is not a regular expression finds nothing.
pub fn search(text: &str, at: usize, pattern: &str, forward: bool, word: bool) -> Option<usize> {
    let pattern = search_pattern(pattern, word).ok()??;
    search_count(text, at, &pattern, forward, 1)
}

/// Where `count` searches find `pattern`, each from the last one's match, as [`search`] does
/// one: `3n`. The text is read once, however large the count.
pub fn search_count(
    text: &str,
    at: usize,
    pattern: &Pattern,
    forward: bool,
    count: usize,
) -> Option<usize> {
    // Every start, so matches may overlap: `aa` is found at both ends of `aaa`.
    let mut starts = Vec::new();
    let mut from = 0;
    while let Some(found) = pattern.find_at(text, from) {
        let start = found.start();
        // Not past a trailing line break, where no line is.
        if start == text.len() && start > 0 {
            break;
        }
        starts.push(start);
        match text[start..].chars().next() {
            Some(c) => from = start + c.len_utf8(),
            None => break,
        }
    }
    let n = starts.len();
    if n == 0 {
        return None;
    }
    // The first search's match, going around the ends; each further one is the next match.
    let steps = (count.max(1) - 1) % n;
    let i = match forward {
        true => (starts.partition_point(|&s| s <= at) + steps) % n,
        false => (starts.partition_point(|&s| s < at) + n - 1 + n - steps) % n,
    };
    Some(starts[i])
}

/// The match of `pattern` in `text` that `gn` takes from byte `at`: the one there or the
/// `count`th from it on, or before it when not `forward` (`gN`), going around the text's ends.
pub fn match_near(
    text: &str,
    at: usize,
    pattern: &Pattern,
    forward: bool,
    count: usize,
) -> Option<std::ops::Range<usize>> {
    let found: Vec<_> = matches(text, pattern).collect();
    let steps = (count.max(1) - 1).checked_rem(found.len())?;
    let i = match forward {
        true => found.partition_point(|m| m.end <= at) + steps,
        false => found.partition_point(|m| m.start <= at) + found.len() - 1 - steps,
    };
    Some(found[i % found.len()].clone())
}

/// The end of a visual mode's selection that `gn` moves from byte `head` of `text`: to the last
/// character of the `count`th match of `pattern` that ends after it, or for `gN` (not `forward`)
/// to the first of one that starts before it. `None` when there is none that way.
pub fn match_beyond(
    text: &str,
    head: usize,
    pattern: &Pattern,
    forward: bool,
    count: usize,
) -> Option<usize> {
    let skip = count.max(1) - 1;
    let last = |m: &std::ops::Range<usize>| {
        let last = text[m.clone()].char_indices().next_back();
        m.start + last.map_or(0, |(i, _)| i)
    };
    match forward {
        true => matches(text, pattern)
            .map(|m| last(&m))
            .filter(|&last| last > head)
            .nth(skip),
        false => {
            let before: Vec<_> = matches(text, pattern)
                .map(|m| m.start)
                .take_while(|&start| start < head)
                .collect();
            before.into_iter().rev().nth(skip)
        }
    }
}

/// The matches of `pattern` in `text` that have characters.
fn matches<'a>(
    text: &'a str,
    pattern: &'a Pattern,
) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
    let all = pattern.find_iter(text).map(|m| m.range());
    all.filter(|m| !m.is_empty())
}

/// Which match of `pattern` in `text` starts at byte `at`, from 1, and how many there are.
pub fn match_place(text: &str, at: usize, pattern: &Pattern) -> (usize, usize) {
    let (mut place, mut all) = (0, 0);
    for found in pattern.find_iter(text) {
        all += 1;
        place += usize::from(found.start() <= at);
    }
    (place, all)
}

/// The word at byte `at` of `text`, or the next one in its line, with where it starts: what
/// `*` and `#` search for.
pub fn word_at(text: &str, at: usize) -> Option<(usize, &str)> {
    let at = at.min(text.len());
    let is_word = |c: char| kind(c) == Kind::Word;
    let line_end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    let start = match text[at..line_end].chars().next().is_some_and(is_word) {
        // Back to the start of the word the cursor is in.
        true => text[..at]
            .char_indices()
            .rev()
            .take_while(|(_, c)| is_word(*c))
            .last()
            .map_or(at, |(i, _)| i),
        false => at + text[at..line_end].find(is_word)?,
    };
    let end = text[start..]
        .find(|c| !is_word(c))
        .map_or(text.len(), |i| start + i);
    Some((start, &text[start..end]))
}

/// An edit to a text: replace bytes `range` with `text`, then put the cursor on byte `cursor`
/// of the result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub range: std::ops::Range<usize>,
    pub text: String,
    pub cursor: usize,
}

/// `J`: joins the line byte `at` is in with the `count` minus one lines after it (with the
/// next one for a count under 2). Each line break and the blanks after it become one space,
/// or nothing before a `)` or after blanks; the cursor goes where the last join was made.
/// `None` on the last line.
pub fn join(text: &str, at: usize, count: Option<usize>) -> Option<Edit> {
    join_as(text, at, count, true)
}

/// `J` when `spaces`, else `gJ`: joins as [`join`] does, or with nothing added or taken
/// away between the lines.
pub fn join_as(text: &str, at: usize, count: Option<usize>, spaces: bool) -> Option<Edit> {
    let at = at.min(text.len());
    let joins = count.unwrap_or(2).max(2) - 1;
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let mut out = String::new();
    let mut i = start;
    let mut cursor = None;
    for _ in 0..joins {
        let Some(newline) = text[i..].find('\n').map(|n| i + n) else {
            break;
        };
        // A line break ending the text has no line after it.
        if newline + 1 >= text.len() {
            break;
        }
        // A `\r` before the break goes with it.
        let line = &text[i..before_cr(text, newline).max(i)];
        if !spaces {
            out.push_str(line);
            cursor = Some(start + out.len());
            i = newline + 1;
            continue;
        }
        let next = &text[newline + 1..];
        let blanks = next.len() - next.trim_start_matches([' ', '\t']).len();
        let rest = &next[blanks..];
        let kept = line.trim_end_matches([' ', '\t']);
        out.push_str(line);
        // An empty line between two others leaves one space between them.
        let space = !(line.len() != kept.len()
            || rest.starts_with(')')
            || ends_line(rest, 0)
            || out.is_empty());
        cursor = Some(start + out.len());
        if space {
            out.push(' ');
        }
        i = newline + 1 + blanks;
    }
    let mut cursor = cursor?;
    // With nothing after the join, on the line's last character.
    if ends_line(text, i) && cursor == start + out.len() {
        cursor -= out.chars().next_back().map_or(0, char::len_utf8);
    }
    Some(Edit {
        range: start..i,
        text: out,
        cursor,
    })
}

/// The number in `line` that ends after byte `from`: its bytes, value, and whether it is
/// hexadecimal (`0x1f`). A `-` before a decimal number makes it negative.
fn number_in(line: &str, from: usize) -> Option<(std::ops::Range<usize>, i128, bool)> {
    let bytes = line.as_bytes();
    let mut p = 0;
    while p < bytes.len() {
        if !bytes[p].is_ascii_digit() {
            p += 1;
            continue;
        }
        let hex = bytes[p] == b'0'
            && matches!(bytes.get(p + 1), Some(b'x' | b'X'))
            && bytes.get(p + 2).is_some_and(u8::is_ascii_hexdigit);
        let digits = if hex { p + 2 } else { p };
        let mut end = digits;
        while end < bytes.len()
            && (bytes[end].is_ascii_digit() || hex && bytes[end].is_ascii_hexdigit())
        {
            end += 1;
        }
        if end <= from {
            p = end;
            continue;
        }
        if hex {
            let value = i128::from_str_radix(&line[digits..end], 16).ok()?;
            return Some((p..end, value, true));
        }
        let start = match p > 0 && bytes[p - 1] == b'-' {
            true => p - 1,
            false => p,
        };
        return Some((start..end, line[start..end].parse().ok()?, false));
    }
    None
}

/// `value` plus `delta`, written as `was` is: hexadecimal keeps its width and case.
fn add_to(was: &str, value: i128, hex: bool, delta: i64) -> String {
    let new = value.saturating_add(i128::from(delta));
    if !hex {
        return new.to_string();
    }
    let digits = &was[2..];
    // Wraps at 64 bits, or the number's own width when it is wider.
    let bits = (4 * digits.len()).clamp(64, 124);
    let new = new.rem_euclid(1 << bits);
    let upper = digits.chars().any(|c| c.is_ascii_uppercase());
    let width = digits.len();
    match upper {
        true => format!("{}{new:0width$X}", &was[..2]),
        false => format!("{}{new:0width$x}", &was[..2]),
    }
}

/// `ctrl-a` (a positive `delta`) and `ctrl-x`: adds `delta` to the number in byte `at`'s line
/// at or after it, with the cursor on the new number's last character. `None` when the line
/// has no number there.
pub fn increment(text: &str, at: usize, delta: i64) -> Option<Edit> {
    let at = at.min(text.len());
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |n| at + n);
    let line = &text[start..end];
    let (range, value, hex) = number_in(line, at - start)?;
    let new = add_to(&line[range.clone()], value, hex, delta);
    Some(Edit {
        range: start + range.start..start + range.end,
        cursor: start + range.start + new.len() - 1,
        text: new,
    })
}

/// `ctrl-a` and `ctrl-x` in a visual mode: adds `delta` to the first number of each line
/// `range` covers that starts within it, with the cursor at its start. `None` when no line
/// has one.
pub fn increment_lines(text: &str, range: std::ops::Range<usize>, delta: i64) -> Option<Edit> {
    let range = range.start.min(text.len())..range.end.min(text.len());
    let mut ranges = Vec::new();
    let mut start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    loop {
        let end = text[start..].find('\n').map_or(text.len(), |n| start + n);
        ranges.push(start.max(range.start)..end.min(range.end.max(range.start + 1)));
        if end >= range.end.max(range.start + 1) || end >= text.len() {
            break;
        }
        start = end + 1;
    }
    increment_ranges(text, &ranges, delta)
}

/// `ctrl-a` and `ctrl-x` over `ranges`, each within one line, in order (a block's parts): adds
/// `delta` to the first number starting in each, with the cursor at the first's start. `None`
/// when none has one.
pub fn increment_ranges(text: &str, ranges: &[std::ops::Range<usize>], delta: i64) -> Option<Edit> {
    let (first, last) = (ranges.first()?, ranges.last()?);
    let start = text[..first.start.min(text.len())]
        .rfind('\n')
        .map_or(0, |i| i + 1);
    let end = text[last.start.min(text.len())..]
        .find('\n')
        .map_or(text.len(), |n| last.start + n);
    let mut out = String::new();
    let mut at = start;
    let mut changed = false;
    for range in ranges {
        let line_start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = text[range.start..]
            .find('\n')
            .map_or(text.len(), |n| range.start + n);
        let line = &text[line_start..line_end];
        let found = number_in(line, range.start - line_start)
            .filter(|(r, _, _)| line_start + r.start < range.end.max(range.start + 1));
        if let Some((r, value, hex)) = found {
            changed = true;
            out.push_str(&text[at..line_start + r.start]);
            out.push_str(&add_to(&line[r.clone()], value, hex, delta));
            at = line_start + r.end;
        }
    }
    out.push_str(&text[at..end]);
    changed.then_some(Edit {
        range: start..end,
        text: out,
        cursor: first.start,
    })
}

/// `o` (below) or `O` (above): an empty line beside the one byte `at` is in, indented as it is,
/// with the cursor at its end.
pub fn open_line(text: &str, at: usize, above: bool) -> Edit {
    let at = at.min(text.len());
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = before_cr(text, text[at..].find('\n').map_or(text.len(), |n| at + n));
    let line = &text[start..end];
    let indent = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
    let newline = newline_at(text, at);
    match above {
        true => Edit {
            range: start..start,
            text: format!("{indent}{newline}"),
            cursor: start + indent.len(),
        },
        false => Edit {
            range: end..end,
            text: format!("{newline}{indent}"),
            cursor: end + newline.len() + indent.len(),
        },
    }
}

/// `ctrl-t` (`more`) and `ctrl-d` in insert mode: the line byte `at` is in, indented by one level
/// (`unit`) more or less, to whole levels, with the cursor on the character it was on. `None` when
/// there is no indentation to take.
pub fn shift_line(text: &str, at: usize, unit: &str, more: bool) -> Option<Edit> {
    /// How many spaces a tab is as wide as, in a file indented by tabs.
    const TAB: usize = 8;
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let line = &text[start..];
    let indent = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
    let level = match unit {
        "\t" => TAB,
        spaces => spaces.len().max(1),
    };
    let width: usize = indent
        .chars()
        .map(|c| if c == '\t' { level } else { 1 })
        .sum();
    let levels = match more {
        true => width / level + 1,
        false => width.checked_sub(1)? / level,
    };
    let new = unit.repeat(levels);
    Some(Edit {
        range: start..start + indent.len(),
        cursor: (at + new.len()).saturating_sub(indent.len()).max(start),
        text: new,
    })
}

/// `r`: replaces the character at byte `at` and the `count` minus one after it with `with`,
/// the cursor on the last one. `None` when the line has fewer characters left.
pub fn replace_chars(text: &str, at: usize, with: char, count: Option<usize>) -> Option<Edit> {
    let at = at.min(text.len());
    let count = count.unwrap_or(1).max(1);
    let end = text[at..].find('\n').map_or(text.len(), |n| at + n);
    let chars: Vec<(usize, char)> = text[at..end].char_indices().take(count).collect();
    if chars.len() < count {
        return None;
    }
    let (last, c) = chars[count - 1];
    let replacement: String = std::iter::repeat_n(with, count).collect();
    Some(Edit {
        range: at..at + last + c.len_utf8(),
        cursor: at + (count - 1) * with.len_utf8(),
        text: replacement,
    })
}

/// `text` with each character but its line breaks replaced by `with`: `r` in a visual mode.
pub fn fill(text: &str, with: char) -> String {
    let mut chars = text.chars().peekable();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        let breaks = c == '\n' || c == '\r' && chars.peek() == Some(&'\n');
        out.push(if breaks { c } else { with });
    }
    out
}

/// A change from one text to another: bytes `at..at + old.len()` held `old` and now hold `new`.
/// What `u` undoes and `ctrl-r` redoes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub at: usize,
    pub old: String,
    pub new: String,
}

/// The change from `before` to `after`: what lies between their common start and end. `None`
/// when they are the same.
pub fn change(before: &str, after: &str) -> Option<Change> {
    if before == after {
        return None;
    }
    let mut start = before
        .bytes()
        .zip(after.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(start) || !after.is_char_boundary(start) {
        start -= 1;
    }
    let room = before.len().min(after.len()) - start;
    let mut end = before
        .bytes()
        .rev()
        .zip(after.bytes().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(before.len() - end) || !after.is_char_boundary(after.len() - end)
    {
        end -= 1;
    }
    Some(Change {
        at: start,
        old: before[start..before.len() - end].to_owned(),
        new: after[start..after.len() - end].to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_put_down_a_column() {
        let apply = |text: &str, at, register, before, count| {
            let (edits, cursor) = paste_block(text, at, register, before, count);
            let mut out = text.to_owned();
            for (pos, new) in edits.iter().rev() {
                out.insert_str(*pos, new);
            }
            (out, cursor)
        };
        // After the cursor's column, a short piece filled when text follows.
        assert_eq!(
            apply("abc\nabc\nabc\n", 0, "XY\nZ", false, 1),
            ("aXYbc\naZ bc\nabc\n".into(), 1)
        );
        // At it, a short line filled to the column, and lines added past the end.
        assert_eq!(
            apply("abc\nx\n", 2, "1\n2\n3", true, 1),
            ("ab1c\nx 2\n  3\n".into(), 2)
        );
        // Across, `count` times.
        assert_eq!(apply("ab\n", 0, "X", false, 3).0, "aXXXb\n");
        // Lines added past the end keep the columns.
        assert_eq!(apply("x\n", 0, "ab\nc", true, 3).0, "abababx\nc c c\n");
        // `gp` ends after the block on its last line, or at a shorter line's end.
        assert_eq!(block_end("aXYbc\naZ bc\n", 1, "XY\nZ", 1), 9);
        assert_eq!(block_end("aXY\nb\n", 1, "XY\nZ", 2), 5);
    }

    #[test]
    fn wide_numbers_keep_their_digits() {
        let run = |text: &str, delta| increment(text, 0, delta).map(|e| edited(text, &e));
        assert_eq!(
            run("0x0123456789abcdef0123\n", 1),
            Some("0x0123456789abcdef0124\n".into())
        );
        assert_eq!(
            run("0xffffffffffffffff\n", 1),
            Some("0x0000000000000000\n".into())
        );
        let max = i128::MAX.to_string();
        assert_eq!(run(&format!("{max}\n"), 1), Some(format!("{max}\n")));
    }

    #[test]
    fn numbers_go_up_and_down() {
        let run = |text: &str, at, delta| {
            increment(text, at, delta).map(|e| (edited(text, &e), e.cursor))
        };
        assert_eq!(run("x = 9;\n", 0, 1), Some(("x = 10;\n".into(), 5)));
        assert_eq!(
            run("a 1 b 2\n", 3, 1),
            Some(("a 1 b 3\n".into(), 6)),
            "after the cursor"
        );
        assert_eq!(
            run("a 1 b 2\n", 2, 1),
            Some(("a 2 b 2\n".into(), 2)),
            "at it"
        );
        assert_eq!(run("y = -3\n", 0, 5), Some(("y = 2\n".into(), 4)));
        assert_eq!(run("y = 3\n", 0, -5), Some(("y = -2\n".into(), 5)));
        assert_eq!(
            run("0x0F\n", 0, 1),
            Some(("0x10\n".into(), 3)),
            "hex keeps width and case"
        );
        assert_eq!(run("0xff\n", 0, 1), Some(("0x100\n".into(), 4)));
        assert_eq!(run("none\n9\n", 0, 1), None, "in the line only");
        let lines = "v1\nv2\nnone\nv3 4\n";
        let edit = increment_lines(lines, 0..14, 1).unwrap();
        assert_eq!(edited(lines, &edit), "v2\nv3\nnone\nv4 4\n");
        assert_eq!(increment_lines("a\nb\n", 0..3, 1), None);
        // Only a number starting in the selection.
        assert_eq!(increment_lines("a 1\n", 0..1, 1), None);
        // A block: each line's part.
        let columns = "a1 b1\na2 b2\n";
        let edit = increment_ranges(columns, &[3..5, 9..11], 1).unwrap();
        assert_eq!(edited(columns, &edit), "a1 b2\na2 b3\n");
        assert_eq!(edit.cursor, 3);
    }

    #[test]
    fn crlf_lines_end_before_the_cr() {
        let text = "ab\r\ncd\r\n\r\n";
        assert_eq!(
            apply(text, 0, Motion::LineEnd, None),
            1,
            "`$` on the last character"
        );
        assert_eq!(apply(text, 8, Motion::LineEnd, None), 8, "an empty line");
        assert_eq!(line_byte(text, 1, 99), Some(6), "a line's end is its `\\r`");
        let joined = join_as(text, 0, None, true).unwrap();
        assert_eq!(edited(text, &joined), "ab cd\r\n\r\n");
        let joined = join_as(text, 0, None, false).unwrap();
        assert_eq!(edited(text, &joined), "abcd\r\n\r\n");
        // A block put past the lines' ends goes before their `\r`.
        let (edits, _) = paste_block(text, 1, "x\ny", false, 1);
        let mut put = text.to_owned();
        for (pos, new) in edits.iter().rev() {
            put.insert_str(*pos, new);
        }
        assert_eq!(put, "abx\r\ncdy\r\n\r\n");

        // `x`, `dl`, `dw`, and `D` stop before the `\r`; the cursor never rests on it.
        let cut = |text: &str, at, motion, count| {
            let (range, _) = motion_range(text, at, motion, count, Operator::Delete);
            let mut out = text.to_owned();
            out.replace_range(range.clone(), "");
            (out.clone(), after_delete(&out, range.start, false))
        };
        assert_eq!(cut("ab\r\n", 1, Motion::Right, None), ("a\r\n".into(), 0));
        assert_eq!(cut("ab\r\n", 0, Motion::Right, Some(5)), ("\r\n".into(), 0));
        assert_eq!(
            cut("foo bar\r\nbaz", 4, Motion::NextWord, None),
            ("foo \r\nbaz".into(), 3)
        );
        assert_eq!(cut("ab\r\n", 0, Motion::LineEnd, None).0, "\r\n");
        assert_eq!(
            cut("\r\nx", 0, Motion::Right, None).0,
            "\r\nx",
            "nothing to delete"
        );
        assert_eq!(
            cut("a\r\n\r\nb", 3, Motion::NextWord, None).0,
            "a\r\nb",
            "an empty line"
        );
        assert_eq!(
            cut("\r\n\r\n", 1, Motion::NextWord, None).0,
            "\r\n\r\n",
            "between a break's two characters"
        );

        // `}`, `{`, and `w` stop at an empty line.
        let text = "a\r\n\r\nb\r\n\r\nc";
        assert_eq!(apply(text, 0, Motion::ParagraphForward, None), 3);
        assert_eq!(apply(text, 9, Motion::ParagraphBack, None), 3);
        assert_eq!(apply(text, 0, Motion::NextWord, None), 3);

        // `o` and `O` open lines with the file's line break, `$` finds a line's end, and `:s`
        // keeps the `\r` and breaks lines alike.
        let opened = open_line("  ab\r\ncd", 0, false);
        assert_eq!(edited("  ab\r\ncd", &opened), "  ab\r\n  \r\ncd");
        assert_eq!(opened.cursor, 8);
        let opened = open_line("ab\r\ncd", 5, true);
        assert_eq!(edited("ab\r\ncd", &opened), "ab\r\n\r\ncd");
        let opened = open_line("ab\r\ncd", 5, false);
        assert_eq!(edited("ab\r\ncd", &opened), "ab\r\ncd\r\n", "the last line");
        let found = search_pattern("b$", false).unwrap().unwrap();
        assert_eq!(found.find("ab\r\ncd").map(|m| m.start()), Some(1));
        let (out, _) = substitute("a \r\nb\r\n", 0, 1, r"\s+$", "", false, false).unwrap();
        assert_eq!(out, "a\r\nb\r\n");
        let (out, _) = substitute("a,b\r\n", 0, 0, ",", "\\n", false, false).unwrap();
        assert_eq!(out, "a\r\nb\r\n");

        // Lines put below a last line without a line break keep theirs.
        let put = paste("ab", 0, "cd\r\n", true, false, 1);
        assert_eq!((put.at, put.text.as_str(), put.cursor), (2, "\r\ncd", 4));
        // Text put on an empty line goes before its `\r`.
        assert_eq!(paste("\r\n", 0, "x", false, false, 1).at, 0);
    }

    #[test]
    fn filling_keeps_the_line_breaks() {
        assert_eq!(fill("a\u{e9} c\r\n\nd\n", '-'), "----\r\n\n-\n");
        assert_eq!(fill("", '-'), "");
    }

    #[test]
    fn g_j_joins_with_nothing_between() {
        let text = "a  \n    b\nc\n";
        let edit = join_as(text, 0, Some(3), false).unwrap();
        assert_eq!(edited(text, &edit), "a      bc\n");
        assert_eq!(edit.cursor, 8);
    }

    #[test]
    fn blocks_are_columns_of_lines() {
        let text = "abcdef\nab\nabcdef\n";
        let get = |anchor, head| -> Vec<&str> {
            block_ranges(text, anchor, head, false)
                .into_iter()
                .map(|r| &text[r])
                .collect()
        };
        assert_eq!(get(1, 13), ["bcd", "b", "bcd"], "b to the third line's d");
        assert_eq!(get(13, 1), ["bcd", "b", "bcd"], "either way");
        assert_eq!(get(4, 14), ["e", "", "e"], "a short line has nothing");
        assert_eq!(block_ranges(text, 4, 14, false)[1], 9..9, "at its end");
        let ends: Vec<&str> = (block_ranges(text, 1, 13, true).into_iter())
            .map(|r| &text[r])
            .collect();
        assert_eq!(ends, ["bcdef", "b", "bcdef"], "`$`: each to its end");
        assert_eq!(line_column(text, 8), (1, 1));
        assert_eq!(line_byte(text, 1, 9), Some(9));
        assert_eq!(line_byte(text, 9, 0), None);
    }

    #[test]
    fn reindents_from_the_line_above() {
        let text = "fn f() {\nlet a = [\n1,\n  ];\n        }\n";
        assert_eq!(
            reindent(text, 0..text.len(), "    "),
            "fn f() {\n    let a = [\n        1,\n    ];\n}\n"
        );
        // From the line above the range.
        let text = "  if x {\ny\n";
        assert_eq!(reindent(text, 9..text.len(), "  "), "    y\n");
        assert_eq!(reindent("a\n   \nb", 0..7, "\t"), "a\n\nb");
    }

    #[test]
    fn operators_at_the_ends_of_motions() {
        let d = |text: &str, at, motion, count| {
            let (range, line) = motion_range(text, at, motion, count, Operator::Delete);
            (text[range].to_owned(), line)
        };
        let f = |target| Motion::Find {
            target,
            forward: true,
            till: false,
            again: false,
        };
        // A motion that fails takes nothing.
        assert!(motion_fails("abc", 0, f('z'), None));
        assert_eq!(d("abc", 0, f('z'), None), (String::new(), false));
        assert!(motion_fails("abc", 0, f('c'), Some(2)));
        assert!(!motion_fails("abc", 0, f('c'), None));
        assert!(motion_fails("a b", 0, Motion::MatchingBracket, None));
        assert!(motion_fails("a\nb", 2, Motion::Down, None));
        assert!(motion_fails("a\nb", 0, Motion::Up, None));
        assert!(!motion_fails("a\nb", 0, Motion::Down, Some(5)));
        // `dw` and `d}` that run into the text's end take its last character.
        assert_eq!(d("foo bar", 4, Motion::NextWord, None).0, "bar");
        assert_eq!(d("foo bar\n", 4, Motion::NextWord, None).0, "bar");
        assert_eq!(d("foo bar", 6, Motion::NextWord, None).0, "r");
        assert_eq!(d("foo b", 0, Motion::NextWord, None).0, "foo ");
        assert_eq!(d("foo b", 4, Motion::NextWord, None).0, "b");
        assert_eq!(
            d("a\n\nb c\nd", 3, Motion::ParagraphForward, None),
            ("\nb c\nd".into(), true),
            "all that is in those lines"
        );
        assert_eq!(d("a\n\nb\n\nc", 0, Motion::ParagraphForward, None).0, "a\n");
        // `2$` ends on the next line.
        assert_eq!(apply("ab\ncd\ne", 0, Motion::LineEnd, Some(2)), 4);
        assert_eq!(apply("ab\ncd", 0, Motion::LineEnd, Some(9)), 4);
        assert_eq!(d("ab\ncd\ne", 1, Motion::LineEnd, Some(2)).0, "b\ncd");
        // The last line without a line break, kept as a whole line.
        assert_eq!(line_range("a\r\nb", 3, 3, Operator::Delete), 1..4);
        // Changing a line keeps its whole line break.
        assert_eq!(line_range("a\r\nb", 0, 0, Operator::Change), 0..1);
        assert_eq!(whole_lines("\nb"), "b\n");
        assert_eq!(whole_lines("\r\nb"), "b\r\n");
        assert_eq!(whole_lines("b"), "b\n");
        assert_eq!(whole_lines("a\nb\n"), "a\nb\n");
    }

    #[test]
    fn big_words_and_backward_word_ends() {
        let text = "a.b c-d  e\n\nf";
        assert_eq!(
            apply(text, 0, Motion::NextBigWord, None),
            4,
            "W over punctuation"
        );
        assert_eq!(apply(text, 0, Motion::NextWord, None), 1, "w stops at it");
        assert_eq!(apply(text, 9, Motion::PreviousBigWord, None), 4);
        assert_eq!(apply(text, 0, Motion::BigWordEnd, None), 2);
        assert_eq!(
            apply(text, 9, Motion::WordEndBack, None),
            6,
            "ge: the previous word's end"
        );
        assert_eq!(apply(text, 9, Motion::BigWordEndBack, None), 6);
        assert_eq!(apply(text, 6, Motion::BigWordEndBack, None), 2);
        assert_eq!(
            apply(text, 12, Motion::WordEndBack, None),
            11,
            "stops at an empty line"
        );
        let (range, _) = motion_range(text, 0, Motion::NextBigWord, None, Operator::Change);
        assert_eq!(&text[range], "a.b", "cW is cE");
    }

    #[test]
    fn sentences_end_with_punctuation_and_a_blank() {
        let text = "One e.g. two. (Three?) four!  Five\ngoes on.\n\n\n  Six. Seven";
        // Each start, and the empty line after the paragraph.
        let mut starts = vec![0];
        while let Some(&at) = starts.last()
            && starts.len() < 20
        {
            starts.push(apply(text, at, Motion::SentenceForward, None));
        }
        let last = text.len() - 1;
        starts.truncate(starts.iter().position(|&at| at == last).unwrap() + 1);
        assert_eq!(starts, [0, 9, 14, 23, 30, 44, 48, 53, last]);
        let mut back = vec![last];
        while back.last() != Some(&0) && back.len() < 20 {
            back.push(apply(
                text,
                back[back.len() - 1],
                Motion::SentenceBack,
                None,
            ));
        }
        assert_eq!(back, [last, 53, 48, 45, 30, 23, 14, 9, 0]);
        assert_eq!(apply(text, 2, Motion::SentenceForward, Some(3)), 23);
        assert_eq!(apply(text, 25, Motion::SentenceBack, Some(2)), 14);
        assert!(motion_fails(text, 50, Motion::SentenceForward, Some(9)));

        let covers = |at, motion| {
            let (range, line) = motion_range(text, at, motion, None, Operator::Delete);
            (&text[range], line)
        };
        assert_eq!(covers(9, Motion::SentenceForward), ("two. ", false));
        assert_eq!(covers(20, Motion::SentenceBack), ("(Three", false));
        assert_eq!(
            covers(55, Motion::SentenceForward),
            ("ven", false),
            "to the end"
        );
        assert_eq!(covers(30, Motion::SentenceForward).0, "Five\ngoes on.");
        assert_eq!(apply("a.\r\nb.\r\n", 0, Motion::SentenceForward, None), 4);
    }

    #[test]
    fn lines_by_their_first_character_and_columns() {
        let text = "one two\n  three four\n\n\tfive\n   \nsix seven";
        let go = |at, motion, count| apply(text, at, motion, count);
        assert_eq!(go(4, Motion::LineBelow, None), 10);
        assert_eq!(go(12, Motion::LineBelow, Some(2)), 23, "past the tab");
        assert_eq!(go(12, Motion::LineAbove, None), 0);
        assert_eq!(go(24, Motion::LineAbove, Some(2)), 10);
        assert_eq!(go(12, Motion::LineOn, None), 10);
        assert_eq!(go(4, Motion::LineOn, Some(3)), 21);
        assert_eq!(go(4, Motion::LineOn, Some(99)), 32);
        for (motion, count, at) in [
            (Motion::LineBelow, None, 34),
            (Motion::LineAbove, None, 4),
            (Motion::LineOn, Some(2), 34),
        ] {
            assert!(motion_fails(text, at, motion, count), "{motion:?}");
        }
        assert!(!motion_fails(text, 34, Motion::LineOn, None));

        assert_eq!(go(15, Motion::Column, None), 8);
        assert_eq!(go(15, Motion::Column, Some(3)), 10);
        assert_eq!(go(4, Motion::Column, Some(99)), 6);

        let covers = |at, motion, count| {
            let (range, line) = motion_range(text, at, motion, count, Operator::Delete);
            (&text[range], line)
        };
        assert_eq!(
            covers(4, Motion::LineBelow, None),
            ("one two\n  three four\n", true)
        );
        assert_eq!(covers(12, Motion::LineOn, None), ("  three four\n", true));
        assert_eq!(covers(23, Motion::LineAbove, None), ("\n\tfive\n", true));
        assert_eq!(covers(4, Motion::LineAbove, None), ("", false));
        assert_eq!(covers(4, Motion::Column, Some(2)), ("ne ", false));
    }

    #[test]
    fn finds_characters_in_the_line() {
        let text = "fn f(a, b, c)\nx, y";
        let find = |forward, till, again| Motion::Find {
            target: ',',
            forward,
            till,
            again,
        };
        assert_eq!(apply(text, 0, find(true, false, false), None), 6);
        assert_eq!(apply(text, 0, find(true, false, false), Some(2)), 9);
        assert_eq!(
            apply(text, 0, find(true, false, false), Some(3)),
            0,
            "not past the line"
        );
        assert_eq!(apply(text, 0, find(true, true, false), None), 5);
        assert_eq!(
            apply(text, 5, find(true, true, false), None),
            5,
            "t beside it stays"
        );
        assert_eq!(
            apply(text, 5, find(true, true, true), None),
            8,
            "; passes it"
        );
        assert_eq!(apply(text, 12, find(false, false, false), None), 9);
        assert_eq!(apply(text, 12, find(false, true, false), None), 10);
        // f and t cover their target; F and T stop before the cursor.
        let (range, _) = motion_range(text, 0, find(true, false, false), None, Operator::Delete);
        assert_eq!(&text[range], "fn f(a,");
        let (range, _) = motion_range(text, 0, find(true, true, false), None, Operator::Delete);
        assert_eq!(&text[range], "fn f(a");
        let (range, _) = motion_range(text, 12, find(false, false, false), None, Operator::Delete);
        assert_eq!(&text[range], ", c");
    }

    #[test]
    fn spans_cover_to_a_jump() {
        let text = "one two\nthree\nfour\n";
        let span = |to, span| span_range(text, 4, to, span, Operator::Delete);
        assert_eq!(span(10, Span::Exclusive), (4..10, false));
        assert_eq!(span(10, Span::Inclusive), (4..11, false));
        assert_eq!(span(10, Span::Lines), (0..14, true));
        assert_eq!(span(0, Span::Exclusive), (0..4, false), "backward");
    }

    #[test]
    fn paragraphs_are_whole_lines() {
        let text = "a\nb\n\n\nc\nd\n\ne";
        let get = |at, around, count| {
            let range = object_range(text, at, Object::Paragraph, around, count).unwrap();
            &text[range]
        };
        assert_eq!(get(2, false, None), "a\nb\n");
        assert_eq!(
            get(2, true, None),
            "a\nb\n\n\n",
            "ap takes the blanks after"
        );
        assert_eq!(
            get(4, false, None),
            "\n\n",
            "blank lines are a paragraph too"
        );
        assert_eq!(get(4, true, None), "\n\nc\nd\n");
        assert_eq!(get(0, false, Some(2)), "a\nb\n\n\n");
        assert_eq!(get(text.len() - 1, false, None), "e");
        assert_eq!(
            get(text.len() - 1, true, None),
            "\ne",
            "else the blanks before"
        );
    }

    #[test]
    fn tags_are_elements() {
        let text = "<div class=\"x\"><p>one <b>two</b></p><br/></div>";
        let get = |at, around, count| {
            object_range(text, at, Object::Tag, around, count).map(|r| &text[r])
        };
        let two = text.find("two").unwrap();
        assert_eq!(get(two, false, None), Some("two"));
        assert_eq!(get(two, true, None), Some("<b>two</b>"));
        assert_eq!(get(two, false, Some(2)), Some("one <b>two</b>"));
        assert_eq!(get(two, false, Some(3)), Some("<p>one <b>two</b></p><br/>"));
        assert_eq!(get(two, false, Some(4)), None);
        let p = text.find("<p>").unwrap();
        assert_eq!(
            get(p, false, None),
            Some("one <b>two</b>"),
            "on a tag, its element"
        );
        assert_eq!(get(0, false, None), Some("<p>one <b>two</b></p><br/>"));
    }

    #[test]
    fn reads_ex_commands() {
        assert_eq!(parse_ex("42"), Ok(Ex::Line(41, None)));
        assert_eq!(parse_ex("42:5"), Ok(Ex::Line(41, Some(4))));
        assert_eq!(parse_ex("w"), Ok(Ex::Write { force: false }));
        assert_eq!(parse_ex("w!"), Ok(Ex::Write { force: true }));
        assert_eq!(parse_ex("q!"), Ok(Ex::Quit { force: true }));
        assert_eq!(parse_ex(" wq "), Ok(Ex::WriteQuit { force: false }));
        assert_eq!(parse_ex("x!"), Ok(Ex::WriteQuit { force: true }));
        let all = |write, quit, force| Ok(Ex::All { write, quit, force });
        assert_eq!(parse_ex("wa"), all(true, false, false));
        assert_eq!(parse_ex("wqa"), all(true, true, false));
        assert_eq!(parse_ex("xall"), all(true, true, false));
        assert_eq!(parse_ex("qa"), all(false, true, false));
        assert_eq!(parse_ex("qa!"), all(false, true, true));
        assert!(parse_ex("wa!").is_err(), "writes over nothing");
        assert!(parse_ex("noh!").is_err());
        assert_eq!(parse_ex("noh"), Ok(Ex::NoHighlight));
        let edit = |path: Option<&str>, force| {
            Ok(Ex::Edit {
                path: path.map(str::to_string),
                force,
            })
        };
        assert_eq!(parse_ex("e"), edit(None, false));
        assert_eq!(parse_ex("e!"), edit(None, true));
        assert_eq!(
            parse_ex("edit src/a b.rs "),
            edit(Some("src/a b.rs"), false)
        );
        let split = |path: Option<&str>, down| {
            Ok(Ex::Split {
                path: path.map(str::to_string),
                down,
            })
        };
        assert_eq!(parse_ex("sp"), split(None, true));
        assert_eq!(parse_ex("split a.rs"), split(Some("a.rs"), true));
        assert_eq!(parse_ex("vs ../a.rs"), split(Some("../a.rs"), false));
        assert_eq!(parse_ex("vsplit"), split(None, false));
        assert!(parse_ex("e.rs").is_err());
        assert!(parse_ex("1,2e a").is_err());
        assert_eq!(
            parse_ex("%s/a\\/b/[&]/gi"),
            Ok(Ex::Substitute {
                range: Some((Address::Line(0).into(), Address::Last.into())),
                pattern: "a/b".into(),
                replacement: "[&]".into(),
                flags: SubstituteFlags {
                    global: true,
                    ignore_case: true,
                    confirm: false,
                },
            })
        );
        assert_eq!(
            parse_ex("'<,'>s#x#y"),
            Ok(Ex::Substitute {
                range: Some((Address::VisualStart.into(), Address::VisualEnd.into())),
                pattern: "x".into(),
                replacement: "y".into(),
                flags: SubstituteFlags::default(),
            })
        );
        let confirm = |typed| match parse_ex(typed) {
            Ok(Ex::Substitute { flags, .. }) => flags.confirm,
            other => panic!("{other:?}"),
        };
        assert!(confirm("s/a/b/gc"));
        assert!(!confirm("s/a/c/g"));
        let range = |typed| match parse_ex(typed) {
            Ok(Ex::Substitute { range, .. }) => range,
            other => panic!("{other:?}"),
        };
        assert_eq!(range("s/a/b/"), None);
        let lines = |a: Address, b: Address| Some((a.into(), b.into()));
        assert_eq!(range("3,$s/a/b/"), lines(Address::Line(2), Address::Last));
        assert_eq!(range(".s/a/b/"), lines(Address::Current, Address::Current));
        assert!(parse_ex("retab").is_err());
        assert!(parse_ex("s/a/b/z").is_err());
        assert!(parse_ex("3w").is_err());
    }

    #[test]
    fn ex_commands_name_lines_and_where_they_go() {
        let to = |typed: &str| match parse_ex(typed) {
            Ok(Ex::Put { to, .. }) => Some((to.address, to.by)),
            _ => None,
        };
        assert_eq!(to("m0"), Some((None, 0)));
        assert_eq!(to("2,3m 5"), Some((Some(Address::Line(4)), 0)));
        assert_eq!(to("t$"), Some((Some(Address::Last), 0)));
        assert_eq!(to("co.+2"), Some((Some(Address::Current), 2)));
        assert_eq!(to("m-2"), Some((Some(Address::Current), -2)));
        assert_eq!(to("m'a-"), Some((Some(Address::Mark('a')), -1)));
        for bad in ["m", "t x", "m 3 4", "sort x", "d 2 x", "g/a/s/a/b/", "g/a"] {
            assert!(parse_ex(bad).is_err(), "{bad}");
        }
        let register = None;
        assert_eq!(
            parse_ex("d"),
            Ok(Ex::Delete {
                range: None,
                register
            })
        );
        let deleted = |typed: &str| match parse_ex(typed) {
            Ok(Ex::Delete {
                range: Some((a, b)),
                ..
            }) => ((a.address, a.by), (b.address, b.by)),
            other => panic!("{typed}: {other:?}"),
        };
        let here = |by| (Address::Current, by);
        assert_eq!(deleted(".,+3d"), (here(0), here(3)));
        assert_eq!(deleted("-2,.d"), (here(-2), here(0)));
        assert_eq!(deleted("++d"), (here(2), here(2)));
        assert_eq!(deleted(".+1+2-d"), (here(2), here(2)));
        let (a, b) = (Address::Mark('a'), Address::Mark('b'));
        assert_eq!(deleted("'a,'b-1d"), ((a, 0), (b, -1)));
        let (third, last) = (Address::Line(2), Address::Last);
        assert_eq!(deleted("3+1,$-1d"), ((third, 1), (last, -1)));
        assert_eq!(deleted("3 , + d"), ((third, 0), here(1)));
        // A line left out is the cursor's.
        assert_eq!(deleted(",3d"), (here(0), (third, 0)));
        assert_eq!(deleted("3,d"), ((third, 0), here(0)));
        // With no command, a range goes to its last line.
        let line = |address, by| Ok(Ex::GoTo(Line { address, by }));
        assert_eq!(parse_ex("+3"), line(Address::Current, 3));
        assert_eq!(parse_ex("$"), line(last, 0));
        assert_eq!(parse_ex("'a,'b-1"), line(b, -1));
        for bad in ["'1d", "+3!", "2;+3d", "'"] {
            assert!(parse_ex(bad).is_err(), "{bad}");
        }
        let by = SortBy {
            reverse: true,
            unique: true,
            number: true,
            ignore_case: false,
        };
        assert_eq!(parse_ex("sort! nu"), Ok(Ex::Sort { range: None, by }));
        let global = |typed: &str| match parse_ex(typed) {
            Ok(Ex::DeleteMatching {
                pattern, others, ..
            }) => (pattern, others),
            other => panic!("{other:?}"),
        };
        assert_eq!(global(r"g/a\/b/d"), ("a/b".into(), false));
        assert_eq!(global("g!#a#d"), ("a".into(), true));
        assert_eq!(global("v/a/d"), ("a".into(), true));
    }

    #[test]
    fn ex_commands_are_taken_shortened() {
        for typed in ["noh", "nohl", "nohlsearch"] {
            assert_eq!(parse_ex(typed), Ok(Ex::NoHighlight), "{typed}");
        }
        let quit = |force| Ok(Ex::Quit { force });
        for typed in ["q", "quit", "bd", "bdelete", "clo", "close", "tabc"] {
            assert_eq!(parse_ex(typed), quit(false), "{typed}");
        }
        assert_eq!(parse_ex("bd!"), quit(true));
        assert_eq!(parse_ex("exi"), Ok(Ex::WriteQuit { force: false }));
        for bad in ["no", "b", "cl", "red x", "u 3", "writes", "sp!", "se nu"] {
            assert!(parse_ex(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_ex("u"), Ok(Ex::Undo { redo: false }));
        assert_eq!(parse_ex("redo"), Ok(Ex::Undo { redo: true }));
        assert_eq!(parse_ex("bn"), Ok(Ex::Tab { next: true }));
        assert_eq!(parse_ex("tabp"), Ok(Ex::Tab { next: false }));
    }

    #[test]
    fn ex_commands_do_what_the_operators_do() {
        let all = Some((Address::Line(0).into(), Address::Last.into()));
        let shift = |range, left, times| Ok(Ex::Shift { range, left, times });
        assert_eq!(parse_ex(">"), shift(None, false, 1));
        assert_eq!(parse_ex("%<<"), shift(all, true, 2));
        let join = |range, spaces| Ok(Ex::Join { range, spaces });
        assert_eq!(parse_ex("%j"), join(all, true));
        assert_eq!(parse_ex("join!"), join(None, false));
        let yank = |range, register| Ok(Ex::Yank { range, register });
        assert_eq!(parse_ex("%y"), yank(all, None));
        assert_eq!(parse_ex("y +"), yank(None, Some('+')));
        assert_eq!(parse_ex("y \"a"), yank(None, Some('a')));
        let register = Some('b');
        assert_eq!(
            parse_ex("%d b"),
            Ok(Ex::Delete {
                range: all,
                register
            })
        );
        let again = |range, flags| Ok(Ex::SubstituteAgain { range, flags });
        assert_eq!(parse_ex("s"), again(None, false));
        assert_eq!(parse_ex("%&&"), again(all, true));
        for bad in ["><", "&&&", "y ab", "y 3", "!"] {
            assert!(parse_ex(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_file_of_an_ex_command() {
        assert_eq!(ex_file("e src/a"), Some(2));
        assert_eq!(ex_file("  vsplit   "), Some(11));
        assert_eq!(ex_file("e! "), Some(3));
        assert_eq!(ex_file("sp a b"), Some(3));
        for other in ["", "e", "w a", "s /a/b", "%s/e a/b/"] {
            assert_eq!(ex_file(other), None, "{other}");
        }
    }

    #[test]
    fn the_file_named_at_the_cursor() {
        let text = "see src/a-b.rs:12:3, or `lib.rs`.\n(\u{e9}t\u{e9}/x.md)\n  \n";
        let at = |at| file_at(text, at);
        let first = Some(("src/a-b.rs".to_owned(), Some(11)));
        assert_eq!(at(4), first);
        assert_eq!(at(13), first);
        assert_eq!(at(0), Some(("see".into(), None)));
        assert_eq!(at(3), first, "the next one");
        assert_eq!(at(24), Some(("lib.rs".into(), None)));
        assert_eq!(at(34), Some(("\u{e9}t\u{e9}/x.md".into(), None)));
        assert_eq!(at(text.len() - 2), None);
        assert_eq!(file_at("In a.rs.", 4), Some(("a.rs".into(), None)));
        assert_eq!(file_at("...", 0), None);
    }

    #[test]
    fn lines_are_moved_copied_sorted_and_deleted() {
        let put = |lines, to, copy| put_lines("a\nb\nc\nd", lines, to, copy).unwrap();
        assert_eq!(put((2, 2), 0, false), ("c\na\nb\nd".into(), 0));
        assert_eq!(put((0, 1), 3, false), ("c\na\nb\nd".into(), 2));
        assert_eq!(put((0, 0), 4, false), ("b\nc\nd\na".into(), 3));
        assert_eq!(put((3, 3), 1, false), ("a\nd\nb\nc".into(), 1));
        assert_eq!(put((1, 1), 2, false), ("a\nb\nc\nd".into(), 1));
        assert_eq!(put((0, 1), 1, true), ("a\na\nb\nb\nc\nd".into(), 2));
        assert_eq!(put((0, 1), 4, true), ("a\nb\nc\nd\na\nb".into(), 5));
        assert!(put_lines("a\nb\nc\n", (0, 2), 2, false).is_err());

        let sorted = |text: &str, flags| {
            let last = text.lines().count() - 1;
            sort_lines(text, (0, last), sort_by(flags, false).unwrap())
        };
        assert_eq!(sorted("b\nB\na\n10\n9", ""), "10\n9\nB\na\nb");
        assert_eq!(sorted("x10\nx9\ny\nx-3\n", "n"), "y\nx-3\nx9\nx10\n");
        assert_eq!(sorted("b\nA\nB\na\n", "i"), "A\na\nb\nB\n");
        assert_eq!(sorted("b\r\na\r\nB\r\nb\r\n", "iu"), "a\r\nb\r\n");
        let down = sort_by("", true).unwrap();
        assert_eq!(sort_lines("d\na\nc\nb\n", (1, 2), down), "d\nc\na\nb\n");

        let a = search_pattern("^a", false).unwrap().unwrap();
        let matching = |lines, others| delete_matching("a1\nb\na2\nc\na3", lines, &a, others);
        assert_eq!(matching((0, 4), false), Some(("b\nc".into(), 2, 3)));
        assert_eq!(matching((0, 4), true), Some(("a1\na2\na3".into(), 2, 2)));
        let some = ("a1\nb\nc\na3".into(), 2, 1);
        assert_eq!(matching((1, 3), false), Some(some));
        assert_eq!(matching((1, 1), false), None);
    }

    /// `text` after `:s` in its lines `first` to `last`, and how many of them it changed.
    fn substitute(
        text: &str,
        first: usize,
        last: usize,
        pattern: &str,
        with: &str,
        global: bool,
        ignore_case: bool,
    ) -> Result<(String, usize), String> {
        let flags = SubstituteFlags {
            global,
            ignore_case,
            confirm: false,
        };
        let matches = substitutions(text, (first, last), pattern, with, flags)?;
        let lines: std::collections::BTreeSet<_> = matches.iter().map(|m| m.line).collect();
        Ok((replace_matches(text, &matches), lines.len()))
    }

    #[test]
    fn substitutes_in_lines() {
        let text = "one two two\ntwo\nthree two";
        let sub = |first, last, pattern, with, global| {
            substitute(text, first, last, pattern, with, global, false).unwrap()
        };
        assert_eq!(
            sub(0, 0, "two", "2", false),
            ("one 2 two\ntwo\nthree two".into(), 1)
        );
        assert_eq!(
            sub(0, 2, "two", "2", true),
            ("one 2 2\n2\nthree 2".into(), 3)
        );
        assert_eq!(
            sub(1, 2, "t(w)o", "<\\1&>", false).0,
            "one two two\n<wtwo>\nthree <wtwo>"
        );
        assert_eq!(sub(0, 2, "x", "y", true), (text.into(), 0));
        assert_eq!(
            sub(0, 0, " ", "\\n", false).0,
            "one\ntwo two\ntwo\nthree two"
        );
        assert_eq!(
            sub(0, 0, "o", "$1", false).0,
            "$1ne two two\ntwo\nthree two"
        );
        assert!(substitute(text, 0, 0, "(", "", false, false).is_err());
        // In another case, all of what follows or the next character.
        let cased = |pattern, with| substitute("a fooBar b", 0, 0, pattern, with, false, false);
        let cased = |pattern, with| cased(pattern, with).unwrap().0;
        assert_eq!(cased("foo", r"\U&"), "a FOOBar b");
        assert_eq!(
            cased("(foo)(Bar)", r"\U\1\E_\2&\u&"),
            "a FOO_BarfooBarFooBar b"
        );
        assert_eq!(cased("fooBar", r"\u\L&x"), "a Foobarx b");
        assert_eq!(cased("(B)ar", r"\l\1\e&"), "a foobBar b");
        assert_eq!(cased("(z)?foo", r"[\1]"), "a []Bar b");
        let (upper, _) = substitute(text, 2, 2, "THREE", "3", false, true).unwrap();
        assert_eq!(upper, "one two two\ntwo\n3 two");
        // Matches of no text, and ones beside each other.
        assert_eq!(
            sub(0, 2, "^", "> ", true).0,
            "> one two two\n> two\n> three two"
        );
        assert_eq!(
            sub(1, 1, "x*", "-", true).0,
            "one two two\n-t-w-o-\nthree two"
        );
        let flags = SubstituteFlags::default();
        let matches = substitutions(text, (1, 2), "(t)w", "\\1", flags).unwrap();
        let matches: Vec<_> = (matches.iter())
            .map(|m| (m.range.clone(), m.line, m.with.as_str()))
            .collect();
        assert_eq!(matches, [(12..14, 1, "t"), (22..24, 2, "t")]);
    }

    #[test]
    fn changes_between_texts() {
        assert_eq!(change("same", "same"), None);
        let c = change("one two three", "one 2 three").unwrap();
        assert_eq!((c.at, c.old.as_str(), c.new.as_str()), (4, "two", "2"));
        let c = change("aaa", "aaaa").unwrap();
        assert_eq!((c.at, c.old.as_str(), c.new.as_str()), (3, "", "a"));
        let c = change("x\ny\n", "").unwrap();
        assert_eq!((c.at, c.old.as_str(), c.new.as_str()), (0, "x\ny\n", ""));
        // On character boundaries: é and è share their first byte.
        let c = change("é", "è").unwrap();
        assert_eq!((c.at, c.old.as_str(), c.new.as_str()), (0, "é", "è"));
    }

    #[test]
    fn the_match_at_or_after_the_cursor() {
        let text = "foo bar foo\nxfoo y\nend";
        let foo = search_pattern("foo", false).unwrap().unwrap();
        let near = |at, forward, count| match_near(text, at, &foo, forward, count).unwrap().start;
        assert_eq!(near(2, true, 1), 0, "the one it is in");
        assert_eq!(near(3, true, 1), 8);
        assert_eq!(near(3, true, 2), 13);
        assert_eq!(near(20, true, 1), 0, "around the end");
        assert_eq!(near(2, false, 1), 0);
        assert_eq!(near(9, false, 1), 8);
        assert_eq!(near(4, false, 2), 13, "around the start");
        let beyond = |at, forward, count| match_beyond(text, at, &foo, forward, count);
        assert_eq!(beyond(0, true, 1), Some(2));
        assert_eq!(beyond(2, true, 1), Some(10));
        assert_eq!(beyond(2, true, 2), Some(15));
        assert_eq!(beyond(15, true, 1), None);
        assert_eq!(beyond(10, false, 1), Some(8));
        assert_eq!(beyond(8, false, 1), Some(0));
        assert_eq!(beyond(0, false, 1), None);
        let none = search_pattern("zz|$", false).unwrap().unwrap();
        assert_eq!(match_near(text, 0, &none, true, 1), None, "nothing to take");
    }

    #[test]
    fn a_line_shifts_by_whole_levels() {
        let shift = |text: &str, at, unit, more| {
            let edit = shift_line(text, at, unit, more)?;
            Some((edited(text, &edit), edit.cursor))
        };
        let to = |text: &str, at| Some((text.to_owned(), at));
        assert_eq!(shift("a\n   bc", 6, "    ", true), to("a\n    bc", 7));
        assert_eq!(shift("     bc", 6, "    ", true), to("        bc", 9));
        assert_eq!(shift("     bc", 6, "    ", false), to("    bc", 5));
        assert_eq!(shift("  bc", 0, "    ", false), to("bc", 0));
        assert_eq!(shift("", 0, "  ", true), to("  ", 2));
        assert_eq!(shift("\tbc", 2, "\t", true), to("\t\tbc", 3));
        assert_eq!(shift("\tbc", 2, "\t", false), to("bc", 1));
        assert_eq!(shift("bc", 1, "    ", false), None);
    }

    /// `text` with `edit` made.
    fn edited(text: &str, edit: &Edit) -> String {
        let mut out = text.to_owned();
        out.replace_range(edit.range.clone(), &edit.text);
        out
    }

    #[test]
    fn joins_lines_with_one_space() {
        let text = "a = f(\n    b,\n    c\n)\nlast\n";
        let edit = join(text, 0, None).unwrap();
        assert_eq!(edited(text, &edit), "a = f( b,\n    c\n)\nlast\n");
        assert_eq!(edit.cursor, 6, "where the join was made");
        // A count joins that many lines; none before a `)`.
        let edit = join(text, 2, Some(4)).unwrap();
        assert_eq!(edited(text, &edit), "a = f( b, c)\nlast\n");
        // Trailing blanks take the space's place; an empty line adds none.
        assert_eq!(
            edited("x  \ny\n", &join("x  \ny\n", 0, None).unwrap()),
            "x  y\n"
        );
        assert_eq!(
            edited("x\n\ny\n", &join("x\n\ny\n", 0, None).unwrap()),
            "x\ny\n"
        );
        // Not on the last line.
        assert_eq!(join(text, text.len() - 2, None), None);
    }

    /// What nvim 0.11 makes of the same keys.
    #[test]
    fn deletions_and_joins_are_as_in_vim() {
        const FORWARD: Motion = Motion::ParagraphForward;
        const BACK: Motion = Motion::ParagraphBack;
        let deleted = |text: &str, covered: (std::ops::Range<usize>, bool)| {
            let (range, line) = covered;
            let mut left = text.to_owned();
            left.replace_range(range.clone(), "");
            let cursor = after_delete(&left, range.start, line);
            (left, cursor)
        };
        for (text, at, motion, count, left, cursor) in [
            // Fewer paragraphs than the count, and a count of `$` on the last line.
            ("a\nb\n", 0, FORWARD, Some(2), "a\nb\n", 0),
            ("a\n\nb\n", 0, FORWARD, Some(2), "", 0),
            ("a\n\nb\n", 0, FORWARD, Some(3), "a\n\nb\n", 0),
            ("a\nb\n", 2, BACK, Some(2), "a\nb\n", 2),
            ("ab\ncd\n", 3, Motion::LineEnd, Some(2), "ab\ncd\n", 3),
            ("ab\ncd\n", 0, Motion::LineEnd, Some(3), "", 0),
            // No word before.
            ("ab\n", 0, Motion::WordEndBack, None, "ab\n", 0),
            ("a b\n", 2, Motion::WordEndBack, Some(2), "a b\n", 2),
            ("foo bar\n", 4, Motion::BigWordEndBack, Some(2), "ar\n", 0),
            ("\nb\n", 1, Motion::PreviousWord, Some(2), "\nb\n", 1),
            // Lines with nothing else in them go whole.
            ("  ab\ncd  \ne\n", 2, Motion::WordEnd, Some(2), "e\n", 0),
            ("ab\n  cd e\n", 0, Motion::WordEnd, Some(2), " e\n", 0),
            ("a\n\n  b\n", 2, Motion::NextWord, None, "a\n  b\n", 4),
            // Past the last word, and from an empty last line.
            ("7)\n", 0, Motion::NextWord, Some(3), "\n", 0),
            ("a\n\n", 2, Motion::NextWord, None, "a\n\n", 2),
            ("_7?\n\n", 1, Motion::NextBigWord, Some(3), "_\n\n", 0),
        ] {
            let covered = motion_range(text, at, motion, count, Operator::Delete);
            let case = format!("{text:?} {at} {motion:?} {count:?}");
            assert_eq!(deleted(text, covered), (left.to_owned(), cursor), "{case}");
        }

        let (paragraph, quote) = (Object::Paragraph, Object::Quote('"'));
        for (text, at, object, around, count, left) in [
            (
                "a\n\nb\n\nc\nd\n",
                0,
                paragraph,
                true,
                Some(2),
                Some("c\nd\n"),
            ),
            ("a\n\nb\n", 0, paragraph, true, Some(2), Some("")),
            ("a\n\nb\n", 0, paragraph, true, Some(3), None),
            ("a\n\nb\n", 0, paragraph, false, Some(4), None),
            ("a\n\n", 2, paragraph, true, None, None),
            ("a\n\n", 2, paragraph, false, None, Some("a\n")),
            ("x \"a\"  y\n", 3, quote, true, None, Some("x y\n")),
            ("x  \"a\";\n", 4, quote, true, None, Some("x;\n")),
            ("x \"a\"  y\n", 3, quote, false, Some(2), Some("x   y\n")),
            (
                "f\n(a\nb)\nc\n",
                3,
                Object::Pair('(', ')'),
                true,
                None,
                Some("f\nc\n"),
            ),
            ("<b>\n</b>\nc\n", 1, Object::Tag, true, None, Some("c\n")),
        ] {
            let covered = operator_object(text, at, object, around, count, Operator::Delete);
            let case = format!("{text:?} {at} {object:?} {around} {count:?}");
            let got = covered.map(|covered| deleted(text, covered).0);
            assert_eq!(got.as_deref(), left, "{case}");
        }

        // An empty line between two others is one space, and nothing joined moves the cursor to
        // the last character.
        for (text, count, spaces, left, cursor) in [
            ("a\n\nb\n", 3, true, "a b\n", 1),
            ("a\r\n\r\nb\r\n", 3, true, "a b\r\n", 1),
            ("\n\nb\n", 3, true, "b\n", 0),
            ("ab\n\n", 2, true, "ab\n", 1),
            ("ab\n\n", 2, false, "ab\n", 1),
            ("a\u{e9}\n\nb", 2, true, "a\u{e9}\nb", 1),
        ] {
            let edit = join_as(text, 0, Some(count), spaces).unwrap();
            let got = (edited(text, &edit), edit.cursor);
            assert_eq!(got, (left.to_owned(), cursor), "{text:?} {count} {spaces}");
        }
    }

    #[test]
    fn opens_indented_lines() {
        let text = "fn f() {\n    body\n}\n";
        let at = text.find("body").unwrap();
        let below = open_line(text, at, false);
        assert_eq!(edited(text, &below), "fn f() {\n    body\n    \n}\n");
        assert_eq!(below.cursor, text.find("}").unwrap() + 4);
        let above = open_line(text, at, true);
        assert_eq!(edited(text, &above), "fn f() {\n    \n    body\n}\n");
        assert_eq!(above.cursor, 13);
        let last = open_line("x", 0, false);
        assert_eq!((edited("x", &last), last.cursor), ("x\n".to_owned(), 2));
    }

    #[test]
    fn replaces_characters_in_the_line() {
        let edit = replace_chars("abc\nd", 0, 'x', Some(2)).unwrap();
        assert_eq!(
            (edited("abc\nd", &edit), edit.cursor),
            ("xxc\nd".to_owned(), 1)
        );
        assert_eq!(
            replace_chars("abc\nd", 1, 'x', Some(3)),
            None,
            "past the line"
        );
        let edit = replace_chars("héllo", 1, 'e', None).unwrap();
        assert_eq!(edited("héllo", &edit), "hello");
    }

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
    fn paragraphs_and_brackets() {
        let text = "a\nb\n\n\nc (d [e] f)\n  g\n\nh\n";
        let go = |at, motion| apply(text, at, motion, None);
        assert_eq!(go(0, Motion::ParagraphForward), 4);
        assert_eq!(
            go(4, Motion::ParagraphForward),
            22,
            "over the empty lines and the text"
        );
        assert_eq!(go(22, Motion::ParagraphForward), 23, "the text's end");
        assert_eq!(apply(text, 0, Motion::ParagraphForward, Some(2)), 22);
        assert_eq!(go(23, Motion::ParagraphBack), 22);
        assert_eq!(go(22, Motion::ParagraphBack), 5);
        assert_eq!(go(5, Motion::ParagraphBack), 0, "the text's start");
        // c (d [e] f): the first bracket at or after the cursor.
        assert_eq!(go(6, Motion::MatchingBracket), 16);
        assert_eq!(go(16, Motion::MatchingBracket), 8);
        assert_eq!(go(9, Motion::MatchingBracket), 13);
        assert_eq!(go(13, Motion::MatchingBracket), 11);
        assert_eq!(apply(text, 6, Motion::MatchingBracket, Some(2)), 16);
        assert_eq!(go(0, Motion::MatchingBracket), 0, "no bracket in the line");
        assert_eq!(
            apply("(a", 0, Motion::MatchingBracket, None),
            0,
            "unmatched"
        );
        assert_eq!(apply("a)", 0, Motion::MatchingBracket, None), 0);
        assert!(Motion::MatchingBracket.is_jump());
        assert!(!Motion::Down.is_jump());
    }

    #[test]
    fn searches_go_around() {
        let text = "let a = ab;\nlet ab = a;\n";
        assert_eq!(search(text, 0, "ab", true, false), Some(8));
        assert_eq!(search(text, 8, "ab", true, false), Some(16));
        assert_eq!(
            search(text, 16, "ab", true, false),
            Some(8),
            "around the end"
        );
        assert_eq!(search(text, 16, "ab", false, false), Some(8));
        assert_eq!(
            search(text, 8, "ab", false, false),
            Some(16),
            "around the start"
        );
        assert_eq!(search(text, 9, "ab", true, false), Some(16));
        assert_eq!(search(text, 0, "let a", true, false), Some(12));
        assert_eq!(search(text, 0, "nope", true, false), None);
        assert_eq!(search(text, 0, "", true, false), None);
        // Whole words only: not the a of ab.
        assert_eq!(search(text, 4, "a", true, true), Some(21));
        assert_eq!(search(text, 4, "a", true, false), Some(8));
        assert_eq!(search(text, 4, "a", false, true), Some(21));
        assert_eq!(search(text, 21, "a", true, true), Some(4));
    }

    #[test]
    fn a_counted_search_is_that_many_searches() {
        let text = "ab a ab\nb ab\n";
        for forward in [true, false] {
            for at in 0..text.len() {
                for count in 0..9 {
                    let mut to = Some(at);
                    for _ in 0..count.max(1) {
                        to = to.and_then(|to| search(text, to, "ab", forward, false));
                    }
                    let ab = search_pattern("ab", false).unwrap().unwrap();
                    let got = search_count(text, at, &ab, forward, count);
                    assert_eq!(got, to, "{count} from {at}, forward {forward}");
                }
            }
        }
        let pattern = |p| search_pattern(p, false).unwrap().unwrap();
        assert_eq!(search_count(text, 0, &pattern("zz"), true, 5), None);
        assert_eq!(search_count("ab", 0, &pattern("ab"), true, 99_999), Some(0));
    }

    #[test]
    fn operators_rewrite_case_and_indentation() {
        let rw = |s, op| rewrite(s, op, "    ").unwrap();
        assert_eq!(rw("Ab_Ç1", Operator::Lowercase), "ab_ç1");
        assert_eq!(rw("Ab_ç1", Operator::Uppercase), "AB_Ç1");
        assert_eq!(rw("Ab_ç1", Operator::ToggleCase), "aB_Ç1");
        // Empty lines are not indented; outdenting takes at most a level.
        assert_eq!(rw("a\n\n  b\n", Operator::Indent), "    a\n\n      b\n");
        assert_eq!(
            rw("      a\n  b\n\tc\nd", Operator::Outdent),
            "  a\nb\nc\nd"
        );
        assert_eq!(rewrite("a", Operator::Delete, "    "), None);
        assert_eq!(rewrite("a", Operator::Yank, "    "), None);
        assert!(Operator::Indent.linewise() && !Operator::Lowercase.linewise());
        assert!(!Operator::Yank.edits() && Operator::ToggleCase.edits());
    }

    #[test]
    fn the_indent_unit_is_the_files() {
        let unit = |text: &str| indent_unit(Path::new("a.rs"), text);
        assert_eq!(unit("fn a() {\n  b\n    c\n}\n"), "  ");
        assert_eq!(unit("a\n\tb\n"), "\t");
        assert_eq!(unit("a\n \n b\n"), "  ", "at least 2, blank lines left out");
        assert_eq!(
            unit("/*\n * a\n * b\n */\na {\n    b\n}\n"),
            "    ",
            "a comment's lines do not count"
        );
        assert_eq!(
            unit("a(b,\n  c)\na {\n    b {\n        c\n"),
            "    ",
            "nor does one line aligned with another"
        );
        assert_eq!(unit("a {\n\tb\n\tc\n}\n  d\n"), "\t", "one line has spaces");
        assert_eq!(unit("        a {\n          b\n"), "  ", "a part of a file");
        assert_eq!(unit("a {\n      b\n    c\n}\n"), "    ", "one too far in");
        // A file with nothing indented has its language's.
        let usual = |name: &str| indent_unit(Path::new(name), "a\n");
        assert_eq!(usual("a.rs"), "    ");
        assert_eq!(usual("cmd/a.go"), "\t");
        assert_eq!(usual("Makefile"), "\t");
        assert_eq!(usual("a.yml"), "  ");
        assert_eq!(usual("a"), "    ");
    }

    #[test]
    fn text_objects_cover_words_strings_and_blocks() {
        let text = "let ab = f(x, (y + z)) + \"s \\\" t\";\n";
        let obj =
            |at, object, around| object_range(text, at, object, around, None).map(|r| &text[r]);
        // Words, punctuation, and blanks; `aw` takes the blanks after, else before.
        assert_eq!(obj(5, Object::Word, false), Some("ab"));
        assert_eq!(obj(5, Object::Word, true), Some("ab "));
        assert_eq!(obj(7, Object::Word, false), Some("="));
        assert_eq!(obj(6, Object::Word, false), Some(" "));
        assert_eq!(object_range("a b", 2, Object::Word, true, None), Some(1..3));
        // Brackets nest; the cursor on one takes its pair; a count goes further out.
        let paren = Object::Pair('(', ')');
        assert_eq!(obj(16, paren, false), Some("y + z"));
        assert_eq!(obj(16, paren, true), Some("(y + z)"));
        assert_eq!(obj(11, paren, false), Some("x, (y + z)"));
        assert_eq!(obj(14, paren, false), Some("y + z"), "on the opening one");
        assert_eq!(obj(20, paren, false), Some("y + z"), "on the closing one");
        let out = object_range(text, 16, paren, false, Some(2)).map(|r| &text[r]);
        assert_eq!(out, Some("x, (y + z)"));
        // With none around the cursor, the next one, also in a line after.
        assert_eq!(obj(2, paren, false), Some("x, (y + z)"));
        assert_eq!(obj(2, paren, true), Some("(x, (y + z))"));
        let ahead = |text: &'static str, at, count| {
            object_range(text, at, paren, false, count).map(|r| &text[r])
        };
        assert_eq!(ahead(text, 2, Some(2)), Some("y + z"), "one further in");
        assert_eq!(ahead("a (b) (c)", 0, Some(2)), None, "not the one after");
        assert_eq!(ahead("a;\nf(b)", 0, None), Some("b"));
        assert_eq!(ahead("f(a);", 4, None), None);
        assert_eq!(ahead("a (b", 0, None), None);
        // Strings in the line, an escaped quote inside; before one, the next.
        let quote = Object::Quote('"');
        assert_eq!(obj(28, quote, false), Some("s \\\" t"));
        assert_eq!(obj(28, quote, true), Some(" \"s \\\" t\""));
        assert_eq!(obj(0, quote, false), Some("s \\\" t"));
        assert_eq!(obj(0, Object::Quote('\''), false), None);
        assert_eq!(object_range("()", 0, paren, false, None), Some(1..1));
    }

    #[test]
    fn words_as_text_objects_take_counts_and_go_over_lines() {
        let words = |text: &'static str, at, around, count| {
            object_range(text, at, Object::Word, around, count).map(|r| &text[r])
        };
        let line = "one two three four five six";
        assert_eq!(words(line, 4, true, None), Some("two "));
        assert_eq!(words(line, 3, true, None), Some(" two"), "on a blank");
        assert_eq!(words(line, 0, true, Some(2)), Some("one two "));
        assert_eq!(words(line, 20, true, Some(2)), Some(" five six"));
        assert_eq!(words(line, 0, true, Some(7)), None, "six words");
        assert_eq!(words(line, 0, false, Some(2)), Some("one "));
        assert_eq!(words(line, 4, false, Some(3)), Some("two three"));
        assert_eq!(words(line, 0, false, Some(12)), None);

        assert_eq!(words("  foo", 0, true, None), Some("  foo"));
        assert_eq!(words("  foo", 2, true, None), Some("foo"), "indented");
        assert_eq!(words("foo  \nbar", 4, true, None), Some("  \nbar"));
        assert_eq!(words("foo  ", 4, true, None), None);
        assert_eq!(words("one\ntwo x", 0, true, Some(2)), Some("one\ntwo "));
        assert_eq!(words("one\n  two", 0, false, Some(2)), Some("one\n  "));
        // An empty line is a word of its own.
        assert_eq!(words("a\n\nb", 2, false, None), Some(""));
        assert_eq!(words("a\n\nb", 2, true, None), Some("\nb"));
        assert_eq!(words("a\r\n\r\nb", 3, true, None), Some("\r\nb"));
        assert_eq!(words("a\n\n\nb", 0, false, Some(2)), Some("a\n"));

        // `iW` and `aW` have punctuation in the word.
        let line = "x foo.bar = \"a b\";";
        let words = |at, around, count| {
            object_range(line, at, Object::BigWord, around, count).map(|r| &line[r])
        };
        assert_eq!(words(6, false, None), Some("foo.bar"));
        assert_eq!(words(6, true, None), Some("foo.bar "));
        assert_eq!(words(9, false, None), Some(" "));
        assert_eq!(words(6, false, Some(3)), Some("foo.bar ="));
        assert_eq!(words(6, true, Some(2)), Some("foo.bar = "));
        assert_eq!(words(16, true, None), Some(" b\";"));

        assert!(takes_lines("a\n\nb", &(2..4)));
        assert!(takes_lines("  a\nb \nc", &(2..5)));
        assert!(!takes_lines("  a\nb c", &(2..5)), "c is left");
        assert!(!takes_lines("a b", &(0..3)), "in a line");
    }

    #[test]
    fn a_text_object_typed_again_selects_more() {
        let line = "one two three four five six";
        let word = |at, around, count| select_object(line, at, Object::Word, around, count);
        assert_eq!(word((0, 0), false, None), Some((0, 2)));
        assert_eq!(word((0, 2), false, None), Some((0, 3)));
        assert_eq!(word((0, 3), false, Some(2)), Some((0, 7)));
        assert_eq!(word((0, 0), true, None), Some((0, 3)));
        assert_eq!(word((0, 3), true, None), Some((0, 7)));
        assert_eq!(word((0, 1), true, None), Some((0, 3)), "the word's rest");
        assert_eq!(word((0, 26), false, None), None);
        // Before the anchor, back.
        assert_eq!(word((9, 7), false, None), Some((9, 4)));
        assert_eq!(word((9, 7), true, None), Some((9, 3)));
        assert_eq!(word((9, 0), true, None), None);

        let big = |at| select_object("a.b c-d e", at, Object::BigWord, false, None);
        assert_eq!(big((1, 1)), Some((0, 2)));
        assert_eq!(big((0, 2)), Some((0, 3)));
        assert_eq!(big((0, 3)), Some((0, 6)));
        assert_eq!(big((8, 6)), Some((8, 4)), "back");

        let text = "a\n\nb\nb\n\nc\n";
        let lines = |at, around| select_object(text, at, Object::Paragraph, around, None);
        assert_eq!(lines((0, 0), false), Some((0, 1)), "not the empty line");
        assert_eq!(lines((0, 0), true), Some((0, 2)));
        assert_eq!(lines((0, 2), true), Some((0, 7)));
        assert_eq!(lines((0, 7), true), Some((0, 8)));
        assert_eq!(lines((0, 8), true), None);
        assert_eq!(lines((0, 2), false), Some((0, 5)));
        assert_eq!(lines((8, 3), false), Some((8, 2)));

        let paren = Object::Pair('(', ')');
        let block = |at, around| select_object("f(a(b)c)", at, paren, around, None);
        assert_eq!(block((4, 4), true), Some((3, 5)));
        assert_eq!(block((3, 5), true), Some((1, 7)), "the one around it");
        assert_eq!(block((4, 4), false), Some((4, 4)));
        assert_eq!(select_object("()", (0, 0), paren, false, None), None);
        let block = |at, count| select_object("f(ab(cd)e)", at, paren, false, count);
        assert_eq!(block((5, 5), None), Some((5, 6)));
        assert_eq!(block((5, 6), None), Some((2, 8)), "the one around it");
        assert_eq!(block((2, 8), None), None);
        assert_eq!(block((5, 5), Some(2)), Some((2, 8)));
    }

    #[test]
    fn inner_blocks_over_lines_leave_the_brackets_lines() {
        let brace = Object::Pair('{', '}');
        fn inner(text: &str, at: usize) -> Option<&str> {
            object_range(text, at, Object::Pair('{', '}'), false, None).map(|r| &text[r])
        }
        let text = "f {\n    a;\n  }\n";
        assert_eq!(inner(text, 8), Some("    a;\n"));
        assert!(whole_lines_in(
            text,
            &object_range(text, 8, brace, false, None).unwrap()
        ));
        assert_eq!(inner("f {\r\n  a;\r\n}", 6), Some("  a;\r\n"));
        // Text after the opening bracket: up to the line break before the closing one.
        assert_eq!(inner("{ a\n  b\n}", 2), Some(" a\n  b"));
        assert_eq!(inner("{\n}", 0), Some(""));
        assert_eq!(inner("{\n  a }", 3), Some("  a "));
    }

    #[test]
    fn exclusive_motions_ending_at_a_lines_start_follow_vim() {
        let text = "xa\nb\n\nc\n";
        let range = |at, motion| {
            let (range, lines) = motion_range(text, at, motion, None, Operator::Delete);
            (&text[range], lines)
        };
        assert_eq!(range(1, Motion::ParagraphForward), ("a\nb", false));
        assert_eq!(range(0, Motion::ParagraphForward), ("xa\nb\n", true));
        // `db` at a line's start does not take the line break; from a word at the line before's
        // start, it takes that line.
        assert_eq!(range(3, Motion::PreviousWord), ("xa\n", true));
        let text = "x ab\nc";
        let (range, lines) = motion_range(text, 5, Motion::PreviousWord, None, Operator::Delete);
        assert_eq!((&text[range], lines), ("ab", false));
    }

    #[test]
    fn searches_are_regular_expressions() {
        let text = "fn a() {}\n  let b1 = a;\nfn c2() {}\n";
        assert_eq!(search(text, 0, r"\d", true, false), Some(17));
        assert_eq!(search(text, 0, r"^fn \w+", true, false), Some(24));
        assert_eq!(search(text, 0, r"\(\)", true, false), Some(4));
        assert_eq!(search(text, 4, "a|c", true, false), Some(21));
        // `^` and `$` match at each line, not only the text's ends.
        assert_eq!(search(text, 0, r"\{\}$", true, false), Some(7));
        assert_eq!(search(text, 0, "^  ", true, false), Some(10));
        // An empty match is found where it is, once per character.
        assert_eq!(search(text, 0, "^", true, false), Some(10));
        // `*` and `#` search the text as written, as a whole word.
        assert_eq!(search(text, 0, "a(", true, true), None);
        assert_eq!(search(text, 0, "b1", true, true), Some(16));
        // A pattern that is not a regular expression says why.
        let bad = search_pattern("a(", false).unwrap_err();
        assert!(bad.contains("unclosed"), "{bad}");
        assert!(matches!(search_pattern("", false), Ok(None)));
    }

    #[test]
    fn a_match_has_its_place_among_all() {
        let ab = search_pattern("ab", false).unwrap().unwrap();
        let text = "ab cd ab\nab";
        assert_eq!(match_place(text, 0, &ab), (1, 3));
        assert_eq!(match_place(text, 6, &ab), (2, 3));
        assert_eq!(match_place(text, 9, &ab), (3, 3));
        assert_eq!(match_place("cd", 0, &ab), (0, 0));
    }

    #[test]
    fn pasting_text_and_lines() {
        let text = "ab\n  cd\nef";
        let p =
            |at, reg: &str, linewise, before, count| paste(text, at, reg, linewise, before, count);
        let got = |p: &Paste| (p.at, p.text.clone(), p.cursor);
        // Characters: after the cursor's, or at it; the cursor on the last one pasted.
        assert_eq!(got(&p(0, "XY", false, false, 1)), (1, "XY".into(), 2));
        assert_eq!(got(&p(0, "XY", false, true, 1)), (0, "XY".into(), 1));
        assert_eq!(got(&p(0, "X", false, false, 3)), (1, "XXX".into(), 3));
        // On a line's end or an empty line, after is at the cursor.
        assert_eq!(got(&p(2, "X", false, false, 1)), (2, "X".into(), 2));
        // Text with a line break leaves the cursor at its start.
        assert_eq!(got(&p(0, "x\ny", false, false, 1)), (1, "x\ny".into(), 1));
        // Lines: below or above, the cursor on the first non-blank of the first.
        assert_eq!(got(&p(0, "  z\n", true, false, 1)), (3, "  z\n".into(), 5));
        assert_eq!(got(&p(4, "z", true, true, 1)), (3, "z\n".into(), 3));
        assert_eq!(got(&p(0, "z\n", true, false, 2)), (3, "z\nz\n".into(), 3));
        // Below the last line, which has no break.
        assert_eq!(got(&p(9, "z\n", true, false, 1)), (10, "\nz".into(), 11));
        // The blank lines it ends in too.
        assert_eq!(
            got(&p(0, "z\n\n", true, false, 2)),
            (3, "z\n\nz\n\n".into(), 3)
        );
        assert_eq!(
            got(&p(9, "z\n\n", true, false, 1)),
            (10, "\nz\n".into(), 11)
        );
    }

    #[test]
    fn overlapping_matches_are_each_found() {
        let text = "aaa\n";
        assert_eq!(search(text, 0, "aa", true, false), Some(1));
        assert_eq!(search(text, 1, "aa", true, false), Some(0), "around");
        assert_eq!(search(text, 1, "aa", false, false), Some(0));
        assert_eq!(search(text, 0, "aa", false, false), Some(1), "around");
    }

    #[test]
    fn the_word_at_or_after_the_cursor() {
        let text = "let a_b = (cd);\n\nx";
        assert_eq!(word_at(text, 0), Some((0, "let")));
        assert_eq!(word_at(text, 2), Some((0, "let")));
        assert_eq!(word_at(text, 3), Some((4, "a_b")));
        assert_eq!(word_at(text, 6), Some((4, "a_b")));
        assert_eq!(word_at(text, 7), Some((11, "cd")));
        assert_eq!(word_at(text, 13), None, "none left in the line");
        assert_eq!(word_at(text, 16), None, "an empty line");
        assert_eq!(word_at(text, 17), Some((17, "x")));
        assert_eq!(word_at(text, 99), None);
    }

    #[test]
    fn visual_ranges_include_both_ends() {
        let text = "ab\ncd\n\u{e9}f";
        assert_eq!(visual_range(text, 0, 0, false), 0..1);
        assert_eq!(visual_range(text, 0, 4, false), 0..5);
        assert_eq!(visual_range(text, 4, 0, false), 0..5);
        assert_eq!(visual_range(text, 3, 6, false), 3..8, "a whole character");
        assert_eq!(visual_range(text, 1, 1, true), 0..3);
        assert_eq!(visual_range(text, 4, 1, true), 0..6);
        assert_eq!(
            visual_range(text, 6, 6, true),
            6..9,
            "the last line has no break"
        );
        assert_eq!(visual_range("", 0, 0, false), 0..0);
    }

    #[test]
    fn operators_cover_what_vim_does() {
        let d = |at, motion, count| {
            let (range, line) = motion_range(TEXT, at, motion, count, Operator::Delete);
            (&TEXT[range], line)
        };
        let c = |at, motion, count| {
            let (range, line) = motion_range(TEXT, at, motion, count, Operator::Change);
            (&TEXT[range], line)
        };
        assert_eq!(d(0, Motion::NextWord, None), ("fn ", false));
        assert_eq!(c(0, Motion::NextWord, None), ("fn", false), "cw is ce");
        assert_eq!(c(16, Motion::NextWord, Some(2)), ("let x", false));
        assert_eq!(c(15, Motion::NextWord, None), (" ", false), "on a blank");
        assert_eq!(d(30, Motion::NextWord, None), ("10", false));
        assert_eq!(
            d(30, Motion::NextWord, Some(2)),
            ("10;", false),
            "not the break"
        );
        assert_eq!(d(34, Motion::NextWord, None), ("\n", true), "an empty line");
        assert_eq!(c(34, Motion::NextWord, None), ("", false), "cw keeps it");
        let text = "a\n\nfoo bar\n";
        let (range, _) = motion_range(text, 2, Motion::NextWord, Some(2), Operator::Delete);
        assert_eq!(&text[range], "\nfoo ", "the line, then a word");
        let (range, _) = motion_range(text, 2, Motion::NextWord, None, Operator::Delete);
        assert_eq!(&text[range], "\n", "just the line");
        assert_eq!(d(16, Motion::WordEnd, None), ("let", false));
        assert_eq!(
            d(16, Motion::PreviousWord, None),
            ("{\n    ", false),
            "joins lines"
        );
        assert_eq!(d(20, Motion::PreviousWord, None), ("let ", false));
        assert_eq!(d(24, Motion::LineEnd, None), ("a_b + 10;", false));
        assert_eq!(d(34, Motion::LineEnd, None), ("", false), "an empty line");
        assert_eq!(d(32, Motion::Right, None), (";", false));
        assert_eq!(d(31, Motion::Right, Some(5)), ("0;", false));
        assert_eq!(d(16, Motion::Left, None), (" ", false));
        assert_eq!(d(20, Motion::LineStart, None), ("    let ", false));
        assert_eq!(
            d(10, Motion::MatchingBracket, None),
            ("{\n    let x = a_b + 10;\n\n}", false)
        );
        assert_eq!(
            d(0, Motion::Down, None),
            ("fn main() {\n    let x = a_b + 10;\n", true)
        );
        assert_eq!(
            c(0, Motion::Down, None),
            ("fn main() {\n    let x = a_b + 10;", true)
        );
        assert_eq!(
            d(20, Motion::Up, None),
            ("fn main() {\n    let x = a_b + 10;\n", true)
        );
        assert_eq!(d(35, Motion::FileEnd, None), ("}\n", true));
    }

    #[test]
    fn whole_lines_for_operators() {
        assert_eq!(line_range("a\nb\n", 2, 2, Operator::Delete), 2..4);
        assert_eq!(
            line_range("a\nb", 2, 2, Operator::Delete),
            1..3,
            "the break before"
        );
        assert_eq!(line_range("a", 0, 0, Operator::Delete), 0..1);
        assert_eq!(line_range("a\nb\n", 0, 0, Operator::Change), 0..1);
        assert_eq!(line_range("a\nb", 2, 2, Operator::Change), 2..3);
    }

    #[test]
    fn the_cursor_after_a_delete() {
        assert_eq!(after_delete("ab\ncd", 0, false), 0);
        assert_eq!(after_delete("ab\ncd", 2, false), 1, "not on the break");
        assert_eq!(after_delete("ab\n\ncd", 3, false), 3, "an empty line");
        assert_eq!(after_delete("ab", 2, false), 1, "the end");
        assert_eq!(after_delete("a\n  b\n", 2, true), 4);
        assert_eq!(after_delete("a\n  b\n", 6, true), 4, "the last line went");
        assert_eq!(after_delete("", 0, true), 0);
        assert_eq!(
            after_delete("a\n\u{e9}", 4, true),
            2,
            "the last character is more than one byte"
        );
    }

    #[test]
    fn every_motion_and_operator_keeps_to_character_boundaries() {
        use Motion::*;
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
        let mut seed: u64 = 5;
        let mut next = move |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let alphabet = ["a", " ", "\t", "\n", "(", ")", ".", "\u{e9}", "\u{1f980}"];
        for _ in 0..3000 {
            let count = next(10);
            let text: String = (0..count)
                .map(|_| alphabet[next(alphabet.len() as u64) as usize])
                .collect();
            let boundaries: Vec<usize> = (0..=text.len())
                .filter(|&i| text.is_char_boundary(i))
                .collect();
            let at = boundaries[next(boundaries.len() as u64) as usize];
            let count = [None, Some(2), Some(9)][next(3) as usize];
            for motion in motions {
                let case = format!("{text:?} at {at} {motion:?} {count:?}");
                let to = apply(&text, at, motion, count);
                assert!(text.is_char_boundary(to), "{case}");
                for operator in [Operator::Delete, Operator::Change] {
                    let (range, line) = motion_range(&text, at, motion, count, operator);
                    let case = format!("{case} {operator:?} {range:?}");
                    assert!(text.get(range.clone()).is_some(), "{case}");
                    let mut left = text.clone();
                    left.replace_range(range.clone(), "");
                    let cursor = after_delete(&left, range.start, line);
                    assert!(left.is_char_boundary(cursor), "{case}");
                }
            }
            for line in [false, true] {
                assert!(text.get(visual_range(&text, at, 0, line)).is_some());
            }
            if let Some((start, word)) = word_at(&text, at) {
                for forward in [false, true] {
                    let found = search(&text, start, word, forward, true);
                    assert!(found.is_none_or(|i| text.is_char_boundary(i)), "{text:?}");
                }
            }
        }
    }

    #[test]
    fn offsets_are_of_whole_characters() {
        let text = "h\u{e9}llo w\u{f6}rld";
        assert_eq!(apply(text, 1, Motion::Right, None), 3);
        assert_eq!(apply(text, 0, Motion::NextWord, None), 7);
        assert_eq!(apply(text, 0, Motion::LineEnd, None), 12);
    }
}

/// What an ex command names a line by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Address {
    /// A line number, from 0.
    Line(usize),
    /// `.`: the cursor's line.
    Current,
    /// `$`: the last line.
    Last,
    /// `'<`: the first line of the last visual selection.
    VisualStart,
    /// `'>`: its last line.
    VisualEnd,
    /// `'a`: the line of a mark.
    Mark(char),
}

/// A line of an ex command's range: the one `by` lines after `address` (`.+3`, `'a-1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    pub address: Address,
    pub by: isize,
}

impl From<Address> for Line {
    fn from(address: Address) -> Line {
        Line { address, by: 0 }
    }
}

/// The first and last lines an ex command's range names.
pub type LineRange = (Line, Line);

/// Where `:m` and `:t` put lines: below the line `by` lines after `address`, or above the first
/// line when that is `None` (`0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Below {
    pub address: Option<Address>,
    pub by: isize,
}

/// How `:sort` orders lines.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SortBy {
    /// `!`: from the last to the first.
    pub reverse: bool,
    /// `u`: of lines that are alike only the first stays.
    pub unique: bool,
    /// `n`: by the first number in each, those without one first.
    pub number: bool,
    /// `i`: whatever their case.
    pub ignore_case: bool,
}

/// The flags of `:s`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SubstituteFlags {
    /// `g`: every match in a line, not only the first.
    pub global: bool,
    /// `i`: whatever their case.
    pub ignore_case: bool,
    /// `c`: only the matches said yes to.
    pub confirm: bool,
}

/// An ex command typed after `:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ex {
    /// A line number, and a column when there is one, e.g. `42` or `42:5`; from 0.
    Line(usize, Option<usize>),
    /// A line named another way: `$`, `+3`, `'a`; of a range, its last.
    GoTo(Line),
    /// `w`, or `w!` (`force`) over a file changed on disk.
    Write { force: bool },
    /// `q`, or `q!` (`force`).
    Quit { force: bool },
    /// `wq`, `x`, or with `!` as `w!`.
    WriteQuit { force: bool },
    /// `wa`, `qa`, `qa!` (`force`), or `wqa` and `xa`: every file of the window.
    All {
        write: bool,
        quit: bool,
        force: bool,
    },
    /// `noh`: searches are not highlighted, so this does nothing.
    NoHighlight,
    /// `e [path]`: open a file, or with none read the shown one again, `e!` (`force`)
    /// dropping its unsaved edits.
    Edit { path: Option<String>, force: bool },
    /// `sp [path]` (`down`) or `vs [path]`: the file, or with none the shown one, in a new
    /// pane below or to the right.
    Split { path: Option<String>, down: bool },
    /// `s/pattern/replacement/flags` over the lines `range` names (the cursor's when `None`;
    /// `%` is the whole text).
    Substitute {
        range: Option<LineRange>,
        pattern: String,
        replacement: String,
        flags: SubstituteFlags,
    },
    /// `s` or `&` alone: the last substitution again, with its flags for `&&` (`flags`).
    SubstituteAgain {
        range: Option<LineRange>,
        flags: bool,
    },
    /// `d`: deletes the lines (the cursor's when `None`, as for the next ones), into `register`.
    Delete {
        range: Option<LineRange>,
        register: Option<char>,
    },
    /// `y`: copies the lines, into `register`.
    Yank {
        range: Option<LineRange>,
        register: Option<char>,
    },
    /// `>` or `<` (`left`): indents the lines, as many times as there are of them.
    Shift {
        range: Option<LineRange>,
        left: bool,
        times: usize,
    },
    /// `j`: joins the lines, or the one of the range and the next; `j!` (not `spaces`) as they are.
    Join {
        range: Option<LineRange>,
        spaces: bool,
    },
    /// `u`, or `red` (`redo`).
    Undo { redo: bool },
    /// `bn` and `tabn`, or `bp` and `tabp` (not `next`): the pane's next tab, or the one before.
    Tab { next: bool },
    /// `m`, or `t` and `co` (`copy`): moves the lines, or puts a copy of them.
    Put {
        range: Option<LineRange>,
        to: Below,
        copy: bool,
    },
    /// `sort`: orders the lines, all when `None`.
    Sort {
        range: Option<LineRange>,
        by: SortBy,
    },
    /// `g/pattern/d`, or `v` and `g!` (`others`): deletes the lines, of all when `None`, that
    /// match, or those that do not.
    DeleteMatching {
        range: Option<LineRange>,
        pattern: String,
        others: bool,
    },
}

/// Whether `typed` is the ex command `name`, or a start of it with its first `least` letters, which
/// vim takes as well.
fn names(typed: &str, least: usize, name: &str) -> bool {
    typed.len() >= least && name.starts_with(typed)
}

/// Reads an ex command, or says why it is not one.
pub fn parse_ex(typed: &str) -> Result<Ex, String> {
    let typed = typed.trim();
    if let Some((line, column)) = line_and_column(typed) {
        return Ok(Ex::Line(line, column));
    }
    let (range, rest) = ex_range(typed)?;
    let command_end = rest
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(rest.len());
    let (command, args) = rest.split_at(command_end);
    let (force, unforced) = match args.strip_prefix('!') {
        Some(rest) => (true, rest),
        None => (false, args),
    };
    let simple = |ex: Ex, args: &str| match range.is_none() && args.trim().is_empty() {
        true => Ok(ex),
        false => Err(format!("not supported: {typed}")),
    };
    // What follows a command taking a file: nothing, or a path after a blank.
    let file =
        |args: &str| match range.is_none() && (args.is_empty() || args.starts_with([' ', '\t'])) {
            true => Ok(Some(args.trim().to_string()).filter(|path| !path.is_empty())),
            false => Err(format!("not supported: {typed}")),
        };
    // The register the lines go to, as `x` or `"x`.
    let register = || {
        let name = args.trim().trim_start_matches('"');
        let mut chars = name.chars();
        match (chars.next(), chars.next()) {
            (None, _) => Ok(None),
            (Some(c), None) if c.is_ascii_alphabetic() || matches!(c, '+' | '*' | '_') => {
                Ok(Some(c))
            }
            _ => Err(format!("not supported: {typed}")),
        }
    };
    let all = |write, quit| Ex::All { write, quit, force };
    match command {
        "" => {}
        c if names(c, 1, "write") => return simple(Ex::Write { force }, unforced),
        c if names(c, 1, "quit") => return simple(Ex::Quit { force }, unforced),
        c if names(c, 2, "bdelete") || names(c, 3, "close") || names(c, 4, "tabclose") => {
            return simple(Ex::Quit { force }, unforced);
        }
        "wq" => return simple(Ex::WriteQuit { force }, unforced),
        c if names(c, 1, "xit") || names(c, 3, "exit") => {
            return simple(Ex::WriteQuit { force }, unforced);
        }
        c if names(c, 2, "wall") => return simple(all(true, false), args),
        c if names(c, 3, "wqall") || names(c, 2, "xall") => {
            return simple(all(true, true), args);
        }
        c if names(c, 2, "qall") || names(c, 5, "quitall") => {
            return simple(all(false, true), unforced);
        }
        c if names(c, 3, "nohlsearch") => return simple(Ex::NoHighlight, args),
        c if names(c, 1, "edit") => {
            return Ok(Ex::Edit {
                path: file(unforced)?,
                force,
            });
        }
        c if names(c, 2, "split") => {
            return Ok(Ex::Split {
                path: file(args)?,
                down: true,
            });
        }
        c if names(c, 2, "vsplit") => {
            return Ok(Ex::Split {
                path: file(args)?,
                down: false,
            });
        }
        c if names(c, 1, "substitute") && args.trim().is_empty() => {
            let flags = false;
            return Ok(Ex::SubstituteAgain { range, flags });
        }
        c if names(c, 1, "substitute") => return substitute_command(range, args),
        c if names(c, 1, "delete") => {
            let register = register()?;
            return Ok(Ex::Delete { range, register });
        }
        c if names(c, 1, "yank") => {
            let register = register()?;
            return Ok(Ex::Yank { range, register });
        }
        c if names(c, 1, "join") && unforced.trim().is_empty() => {
            let spaces = !force;
            return Ok(Ex::Join { range, spaces });
        }
        c if names(c, 1, "undo") => return simple(Ex::Undo { redo: false }, args),
        c if names(c, 3, "redo") => return simple(Ex::Undo { redo: true }, args),
        c if names(c, 2, "bnext") || names(c, 4, "tabnext") => {
            return simple(Ex::Tab { next: true }, args);
        }
        c if names(c, 2, "bprevious") || names(c, 4, "tabprevious") => {
            return simple(Ex::Tab { next: false }, args);
        }
        c if names(c, 1, "move") || c == "t" || names(c, 2, "copy") => {
            return Ok(Ex::Put {
                range,
                to: below(args.trim())?,
                copy: !c.starts_with('m'),
            });
        }
        c if names(c, 3, "sort") => {
            return Ok(Ex::Sort {
                range,
                by: sort_by(unforced, force)?,
            });
        }
        c if names(c, 1, "global") => return global_command(range, unforced, force),
        c if names(c, 1, "vglobal") => return global_command(range, args, true),
        _ => return Err(format!("not supported: {typed}")),
    }
    // Those without a letter.
    let signs = args.trim_end();
    if !signs.is_empty() && signs.bytes().all(|sign| sign == signs.as_bytes()[0]) {
        let times = signs.len();
        match signs.as_bytes()[0] {
            sign @ (b'>' | b'<') => {
                return Ok(Ex::Shift {
                    range,
                    left: sign == b'<',
                    times,
                });
            }
            b'&' if times <= 2 => {
                let flags = times == 2;
                return Ok(Ex::SubstituteAgain { range, flags });
            }
            _ => {}
        }
    }
    match range {
        Some((_, line)) if args.is_empty() => Ok(Ex::GoTo(line)),
        _ => Err(format!("not a command: {typed}")),
    }
}

/// Of an ex command that takes a file, where the file starts in what is `typed` so far, to complete
/// it. `None` for another command, or before the blank after it.
pub fn ex_file(typed: &str) -> Option<usize> {
    let start = typed.trim_start();
    let command = start.split(|c: char| !c.is_ascii_alphabetic()).next()?;
    let takes =
        names(command, 1, "edit") || names(command, 2, "split") || names(command, 2, "vsplit");
    let rest = start[command.len()..].trim_start_matches('!');
    let file = rest.trim_start();
    (takes && file.len() < rest.len()).then(|| typed.len() - file.len())
}

/// The name of a file at byte `at` of `text`, or the next one in its line, and the line (from 0)
/// written after it (`src/a.rs:12`).
pub fn file_at(text: &str, at: usize) -> Option<(String, Option<usize>)> {
    let named = |c: char| c.is_alphanumeric() || "/._-+~@%#$".contains(c);
    let at = at.min(text.len());
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    let first = at + text[at..end].find(named)?;
    let before = text[start..first].trim_end_matches(named).len();
    let rest = &text[start + before..end];
    let name = &rest[..rest.find(|c| !named(c)).unwrap_or(rest.len())];
    let line = (rest[name.len()..].strip_prefix(':'))
        .map(|after| {
            &after[..after
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(after.len())]
        })
        .and_then(|digits| digits.parse::<usize>().ok());
    // A sentence's end is not of the name.
    let name = name.trim_end_matches('.');
    (!name.is_empty()).then(|| (name.to_owned(), line.map(|line| line.saturating_sub(1))))
}

/// `42` or `42:5` (from 1), as lines and columns from 0.
fn line_and_column(typed: &str) -> Option<(usize, Option<usize>)> {
    // A number with a sign counts from the cursor's line.
    typed.strip_prefix(|c: char| c.is_ascii_digit())?;
    let from_1 = |typed: &str| Some(typed.trim().parse::<usize>().ok()?.saturating_sub(1));
    match typed.split_once(':') {
        Some((line, column)) => Some((from_1(line)?, Some(from_1(column)?))),
        None => Some((from_1(typed)?, None)),
    }
}

/// The range before an ex command, and the rest. As in vim, a line left out by a comma is the
/// cursor's.
fn ex_range(typed: &str) -> Result<(Option<LineRange>, &str), String> {
    if let Some(rest) = typed.strip_prefix('%') {
        let all = (Address::Line(0).into(), Address::Last.into());
        return Ok((Some(all), rest.trim_start()));
    }
    let (first, rest) = range_line(typed)?;
    let Some(rest) = rest.strip_prefix(',') else {
        return Ok((first.map(|line| (line, line)), rest));
    };
    let (last, rest) = range_line(rest)?;
    let [first, last] = [first, last].map(|line| line.unwrap_or(Address::Current.into()));
    Ok((Some((first, last)), rest))
}

/// The line that `typed` starts with, if it does with one, and the rest.
fn range_line(typed: &str) -> Result<(Option<Line>, &str), String> {
    let typed = typed.trim_start();
    let (address, rest) = match address(typed)? {
        Some((address, rest)) => (Some(address), rest),
        None => (None, typed),
    };
    let (by, rest) = offset(rest)?;
    let line = (address.is_some() || by.is_some()).then(|| Line {
        address: address.unwrap_or(Address::Current),
        by: by.unwrap_or(0),
    });
    Ok((line, rest))
}

/// How many lines after an address the offsets that `typed` starts with say (`+3`, `-`, `+1-2`), if
/// it does with any, and the rest.
fn offset(typed: &str) -> Result<(Option<isize>, &str), String> {
    let mut by = None;
    let mut rest = typed.trim_start();
    while let Some(after) = rest.strip_prefix(['+', '-']) {
        let end = after.find(|c: char| !c.is_ascii_digit());
        let (digits, next) = after.split_at(end.unwrap_or(after.len()));
        let lines = match digits {
            "" => 1,
            digits => (digits.parse::<isize>()).map_err(|_| format!("not a line: {typed}"))?,
        };
        let lines = match rest.starts_with('-') {
            true => -lines,
            false => lines,
        };
        by = Some(by.unwrap_or(0isize).saturating_add(lines));
        rest = next.trim_start();
    }
    Ok((by, rest))
}

fn address(typed: &str) -> Result<Option<(Address, &str)>, String> {
    for (prefix, address) in [
        (".", Address::Current),
        ("$", Address::Last),
        ("'<", Address::VisualStart),
        ("'>", Address::VisualEnd),
    ] {
        if let Some(rest) = typed.strip_prefix(prefix) {
            return Ok(Some((address, rest)));
        }
    }
    if let Some(rest) = typed.strip_prefix('\'') {
        let mark = rest.chars().next().filter(|c| c.is_alphabetic());
        let mark = mark.ok_or_else(|| format!("not a mark: {typed}"))?;
        return Ok(Some((Address::Mark(mark), &rest[mark.len_utf8()..])));
    }
    let digits = typed
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(typed.len());
    if digits == 0 {
        return Ok(None);
    }
    let line: usize = typed[..digits]
        .parse()
        .map_err(|_| format!("not a line: {typed}"))?;
    Ok(Some((
        Address::Line(line.saturating_sub(1)),
        &typed[digits..],
    )))
}

/// The line `:m` or `:t` puts lines below: `0`, `3`, `$`, `'a`, `.+1`, `-2` (from the cursor's).
fn below(typed: &str) -> Result<Below, String> {
    let (address, rest) = match address(typed)? {
        Some((_, rest)) if typed.starts_with('0') => (None, rest),
        Some((address, rest)) => (Some(address), rest),
        None => (Some(Address::Current), typed),
    };
    match offset(rest)? {
        (by, "") if !typed.is_empty() => Ok(Below {
            address,
            by: by.unwrap_or(0),
        }),
        _ => Err(format!("give a line to put them below, not \"{typed}\"")),
    }
}

/// The flags of `:sort`.
fn sort_by(flags: &str, reverse: bool) -> Result<SortBy, String> {
    let mut by = SortBy {
        reverse,
        ..SortBy::default()
    };
    for flag in flags.chars().filter(|c| !c.is_whitespace()) {
        match flag {
            'u' => by.unique = true,
            'n' => by.number = true,
            'i' => by.ignore_case = true,
            _ => return Err(format!("not a flag: {flag}")),
        }
    }
    Ok(by)
}

/// `/pattern/d`, any punctuation in place of `/`.
fn global_command(range: Option<LineRange>, args: &str, others: bool) -> Result<Ex, String> {
    match split_at_delimiter(args) {
        Some((_, parts)) if parts.len() == 2 && matches!(parts[1].trim(), "d" | "delete") => {
            Ok(Ex::DeleteMatching {
                range,
                pattern: parts[0].clone(),
                others,
            })
        }
        _ => Err("only deleting lines is supported: g/pattern/d".into()),
    }
}

/// `/pattern/replacement/flags`, any punctuation in place of `/`.
fn substitute_command(range: Option<LineRange>, args: &str) -> Result<Ex, String> {
    let Some((delimiter, parts)) = split_at_delimiter(args) else {
        return Err("give a pattern: s/pattern/replacement/".into());
    };
    if parts.len() > 3 {
        return Err(format!("too many {delimiter}: s{args}"));
    }
    let mut parts = parts.into_iter();
    let pattern = parts.next().unwrap_or_default();
    let replacement = parts.next().unwrap_or_default();
    let flags = parts.next().unwrap_or_default();
    if let Some(bad) = flags.chars().find(|c| !"gic".contains(*c)) {
        return Err(format!("not a flag: {bad}"));
    }
    Ok(Ex::Substitute {
        range,
        pattern,
        replacement,
        flags: SubstituteFlags {
            global: flags.contains('g'),
            ignore_case: flags.contains('i'),
            confirm: flags.contains('c'),
        },
    })
}

/// The punctuation `args` start with, and the parts after it, split at each one no backslash
/// escapes; an escaped one is itself.
fn split_at_delimiter(args: &str) -> Option<(char, Vec<String>)> {
    let mut chars = args.chars();
    let delimiter = chars
        .next()
        .filter(|c| c.is_ascii_punctuation() && *c != '\\')?;
    let mut parts = Vec::new();
    let mut part = String::new();
    let mut escaped = false;
    for c in chars {
        match (escaped, c) {
            (false, '\\') => escaped = true,
            (false, c) if c == delimiter => parts.push(std::mem::take(&mut part)),
            (true, c) if c == delimiter => {
                escaped = false;
                part.push(c);
            }
            (true, c) => {
                escaped = false;
                part.push('\\');
                part.push(c);
            }
            (false, c) => part.push(c),
        }
    }
    parts.push(part);
    Some((delimiter, parts))
}

/// `text` with its lines, each with its line break, as `edit` makes them. Without a break at its
/// end, the last one has none then either.
fn edit_lines(text: &str, edit: impl FnOnce(&mut Vec<&str>)) -> String {
    let newline = newline_at(text, 0);
    let ended = text.is_empty() || text.ends_with('\n');
    let whole = match ended {
        true => text.to_owned(),
        false => format!("{text}{newline}"),
    };
    let mut lines: Vec<&str> = whole.split_inclusive('\n').collect();
    edit(&mut lines);
    let new = lines.concat();
    match new.strip_suffix(newline).filter(|_| !ended) {
        Some(new) => new.to_owned(),
        None => new,
    }
}

/// `line` without its line break.
fn line_body(line: &str) -> &str {
    line.trim_end_matches(['\n', '\r'])
}

/// `:m`, or `:t` when `copy`: `text` with its lines `first` to `last` (from 0), or a copy of them,
/// below the first `to` lines, and which line the last of them is then. An error when they would
/// go within themselves.
pub fn put_lines(
    text: &str,
    (first, last): (usize, usize),
    to: usize,
    copy: bool,
) -> Result<(String, usize), String> {
    if !copy && (first + 1..=last).contains(&to) {
        return Err("lines cannot be moved into themselves".into());
    }
    let count = last + 1 - first;
    let at = match !copy && to > last {
        true => to - count,
        false => to,
    };
    let new = edit_lines(text, |lines| {
        let put = lines[first..=last].to_vec();
        if !copy {
            lines.drain(first..=last);
        }
        lines.splice(at..at, put);
    });
    Ok((new, at + count - 1))
}

/// `:sort`: `text` with its lines `first` to `last` (from 0) in order.
pub fn sort_lines(text: &str, (first, last): (usize, usize), by: SortBy) -> String {
    let number = |line: &str| -> Option<i128> {
        let start = line.find(|c: char| c.is_ascii_digit())?;
        let digits = &line[start..];
        let end = digits.find(|c: char| !c.is_ascii_digit());
        let number: i128 = digits[..end.unwrap_or(digits.len())].parse().ok()?;
        Some(match line[..start].ends_with('-') {
            true => -number,
            false => number,
        })
    };
    let order = |a: &str, b: &str| {
        let (a, b) = (line_body(a), line_body(b));
        match (by.number, by.ignore_case) {
            (true, _) => number(a).cmp(&number(b)),
            (false, true) => a.to_lowercase().cmp(&b.to_lowercase()),
            (false, false) => a.cmp(b),
        }
    };
    edit_lines(text, |lines| {
        let mut sorted: Vec<&str> = lines.drain(first..=last).collect();
        sorted.sort_by(|a, b| match by.reverse {
            true => order(b, a),
            false => order(a, b),
        });
        if by.unique {
            sorted.dedup_by(|b, a| order(a, b).is_eq());
        }
        lines.splice(first..first, sorted);
    })
}

/// `:g/pattern/d`, or `:v/pattern/d` with `others`: `text` without those of its lines `first` to
/// `last` (from 0) that match, or that do not; which line is then where the last of them was; and
/// how many they were. `None` when there are none.
pub fn delete_matching(
    text: &str,
    (first, last): (usize, usize),
    pattern: &Pattern,
    others: bool,
) -> Option<(String, usize, usize)> {
    let mut deleted = 0;
    let mut at = None;
    let new = edit_lines(text, |lines| {
        let mut next = 0;
        lines.retain(|line| {
            let here = next;
            next += 1;
            let matches = pattern.is_match(line_body(line));
            let goes = (first..=last).contains(&here) && matches != others;
            if goes {
                at = Some(here - deleted);
                deleted += 1;
            }
            !goes
        });
    });
    at.map(|at| (new, at, deleted))
}

/// What a vim replacement makes of a match: `&` and `\0` are the match, `\1` to `\9` its groups,
/// `\n` a line break, and `\&` a `&`. `\U` and `\L` put what follows in upper or lower case until
/// `\E`, and `\u` and `\l` the next character.
fn replacement(vim: &str, found: &regex::Captures) -> String {
    let mut out = String::new();
    // Whether to put characters in upper case, or in lower: the next one, and those until `\E`.
    let (mut once, mut all) = (None, None);
    let mut put = |text: &str, once: &mut Option<bool>, all: Option<bool>| {
        for c in text.chars() {
            match once.take().or(all) {
                Some(true) => out.extend(c.to_uppercase()),
                Some(false) => out.extend(c.to_lowercase()),
                None => out.push(c),
            }
        }
    };
    let group = |n: usize| found.get(n).map_or("", |group| group.as_str());
    let mut chars = vim.chars();
    while let Some(c) = chars.next() {
        match c {
            '&' => put(group(0), &mut once, all),
            '\\' => match chars.next() {
                Some(d) if let Some(n) = d.to_digit(10) => put(group(n as usize), &mut once, all),
                // A line break, as `\r` is in vim (whose `\n` is a null byte).
                Some('n' | 'r') => put("\n", &mut once, all),
                Some('t') => put("\t", &mut once, all),
                Some('u') => once = Some(true),
                Some('l') => once = Some(false),
                Some('U') => all = Some(true),
                Some('L') => all = Some(false),
                Some('E' | 'e') => (once, all) = (None, None),
                Some(other) => put(other.encode_utf8(&mut [0; 4]), &mut once, all),
                None => put("\\", &mut once, all),
            },
            c => put(c.encode_utf8(&mut [0; 4]), &mut once, all),
        }
    }
    out
}

/// A match that `:s` replaces: its bytes, its line (from 0), and what goes in its place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Substitution {
    pub range: std::ops::Range<usize>,
    pub line: usize,
    pub with: String,
}

/// The matches that `:s` replaces in `text` over its lines `first` to `last` (from 0), in order,
/// or why the pattern is wrong.
pub fn substitutions(
    text: &str,
    (first, last): (usize, usize),
    pattern: &str,
    with: &str,
    flags: SubstituteFlags,
) -> Result<Vec<Substitution>, String> {
    let regex = regex::RegexBuilder::new(pattern)
        .case_insensitive(flags.ignore_case)
        .build()
        .map_err(|e| match e {
            regex::Error::Syntax(why) => why
                .lines()
                .last()
                .unwrap_or_default()
                .trim()
                .trim_start_matches("error: ")
                .to_owned(),
            e => e.to_string(),
        })?;
    let most = match flags.global {
        true => usize::MAX,
        false => 1,
    };
    let mut matches = Vec::new();
    let mut start = 0;
    for (n, line) in text.split_inclusive('\n').enumerate().take(last + 1) {
        let (body, crlf) = match line.strip_suffix("\r\n") {
            Some(body) => (body, true),
            None => (line.strip_suffix('\n').unwrap_or(line), false),
        };
        let found = match n < first {
            true => 0,
            false => most,
        };
        for captures in regex.captures_iter(body).take(found) {
            let Some(whole) = captures.get(0) else {
                continue;
            };
            let mut with = replacement(with, &captures);
            // Line breaks put in are the line's own kind.
            if crlf {
                with = with.replace('\n', "\r\n");
            }
            matches.push(Substitution {
                range: start + whole.start()..start + whole.end(),
                line: n,
                with,
            });
        }
        start += line.len();
    }
    Ok(matches)
}

/// `text` with `matches` of it, in order, replaced.
pub fn replace_matches(text: &str, matches: &[Substitution]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for found in matches {
        out.push_str(&text[at..found.range.start]);
        out.push_str(&found.with);
        at = found.range.end;
    }
    out.push_str(&text[at..]);
    out
}
