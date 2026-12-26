//! Edits of whole lines: commenting, moving, duplicating, and deleting those that cursors and
//! selections are in.

use std::borrow::Cow;
use std::ops::Range;
use std::path::Path;

/// What a line is commented with: the text before it and after it (see [`comment_style`]).
pub type CommentStyle = (&'static str, &'static str);

/// What to do with the lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEdit<'a> {
    /// Comments them, or takes the comments out when all are commented.
    Comment(CommentStyle),
    MoveUp,
    MoveDown,
    /// Puts a copy beside them, and the cursors in the upper of the two.
    DuplicateUp,
    /// Puts a copy beside them, and the cursors in the lower of the two.
    DuplicateDown,
    Delete,
    /// Puts [`texts`] above them: one above each run of lines when there are as many, else all
    /// above each.
    PutAbove(&'a [String]),
}

/// A text after an edit of its lines.
pub struct Edited {
    pub text: String,
    /// Where each line of the text before is.
    lines: Vec<Placed>,
}

/// Where a line went, in bytes.
struct Placed {
    was: usize,
    now: usize,
    /// Without its line break.
    len: usize,
    columns: Columns,
}

/// Where the columns of a line went: those at `from` or later are `shift` further on, but not
/// before `from`.
#[derive(Clone, Copy, Default)]
struct Columns {
    from: usize,
    shift: isize,
}

impl Edited {
    /// Where the byte `was` of the text before is.
    pub fn place(&self, was: usize) -> usize {
        let line = &self.lines[self.line_of(was)];
        let Columns { from, shift } = line.columns;
        let mut column = was - line.was;
        if column >= from {
            column = from.max(column.saturating_add_signed(shift));
        }
        self.text
            .floor_char_boundary(line.now + column.min(line.len))
    }

    /// Where the bytes `was`, selected in the text before, are. An end at the start of a line
    /// stays after the line above it, the last one selected.
    pub fn selection(&self, was: Range<usize>) -> Range<usize> {
        let start = self.place(was.start);
        let last = self.line_of(was.end);
        if was.is_empty() || self.lines[last].was != was.end {
            return start..self.place(was.end);
        }
        let above = &self.lines[last - 1];
        let end = above.now + above.len;
        start
            ..end
                + unbroken(self.text[end..].split_inclusive('\n').next().unwrap_or(""))
                    .1
                    .len()
    }

    fn line_of(&self, was: usize) -> usize {
        self.lines.partition_point(|line| line.was <= was) - 1
    }
}

/// A line of the text an edit makes.
struct Line<'a> {
    text: Cow<'a, str>,
    end: &'a str,
    /// Which line of the text before it is.
    was: Option<(usize, Columns)>,
}

/// Does `edit` to the lines of `text` that `selections` are in, each a cursor when empty. `None`
/// when there is nothing to do, as moving the last line down.
pub fn edit<'a>(text: &'a str, selections: &[Range<usize>], edit: LineEdit<'a>) -> Option<Edited> {
    let old = split(text);
    let mut runs = runs(&old, selections);
    let mut lines: Vec<Line> = (old.iter().enumerate())
        .map(|(at, (text, end))| Line {
            text: (*text).into(),
            end,
            was: Some((at, Columns::default())),
        })
        .collect();
    let copy = |run: &Range<usize>| {
        old[run.clone()].iter().map(|(text, end)| Line {
            text: (*text).into(),
            end,
            was: None,
        })
    };
    // The empty line after the last line break stays last.
    let count = old.len() - usize::from(old[old.len() - 1].0.is_empty());
    match edit {
        LineEdit::Comment(style) => {
            let bodies = |run: &Range<usize>| -> Vec<&str> {
                old[run.clone()].iter().map(|(text, _)| *text).collect()
            };
            let all: Vec<&str> = runs.iter().flat_map(bodies).collect();
            let commenting = Commenting::of(&all, style);
            for run in &runs {
                let done = commenting.done(&bodies(run));
                for ((at, line), (text, columns)) in
                    run.clone().zip(&mut lines[run.clone()]).zip(done)
                {
                    line.text = text.into();
                    line.was = Some((at, columns));
                }
            }
        }
        LineEdit::MoveUp => {
            runs = joined(runs, count);
            if runs.first()?.start == 0 {
                return None;
            }
            for run in &runs {
                lines[run.start - 1..run.end].rotate_left(1);
            }
        }
        LineEdit::MoveDown => {
            runs = joined(runs, count);
            if runs.last()?.end == count {
                return None;
            }
            for run in &runs {
                lines[run.start..run.end + 1].rotate_right(1);
            }
        }
        LineEdit::DuplicateUp => {
            for run in runs.iter().rev() {
                lines.splice(run.end..run.end, copy(run));
            }
        }
        LineEdit::DuplicateDown => {
            for run in runs.iter().rev() {
                lines.splice(run.start..run.start, copy(run));
            }
        }
        LineEdit::Delete => {
            for run in runs.iter().rev() {
                lines.drain(run.clone());
            }
        }
        LineEdit::PutAbove(texts) => {
            let each = texts.len() == runs.len();
            for (i, run) in runs.iter().enumerate().rev() {
                let put = if each { &texts[i..=i] } else { texts };
                let put = put.iter().map(|text| {
                    let (text, end) = unbroken(text);
                    Line {
                        text: text.into(),
                        end,
                        was: None,
                    }
                });
                lines.splice(run.start..run.start, put);
            }
        }
    }
    let edited = put_together(&old, lines);
    (edited.text != text).then_some(edited)
}

/// The text of `lines`, made of `old`.
fn put_together(old: &[(&str, &str)], lines: Vec<Line>) -> Edited {
    let mut text = String::new();
    let mut placed: Vec<Option<(usize, usize, Columns)>> = vec![None; old.len()];
    let count = lines.len();
    // Where one that is no more is: at the line after it, or at the last.
    let mut next = (0, 0);
    for (i, line) in lines.into_iter().enumerate() {
        next = (text.len(), line.text.len());
        if let Some((at, columns)) = line.was {
            placed[at] = Some((next.0, next.1, columns));
        }
        text.push_str(&line.text);
        // The last line has no line break, whichever it was.
        if i + 1 < count {
            text.push_str(if line.end.is_empty() {
                line_break(old)
            } else {
                line.end
            });
        }
    }
    let mut lines = Vec::with_capacity(old.len());
    let mut was: usize = old.iter().map(|(text, end)| text.len() + end.len()).sum();
    for ((text, end), placed) in old.iter().zip(placed).rev() {
        was -= text.len() + end.len();
        let (now, len, columns) = placed.unwrap_or((next.0, next.1, Columns::default()));
        next = (now, len);
        lines.push(Placed {
            was,
            now,
            len,
            columns,
        });
    }
    lines.reverse();
    Edited { text, lines }
}

/// The lines of `text` that each of `selections` is in, with their line breaks.
pub fn texts(text: &str, selections: &[Range<usize>]) -> Vec<String> {
    let lines = split(text);
    let whole = |(text, end): &(&str, &str)| {
        let end = if end.is_empty() {
            line_break(&lines)
        } else {
            end
        };
        format!("{text}{end}")
    };
    (runs(&lines, selections).into_iter())
        .map(|run| lines[run].iter().map(whole).collect())
        .collect()
}

/// The lines of `text`, each with its line break. The last one has none.
fn split(text: &str) -> Vec<(&str, &str)> {
    let mut lines: Vec<_> = text.split_inclusive('\n').map(unbroken).collect();
    if text.is_empty() || text.ends_with('\n') {
        lines.push(("", ""));
    }
    lines
}

/// `text` without the line break it ends with, and that.
fn unbroken(text: &str) -> (&str, &str) {
    let line = text.strip_suffix('\n').unwrap_or(text);
    let line = match line.len() < text.len() {
        true => line.strip_suffix('\r').unwrap_or(line),
        false => line,
    };
    text.split_at(line.len())
}

/// The line break of `lines`: the first one's.
fn line_break<'a>(lines: &[(&str, &'a str)]) -> &'a str {
    match lines[0].1 {
        "" => "\n",
        end => end,
    }
}

/// The runs of lines that `selections` are in, in order. One that ends at the start of a line
/// leaves that line out, and those that share a line are one.
fn runs(lines: &[(&str, &str)], selections: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut starts = Vec::with_capacity(lines.len());
    let mut at = 0;
    for (text, end) in lines {
        starts.push(at);
        at += text.len() + end.len();
    }
    let line_of = |at: usize| starts.partition_point(|start| *start <= at) - 1;
    let mut selections = selections.to_vec();
    selections.sort_by_key(|selection| selection.start);
    let mut runs: Vec<Range<usize>> = Vec::new();
    for selection in selections {
        let first = line_of(selection.start);
        let last = line_of(selection.end);
        let whole = last > first && starts[last] == selection.end;
        let end = if whole { last } else { last + 1 };
        match runs.last_mut() {
            Some(run) if first < run.end => run.end = run.end.max(end),
            _ => runs.push(first..end),
        }
    }
    runs
}

/// `runs` of the first `count` lines, those next to each other as one.
fn joined(runs: Vec<Range<usize>>, count: usize) -> Vec<Range<usize>> {
    let mut joined: Vec<Range<usize>> = Vec::new();
    for run in runs {
        let run = run.start..run.end.min(count);
        match joined.last_mut() {
            _ if run.is_empty() => {}
            Some(last) if last.end == run.start => last.end = run.end,
            _ => joined.push(run),
        }
    }
    joined
}

/// How a file's lines are commented, by its name: the text before a line and after it (empty
/// for line comments). `None` for a file of a kind not known.
pub fn comment_style(path: &Path) -> Option<CommentStyle> {
    let name = path.file_name()?.to_str()?;
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    let hash = [
        "Makefile",
        "Dockerfile",
        "Containerfile",
        ".gitignore",
        ".gitattributes",
    ];
    if hash.contains(&name) {
        return Some(("#", ""));
    }
    Some(match extension.to_ascii_lowercase().as_str() {
        "rs" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "js" | "jsx" | "mjs" | "cjs"
        | "ts" | "tsx" | "mts" | "cts" | "go" | "java" | "kt" | "kts" | "swift" | "scala"
        | "cs" | "dart" | "zig" | "proto" | "php" | "groovy" | "gradle" | "v" | "sv" | "jsonc"
        | "glsl" | "wgsl" | "m" | "mm" | "fs" | "fsx" | "sol" => ("//", ""),
        "py" | "pyi" | "sh" | "bash" | "zsh" | "fish" | "rb" | "pl" | "pm" | "toml" | "yaml"
        | "yml" | "r" | "ex" | "exs" | "nix" | "cmake" | "conf" | "tf" | "hcl" | "ps1" | "jl"
        | "awk" | "mk" | "dockerfile" | "env" | "cfg" | "properties" | "gitignore" => ("#", ""),
        "sql" | "lua" | "hs" | "elm" | "ada" | "adb" | "ads" => ("--", ""),
        "lisp" | "el" | "clj" | "cljs" | "scm" | "rkt" | "asm" | "s" | "ini" => (";", ""),
        "tex" | "sty" | "erl" | "hrl" => ("%", ""),
        "vim" => ("\"", ""),
        "css" | "scss" | "less" => ("/*", "*/"),
        "html" | "htm" | "xml" | "svg" | "md" | "markdown" | "vue" | "svelte" => ("<!--", "-->"),
        _ => return None,
    })
}

/// Comments lines, or takes their comments out.
struct Commenting {
    style: CommentStyle,
    out: bool,
    /// All of the lines are blank. Else those that are stay as they are.
    blank: bool,
}

impl Commenting {
    /// What toggling the comments of `lines` does: takes them out when each line that is not
    /// blank has one.
    fn of(lines: &[&str], style: CommentStyle) -> Commenting {
        let (before, after) = style;
        let commented = |line: &&str| {
            let text = line.trim();
            text.len() >= before.len() + after.len()
                && text.starts_with(before)
                && text.ends_with(after)
        };
        let filled = || lines.iter().filter(|line| !line.trim().is_empty());
        let blank = filled().next().is_none();
        Commenting {
            style,
            out: !blank && filled().all(commented),
            blank,
        }
    }

    /// The new texts of `lines`, one after another, and where their columns went. Comments go
    /// after the least indentation among them.
    fn done(&self, lines: &[&str]) -> Vec<(String, Columns)> {
        let (before, after) = self.style;
        let skipped = |line: &str| !self.blank && line.trim().is_empty();
        let least = (lines.iter().filter(|line| !skipped(line)))
            .map(|line| line.len() - line.trim_start_matches([' ', '\t']).len())
            .min()
            .unwrap_or(0);
        let done = |line: &&str| {
            if skipped(line) {
                return ((*line).to_owned(), Columns::default());
            }
            if !self.out {
                let (indent, rest) = line.split_at(least);
                let space = if after.is_empty() { "" } else { " " };
                let columns = Columns {
                    from: least,
                    shift: before.len() as isize + 1,
                };
                return (format!("{indent}{before} {rest}{space}{after}"), columns);
            }
            let indent = &line[..line.len() - line.trim_start().len()];
            // Blanks after a comment to the line's end are of its text.
            let text = match after.is_empty() {
                true => line.trim_start(),
                false => line.trim(),
            };
            let inner = &text[before.len()..text.len() - after.len()];
            let shorter = inner.strip_prefix(' ').unwrap_or(inner);
            let columns = Columns {
                from: indent.len(),
                shift: -((before.len() + inner.len() - shorter.len()) as isize),
            };
            let inner = match after.is_empty() {
                true => shorter,
                false => shorter.strip_suffix(' ').unwrap_or(shorter),
            };
            (format!("{indent}{inner}"), columns)
        };
        lines.iter().map(done).collect()
    }
}

/// `covered`, whole lines, with their comments toggled: taken out when each line that is not
/// blank is commented, else put on those. Blank lines alone stay as they are.
pub fn toggle_comment(covered: &str, style: CommentStyle) -> String {
    let lines = split(covered);
    let bodies: Vec<&str> = lines.iter().map(|(text, _)| *text).collect();
    let commenting = Commenting::of(&bodies, style);
    if commenting.blank {
        return covered.to_owned();
    }
    (commenting.done(&bodies).into_iter().zip(&lines))
        .map(|((text, _), (_, end))| text + end)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: CommentStyle = ("#", "");

    /// `text` with its selections marked: `[` and `]` around one, `|` for a cursor.
    fn parse(marked: &str) -> (String, Vec<Range<usize>>) {
        let (mut text, mut selections, mut start) = (String::new(), Vec::new(), 0);
        for c in marked.chars() {
            match c {
                '|' => selections.push(text.len()..text.len()),
                '[' => start = text.len(),
                ']' => selections.push(start..text.len()),
                c => text.push(c),
            }
        }
        (text, selections)
    }

    /// `marked` after `how`, marked as it was, or `None` when there was nothing to do.
    fn done(marked: &str, how: LineEdit) -> Option<String> {
        let (text, selections) = parse(marked);
        let edited = edit(&text, &selections, how)?;
        let mut marks: Vec<(usize, char)> = Vec::new();
        for selection in selections {
            let now = edited.selection(selection.clone());
            match selection.is_empty() {
                true => marks.push((now.start, '|')),
                false => marks.extend([(now.start, '['), (now.end, ']')]),
            }
        }
        marks.sort_by_key(|(at, _)| *at);
        let mut out = edited.text.clone();
        for (at, mark) in marks.into_iter().rev() {
            out.insert(at, mark);
        }
        Some(out)
    }

    #[test]
    fn moves_the_lines_selected() {
        let up = |marked| done(marked, LineEdit::MoveUp);
        let down = |marked| done(marked, LineEdit::MoveDown);
        assert_eq!(up("a\nb|c\nd\n").as_deref(), Some("b|c\na\nd\n"));
        assert_eq!(down("a\nb|c\nd\n").as_deref(), Some("a\nd\nb|c\n"));
        // The line an end at its start is in stays.
        assert_eq!(down("[a\nb\n]c\nd").as_deref(), Some("c\n[a\nb\n]d"));
        assert_eq!(down("a[a\nb]b\nc\n").as_deref(), Some("c\na[a\nb]b\n"));
        // Each run of lines moves by one, and lines next to each other as one run.
        assert_eq!(up("a\n|b\nc\n|d\n").as_deref(), Some("|b\na\n|d\nc\n"));
        assert_eq!(up("a\n|b\n|c\nd\n").as_deref(), Some("|b\n|c\na\nd\n"));
        // At either end there is nowhere to go, for any of them.
        assert_eq!(up("|a\nb\n|c\n"), None);
        assert_eq!(down("|a\nb\n|c\n"), None);
        assert_eq!(down("a\nb\n|"), None, "the empty line after the last");
        assert_eq!(up("a\nb\n|"), None);
        assert_eq!(up("|"), None);
        // A last line without a line break gets one, and the one that is last now has none.
        assert_eq!(up("a\n|b").as_deref(), Some("|b\na"));
        assert_eq!(down("[a\n]b").as_deref(), Some("b\n[a]"));
        assert_eq!(up("a\r\n|b").as_deref(), Some("|b\r\na"));
    }

    #[test]
    fn duplicates_the_lines_selected() {
        let up = |marked| done(marked, LineEdit::DuplicateUp);
        let down = |marked| done(marked, LineEdit::DuplicateDown);
        assert_eq!(up("a|b\nc\n").as_deref(), Some("a|b\nab\nc\n"));
        assert_eq!(down("a|b\nc\n").as_deref(), Some("ab\na|b\nc\n"));
        assert_eq!(down("[a\nb\n]c").as_deref(), Some("a\nb\n[a\nb\n]c"));
        assert_eq!(up("[a\nb\n]c").as_deref(), Some("[a\nb\n]a\nb\nc"));
        // Two cursors in a line are one copy of it, and two lines one of each.
        assert_eq!(down("a|b|\nc").as_deref(), Some("ab\na|b|\nc"));
        assert_eq!(down("|a\n|b").as_deref(), Some("a\n|a\nb\n|b"));
        assert_eq!(up("|a\n|b").as_deref(), Some("|a\na\n|b\nb"));
        assert_eq!(down("a\r\n|b").as_deref(), Some("a\r\nb\r\n|b"));
    }

    #[test]
    fn deletes_the_lines_selected() {
        let delete = |marked| done(marked, LineEdit::Delete);
        assert_eq!(delete("a\nb|b\ncc\n").as_deref(), Some("a\nc|c\n"));
        assert_eq!(delete("aaaa|\nb\n").as_deref(), Some("b|\n"));
        assert_eq!(
            delete("aa|\n\u{e9}\u{e9}").as_deref(),
            Some("\u{e9}|\u{e9}")
        );
        assert_eq!(delete("a\n|b\nc\n|d\n").as_deref(), Some("a\n|c\n|"));
        // The last line goes with the line break before it.
        assert_eq!(delete("a\nb|").as_deref(), Some("a|"));
        assert_eq!(delete("a\n|").as_deref(), Some("|a"));
        assert_eq!(delete("a|").as_deref(), Some("|"));
        assert_eq!(delete("|"), None);
    }

    #[test]
    fn comments_the_lines_selected() {
        let comment = |marked| done(marked, LineEdit::Comment(HASH));
        assert_eq!(comment("  a|b\n").as_deref(), Some("  # a|b\n"));
        assert_eq!(comment(" | ab\n").as_deref(), Some(" | # ab\n"));
        assert_eq!(comment("  # a|b\n").as_deref(), Some("  a|b\n"));
        assert_eq!(comment("  #| ab\n").as_deref(), Some("  |ab\n"));
        assert_eq!(comment("  #a|b\n").as_deref(), Some("  a|b\n"));
        // Those of all cursors go one way, after the least indentation of the run.
        assert_eq!(
            comment("# a|\n\n  b|\n").as_deref(),
            Some("# # a|\n\n  # b|\n")
        );
        assert_eq!(
            comment("[  a\n\n b\n]c").as_deref(),
            Some("[ #  a\n\n # b\n]c")
        );
        assert_eq!(
            comment("[ #  a\n\n # b\n]c").as_deref(),
            Some("[  a\n\n b\n]c")
        );
        // An empty line gets one, to write it.
        assert_eq!(comment("a\n  |\n").as_deref(), Some("a\n  # |\n"));
        assert_eq!(comment("a\n  # |\n").as_deref(), Some("a\n  |\n"));
        assert_eq!(comment("|").as_deref(), Some("# |"));
        // White space that is not indentation is not split.
        assert_eq!(
            comment("[ a\n\u{3000}b]").as_deref(),
            Some("# [ a\n# \u{3000}b]")
        );
        let html = done("<p|>\r\n", LineEdit::Comment(("<!--", "-->")));
        assert_eq!(html.as_deref(), Some("<!-- <p|> -->\r\n"));
    }

    #[test]
    fn copies_and_puts_whole_lines() {
        let (text, cursors) = parse("a|a\nb\nc|c");
        let copied = texts(&text, &cursors);
        assert_eq!(copied, ["aa\n", "cc\n"]);
        let put = |marked, texts: &[&str]| {
            let texts: Vec<String> = texts.iter().map(|text| text.to_string()).collect();
            done(marked, LineEdit::PutAbove(&texts))
        };
        assert_eq!(put("a\nb|b", &["x\n"]).as_deref(), Some("a\nx\nb|b"));
        assert_eq!(put("a\n|", &["x\ny\n"]).as_deref(), Some("a\nx\ny\n|"));
        let each = put("|a\nb|", &["x\n", "y\n"]);
        assert_eq!(each.as_deref(), Some("x\n|a\ny\nb|"));
        let all = put("|a\nb|\nc|", &["x\n", "y\n"]);
        assert_eq!(all.as_deref(), Some("x\ny\n|a\nx\ny\nb|\nx\ny\nc|"));
    }

    #[test]
    fn comments_lines_in_and_out() {
        let rust = comment_style(Path::new("src/lib.rs")).unwrap();
        let text = "    a\n\n      b\n";
        let commented = toggle_comment(text, rust);
        assert_eq!(commented, "    // a\n\n    //   b\n");
        assert_eq!(toggle_comment(&commented, rust), text);
        // Blanks at a line's end stay.
        assert_eq!(toggle_comment("// a  \r\n", rust), "a  \r\n");
        // Some commented, some not: all are commented.
        assert_eq!(toggle_comment("// a\nb\n", rust), "// // a\n// b\n");
        assert_eq!(toggle_comment("  \n\n", rust), "  \n\n");
        let html = comment_style(Path::new("index.html")).unwrap();
        assert_eq!(toggle_comment("<p>\n", html), "<!-- <p> -->\n");
        assert_eq!(toggle_comment("<!-- <p> -->\n", html), "<p>\n");
        assert_eq!(comment_style(Path::new("Makefile")), Some(HASH));
        assert_eq!(comment_style(Path::new("notes.unknown")), None);
    }
}
