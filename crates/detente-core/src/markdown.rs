//! Markdown files: which files are, where their relative links lead, and which heading an anchor
//! names, as GitHub has it.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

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

/// The bytes of the heading of `text` that `#anchor` names: its words in lowercase joined by
/// `-`, with `-1`, `-2`, ... for those of the same words after the first.
pub fn heading(text: &str, anchor: &str) -> Option<Range<usize>> {
    let anchor = anchor.to_lowercase();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut fence: Option<&str> = None;
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let at = start;
        start += line.len();
        let line = line.trim_end();
        let bare = line.trim_start();
        // What is in a fenced block is no heading.
        let marks = ["```", "~~~"].into_iter().find(|m| bare.starts_with(m));
        match (fence, marks) {
            (Some(open), Some(marks)) if open == marks => fence = None,
            (None, Some(marks)) => fence = Some(marks),
            _ => {}
        }
        let level = bare.bytes().take_while(|b| *b == b'#').count();
        let title = &bare[level..];
        if fence.is_some() || !(1..=6).contains(&level) || !title.starts_with([' ', '\t']) {
            continue;
        }
        let slug = slug(title.trim().trim_end_matches('#').trim_end());
        let before = seen.entry(slug.clone()).or_default();
        let named = match *before {
            0 => slug,
            n => format!("{slug}-{n}"),
        };
        *before += 1;
        if named == anchor {
            return Some(at..at + line.len());
        }
    }
    None
}

/// The anchor of a heading titled `title`: a link in it counts as its text.
fn slug(title: &str) -> String {
    let mut shown = String::new();
    let mut rest = title;
    while let Some(end) = rest.find("](") {
        shown.push_str(&rest[..end]);
        let after = &rest[end + 2..];
        rest = after.split_once(')').map_or("", |(_, rest)| rest);
    }
    shown.push_str(rest);
    (shown.to_lowercase().chars())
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
}
