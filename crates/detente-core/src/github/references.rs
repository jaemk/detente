//! What GitHub makes of the text of Markdown written there: `#N`, `@name`, and commits are links,
//! an address on it is shown by its name, and `:name:` is an emoji. Tickets of other trackers are
//! links too, as the user's settings say.

use std::borrow::Cow;
use std::ops::Range;

use crate::pictures::themed;
use crate::tickets::Tickets;

/// HTML elements whose text is left as it is.
const VERBATIM: [&str; 3] = ["a", "code", "pre"];

/// The elements whose tag at the start of a line makes it, and what follows up to a blank line,
/// HTML with no Markdown in it, as CommonMark lists them.
const BLOCKS: &[&str] = &[
    "address",
    "article",
    "aside",
    "base",
    "basefont",
    "blockquote",
    "body",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hr",
    "html",
    "iframe",
    "legend",
    "li",
    "link",
    "main",
    "menu",
    "menuitem",
    "nav",
    "noframes",
    "ol",
    "optgroup",
    "option",
    "p",
    "param",
    "search",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "track",
    "ul",
];

/// `markdown` from `page` (a pull request's or an issue's URL) with each `#N` linked to issue
/// or pull request N of its repository, `OWNER/NAME#N` to that one's, each `@name` to the user's
/// page, and each whole commit hash to the commit. The address of any of these on the page's host
/// is shown as GitHub names it, and `:tada:` is its emoji. Only the `tickets` it names are linked
/// when `page` is not a URL of those. Code, links, other URLs, and HTML tags are left as they are.
pub fn link_references(markdown: &str, page: &str, tickets: &Tickets) -> String {
    let on = page_parts(page);
    if on.is_none() && tickets.is_empty() {
        return markdown.to_owned();
    }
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
            link_paragraph(&mut paragraph, on, tickets, &mut out);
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
    link_paragraph(&mut paragraph, on, tickets, &mut out);
    out
}

/// `markdown` of a file with each `<picture>` that has a version for dark themes as the `img` tag in
/// it, which names both ([`versions`](crate::pictures::versions)). Spaces fill the rest of the
/// element, so that what comes after is where it was. Code is left as it is.
pub fn with_dark_pictures(markdown: &str) -> String {
    rewrite(markdown, |rest| match rest.as_bytes()[0] {
        b'`' => (code_span(rest), None),
        b'<' => match picture_at(rest, |target| !target.is_empty()) {
            Some((length, mut drawn, _)) if drawn.len() <= length => {
                drawn.extend(std::iter::repeat_n(' ', length - drawn.len()));
                (length, Some(drawn))
            }
            _ => (1, None),
        },
        _ => (0, None),
    })
}

/// `markdown` with the code in its text as plain text, between its backticks. Blocks of code are left
/// as they are.
pub fn with_plain_code(markdown: &str) -> String {
    rewrite(markdown, |rest| {
        if !rest.starts_with('`') {
            return (0, None);
        }
        let length = code_span(rest);
        let span = rest[..length].replace('\n', " ");
        (length, Some(plain_markdown(&span)))
    })
}

/// Plain `text` as Markdown that is drawn as `text`, with its lines and their indentation.
pub fn plain_markdown(text: &str) -> String {
    let line = |line: &str| {
        let inner = line.trim_start();
        let mut drawn = "\u{a0}".repeat(line.len() - inner.len());
        for c in inner.trim_end().chars() {
            if c.is_ascii_punctuation() {
                drawn.push('\\');
            }
            drawn.push(c);
        }
        drawn
    };
    let paragraphs = text.split("\n\n").map(|paragraph| {
        let lines = paragraph.lines().filter(|line| !line.trim().is_empty());
        lines.map(line).collect::<Vec<_>>().join("\\\n")
    });
    paragraphs.collect::<Vec<_>>().join("\n\n")
}

/// `markdown` with what `replace` gives in place of what it starts with, asked at each character out
/// of fenced code: how far to go on, or 0 for the character alone, and what to put there, if anything.
fn rewrite(markdown: &str, replace: impl Fn(&str) -> (usize, Option<String>)) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut fence: Option<(char, usize)> = None;
    // Up to where `markdown` is in `out`, and where to look on.
    let (mut copied, mut at) = (0, 0);
    let mut starts_line = true;
    while let Some(c) = markdown[at..].chars().next() {
        let rest = &markdown[at..];
        if std::mem::take(&mut starts_line) {
            let line = rest.split_inclusive('\n').next().unwrap_or(rest);
            let run = fence_run(line.trim_start_matches([' ', '>']));
            let closes = |(mark, length)| run.is_some_and(|(m, n)| m == mark && n >= length);
            if fence.is_some() || run.is_some() {
                fence = match fence {
                    Some(open) => Some(open).filter(|open| !closes(*open)),
                    None => run,
                };
                at += line.len();
                starts_line = true;
                continue;
            }
        }
        let (length, with) = match c {
            // What it escapes is text.
            '\\' => (1 + rest[1..].chars().next().map_or(0, char::len_utf8), None),
            _ => replace(rest),
        };
        let length = length.max(c.len_utf8());
        if let Some(with) = with {
            out.push_str(&markdown[copied..at]);
            out.push_str(&with);
            copied = at + length;
        }
        at += length;
        starts_line = markdown[..at].ends_with('\n');
    }
    out.push_str(&markdown[copied..]);
    out
}

/// Where plain `text`, as a commit's message, names a page, and the page: web addresses, and with
/// the URL of a `repository` on GitHub also `#N` and whole commit hashes of it, `OWNER/NAME#N`, and
/// `OWNER/NAME@HASH`. The `tickets` it names too.
pub fn plain_links(
    text: &str,
    repository: Option<&str>,
    tickets: &Tickets,
) -> Vec<(Range<usize>, String)> {
    let addresses = crate::links::addresses(text);
    let mut addresses = addresses.into_iter().peekable();
    let host = repository.and_then(|url| url.rsplitn(3, '/').nth(2));
    let of = repository.zip(host);
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        if let Some(range) = addresses.next_if(|range| range.start == at) {
            at = range.end;
            let url = text[range.clone()].to_owned();
            found.push((range, url));
            continue;
        }
        let (rest, before) = (&text[at..], text[..at].chars().next_back());
        let named = of.and_then(|(repository, host)| match c {
            '#' => reference(rest, before, repository, host),
            c if c.is_ascii_alphanumeric() && starts_word(before) => {
                let (length, link) = word(rest, repository, host)?;
                let (_, target) = link.strip_suffix(')')?.rsplit_once("](")?;
                Some((length, target.to_owned()))
            }
            _ => None,
        });
        match named.or_else(|| tickets.starting(rest, before)) {
            Some((length, url)) => {
                found.push((at..at + length, url));
                at += length;
            }
            None => at += c.len_utf8(),
        }
    }
    found
}

/// The repository's URL and the host's, of the URL of a pull request, an issue, a commit, or a
/// release.
fn page_parts(page: &str) -> Option<(&str, &str)> {
    let kinds = ["/pull/", "/issues/", "/commit/", "/releases/"];
    let at = kinds.iter().find_map(|kind| page.rfind(kind))?;
    let repository = &page[..at];
    let start = repository.find("://")? + 3;
    let host = start + repository[start..].find('/')?;
    Some((repository, &repository[..host]))
}

/// The fence a line opens or closes: its character and how many.
pub(super) fn fence_run(line: &str) -> Option<(char, usize)> {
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

/// Where in `paragraph` HTML with no Markdown in it starts, if it does: at a line starting with
/// the tag of one of [`BLOCKS`], or at its start when any other tag is all of its first line.
fn html_block(paragraph: &str) -> Option<usize> {
    let mut start = 0;
    for line in paragraph.split_inclusive('\n') {
        let mut inner = line.trim_start_matches([' ', '>']);
        if list_item(inner) {
            inner = inner[inner.find([' ', '\t'])?..].trim_start();
        }
        let at = start + line.len() - inner.len();
        let rest = &paragraph[at..];
        if let Some(tag) = inner.strip_prefix('<') {
            let name = tag.strip_prefix('/').unwrap_or(tag);
            let length = run(name, |c| c.is_ascii_alphanumeric());
            let (name, after) = name.split_at(length);
            let block = BLOCKS.iter().any(|b| b.eq_ignore_ascii_case(name));
            if block && (after.is_empty() || after.starts_with([' ', '\t', '\r', '\n', '>', '/'])) {
                return Some(at);
            }
            let alone = || inner.trim_end().find('>') == Some(inner.trim_end().len() - 1);
            // What is shown as a picture with a link is Markdown.
            let shown = || picture(rest).is_some() || image(rest).is_some();
            if start == 0 && !name.is_empty() && alone() && !shown() {
                return Some(at);
            }
        }
        start += line.len();
    }
    None
}

/// The Markdown `link`, `[TEXT](URL)` with maybe code in the text, as HTML.
fn as_html(link: &str) -> String {
    let parts = (link.strip_prefix('[')).and_then(|l| l.strip_suffix(')')?.split_once("]("));
    let Some((text, url)) = parts else {
        return link.to_owned();
    };
    let mut shown = String::new();
    for (i, part) in text.split('`').enumerate() {
        match i % 2 {
            0 => shown.push_str(part),
            _ => shown.push_str(&format!("<code>{part}</code>")),
        }
    }
    format!("<a href=\"{url}\">{shown}</a>")
}

/// Appends `paragraph` to `out` with the `tickets` it names linked, and, `on` a repository and host
/// ([`page_parts`]), what GitHub links. Empties it.
fn link_paragraph(
    paragraph: &mut String,
    on: Option<(&str, &str)>,
    tickets: &Tickets,
    out: &mut String,
) {
    let text = paragraph.as_str();
    let block = html_block(text).unwrap_or(text.len());
    // Up to where `text` is in `out`.
    let mut copied = 0;
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let before = text[..at].chars().next_back();
        // `[TEXT](URL)`, or the element where Markdown is not read.
        let linked = |shown: &str, target: &str| match at < block {
            true => format!("[{shown}]({target})"),
            false => format!("<a href=\"{target}\">{shown}</a>"),
        };
        let skip = match c {
            '\\' => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
            '`' => code_span(rest),
            '[' => link(rest),
            '<' if on.is_some()
                && let Some((length, drawn, target)) = picture(rest) =>
            {
                out.push_str(&text[copied..at]);
                out.push_str(&linked(&drawn, target));
                at += length;
                copied = at;
                continue;
            }
            '!' | '<' => match image(rest).filter(|_| c == '<' || at < block) {
                Some((length, _)) if on.is_none() => length,
                Some((length, target)) => {
                    out.push_str(&text[copied..at]);
                    out.push_str(&linked(&rest[..length], target));
                    at += length;
                    copied = at;
                    continue;
                }
                None if c == '<' => html(rest),
                None => 1,
            },
            ':' => match on.and_then(|_| named_emoji(rest, before)) {
                Some((length, emoji)) => {
                    out.push_str(&text[copied..at]);
                    out.push_str(emoji);
                    at += length;
                    copied = at;
                    continue;
                }
                None => 1,
            },
            c if c.is_ascii_alphanumeric() && starts_word(before) => {
                let address = url(rest);
                let named = on.and_then(|(repository, host)| match address {
                    0 => word(rest, repository, host),
                    length => shown_address(&rest[..length], repository, host),
                });
                let ticket = || {
                    let (length, page) = tickets.starting(rest, before)?;
                    Some((length, format!("[{}]({page})", &rest[..length])))
                };
                let named = named.or_else(|| ticket().filter(|_| address == 0));
                if let Some((length, link)) = named {
                    out.push_str(&text[copied..at]);
                    match at < block {
                        true => out.push_str(&link),
                        false => out.push_str(&as_html(&link)),
                    }
                    at += length;
                    copied = at;
                    continue;
                }
                address.max(1)
            }
            '#' | '@' => {
                let named =
                    on.and_then(|(repository, host)| reference(rest, before, repository, host));
                if let Some((length, target)) = named {
                    out.push_str(&text[copied..at]);
                    out.push_str(&linked(&rest[..length], &target));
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
pub(super) fn code_span(rest: &str) -> usize {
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
    image_at(rest).filter(|(_, target)| is_web(target))
}

/// [`image`], wherever it is.
fn image_at(rest: &str) -> Option<(usize, &str)> {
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
    Some((length, target))
}

/// Whether `target` is an address on the web that can be the target of a link as it is.
fn is_web(target: &str) -> bool {
    let plain = |c: char| !c.is_whitespace() && !"()<>[]\\".contains(c);
    let web = target.starts_with("https://") || target.starts_with("http://");
    web && target.chars().all(plain)
}

/// The length of the `picture` element `rest` starts with, when it has a version for dark themes;
/// its `img` tag, which names both ([`themed`]); and the URL of the one for light themes. They are on
/// the web.
fn picture(rest: &str) -> Option<(usize, String, &str)> {
    picture_at(rest, is_web)
}

/// The longest `picture` element read, in bytes. Many without an end would each be looked through
/// to the end of the text.
const LONGEST_PICTURE: usize = 4096;

/// [`picture`], of versions that `takes` takes.
fn picture_at(rest: &str, takes: fn(&str) -> bool) -> Option<(usize, String, &str)> {
    let (name, after) = rest.split_at_checked("<picture".len())?;
    if !name.eq_ignore_ascii_case("<picture") || !after.starts_with(['>', ' ']) {
        return None;
    }
    let rest = &rest[..rest.floor_char_boundary(LONGEST_PICTURE)];
    let end = rest.find("</picture>")?;
    let inside = &rest[..end];
    let version = |theme: &str| {
        let media = format!("prefers-color-scheme:{theme}");
        let mut sources = (inside.split("<source").skip(1)).filter_map(|s| s.split('>').next());
        let source = sources.find(|s| s.replace(' ', "").contains(&media))?;
        let set = source.split_once("srcset=")?.1.get(1..)?;
        let first = set.split(['"', '\'', ',', ' ', '\n']).next()?;
        takes(first).then_some(first)
    };
    let dark = version("dark")?;
    let start = inside.find("<img")?;
    let (length, shown) = image_at(&inside[start..]).filter(|(_, shown)| takes(shown))?;
    let light = version("light").unwrap_or(shown);
    let (before, after) = inside[start..start + length].split_once("src=")?;
    let (quote, after) = (&after[..1], &after[1 + shown.len()..]);
    let drawn = format!("{before}src={quote}{}{after}", themed(light, dark));
    Some((end + "</picture>".len(), drawn, light))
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

/// The length of the URL `rest` starts with, 0 when it starts with none.
fn url(rest: &str) -> usize {
    let starts = ["http://", "https://", "www."]
        .iter()
        .any(|start| rest.starts_with(start));
    match starts {
        true => (rest.find(|c: char| c.is_whitespace() || c == '<')).unwrap_or(rest.len()),
        false => 0,
    }
}

/// Whether what follows `before` starts a word, not the middle of one, of a path, or of an
/// address.
fn starts_word(before: Option<char>) -> bool {
    !before.is_some_and(|c| c.is_alphanumeric() || "_#&/\\@.-=+".contains(c))
}

/// Whether a word ends where `after` starts: at its end, or at what cannot go on in one.
fn ends_word(after: &str) -> bool {
    let mut after = after.chars();
    match after.next() {
        Some('.') => !after.next().is_some_and(char::is_alphanumeric),
        Some(c) => !(c.is_alphanumeric() || "_-@/#".contains(c)),
        None => true,
    }
}

/// How many characters of `text` from its start `part` holds of, all of them ASCII.
fn run(text: &str, part: impl Fn(char) -> bool) -> usize {
    text.find(|c: char| !c.is_ascii() || !part(c))
        .unwrap_or(text.len())
}

/// Whether `text` is a whole commit hash.
fn is_hash(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The number `text` is, of an issue or a pull request.
fn is_number(text: &str) -> bool {
    text.bytes().all(|b| b.is_ascii_digit()) && text.parse::<u64>().is_ok_and(|n| n > 0)
}

/// `hash` as a commit is named: its start, as code.
fn short(hash: &str) -> String {
    format!("`{}`", &hash[..7])
}

/// The length of the commit hash, `OWNER/NAME#N`, or `OWNER/NAME@HASH` that `rest` starts with,
/// and the link it is shown as.
fn word(rest: &str, repository: &str, host: &str) -> Option<(usize, String)> {
    let owner = run(rest, |c| c.is_ascii_alphanumeric() || c == '-');
    let (first, after) = rest.split_at(owner);
    if is_hash(first) && ends_word(after) {
        let link = format!("[{}]({repository}/commit/{first})", short(first));
        return Some((owner, link));
    }
    let name = after.strip_prefix('/')?;
    let length = run(name, |c| c.is_ascii_alphanumeric() || "._-".contains(c));
    let (name, after) = name.split_at(length);
    if name.is_empty() || first.len() > 39 {
        return None;
    }
    let mark = after.chars().next().filter(|c| matches!(c, '#' | '@'))?;
    let which = &after[1..][..run(&after[1..], |c| c.is_ascii_alphanumeric())];
    let whole = owner + 1 + length + 1 + which.len();
    if !ends_word(&rest[whole..]) {
        return None;
    }
    let of = format!("{first}/{name}");
    let link = match mark {
        '#' if is_number(which) => format!("[{of}#{which}]({host}/{of}/issues/{which})"),
        '@' if is_hash(which) => {
            format!("[{of}@{}]({host}/{of}/commit/{which})", short(which))
        }
        _ => return None,
    };
    Some((whole, link))
}

/// The length of the address `text` holds without the punctuation after it, and the link it is
/// shown as, when it is of an issue, a pull request, a commit, or a comparison on `host`: `#N`,
/// `HASH`, or `A...B` of `repository`, else with the repository's name.
fn shown_address(text: &str, repository: &str, host: &str) -> Option<(usize, String)> {
    let mut address = text.trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', '"', '*', '~']);
    if address.ends_with(')') && !address.contains('(') {
        address = address.trim_end_matches(')');
    }
    let path = address.strip_prefix(host)?.strip_prefix('/')?;
    let (path, anchor) = path.split_once('#').unwrap_or((path, ""));
    let [owner, name, kind, which] = path.splitn(4, '/').collect::<Vec<_>>()[..] else {
        return None;
    };
    let plain = |part: &str| {
        !part.is_empty()
            && run(part, |c| c.is_ascii_alphanumeric() || "._-".contains(c)) == part.len()
    };
    if !plain(owner) || !plain(name) || !address.chars().all(|c| !"()[]<>\\".contains(c)) {
        return None;
    }
    let of = match repository.strip_prefix(host) == Some(&format!("/{owner}/{name}")) {
        true => String::new(),
        false => format!("{owner}/{name}"),
    };
    let shown = match kind {
        "pull" | "issues" if is_number(which) => {
            let place = match anchor {
                "" => "",
                _ if anchor.starts_with("pullrequestreview-") => " (review)",
                _ if anchor.starts_with("issuecomment-") => " (comment)",
                _ if anchor.starts_with("discussion_r") => " (comment)",
                _ => return None,
            };
            format!("{of}#{which}{place}")
        }
        "commit" if is_hash(which) && anchor.is_empty() => match of.is_empty() {
            true => short(which),
            false => format!("{of}@{}", short(which)),
        },
        "compare" if is_range(which) && anchor.is_empty() => match of.is_empty() {
            true => format!("`{which}`"),
            false => format!("{of}@`{which}`"),
        },
        _ => return None,
    };
    Some((address.len(), format!("[{shown}]({address})")))
}

/// Whether `text`, of an address, is of two revisions with dots between.
fn is_range(text: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || "._-/@+".contains(c);
    let sides = text.split_once("...").or_else(|| text.split_once(".."));
    sides.is_some_and(|(from, to)| !from.is_empty() && !to.is_empty()) && text.chars().all(plain)
}

/// The length of the `:name:` that `text` starts with, after `before`, and the emoji it names.
fn named_emoji(text: &str, before: Option<char>) -> Option<(usize, &'static str)> {
    if before.is_some_and(|c| c.is_alphanumeric() || c == ':') {
        return None;
    }
    let name = text.strip_prefix(':')?;
    let length = run(name, |c| c.is_ascii_alphanumeric() || "_+-".contains(c));
    let after = name[length..].strip_prefix(':')?;
    if after.starts_with(':') {
        return None;
    }
    let emoji = emojis::get_by_shortcode(&name[..length])?;
    Some((length + 2, emoji.as_str()))
}

/// `text` with each `:name:` of an emoji as that emoji, as GitHub shows titles.
pub fn with_emoji(text: &str) -> Cow<'_, str> {
    let mut out = String::new();
    let (mut copied, mut at) = (0, 0);
    while let Some(found) = text[at..].find(':') {
        at += found;
        match named_emoji(&text[at..], text[..at].chars().next_back()) {
            Some((length, emoji)) => {
                out.push_str(&text[copied..at]);
                out.push_str(emoji);
                at += length;
                copied = at;
            }
            None => at += 1,
        }
    }
    if copied == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[copied..]);
    Cow::Owned(out)
}

/// The length and link target of the reference `rest` starts with, after `before`.
fn reference(
    rest: &str,
    before: Option<char>,
    repository: &str,
    host: &str,
) -> Option<(usize, String)> {
    // Part of a word, an address, a path, or an entity.
    if !starts_word(before) {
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

    #[test]
    fn plain_text_links_what_it_names() {
        let hash = "0123456789abcdef0123456789abcdef01234567";
        let text = format!(
            "é (#12), a/b#3, a/b@{hash}. Reverts {hash}\nhttps://x.y/#4 and `#5`, not a#6, @who, #0, or 0123456"
        );
        let found = |repository: Option<&str>| -> Vec<(String, String)> {
            (plain_links(&text, repository, &Tickets::default()).into_iter())
                .map(|(range, url)| (text[range].to_owned(), url))
                .collect()
        };
        let on = "https://github.com";
        let is = |said: &str, url: String| (said.to_owned(), url);
        assert_eq!(
            found(Some("https://github.com/o/n")),
            [
                is("#12", format!("{on}/o/n/issues/12")),
                is("a/b#3", format!("{on}/a/b/issues/3")),
                is(&format!("a/b@{hash}"), format!("{on}/a/b/commit/{hash}")),
                is(hash, format!("{on}/o/n/commit/{hash}")),
                is("https://x.y/#4", "https://x.y/#4".into()),
                is("#5", format!("{on}/o/n/issues/5")),
            ]
        );
        assert_eq!(found(None), [is("https://x.y/#4", "https://x.y/#4".into())]);
    }

    #[test]
    fn tickets_are_links_with_and_without_a_page() {
        let setting = [("AB-".to_owned(), "https://a.b/AB-<num>".to_owned())];
        let tickets = Tickets::new(&setting.into_iter().collect());
        let text = "AB-1, (AB-2) `AB-3` [AB-4](u) https://x.y/AB-5 #6 :tada:\n\n    AB-7\n\n\
                    <p>AB-8</p>\n";
        let ab = |n: u64| format!("[AB-{n}](https://a.b/AB-{n})");
        let linked = |page: &str| link_references(text, page, &tickets);
        let kept = "`AB-3` [AB-4](u) https://x.y/AB-5";
        let end = "    AB-7\n\n<p><a href=\"https://a.b/AB-8\">AB-8</a></p>\n";
        assert_eq!(
            linked(PAGE),
            format!(
                "{}, ({}) {kept} {} \u{1f389}\n\n{end}",
                ab(1),
                ab(2),
                issue(6)
            )
        );
        let elsewhere = format!("{}, ({}) {kept} #6 :tada:\n\n{end}", ab(1), ab(2));
        assert_eq!(linked(""), elsewhere);
        let picture = "![AB-1](https://x.y/AB-1.png)";
        assert_eq!(link_references(picture, "", &tickets), picture);

        let plain = plain_links("fix/AB-1 of #2 https://x.y/AB-3", None, &tickets);
        let urls: Vec<_> = plain.into_iter().map(|(_, url)| url).collect();
        assert_eq!(urls, ["https://a.b/AB-1", "https://x.y/AB-3"]);
    }

    fn issue(n: u64) -> String {
        format!("[#{n}](https://github.com/o/n/issues/{n})")
    }

    #[test]
    fn numbers_and_names_are_linked() {
        let linked = |markdown: &str| link_references(markdown, PAGE, &Tickets::default());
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
        for page in ["issues/2", "commit/6aa34bb", "releases/tag/v1.0.0"] {
            let page = format!("https://github.com/o/n/{page}");
            let linked = link_references("#1", &page, &Tickets::default());
            assert_eq!(linked, issue(1), "{page}");
        }
    }

    #[test]
    fn commits_and_other_repositories_are_linked() {
        let linked = |markdown: &str| link_references(markdown, PAGE, &Tickets::default());
        let hash = "6aa34bb1f0f0a7a9d1c1b3b3c3d3e3f3a3b3c3d3";
        for (markdown, shown) in [
            (
                format!("in {hash}."),
                format!("in [`6aa34bb`](https://github.com/o/n/commit/{hash})."),
            ),
            (
                "see a-b/c.d#4, x".to_owned(),
                "see [a-b/c.d#4](https://github.com/a-b/c.d/issues/4), x".to_owned(),
            ),
            (
                format!("a/b@{hash}"),
                format!("[a/b@`6aa34bb`](https://github.com/a/b/commit/{hash})"),
            ),
        ] {
            assert_eq!(linked(&markdown), shown);
        }
        for markdown in [
            "6aa34bb and deadbeef",
            &format!("{hash}0 a{hash} {hash}/x"),
            "src/lib.rs#L4 a/b#0 a/b/c#1 a/b#1c a/b@main and/or",
        ] {
            assert_eq!(linked(markdown), markdown, "{markdown}");
        }
    }

    #[test]
    fn addresses_on_the_host_are_shown_by_name() {
        let linked = |markdown: &str| link_references(markdown, PAGE, &Tickets::default());
        let hash = "6aa34bb1f0f0a7a9d1c1b3b3c3d3e3f3a3b3c3d3";
        let commit = format!("commit/{hash}");
        for (path, shown) in [
            ("o/n/pull/3", "#3"),
            ("o/n/issues/3#issuecomment-1", "#3 (comment)"),
            ("o/n/pull/3#discussion_r1", "#3 (comment)"),
            ("o/n/pull/3#pullrequestreview-1", "#3 (review)"),
            ("a/b/pull/3", "a/b#3"),
            (&format!("o/n/{commit}"), "`6aa34bb`"),
            (&format!("a/b/{commit}"), "a/b@`6aa34bb`"),
            ("o/n/compare/v1.0...v1.1", "`v1.0...v1.1`"),
            ("a/b/compare/main..fix/x_y", "a/b@`main..fix/x_y`"),
        ] {
            let url = format!("https://github.com/{path}");
            assert_eq!(linked(&format!("({url}).")), format!("([{shown}]({url}))."));
            assert_eq!(linked(&format!("[x]({url})")), format!("[x]({url})"));
        }
        for markdown in [
            "https://github.com/o/n/pull/3/files",
            "https://github.com/o/n/compare/v1",
            "https://github.com/o/n/compare/v1...",
            "https://github.com/o/n/compare/v1...v2?w=1",
            "https://github.com/o/n/pull/3#top",
            "https://github.com/o/n",
            "https://x.y/o/n/pull/3",
        ] {
            assert_eq!(linked(markdown), markdown);
        }
    }

    #[test]
    fn named_emoji_are_shown() {
        let linked = |markdown: &str| link_references(markdown, PAGE, &Tickets::default());
        assert_eq!(linked(":tada: done (:+1:)"), "\u{1f389} done (\u{1f44d})");
        assert_eq!(with_emoji(":bug: fix"), "\u{1f41b} fix");
        for text in ["std::bug::x", "10:30:45", ":no-such:", "a :bug", "`:bug:`"] {
            assert_eq!(linked(text), text);
        }
        assert_eq!(with_emoji("a: b: c"), "a: b: c");
    }

    #[test]
    fn the_pictures_of_a_file_name_their_versions_for_dark_themes_in_place() {
        let picture = "<picture>\n  <source media=\"(prefers-color-scheme: dark)\" srcset=\"img/d.svg\">\n  \
                       <img src=\"img/l.svg\" width=\"62\">\n</picture>";
        let img = format!(
            "<img src=\"{}\" width=\"62\">",
            themed("img/l.svg", "img/d.svg")
        );
        for (before, after) in [
            ("# App\n\n<p align=\"center\">\n", "\n</p>\n\ntext\n"),
            ("a `b` ", " c"),
            ("```html\n<picture>\n```\n", ""),
        ] {
            let drawn = with_dark_pictures(&format!("{before}{picture}{after}"));
            let start = format!("{before}{img} ");
            assert!(drawn.starts_with(&start), "{drawn}");
            assert!(drawn.ends_with(after), "{drawn}");
            assert_eq!(drawn.len(), before.len() + picture.len() + after.len());
            let filled = &drawn[start.len()..drawn.len() - after.len()];
            assert_eq!(filled.trim(), "");
        }
        for left in [
            format!("```html\n{picture}\n```\n"),
            format!("~~~\n```\n{picture}\n~~~\n"),
            format!("a `{}` b", picture.replace('\n', " ")),
            "<picture><img src=\"a.png\"></picture>".into(),
            "a < b\n\n<picture>".into(),
            picture.replace("<img", &format!("{}<img", " ".repeat(LONGEST_PICTURE))),
        ] {
            assert_eq!(with_dark_pictures(&left), left);
        }
    }

    #[test]
    fn plain_text_is_drawn_as_it_is() {
        for (text, drawn) in [
            ("no `x` on Vec<T>", "no \\`x\\` on Vec\\<T\\>"),
            (
                "expected `A`\n   found `B`\n\nnote: *here*\n",
                "expected \\`A\\`\\\n\u{a0}\u{a0}\u{a0}found \\`B\\`\n\nnote\\: \\*here\\*",
            ),
            ("a\n\n\nb", "a\n\nb"),
        ] {
            assert_eq!(plain_markdown(text), drawn);
        }
    }

    #[test]
    fn code_in_text_becomes_plain_text() {
        for (text, drawn) in [
            (
                "is `a_b` *or* ``c`d``",
                "is \\`a\\_b\\` *or* \\`\\`c\\`d\\`\\`",
            ),
            ("`one\nspan`", "\\`one span\\`"),
            ("an escaped \\` and `one`", "an escaped \\` and \\`one\\`"),
            (
                "```rust\nlet a = `b`;\n```\n`c`",
                "```rust\nlet a = `b`;\n```\n\\`c\\`",
            ),
        ] {
            assert_eq!(with_plain_code(text), drawn);
        }
    }

    #[test]
    fn tags_before_characters_of_several_bytes_are_left() {
        // The character is over where `<picture` would end, or right there.
        for text in [
            "<sub>\u{1f916} by a bot</sub>",
            "<br> \u{1f680}",
            "<br/> \u{2014} so",
            "<b>voil\u{e0}</b>",
            "<picture\u{e9}>",
            "<\u{1f916}",
        ] {
            assert_eq!(with_dark_pictures(text), text);
            assert_eq!(link_references(text, PAGE, &Tickets::default()), text);
        }
    }

    #[test]
    fn a_picture_names_its_version_for_dark_themes() {
        let linked = |markdown: &str| link_references(markdown, PAGE, &Tickets::default());
        let source = |theme: &str, set: &str| {
            format!("<source media=\"(prefers-color-scheme: {theme})\" srcset=\"{set}\">")
        };
        let (dark, light) = (
            source("dark", "https://x.y/d.svg"),
            source("light", "https://x.y/l.svg"),
        );
        let img = "<img src=\"https://x.y/a.png\" alt=\"Low\" width=\"62\">";
        let drawn = |url: &str| {
            let both = themed(url, "https://x.y/d.svg");
            format!("- [<img src=\"{both}\" alt=\"Low\" width=\"62\">]({url}) see")
        };
        for (picture, url) in [
            (
                format!("<picture>{dark}{light}{img}</picture>"),
                "https://x.y/l.svg",
            ),
            (
                format!("<picture>\n  {dark}\n  {img}\n</picture>"),
                "https://x.y/a.png",
            ),
        ] {
            assert_eq!(linked(&format!("- {picture} see")), drawn(url));
        }
        let several = source("dark", "https://x.y/d.svg 1x, https://x.y/d2.svg 2x");
        let several = format!("- <picture>{several}{img}</picture> see");
        assert_eq!(linked(&several), drawn("https://x.y/a.png"));
        // One without such a version, or whose version is not on the web, shows its image.
        let relative = source("dark", "d.svg");
        for sources in [&light, &relative] {
            let shown = format!("<picture>{sources}[{img}](https://x.y/a.png)</picture>");
            assert_eq!(linked(&format!("<picture>{sources}{img}</picture>")), shown);
        }
        for left in [
            format!("`<picture>{dark}{img}</picture>`"),
            format!("<picture>{dark}</picture>"),
            "<picture".into(),
            "<picture>".into(),
        ] {
            assert_eq!(linked(&left), left);
        }
    }

    #[test]
    fn images_link_to_themselves() {
        let linked = |markdown: &str| link_references(markdown, PAGE, &Tickets::default());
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
    fn html_blocks_are_linked_in_html() {
        let linked = |markdown: &str| link_references(markdown, PAGE, &Tickets::default());
        let tag = "<img src=\"https://x.y/a.png\" width=\"9\">";
        let shown = format!("<a href=\"https://x.y/a.png\">{tag}</a>");
        let one = "<a href=\"https://github.com/o/n/issues/1\">#1</a>";
        let hash = "6aa34bb1c5ed0d9e4c6a2f0e6f4d9b8a7c6d5e4f";
        for (markdown, html) in [
            (
                format!("<p align=\"center\">\n  {tag}\n</p>\n"),
                format!("<p align=\"center\">\n  {shown}\n</p>\n"),
            ),
            (
                "<details>\n<summary>See #1 :tada:</summary>\n\n#1\n\n</details> #1".into(),
                format!(
                    "<details>\n<summary>See {one} \u{1f389}</summary>\n\n{}\n\n</details> {one}",
                    issue(1)
                ),
            ),
            // One that starts below other text, in a list.
            (
                format!("- #1\n  <div>#1 {hash}</div>"),
                format!(
                    "- {}\n  <div>{one} <a href=\"https://github.com/o/n/commit/{hash}\">\
                     <code>6aa34bb</code></a></div>",
                    issue(1)
                ),
            ),
            (format!("- <TD>{tag}"), format!("- <TD>{shown}")),
            (
                "<span>\n#1\n</span>".into(),
                format!("<span>\n{one}\n</span>"),
            ),
            // Tags within text start none.
            (
                "<span>#1</span>".into(),
                format!("<span>{}</span>", issue(1)),
            ),
            ("#1\n<span>\n".into(), format!("{}\n<span>\n", issue(1))),
            (
                "<pre-x>#1</pre-x>".into(),
                format!("<pre-x>{}</pre-x>", issue(1)),
            ),
        ] {
            assert_eq!(linked(&markdown), html);
        }
        let markdown = "<p>\n![a](https://x.y/a.png)";
        assert_eq!(linked(markdown), markdown);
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
            assert_eq!(
                link_references(markdown, PAGE, &Tickets::default()),
                markdown,
                "{markdown}"
            );
        }
        assert_eq!(
            link_references("#1 @a", "not a page", &Tickets::default()),
            "#1 @a"
        );
        // What follows each is linked as usual.
        assert_eq!(
            link_references("`x` #1 [y](u) #2 <br> #3 ` #4", PAGE, &Tickets::default()),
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
