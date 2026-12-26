//! What of a region's text its cells show: all of it, or for long unchanged text its ends and
//! the lines around one found in it.

use std::ops::Range;

use gpui::HighlightStyle;

/// Unchanged text longer than this many lines shows only its ends.
pub const COLLAPSE_LINES: usize = 8;
/// Lines kept at each end of collapsed unchanged text, and around a line shown in it.
const CONTEXT_LINES: usize = 3;
/// A longer changed text is shown this many lines at a time, each in a row of its own.
pub const ROW_LINES: usize = 40;

/// How much of a text is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    All,
    /// This [`ROW_LINES`] lines of it, counted from 0.
    Part(usize),
    /// Its ends, when it is longer than [`COLLAPSE_LINES`].
    Ends,
    /// The ends, and the lines around this one (from 0).
    Around(usize),
}

/// The part of `text` a [`Show::Part`] shows, its first byte and line, and how that is shown.
/// The rest are of the whole text.
fn part(text: &str, show: Show) -> (&str, usize, usize, Show) {
    let Show::Part(part) = show else {
        return (text, 0, 0, show);
    };
    // Where the line after `n` more of them starts in `text`.
    let past = |text: &str, n: usize| match n {
        0 => 0,
        n => (text.match_indices('\n').nth(n - 1)).map_or(text.len(), |(at, _)| at + 1),
    };
    let line = part * ROW_LINES;
    let at = past(text, line);
    let text = &text[at..];
    (&text[..past(text, ROW_LINES)], at, line, Show::All)
}

impl Show {
    /// The bytes of `text` a [`Show::Part`] shows, all of it for the rest.
    pub fn bytes(self, text: &str) -> Range<usize> {
        let (shown, at, ..) = part(text, self);
        at..at + shown.len()
    }

    /// The lines shown of `count`, in runs.
    fn lines(self, count: usize) -> Vec<Range<usize>> {
        if self == Show::All || count <= COLLAPSE_LINES {
            return std::iter::once(0..count).collect();
        }
        let around = match self {
            Show::Around(line) if line < count => Some(line),
            _ => None,
        };
        let around = around
            .map(|line| line.saturating_sub(CONTEXT_LINES)..(line + CONTEXT_LINES + 1).min(count));
        let mut runs: Vec<Range<usize>> = Vec::new();
        let ends = [0..CONTEXT_LINES, count - CONTEXT_LINES..count];
        for run in [Some(ends[0].clone()), around, Some(ends[1].clone())] {
            match (runs.last_mut(), run) {
                (_, None) => {}
                // One line is not worth counting.
                (Some(last), Some(run)) if run.start <= last.end + 1 => {
                    last.end = last.end.max(run.end);
                }
                (_, Some(run)) => runs.push(run),
            }
        }
        runs
    }

    /// Whether line `line` of a text of `count` is shown.
    pub fn shows(self, line: usize, count: usize) -> bool {
        self.lines(count).iter().any(|run| run.contains(&line))
    }
}

/// `text` without its final line break, and its lines.
fn lines_of(text: &str) -> (&str, Vec<&str>) {
    let text = text.strip_suffix('\n').unwrap_or(text);
    (text, text.split('\n').collect())
}

/// `text` for display: without its final line break, the lines `show` leaves out counted in
/// their place.
pub fn display(text: &str, show: Show) -> String {
    let (text, _, _, show) = part(text, show);
    let (_, lines) = lines_of(text);
    let mut out = String::new();
    let mut end = 0;
    for run in show.lines(lines.len()) {
        if run.start > 0 {
            let hidden = run.start - end;
            out.push_str(&format!("\n... {hidden} unchanged lines ...\n"));
        }
        end = run.end;
        out.push_str(&lines[run].join("\n"));
    }
    out
}

/// The line number of each line of `display(text, show)` for a text starting on line `first`
/// (from 0), from 1: `None` for the count of the lines hidden, and for a part past its end.
pub fn display_numbers(text: &str, show: Show, first: usize) -> Vec<Option<usize>> {
    let (text, _, before, show) = part(text, show);
    if before > 0 && text.is_empty() {
        return vec![None];
    }
    let mut numbers = Vec::new();
    for run in show.lines(lines_of(text).1.len()) {
        if run.start > 0 {
            numbers.push(None);
        }
        numbers.extend(run.map(|line| Some(first + before + line + 1)));
    }
    numbers
}

/// The styles of `display(text, show)`, from `styles`: those of a text holding `text` at
/// `start`.
pub fn display_styles(
    text: &str,
    show: Show,
    start: usize,
    styles: &[(Range<usize>, HighlightStyle)],
) -> Vec<(Range<usize>, HighlightStyle)> {
    let (text, at, _, show) = part(text, show);
    let start = start + at;
    let (_, lines) = lines_of(text);
    let length = |lines: &[&str]| lines.iter().map(|l| l.len() + 1).sum::<usize>();
    let mut out = Vec::new();
    // Where the run is in `text` and in the display.
    let (mut from, mut to, mut end) = (0, 0, 0);
    for run in show.lines(lines.len()) {
        if run.start > 0 {
            from += length(&lines[end..run.start]);
            let hidden = run.start - end;
            to += format!("... {hidden} unchanged lines ...\n").len();
        }
        end = run.end;
        let len = length(&lines[run]);
        // Without the last line's break.
        let (a, b) = (start + from, start + from + len - 1);
        let first = styles.partition_point(|(r, _)| r.end <= a);
        for (r, style) in styles[first..].iter().take_while(|(r, _)| r.start < b) {
            let (s, e) = (r.start.max(a), r.end.min(b));
            if s < e {
                out.push((s - a + to..e - a + to, *style));
            }
        }
        from += len;
        to += len;
    }
    out
}
