//! Markdown files: which files are, where their relative links lead, and which heading an anchor
//! names, as GitHub has it.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use markdown::mdast::Node;
use regex::Regex;
use tree_sitter::{Parser, Tree};

use crate::navigate::Symbol;

/// Whether the file at `path` is Markdown.
pub fn is_markdown(path: &Path) -> bool {
    (path.extension().and_then(|e| e.to_str()))
        .is_some_and(|e| ["md", "markdown", "mdown"].contains(&e.to_ascii_lowercase().as_str()))
}

/// The file of the repository and the anchor in it that `link` in the file at `from` leads to,
/// both from the repository's root: a link starting with `/` is from there too, and one of only
/// an anchor is to `from` itself. `None` for a link with a scheme or a host, and one leading out
/// of the repository.
pub fn target(from: &Path, link: &str) -> Option<(PathBuf, Option<String>)> {
    let link = link.trim();
    let scheme = link.split(['/', '?', '#']).next().unwrap_or_default();
    if link.is_empty() || link.starts_with("//") || scheme.contains(':') {
        return None;
    }
    let (link, anchor) = match link.split_once('#') {
        Some((link, anchor)) => (link, Some(unescape(anchor)).filter(|a| !a.is_empty())),
        None => (link, None),
    };
    let link = unescape(link.split('?').next().unwrap_or(link));
    if link.is_empty() {
        return Some((from.to_path_buf(), anchor));
    }
    let mut path = match link.starts_with('/') {
        true => PathBuf::new(),
        false => from.parent().unwrap_or(Path::new("")).to_path_buf(),
    };
    for part in Path::new(link.trim_start_matches('/')).components() {
        match part {
            Component::Normal(name) => path.push(name),
            Component::CurDir => {}
            Component::ParentDir if path.pop() => {}
            _ => return None,
        }
    }
    Some((path, anchor))
}

/// `text` with its `%XX` escapes decoded, or as it is when that is not text.
pub(crate) fn unescape(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        let hex = (byte == b'%').then(|| after.get(..2)).flatten();
        let decoded = hex
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        bytes.push(decoded.unwrap_or(byte));
        rest = if decoded.is_some() {
            &after[2..]
        } else {
            after
        };
    }
    String::from_utf8(bytes).unwrap_or_else(|_| text.to_owned())
}

/// The bytes of what `#anchor` names in `text`: a heading, by its words in lowercase joined by
/// `-`, with `-1`, `-2`, ... for those of the same words after the first, or an HTML element, by
/// its `id` or `name`.
pub fn heading(text: &str, anchor: &str) -> Option<Range<usize>> {
    let anchor = anchor.to_lowercase();
    // As GitHub has the names in the page itself.
    let anchor = anchor.strip_prefix("user-content-").unwrap_or(&anchor);
    let mut seen: HashMap<String, usize> = HashMap::new();
    for part in parts(text) {
        let name = match part.what {
            What::Id(id) => id.to_lowercase(),
            What::Heading { title, .. } => {
                let slug = slug(&title);
                let before = seen.entry(slug.clone()).or_default();
                *before += 1;
                match *before {
                    1 => slug,
                    n => format!("{slug}-{}", n - 1),
                }
            }
        };
        if name == anchor {
            return Some(part.at);
        }
    }
    None
}

/// The largest text whose sections are read.
const LARGEST: usize = 1 << 20;

/// The sections of `text` as declarations are (NAVIGA-6): each heading, of the kind its `#`s are,
/// down to the next one of its level or a higher one. Empty for a text over 1 MiB.
pub(crate) fn sections(text: &str) -> Vec<Symbol> {
    const KINDS: [&str; 6] = ["#", "##", "###", "####", "#####", "######"];
    if text.len() > LARGEST {
        return Vec::new();
    }
    let starts: Vec<usize> = (std::iter::once(0))
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let last = text.lines().count().saturating_sub(1);
    let mut found: Vec<Symbol> = Vec::new();
    // Those the next heading may be in, with their levels.
    let mut open: Vec<(usize, usize)> = Vec::new();
    for part in parts(text) {
        let What::Heading { level, title } = part.what else {
            continue;
        };
        let name = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            continue;
        }
        let line = starts.partition_point(|&start| start <= part.at.start) - 1;
        while let Some((_, at)) = open.pop_if(|(around, _)| *around >= level) {
            found[at].end = line.saturating_sub(1).max(found[at].line);
        }
        let before = &text[starts[line]..part.at.start];
        let depth = open.len();
        open.push((level, found.len()));
        found.push(Symbol {
            line,
            column: before.chars().count(),
            start: line,
            end: last,
            kind: KINDS[level.clamp(1, 6) - 1],
            name,
            depth,
        });
    }
    found
}

/// What an anchor can lead to, with its bytes.
struct Part {
    at: Range<usize>,
    what: What,
}

enum What {
    Heading {
        level: usize,
        title: String,
    },
    /// An HTML element, by its `id` or `name`.
    Id(String),
}

/// The parts of `text`, in order. Its blocks are told by the grammar the editor colors them with,
/// and only the lines that need it are read by the parser the preview draws them with, whose time
/// grows with the square of a text's length.
fn parts(text: &str) -> Vec<Part> {
    let mut found = Vec::new();
    let mut parser = Parser::new();
    if (parser.set_language(&tree_sitter_md::LANGUAGE.into())).is_err() {
        return found;
    }
    let Some(tree) = parser.parse(text, None) else {
        return found;
    };
    // They can be after the headings that use them.
    let mut defined = HashSet::new();
    if text.contains("]:") {
        walk(&tree, |node| {
            if node.kind() == "link_label" {
                defined.insert(label(&text[node.byte_range()]));
            }
            true
        });
    }
    walk(&tree, |node| {
        let at = node.byte_range();
        match node.kind() {
            "atx_heading" | "setext_heading" => {
                heading_of(node, text, &defined, &mut found);
                false
            }
            "html_block" => {
                found.extend(of_html(&text[at.clone()], at));
                false
            }
            "inline" => {
                found.extend(html_in(&text[at.clone()], at.start));
                false
            }
            "fenced_code_block" | "indented_code_block" | "minus_metadata" | "plus_metadata" => {
                false
            }
            _ => true,
        }
    });
    found
}

/// Calls `enter` with the nodes of `tree` in order, those in a node only when it says so of that.
fn walk<'t>(tree: &'t Tree, mut enter: impl FnMut(tree_sitter::Node<'t>) -> bool) {
    let mut cursor = tree.walk();
    loop {
        if enter(cursor.node()) && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

/// The name of a link's definition, `written` in its brackets or without them, as those of links
/// are compared.
fn label(written: &str) -> String {
    let name = written.strip_prefix('[').unwrap_or(written);
    let name = name.strip_suffix(']').unwrap_or(name);
    let words: Vec<_> = name.split_whitespace().map(str::to_lowercase).collect();
    words.join(" ")
}

/// Definitions of those links in `words` that are among `defined`, a line each: without them,
/// `[1.0]` is not read as a link.
fn definitions(words: &str, defined: &HashSet<String>) -> String {
    static LABEL: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"\[((?:[^\[\]\\]|\\.)+)\]").ok());
    let names = LABEL.iter().flat_map(|label| label.captures_iter(words));
    let names = names.filter_map(|name| Some(name.get(1)?.as_str()));
    names
        .filter(|name| defined.contains(&label(name)))
        .map(|name| format!("\n[{name}]: x"))
        .collect()
}

/// Adds the heading `node` of `text`, whose links are `defined`, and the elements in it that have
/// a name.
fn heading_of(
    node: tree_sitter::Node,
    text: &str,
    defined: &HashSet<String>,
    found: &mut Vec<Part>,
) {
    let mut level = 1;
    let mut inline = None;
    let mut children = node.walk();
    for child in node.children(&mut children) {
        match child.kind() {
            "inline" => inline = Some(child),
            "paragraph" => inline = child.named_child(0),
            // `atx_h2_marker` or `setext_h2_underline`; in a list others too.
            mark => {
                let digit = mark.chars().find_map(|c| c.to_digit(10));
                level = digit.map_or(level, |digit| digit as usize);
            }
        }
    }
    let start = node.start_byte();
    let indent = text[start..].len() - text[start..].trim_start().len();
    let at = start + indent..start + text[node.byte_range()].trim_end().len();
    let words = inline.map_or("", |inline| &text[inline.byte_range()]);
    let plain = |c: char| c.is_alphanumeric() || " -.,()'".contains(c);
    let title = match words.chars().all(plain) {
        true => words.trim().to_owned(),
        false => {
            // As a heading: alone, `1. Install` is a list.
            let line = words.replace(['\r', '\n'], " ");
            let line = format!("# {line}{}", definitions(&line, defined));
            parsed(&line).as_ref().map(shown).unwrap_or_default()
        }
    };
    let what = What::Heading { level, title };
    found.push(Part { at, what });
    if let Some(inline) = inline {
        found.extend(html_in(words, inline.start_byte()));
    }
}

/// `text` as the `markdown` crate reads it; `None` for one it panics on.
fn parsed(text: &str) -> Option<Node> {
    let read = || markdown::to_mdast(text, &markdown::ParseOptions::gfm());
    std::panic::catch_unwind(read).ok()?.ok()
}

/// The parts in the HTML of `text`, which starts at byte `start` of its file and is no block of
/// its own: HTML in code is none.
fn html_in(text: &str, start: usize) -> Vec<Part> {
    fn read(node: &Node, start: usize, found: &mut Vec<Part>) {
        if let (Node::Html(html), Some(at)) = (node, node.position()) {
            let at = start + at.start.offset..start + at.end.offset;
            found.extend(of_html(&html.value, at));
        }
        (node.children().into_iter().flatten()).for_each(|child| read(child, start, found));
    }
    let mut found = Vec::new();
    if of_html(text, 0..0).next().is_some()
        && let Some(tree) = parsed(text)
    {
        read(&tree, start, &mut found);
    }
    found
}

/// The parts in `html`, whose bytes are `at`.
fn of_html(html: &str, at: Range<usize>) -> impl Iterator<Item = Part> {
    let titles = html_titles(html).map(|(level, title)| What::Heading { level, title });
    let ids = ids(html).map(|id| What::Id(id.to_owned()));
    (titles.chain(ids)).map(move |what| Part {
        at: at.clone(),
        what,
    })
}

/// The text of `node`: a link in it counts as its text, and a picture as nothing.
fn shown(node: &Node) -> String {
    match node {
        Node::Text(text) => text.value.clone(),
        Node::InlineCode(code) => code.value.clone(),
        _ => (node.children().into_iter().flatten()).map(shown).collect(),
    }
}

/// What the elements of `html` are named.
fn ids(html: &str) -> impl Iterator<Item = &str> {
    static ID: LazyLock<Option<Regex>> = LazyLock::new(|| {
        let id = r#"(?i)<[a-z][^<>]*?\s(?:id|name)\s*=\s*["']?([^"'\s<>]+)"#;
        Regex::new(id).ok()
    });
    let found = (ID.iter()).flat_map(|id| id.captures_iter(html));
    found.filter_map(|found| Some(found.get(1)?.as_str()))
}

/// The level and the text of each heading in `html`.
fn html_titles(html: &str) -> impl Iterator<Item = (usize, String)> {
    static TITLE: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"(?is)<h([1-6])\b[^<>]*>(.*?)</h[1-6]\s*>").ok());
    static TAG: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(?s)<[^<>]*>").ok());
    let titles = TITLE.iter().flat_map(|title| title.captures_iter(html));
    titles.zip(TAG.iter().cycle()).map(|(found, tag)| {
        let title = tag.replace_all(&found[2], "");
        (found[1].parse().unwrap_or(1), title.trim().to_owned())
    })
}

/// The anchor of a heading that shows `title`.
fn slug(title: &str) -> String {
    (title.to_lowercase().chars())
        .filter(|c| c.is_alphanumeric() || "-_ ".contains(*c))
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_is_told_by_the_extension() {
        for path in ["README.md", "a/b.MD", "c.markdown"] {
            assert!(is_markdown(Path::new(path)), "{path}");
        }
        for path in ["README", "md", "a.mdx", "b.rs"] {
            assert!(!is_markdown(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn relative_links_lead_to_files_of_the_repository() {
        let to = |link: &str| {
            target(Path::new("docs/a.md"), link)
                .map(|(path, anchor)| (path.display().to_string(), anchor.unwrap_or_default()))
        };
        let file = |path: &str, anchor: &str| Some((path.to_owned(), anchor.to_owned()));
        assert_eq!(to("b.md"), file("docs/b.md", ""));
        assert_eq!(to("./img/c%20d.png?raw=1"), file("docs/img/c d.png", ""));
        assert_eq!(to("../README.md#the-end"), file("README.md", "the-end"));
        assert_eq!(to("/src/a.rs#L3"), file("src/a.rs", "L3"));
        assert_eq!(to("#here"), file("docs/a.md", "here"));
        assert_eq!(to("50%.md"), file("docs/50%.md", ""));
        for link in [
            "",
            "https://a.b/c",
            "//a.b/c",
            "mailto:a@b",
            "file:///etc/passwd",
            "../../x",
        ] {
            assert_eq!(to(link), None, "{link}");
        }
    }

    #[test]
    fn anchors_name_headings_as_on_github() {
        let text = "# The App!\n\n```sh\n# The App!\n```\n\n## Set-up & use\ntext\n## [Link](x) \
                    `code` ##\n#no\n### The App!\n";
        let at = |anchor| heading(text, anchor).map(|range| &text[range]);
        assert_eq!(at("the-app"), Some("# The App!"));
        assert_eq!(at("The-App-1"), Some("### The App!"));
        assert_eq!(at("set-up--use"), Some("## Set-up & use"));
        assert_eq!(at("link-code"), Some("## [Link](x) `code` ##"));
        assert_eq!(at("no"), None);
        assert_eq!(at("the-app-2"), None);
    }

    #[test]
    fn anchors_name_headings_however_they_are_written() {
        let text = "\
---
title: Front
---

The App
=======

````md
```
# Usage
```
````

    # Usage

> Usage
> ---

- item

  ## _Usage_

<h2 align=\"center\">
  Get <b>it</b>
</h2>

<a name=\"Install\"></a>

## <a id='build'></a>Build it

## :tada: snake_case

`<a id=\"coded\">` and <a id=\"here\"></a> there

## 1. First, `x`
";
        let at = |anchor| heading(text, anchor).map(|range| &text[range]);
        assert_eq!(at("the-app"), Some("The App\n======="));
        assert_eq!(at("usage"), Some("Usage\n> ---"));
        assert_eq!(at("usage-1"), Some("## _Usage_"));
        assert_eq!(at("usage-2"), None);
        assert!(at("get-it").unwrap().starts_with("<h2 align"));
        assert!(at("install").unwrap().starts_with("<a name="));
        assert_eq!(at("user-content-install"), at("install"));
        assert_eq!(at("build"), Some("<a id='build'>"));
        assert_eq!(at("build-it"), Some("## <a id='build'></a>Build it"));
        assert_eq!(at("tada-snake_case"), Some("## :tada: snake_case"));
        assert_eq!(at("here"), Some("<a id=\"here\">"));
        assert_eq!(at("1-first-x"), Some("## 1. First, `x`"));
        for none in ["title-front", "front", "coded", ""] {
            assert_eq!(at(none), None, "{none:?}");
        }
    }

    #[test]
    fn a_text_the_parser_panics_on_has_its_other_sections() {
        let text = "# App\n\n- [ ] 1. <!--\0\n- [ ] <a id=b>\n\n## Use\n";
        let found: Vec<_> = sections(text).into_iter().map(|s| s.name).collect();
        assert_eq!(found, ["App", "Use"]);
    }

    #[test]
    fn links_in_headings_are_read_by_their_definitions() {
        let text = "\
# App [![Build Status]][ci] [docs][]

## [Unreleased]

## [1.0.0] - 2026-12-30

## [not one] [a\\]b]

- list

    ### Within

[build status]: https://example.com/a.svg
[CI]: https://example.com
[docs]: <https://example.com/docs> \"The docs\"
[unreleased]: https://example.com/c
> [1.0.0]: https://example.com/d
";
        let found: Vec<_> = (sections(text).into_iter())
            .map(|s| format!("{} {}", s.kind, s.name))
            .collect();
        let expected = [
            "# App docs",
            "## Unreleased",
            "## 1.0.0 - 2026-12-30",
            "## [not one] [a]b]",
            "### Within",
        ];
        assert_eq!(found, expected);
        for anchor in ["app--docs", "unreleased", "100---2026-12-30", "within"] {
            assert!(heading(text, anchor).is_some(), "{anchor}");
        }
    }

    #[test]
    fn sections_run_to_the_next_heading_of_their_level() {
        let text = "\
intro

# The `App`
text
## Install
```sh
# not one
```
Linux
-----
### Deep *er*
end
<h2>Use</h2>

- # In a list

##
";
        let found: Vec<_> = (sections(text).into_iter())
            .map(|s| (s.kind, s.name, s.line..s.end + 1, s.column, s.depth))
            .collect();
        let section =
            |kind, name: &str, lines, column, depth| (kind, name.to_owned(), lines, column, depth);
        assert_eq!(
            found,
            [
                section("#", "The App", 2..14, 0, 0),
                section("##", "Install", 4..8, 0, 1),
                section("##", "Linux", 8..12, 0, 1),
                section("###", "Deep er", 10..12, 0, 2),
                section("##", "Use", 12..14, 0, 1),
                section("#", "In a list", 14..17, 2, 0),
            ]
        );
        assert!(sections("").is_empty());
        assert!(sections(&"# a\n".repeat(LARGEST / 4 + 1)).is_empty());
    }
}
