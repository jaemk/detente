//! `<details>` in Markdown from GitHub, which shows only its summary until it is clicked. What
//! draws Markdown knows no such thing, so each is written as a code block holding a [`Details`],
//! which it can be told to draw another way.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use super::references::{code_span, fence_run};

/// The language of the code block a [`Details`] is written as.
pub const DETAILS: &str = "detente-details";

/// A `<details>` element.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Details {
    /// The page it is on, as [`fold_details`] was given it.
    pub page: String,
    /// Whether it says to be shown unfolded.
    pub open: bool,
    /// Its summary, as Markdown on one line.
    pub summary: String,
    /// What it holds, as Markdown.
    pub body: String,
}

impl Details {
    /// Reads the text of a code block of [`DETAILS`].
    pub fn parse(block: &str) -> Option<Details> {
        serde_json::from_str(block).ok()
    }

    /// It as it is written on GitHub.
    pub fn source(&self) -> String {
        let open = if self.open { " open" } else { "" };
        let (summary, body) = (&self.summary, &self.body);
        format!("<details{open}>\n<summary>{summary}</summary>\n\n{body}\n\n</details>")
    }
}

/// `markdown` from `page` with each `<details>` that starts a line as a code block of
/// [`DETAILS`]. Those within one are left in its body. One in a list or a quote, without its end,
/// in code, or in a comment is left as it is.
pub fn fold_details(markdown: &str, page: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    walk(markdown, page, |piece| match piece {
        Piece::Text(range) => out.push_str(&markdown[range]),
        Piece::Folded(block) => {
            // A blank line ends the HTML before it, which would take the block as its text.
            if !out.is_empty() {
                out.push_str(if out.ends_with('\n') { "\n" } else { "\n\n" });
            }
            out.push_str(&format!("~~~{DETAILS}\n{block}\n~~~\n\n"));
        }
    });
    out
}

/// Where the text of `markdown` is that [`fold_details`] leaves as it is.
pub(super) fn pieces(markdown: &str) -> Vec<Range<usize>> {
    let mut pieces = Vec::new();
    walk(markdown, "", |piece| {
        if let Piece::Text(range) = piece {
            pieces.push(range);
        }
    });
    pieces
}

enum Piece {
    /// A line left as it is.
    Text(Range<usize>),
    /// A `<details>`, as the text of its code block.
    Folded(String),
}

/// Gives `each` the pieces of `markdown` in order.
fn walk(markdown: &str, page: &str, mut each: impl FnMut(Piece)) {
    let mut fence = None;
    let mut comment = false;
    let mut at = 0;
    while at < markdown.len() {
        let rest = &markdown[at..];
        let line = first_line(rest);
        if fence.is_none()
            && !comment
            && let Some((details, length)) = read(rest, page)
            && let Ok(block) = serde_json::to_string(&details)
        {
            each(Piece::Folded(block));
            at += length;
            continue;
        }
        if !comment {
            step_fence(line, &mut fence);
        }
        if fence.is_none() {
            comment = match (line.rfind("<!--"), line.rfind("-->")) {
                (Some(open), Some(close)) => open > close,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => comment,
            };
        }
        each(Piece::Text(at..at + line.len()));
        at += line.len();
    }
}

/// The first line of `text`, with its line break.
fn first_line(text: &str) -> &str {
    text.split_inclusive('\n').next().unwrap_or("")
}

/// Moves `fence`, the fence of the code block open before `line`, past it.
pub(super) fn step_fence(line: &str, fence: &mut Option<(char, usize)>) {
    let inner = line.trim_start_matches([' ', '>']);
    let run = fence_run(inner);
    *fence = match *fence {
        Some((mark, length)) => {
            let closes = run.is_some_and(|(m, n)| m == mark && n >= length)
                && inner.trim_start_matches(mark).trim().is_empty();
            (!closes).then_some((mark, length))
        }
        None => run,
    };
}

/// The length of the tag `name` that `text` starts with (`/name` for its end).
fn tag(text: &str, name: &str) -> Option<usize> {
    let after = text.strip_prefix('<')?;
    let named = (after.get(..name.len())?).eq_ignore_ascii_case(name);
    let after = &after[name.len()..];
    if !named || !after.starts_with(|c: char| c == '>' || c.is_ascii_whitespace()) {
        return None;
    }
    Some(1 + name.len() + after.find('>')? + 1)
}

/// The `<details>` that `text` starts with, and its length with its end.
fn read(text: &str, page: &str) -> Option<(Details, usize)> {
    let start = tag(text, "details")?;
    let end = start + ending(&text[start..])?;
    let length = end + tag(&text[end..], "/details")?;
    let attributes = text["<details".len()..start - 1].split_ascii_whitespace();
    let open = attributes
        .map(|attribute| attribute.split('=').next().unwrap_or(attribute))
        .any(|name| name.eq_ignore_ascii_case("open"));
    let (summary, body) = summary(&text[start..end]);
    let details = Details {
        page: page.to_owned(),
        open,
        summary,
        body: body.trim_matches(['\n', '\r']).trim_end().to_owned(),
    };
    Some((details, length))
}

/// Where the `</details>` is that ends the one whose inside `text` starts with.
fn ending(text: &str) -> Option<usize> {
    let mut depth = 0;
    let mut fence = None;
    let mut at = 0;
    while at < text.len() {
        let line = first_line(&text[at..]);
        let coded = fence.is_some();
        step_fence(line, &mut fence);
        let mut in_line = if coded || fence.is_some() {
            line.len()
        } else {
            0
        };
        while let Some(found) = line[in_line..].find(['`', '<']) {
            in_line += found;
            let rest = &line[in_line..];
            if rest.starts_with('`') {
                in_line += code_span(rest);
                continue;
            }
            if tag(rest, "/details").is_some() {
                if depth == 0 {
                    return Some(at + in_line);
                }
                depth -= 1;
            } else if tag(rest, "details").is_some() {
                depth += 1;
            }
            in_line += 1;
        }
        at += line.len();
    }
    None
}

/// The summary the inside of a `<details>` starts with, and what is after it.
fn summary(inside: &str) -> (String, &str) {
    let text = inside.trim_start();
    let named = tag(text, "summary").and_then(|start| {
        let end = text.to_ascii_lowercase()[start..].find("</summary>")?;
        Some((start, start + end))
    });
    let Some((start, end)) = named else {
        return ("Details".into(), inside);
    };
    let words: Vec<&str> = text[start..end].split_whitespace().collect();
    let summary = match words.is_empty() {
        true => "Details".into(),
        false => words.join(" "),
    };
    (summary, &text[end + "</summary>".len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Markdown and the details `markdown` is of, in order.
    fn parts(markdown: &str) -> Vec<Result<Details, String>> {
        let folded = fold_details(markdown, "p");
        let mut parts = Vec::new();
        let mut rest = folded.as_str();
        while let Some((before, after)) = rest.split_once("~~~detente-details\n") {
            let (block, after) = after.split_once("\n~~~\n").unwrap();
            parts.push(Err(before.trim().to_owned()));
            parts.push(Ok(Details::parse(block).unwrap()));
            rest = after;
        }
        parts.push(Err(rest.trim().to_owned()));
        parts.retain(|part| !matches!(part, Err(text) if text.is_empty()));
        parts
    }

    fn details(summary: &str, body: &str) -> Result<Details, String> {
        Ok(Details {
            page: "p".into(),
            open: false,
            summary: summary.into(),
            body: body.into(),
        })
    }

    #[test]
    fn details_are_folded_with_what_is_around_them() {
        let text = |text: &str| Err(text.to_owned());
        assert_eq!(
            parts("a\n<details>\n<summary>One <b>two</b></summary>\n\n- b\n\n</details>\n\nc"),
            [text("a"), details("One <b>two</b>", "- b"), text("c")]
        );
        assert_eq!(
            parts("<Details><SUMMARY>\n x\n y </SUMMARY>b</Details> after"),
            [details("x y", "b"), text("after")]
        );
        assert_eq!(parts("<details>\nb\n</details>"), [details("Details", "b")]);
        let open = parts("<details class=\"x\" open=\"\">b</details>");
        assert!(open[0].as_ref().unwrap().open);
    }

    #[test]
    fn one_within_another_is_left_in_it() {
        let inner = "<details><summary>in</summary>\n\nb\n\n</details>";
        let outer = format!("<details><summary>out</summary>\n\n{inner}\n\nc\n</details>\n");
        assert_eq!(
            parts(&outer),
            [details("out", &format!("{inner}\n\nc"))],
            "{outer}"
        );
        assert_eq!(parts(inner), [details("in", "b")]);
        // It is written again as it was read.
        let read = details("in", "b").unwrap();
        assert_eq!(parts(&read.source()), [Ok(read)]);
    }

    #[test]
    fn its_end_is_not_one_in_code() {
        let body = "```html\n</details>\n```\n\nand `</details>` too";
        assert_eq!(
            parts(&format!(
                "<details><summary>s</summary>\n\n{body}\n</details>"
            )),
            [details("s", body)]
        );
    }

    #[test]
    fn what_is_not_a_block_of_its_own_is_left() {
        for markdown in [
            "```\n<details>\nb\n</details>\n```\n",
            "<!--\n<details>\nb\n</details>\n-->\n",
            "- a\n  <details>\n  b\n  </details>\n",
            "> <details>\n> b\n> </details>\n",
            "<details>\n<summary>s</summary>\nno end\n",
            "<detailsx>b</details>\n",
            "text <details>b</details>\n",
            "plain \u{e9}\n",
            "",
        ] {
            assert_eq!(fold_details(markdown, "p"), markdown);
        }
        // A comment on its own line does not hide what follows it.
        assert_eq!(parts("<!-- x -->\n<details>b</details>").len(), 2);
    }
}
