//! `#N` and `@name` in Markdown from GitHub turned into links, as GitHub shows them.

/// HTML elements whose text is left as it is.
const VERBATIM: [&str; 3] = ["a", "code", "pre"];

/// `markdown` from `page` (a pull request's or an issue's URL) with each `#N` linked to issue
/// or pull request N of its repository and each `@name` to the user's page. Code, links, URLs,
/// and HTML tags are left as they are, as is all of it when `page` is not a URL of those.
pub fn link_references(markdown: &str, page: &str) -> String {
    let Some((repository, host)) = page_parts(page) else {
        return markdown.to_owned();
    };
    let mut out = String::with_capacity(markdown.len());
    // The fence of the code block the lines are in: its character and length.
    let mut fence: Option<(char, usize)> = None;
    // Whether the line before was blank or indented code, and whether a list is open: an
    // indented line is code after the former, outside the latter.
    let (mut blank, mut list) = (true, false);
    let mut paragraph = String::new();
    for line in markdown.split_inclusive('\n') {
        let inner = line.trim_start_matches([' ', '>']);
        let run = fence_run(inner);
        if let Some((mark, length)) = fence {
            out.push_str(line);
            if run.is_some_and(|(m, n)| m == mark && n >= length)
                && inner.trim_start_matches(mark).trim().is_empty()
            {
                fence = None;
            }
            continue;
        }
        let indented = line.starts_with("    ") || line.starts_with('\t');
        let code = indented && blank && !list;
        let empty = line.trim().is_empty();
        if run.is_some() || code || empty || definition(inner) {
            link_paragraph(&mut paragraph, repository, host, &mut out);
            out.push_str(line);
            fence = run;
            blank = empty || code;
            continue;
        }
        if !indented {
            list = list_item(inner) || (list && !blank);
        }
        blank = false;
        paragraph.push_str(line);
    }
    link_paragraph(&mut paragraph, repository, host, &mut out);
    out
}

/// The repository's URL and the host's, of a pull request's or an issue's URL.
fn page_parts(page: &str) -> Option<(&str, &str)> {
    let at = page.rfind("/pull/").or_else(|| page.rfind("/issues/"))?;
    let repository = &page[..at];
    let start = repository.find("://")? + 3;
    let host = start + repository[start..].find('/')?;
    Some((repository, &repository[..host]))
}

/// The fence a line opens or closes: its character and how many.
fn fence_run(line: &str) -> Option<(char, usize)> {
    let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let length = line.len() - line.trim_start_matches(mark).len();
    // Backticks followed by more on the line are a code span.
    let span = mark == '`' && line[length..].contains('`');
    (length >= 3 && !span).then_some((mark, length))
}

/// Whether a line defines a link: `[name]: url`.
fn definition(line: &str) -> bool {
    line.starts_with('[')
        && line
            .find("]:")
            .is_some_and(|end| !line[1..end].contains(']'))
}

/// Whether a line starts a list item.
fn list_item(line: &str) -> bool {
    let number = line.trim_start_matches(|c: char| c.is_ascii_digit());
    let after = match number.len() < line.len() {
        true => number.strip_prefix(['.', ')']),
        false => line.strip_prefix(['-', '*', '+']),
    };
    after.is_some_and(|rest| rest.starts_with([' ', '\t']))
}

/// Appends `paragraph` to `out` with its references linked, and empties it.
fn link_paragraph(paragraph: &mut String, repository: &str, host: &str, out: &mut String) {
    let text = paragraph.as_str();
    // Up to where `text` is in `out`.
    let mut copied = 0;
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let before = text[..at].chars().next_back();
        let skip = match c {
            '\\' => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
            '`' => code_span(rest),
            '[' => link(rest),
            '!' | '<' => match image(rest) {
                Some((length, target)) => {
                    out.push_str(&text[copied..at]);
                    out.push_str(&format!("[{}]({target})", &rest[..length]));
                    at += length;
                    copied = at;
                    continue;
                }
                None if c == '<' => html(rest),
                None => 1,
            },
            'h' | 'w' => url(rest, before),
            '#' | '@' => {
                if let Some((length, target)) = reference(rest, before, repository, host) {
                    out.push_str(&text[copied..at]);
                    out.push_str(&format!("[{}]({target})", &rest[..length]));
                    at += length;
                    copied = at;
                    continue;
                }
                1
            }
            _ => c.len_utf8(),
        };
        at += skip;
    }
    out.push_str(&text[copied..]);
    paragraph.clear();
}

/// How far to go past the backticks `rest` starts with: the code span they open, or only
/// themselves when nothing closes it.
fn code_span(rest: &str) -> usize {
    let ticks = rest.len() - rest.trim_start_matches('`').len();
    let mut at = ticks;
    while let Some(found) = rest[at..].find('`') {
        let start = at + found;
        let length = rest[start..].len() - rest[start..].trim_start_matches('`').len();
        at = start + length;
        if length == ticks {
            return at;
        }
    }
    ticks
}

/// How far to go past the `[` `rest` starts with: the whole link or image text and target,
/// or the bracket alone when it is not one.
fn link(rest: &str) -> usize {
    let mut depth = 0;
    let mut chars = rest.char_indices();
    let end = loop {
        let Some((at, c)) = chars.next() else {
            return 1;
        };
        match c {
            '\\' => _ = chars.next(),
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    break at + 1;
                }
            }
            _ => {}
        }
    };
    let close = match rest[end..].chars().next() {
        Some('(') => ')',
        Some('[') => ']',
        _ => return 1,
    };
    let open = if close == ')' { '(' } else { '[' };
    let mut depth = 0;
    for (at, c) in rest[end..].char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return end + at + 1;
            }
        }
    }
    1
}

/// The length and URL of the image `rest` starts with, `![TEXT](URL)` or an `img` tag, when it is
/// on the web.
fn image(rest: &str) -> Option<(usize, &str)> {
    let (length, target) = if let Some(image) = rest.strip_prefix('!') {
        let length = image.starts_with('[').then(|| link(image))?;
        let (_, target) = image[..length].strip_suffix(')')?.rsplit_once("](")?;
        (1 + length, target.split_whitespace().next()?)
    } else {
        let name = rest.get(1..5)?.to_ascii_lowercase();
        if !name.starts_with("img") || !name.ends_with([' ', '\n', '\t']) {
            return None;
        }
        let end = rest.find('>')?;
        let source = rest[..end].split_once("src=")?.1;
        let quote = source.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        (end + 1, source[1..].split_once(quote)?.0)
    };
    let plain = |c: char| !c.is_whitespace() && !"()<>[]\\".contains(c);
    let web = target.starts_with("https://") || target.starts_with("http://");
    (web && target.chars().all(plain)).then_some((length, target))
}

/// How far to go past the `<` `rest` starts with: a comment, an autolink, a tag, or the whole
/// of an element whose text is left alone.
fn html(rest: &str) -> usize {
    if rest.starts_with("<!--") {
        return rest.find("-->").map_or(rest.len(), |end| end + 3);
    }
    let opens = rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/');
    let Some(end) = rest.find('>').filter(|_| opens) else {
        return 1;
    };
    let name: String = (rest[1..].chars())
        .take_while(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    if !VERBATIM.contains(&name.as_str()) {
        return end + 1;
    }
    let closing = format!("</{name}>");
    let lower = rest.to_ascii_lowercase();
    lower
        .find(&closing)
        .map_or(end + 1, |at| at + closing.len())
}

/// How far to go past the `h` or `w` `rest` starts with: the whole URL when it starts one.
fn url(rest: &str, before: Option<char>) -> usize {
    let starts = ["http://", "https://", "www."]
        .iter()
        .any(|start| rest.starts_with(start));
    if !starts || before.is_some_and(char::is_alphanumeric) {
        return 1;
    }
    rest.find(|c: char| c.is_whitespace() || c == '<')
        .unwrap_or(rest.len())
}

/// The length and link target of the reference `rest` starts with, after `before`.
fn reference(
    rest: &str,
    before: Option<char>,
    repository: &str,
    host: &str,
) -> Option<(usize, String)> {
    // Part of a word, an address, a path, or an entity.
    if before.is_some_and(|c| c.is_alphanumeric() || "_#&/\\@.-=+".contains(c)) {
        return None;
    }
    let name = &rest[1..];
    let number = rest.starts_with('#');
    let part = |c: char| match number {
        true => c.is_ascii_digit(),
        false => c.is_ascii_alphanumeric() || c == '-',
    };
    let length = name.find(|c| !part(c)).unwrap_or(name.len());
    let (name, after) = name.split_at(length);
    let mut after = after.chars();
    let next = after.next();
    if next.is_some_and(|c| c.is_alphanumeric() || "_@/".contains(c))
        || (next == Some('.') && after.next().is_some_and(char::is_alphanumeric))
    {
        return None;
    }
    let target = if number {
        name.parse::<u64>().ok().filter(|&n| n > 0)?;
        format!("{repository}/issues/{name}")
    } else {
        let login = !name.starts_with('-') && !name.ends_with('-');
        if name.is_empty() || name.len() > 39 || !login {
            return None;
        }
        format!("{host}/{name}")
    };
    Some((1 + length, target))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://github.com/o/n/pull/12";

    fn issue(n: u64) -> String {
        format!("[#{n}](https://github.com/o/n/issues/{n})")
    }

    #[test]
    fn numbers_and_names_are_linked() {
        let linked = |markdown: &str| link_references(markdown, PAGE);
        assert_eq!(linked("#12 is it"), format!("{} is it", issue(12)));
        assert_eq!(
            linked("(#3), #4."),
            format!("({}), {}.", issue(3), issue(4))
        );
        assert_eq!(
            linked("- cc @ann-b, **@bo**"),
            "- cc [@ann-b](https://github.com/ann-b), **[@bo](https://github.com/bo)**"
        );
        assert_eq!(linked("fixes:#5\n"), format!("fixes:{}\n", issue(5)));
        // An indented line in a list is the list's text.
        assert_eq!(
            linked("- a\n\n    #6\n"),
            format!("- a\n\n    {}\n", issue(6))
        );
        assert_eq!(
            link_references("#1", "https://github.com/o/n/issues/2"),
            issue(1)
        );
    }

    #[test]
    fn images_link_to_themselves() {
        let linked = |markdown: &str| link_references(markdown, PAGE);
        let image = "![a #1](https://x.y/a.png \"t\")";
        assert_eq!(
            linked(&format!("see {image} #2")),
            format!("see [{image}](https://x.y/a.png) {}", issue(2))
        );
        let tag = "<img width=\"9\" alt=\"a\" src=\"https://x.y/a?b=c\" />";
        assert_eq!(linked(tag), format!("[{tag}](https://x.y/a?b=c)"));
        for markdown in [
            "[![a](https://x.y/a.png)](u)",
            "<a href=\"u\"><img src=\"https://x.y/a.png\"></a>",
            "![a](docs/a.png) ![b] !",
            "![a][b]",
            "`![a](https://x.y/a.png)`",
            "<img src=https://x.y/a.png>",
            "<img",
        ] {
            assert_eq!(linked(markdown), markdown, "{markdown}");
        }
    }

    #[test]
    fn code_links_and_words_are_left_alone() {
        for markdown in [
            "a#1",
            "me@example.com",
            "#1a and #0",
            "`#1` and ``a ` @b``",
            "```\n#1 @a\n```\n",
            "~~~~\n~~~\n#1\n~~~~\n",
            "> ```\n> #1\n> ```\n",
            "text\n\n    #1\n    @a\n",
            "[#1](u) [see @a][r] ![#2](v)",
            "[r]: https://x.y/#1\n",
            "https://x.y/a#1 www.x.y/@a",
            "<https://x.y/#1> <a href=\"u\">#1</a> <code>@a</code>",
            "<!-- #1\n@a -->",
            "\\#1 &#123; @types/node @a.b",
        ] {
            assert_eq!(link_references(markdown, PAGE), markdown, "{markdown}");
        }
        assert_eq!(link_references("#1 @a", "not a page"), "#1 @a");
        // What follows each is linked as usual.
        assert_eq!(
            link_references("`x` #1 [y](u) #2 <br> #3 ` #4", PAGE),
            format!(
                "`x` {} [y](u) {} <br> {} ` {}",
                issue(1),
                issue(2),
                issue(3),
                issue(4)
            )
        );
    }
}
