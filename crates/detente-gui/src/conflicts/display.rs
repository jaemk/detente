//! What of a region's text its cells show: all of it, or for long unchanged text its ends and
//! the lines around one found in it.

use std::ops::Range;

use gpui::HighlightStyle;

/// Unchanged text longer than this many lines shows only its ends.
pub const COLLAPSE_LINES: usize = 8;
/// Lines kept at each end of collapsed unchanged text, and around a line shown in it.
const CONTEXT_LINES: usize = 3;

/// How much of a text longer than [`COLLAPSE_LINES`] is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    All,
    Ends,
    /// The ends, and the lines around this one (from 0).
    Around(usize),
}

impl Show {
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
/// (from 0), from 1: `None` for the count of the lines hidden.
pub fn display_numbers(text: &str, show: Show, first: usize) -> Vec<Option<usize>> {
    let mut numbers = Vec::new();
    for run in show.lines(lines_of(text).1.len()) {
        if run.start > 0 {
            numbers.push(None);
        }
        numbers.extend(run.map(|line| Some(first + line + 1)));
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
