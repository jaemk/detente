//! Git conflict markers: the `<<<<<<<`, `|||||||`, `=======`, and `>>>>>>>` lines git writes
//! into a file it could not merge, in both the default and the `diff3`/`zdiff3` styles.

use std::fmt;

/// How long git makes a marker, unless `conflict-marker-size` in `.gitattributes` says otherwise.
pub const MARKER_SIZE: usize = 7;

/// One conflict hunk. Line numbers are 1-based and inclusive of the marker lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// The `<<<<<<<` line.
    pub start: usize,
    /// The `>>>>>>>` line.
    pub end: usize,
    /// The label after `<<<<<<<`, e.g. `HEAD`.
    pub ours_label: String,
    /// Our side's text, each line with its line ending.
    pub ours: String,
    /// The common ancestor's label and text, present in the `diff3` and `zdiff3` styles.
    pub base: Option<Side>,
    /// The label after `>>>>>>>`, e.g. the merged branch's name.
    pub theirs_label: String,
    /// Their side's text, each line with its line ending.
    pub theirs: String,
}

/// A labeled side of a conflict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Side {
    pub label: String,
    pub text: String,
}

/// A malformed conflict: a marker out of order, or a hunk with no closing marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// The 1-based line the problem was found on.
    pub line: usize,
    pub message: &'static str,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Marker {
    Ours,
    Base,
    Separator,
    Theirs,
}

/// The marker of `size` characters that `line` starts, and the label after it.
fn marker(line: &str, size: usize) -> Option<(Marker, &str)> {
    let body = line.trim_end_matches(['\n', '\r']);
    let first = body.chars().next()?;
    let kind = match first {
        '<' => Marker::Ours,
        '|' => Marker::Base,
        '=' => Marker::Separator,
        '>' => Marker::Theirs,
        _ => return None,
    };
    let rest = body.trim_start_matches(first);
    if body.len() - rest.len() != size {
        return None;
    }
    match kind {
        Marker::Separator if rest.is_empty() => Some((kind, "")),
        Marker::Separator => None,
        _ if rest.is_empty() => Some((kind, "")),
        _ => rest.strip_prefix(' ').map(|label| (kind, label)),
    }
}

/// Whether `line` is a `<<<<<<<`, `|||||||`, or `>>>>>>>` marker. A `=======` line is left
/// out: alone, it is often text.
pub fn is_marker(line: &str) -> bool {
    marker(line, MARKER_SIZE).is_some_and(|(kind, _)| kind != Marker::Separator)
}

enum State {
    Outside,
    Ours(Conflict),
    Base(Conflict, Side),
    Theirs(Conflict),
}

/// Finds every conflict hunk in `text`, by markers of git's own size.
pub fn parse(text: &str) -> Result<Vec<Conflict>, Error> {
    parse_sized(text, MARKER_SIZE)
}

/// Finds every conflict hunk in `text`, by markers of `size` characters
/// ([`crate::git::Repo::marker_size`]).
pub fn parse_sized(text: &str, size: usize) -> Result<Vec<Conflict>, Error> {
    let mut found = Vec::new();
    let mut state = State::Outside;
    for (index, line) in text.split_inclusive('\n').enumerate() {
        let n = index + 1;
        let err = |message| Error { line: n, message };
        state = match (state, marker(line, size)) {
            (State::Outside, Some((Marker::Ours, label))) => State::Ours(Conflict {
                start: n,
                end: n,
                ours_label: label.to_owned(),
                ours: String::new(),
                base: None,
                theirs_label: String::new(),
                theirs: String::new(),
            }),
            (State::Outside, Some((Marker::Theirs | Marker::Base, _))) => {
                return Err(err("marker outside a conflict"));
            }
            // A lone `=======` outside a conflict is ordinary text (e.g. a setext heading).
            (State::Outside, _) => State::Outside,
            (State::Ours(c), Some((Marker::Base, label))) => State::Base(
                c,
                Side {
                    label: label.to_owned(),
                    text: String::new(),
                },
            ),
            (State::Ours(c), Some((Marker::Separator, _))) => State::Theirs(c),
            (State::Base(mut c, base), Some((Marker::Separator, _))) => {
                c.base = Some(base);
                State::Theirs(c)
            }
            (State::Theirs(mut c), Some((Marker::Theirs, label))) => {
                c.end = n;
                c.theirs_label = label.to_owned();
                found.push(c);
                State::Outside
            }
            (_, Some(_)) => return Err(err("conflict marker out of order")),
            (State::Ours(mut c), None) => {
                c.ours.push_str(line);
                State::Ours(c)
            }
            (State::Base(c, mut base), None) => {
                base.text.push_str(line);
                State::Base(c, base)
            }
            (State::Theirs(mut c), None) => {
                c.theirs.push_str(line);
                State::Theirs(c)
            }
        };
    }
    match state {
        State::Outside => Ok(found),
        State::Ours(c) | State::Base(c, _) | State::Theirs(c) => Err(Error {
            line: c.start,
            message: "conflict has no closing `>>>>>>>` marker",
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_conflicts() {
        assert_eq!(parse("a\nb\n").unwrap(), vec![]);
        assert_eq!(parse("").unwrap(), vec![]);
    }

    #[test]
    fn merge_style() {
        let text = "keep\n<<<<<<< HEAD\nours\n=======\ntheirs 1\ntheirs 2\n>>>>>>> feature\nend\n";
        assert_eq!(
            parse(text).unwrap(),
            vec![Conflict {
                start: 2,
                end: 7,
                ours_label: "HEAD".into(),
                ours: "ours\n".into(),
                base: None,
                theirs_label: "feature".into(),
                theirs: "theirs 1\ntheirs 2\n".into(),
            }]
        );
    }

    #[test]
    fn diff3_style() {
        let text =
            "<<<<<<< HEAD\na\n||||||| merged common ancestors\nb\n=======\nc\n>>>>>>> topic\n";
        let c = &parse(text).unwrap()[0];
        assert_eq!(
            c.base,
            Some(Side {
                label: "merged common ancestors".into(),
                text: "b\n".into(),
            })
        );
        assert_eq!((c.ours.as_str(), c.theirs.as_str()), ("a\n", "c\n"));
    }

    #[test]
    fn several_hunks_crlf_and_empty_sides() {
        let text = "<<<<<<<\r\n=======\r\nx\r\n>>>>>>>\r\nmid\n<<<<<<< a\n=======\n>>>>>>> b";
        let found = parse(text).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].theirs, "x\r\n");
        assert_eq!(found[0].ours_label, "");
        assert_eq!((found[1].start, found[1].end), (6, 8));
        assert_eq!(found[1].ours, "");
    }

    #[test]
    fn marker_like_text_is_content() {
        // Longer runs and markers without a space before the label are not markers.
        let text = "========\n<<<<<<<<\n<<<<<<<x\n=======\n";
        assert_eq!(parse(text).unwrap(), vec![]);
    }

    #[test]
    fn markers_of_another_size() {
        let text = "<<<<<<< a\n<<<<<<<<< a\nx\n=======\n=========\ny\n>>>>>>>>> b\n";
        assert_eq!(parse_sized(text, 9).unwrap()[0].ours, "x\n=======\n");
        assert_eq!(parse_sized(text, 8).unwrap(), vec![]);
    }

    #[test]
    fn malformed() {
        assert_eq!(
            parse("a\n>>>>>>> b\n").unwrap_err(),
            Error {
                line: 2,
                message: "marker outside a conflict"
            }
        );
        let err = parse("<<<<<<< a\n<<<<<<< b\n").unwrap_err();
        assert_eq!(err.line, 2);
        assert_eq!(err.to_string(), "line 2: conflict marker out of order");
        let err = parse("x\n<<<<<<< a\nours\n=======\n").unwrap_err();
        assert_eq!(err.line, 2);
        assert!(err.message.contains("no closing"));
    }
}
