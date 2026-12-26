//! What a search of the repository's files takes for a match (NAVIGA-5, NAVIGA-13): text as it is
//! typed or a regular expression, in any case or the same one, anywhere or as a whole word.

use std::ops::Range;
use std::path::PathBuf;

use crate::git::{Error, Repo};
use crate::navigate::{Location, is_word};
use crate::within::Within;

/// The files read at once for an expression git cannot search for.
const READ_AT_ONCE: usize = 256;

/// Which text counts as a match of what is searched for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Matching {
    /// Only the same case.
    pub case: bool,
    /// Only whole words.
    pub word: bool,
    /// What the text, read as a regular expression, matches.
    pub regex: bool,
}

impl Matching {
    /// Itself, for the same case only when `query` has an uppercase letter too: one outside the
    /// escapes of an expression, e.g. not in `\S`.
    pub fn smart(self, query: &str) -> Matching {
        let mut case = self.case;
        let mut chars = query.chars();
        while let Some(c) = chars.next() {
            match self.regex && c == '\\' {
                true => drop(chars.next()),
                false => case |= c.is_uppercase(),
            }
        }
        Matching { case, ..self }
    }
}

/// Finds the matches of a query in texts.
#[derive(Debug, Clone)]
pub struct Matcher {
    query: String,
    matching: Matching,
    regex: regex::Regex,
}

impl Matcher {
    /// Reads `query` as `matching` has it: `None` when it is empty, and an error when it is no
    /// regular expression, saying why.
    pub fn new(query: &str, matching: Matching) -> Result<Option<Matcher>, Error> {
        if query.is_empty() {
            return Ok(None);
        }
        let source = match matching.regex {
            true => query.to_owned(),
            false => regex::escape(query),
        };
        let build = |source: &str| {
            regex::RegexBuilder::new(source)
                .case_insensitive(!matching.case)
                .multi_line(true)
                .crlf(true)
                .build()
        };
        let regex = build(&source).map_err(|error| {
            let said = error.to_string();
            // The rest draws where it is, over several lines.
            let why = said.rsplit("error: ").next().unwrap_or(&said).trim();
            Error {
                command: String::new(),
                message: format!("not a regular expression: {why}"),
            }
        })?;
        // So that of `run|running` the one that is a whole word is taken. An expression that ends
        // in a comment keeps the first.
        let whole = (matching.word && matching.regex)
            .then(|| build(&format!(r"\b{{start-half}}(?:{source})\b{{end-half}}")).ok())
            .flatten();
        let regex = whole.unwrap_or(regex);
        Ok(Some(Matcher {
            query: query.to_owned(),
            matching,
            regex,
        }))
    }

    /// The bytes of `text` that match, none of them empty.
    pub fn places(&self, text: &str) -> Vec<Range<usize>> {
        let mut found = Vec::new();
        let mut at = 0;
        while let Some(m) = self.regex.find_at(text, at) {
            let word = !text[..m.start()].chars().next_back().is_some_and(is_word)
                && !text[m.end()..].chars().next().is_some_and(is_word);
            if !m.is_empty() && (word || !self.matching.word) {
                found.push(m.range());
                at = m.end();
                continue;
            }
            // One that is a whole word may start inside it.
            let Some(next) = text[m.start()..].chars().next() else {
                break;
            };
            at = m.start() + next.len_utf8();
        }
        found
    }

    /// `text` with `with` in place of each match, and how many there were. For an expression,
    /// `$1` and `${name}` in `with` are what its groups matched.
    pub fn replaced(&self, text: &str, with: &str) -> (String, usize) {
        let places = self.places(text);
        let mut after = String::with_capacity(text.len());
        let mut copied = 0;
        for at in &places {
            after.push_str(&text[copied..at.start]);
            after.push_str(&self.replacement(text, at, with));
            copied = at.end;
        }
        after.push_str(&text[copied..]);
        (after, places.len())
    }

    /// What `with` puts in place of the match `at` of `text`. For an expression, `$1` and
    /// `${name}` in it are what its groups matched.
    pub fn replacement(&self, text: &str, at: &Range<usize>, with: &str) -> String {
        let groups = (self.matching.regex)
            .then(|| self.regex.captures_at(text, at.start))
            .flatten();
        match groups {
            Some(groups) => {
                let mut put = String::new();
                groups.expand(with, &mut put);
                put
            }
            None => with.to_owned(),
        }
    }

    /// The options of `git grep` for the lines that may match, `None` when git reads the
    /// expression otherwise.
    fn grep_args(&self) -> Option<Vec<&str>> {
        // Word boundaries and operations on sets here, text there.
        const OTHERWISE: [&str; 6] = ["\\<", "\\>", "\\b{", "&&", "--", "~~"];
        let regex = self.matching.regex;
        if regex && OTHERWISE.iter().any(|part| self.query.contains(part)) {
            return None;
        }
        let mut args = vec![if regex { "-P" } else { "-F" }];
        if !self.matching.case {
            args.push("-i");
        }
        args.extend(["-e", &self.query]);
        Some(args)
    }
}

impl Repo {
    /// The lines of the files of `within` that `matcher` matches, in revision `rev` or in
    /// the work tree when `None`: each at its first match, in the order of `within`, cut to
    /// `limit`.
    pub fn lines_matching(
        &self,
        rev: Option<&str>,
        matcher: &Matcher,
        within: &Within,
        limit: usize,
    ) -> Result<Vec<Location>, Error> {
        let first = |line: &str| {
            (matcher.places(line).first())
                .map(|at| line[..at.start].chars().count())
                .into_iter()
                .collect::<Vec<_>>()
        };
        if let Some(args) = matcher.grep_args() {
            match self.search(rev, &args, within, first) {
                // Git may be built without these expressions.
                Err(_) if matcher.matching.regex => {}
                found => {
                    return found.map(|mut found| {
                        within.order(&mut found, |at| &at.path);
                        found.truncate(limit);
                        found
                    });
                }
            }
        }
        let mut found = Vec::new();
        for paths in self
            .files_holding(rev, &["-F", "-e", ""], within)?
            .chunks(READ_AT_ONCE)
        {
            let texts = self.read_all(rev, paths)?;
            let read: Vec<_> = paths.iter().zip(texts).collect();
            let lines = crate::threads::each(&read, |(path, text)| {
                let lines = text.as_deref().unwrap_or_default().lines().enumerate();
                lines
                    .flat_map(|(line, text)| {
                        let path = (*path).clone();
                        first(text).into_iter().map(move |column| Location {
                            path: path.clone(),
                            line,
                            column,
                        })
                    })
                    .collect::<Vec<_>>()
            });
            found.extend(lines.into_iter().flatten());
            if found.len() >= limit {
                break;
            }
        }
        found.truncate(limit);
        Ok(found)
    }

    /// The files of `within` that `matcher` may match text in, in the work tree, in order.
    pub(crate) fn files_matching(
        &self,
        matcher: &Matcher,
        within: &Within,
    ) -> Result<Vec<PathBuf>, Error> {
        if let Some(args) = matcher.grep_args() {
            match self.files_holding(None, &args, within) {
                Err(_) if matcher.matching.regex => {}
                found => return found,
            }
        }
        self.files_holding(None, &["-F", "-e", ""], within)
    }

    /// The text files of `within` that `git grep` with `pattern_args` finds, in its order.
    fn files_holding(
        &self,
        rev: Option<&str>,
        pattern_args: &[&str],
        within: &Within,
    ) -> Result<Vec<PathBuf>, Error> {
        let prefix = rev.map(|rev| format!("{rev}:")).unwrap_or_default();
        let out = self.grep_in(rev, &[&["-l"], pattern_args].concat(), within)?;
        let mut paths: Vec<PathBuf> = (String::from_utf8_lossy(&out).split('\0'))
            .filter_map(|path| path.strip_prefix(prefix.as_str()))
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .collect();
        paths.sort();
        paths.dedup();
        within.order(&mut paths, |path| path);
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    const ANY: Matching = Matching {
        case: false,
        word: false,
        regex: false,
    };
    const REGEX: Matching = Matching { regex: true, ..ANY };

    /// Where each place starts and ends.
    fn places(text: &str, query: &str, matching: Matching) -> Vec<(usize, usize)> {
        let matcher = Matcher::new(query, matching).unwrap();
        let places = matcher.map_or_else(Vec::new, |matcher| matcher.places(text));
        places.into_iter().map(|at| (at.start, at.end)).collect()
    }

    #[test]
    fn places_match_case_and_whole_words_as_asked() {
        let found = |query, matching| places("Run rerun run_all run", query, matching);
        let case = Matching { case: true, ..ANY };
        let word = Matching { word: true, ..ANY };
        assert_eq!(found("run", ANY), [(0, 3), (6, 9), (10, 13), (18, 21)]);
        assert_eq!(found("run", case), [(6, 9), (10, 13), (18, 21)]);
        assert_eq!(found("run", word), [(0, 3), (18, 21)]);
        assert!(found("", ANY).is_empty());
        assert_eq!(places("a.b aXb", "a.b", ANY), [(0, 3)], "not an expression");
        assert!(places("aa_aa", "aa", word).is_empty());
    }

    #[test]
    fn places_of_an_expression_are_never_empty() {
        assert_eq!(
            places("Run rerun", "r[eu]+n?", REGEX),
            [(0, 3), (4, 6), (6, 9)]
        );
        assert_eq!(places("baac", "a*", REGEX), [(1, 3)]);
        assert!(places("\u{e9}", "x*", REGEX).is_empty());
        assert_eq!(places("a  \r\n", " +$", REGEX), [(1, 3)]);
        let word = Matching {
            word: true,
            ..REGEX
        };
        assert_eq!(places("fn_a fn b", "f\\w", word), [(5, 7)]);
        // The first way to read it that is a whole word.
        assert_eq!(places("a running", "run|running", word), [(2, 9)]);
        assert_eq!(places("rerun run", "run|rerun", word), [(0, 5), (6, 9)]);
        assert_eq!(places("run", "(?x)run # all", word), [(0, 3)]);
    }

    #[test]
    fn an_expression_that_is_none_says_why() {
        let error = Matcher::new("(a", REGEX).unwrap_err().to_string();
        assert_eq!(error, "not a regular expression: unclosed group");
        let word = Matching {
            word: true,
            ..REGEX
        };
        assert!(Matcher::new("a)(b", word).is_err());
        assert!(Matcher::new("(a", ANY).unwrap().is_some());
        assert!(Matcher::new("", REGEX).unwrap().is_none());
    }

    #[test]
    fn a_capital_minds_case_but_not_in_an_escape() {
        let minds = |query: &str, matching: Matching| matching.smart(query).case;
        assert!(minds("Run", ANY) && !minds("run", ANY));
        assert!(minds("\\S", ANY), "text");
        assert!(!minds("\\S+x", REGEX) && minds("\\S+X", REGEX) && minds("\\\\S", REGEX));
        assert!(minds("run", Matching { case: true, ..ANY }));
    }

    #[test]
    fn groups_go_in_what_replaces_an_expression() {
        let replaced = |query, matching, with| {
            let matcher = Matcher::new(query, matching).unwrap().unwrap();
            matcher.replaced("get(a, b) get(c)", with)
        };
        assert_eq!(
            replaced("get\\((\\w)(?<rest>[^)]*)\\)", REGEX, "$1.get(${rest})"),
            ("a.get(, b) c.get()".into(), 2)
        );
        assert_eq!(replaced("get", ANY, "$1"), ("$1(a, b) $1(c)".into(), 2));
        assert_eq!(replaced("x", ANY, "y"), ("get(a, b) get(c)".into(), 0));
    }

    #[test]
    fn lines_match_as_git_reads_the_expression_or_not() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let done = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .current_dir(dir.path())
                .status();
            assert!(done.unwrap().success());
        };
        git(&["init", "-q"]);
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("a.txt"), "Run\n rerun run\nrerun\n").unwrap();
        std::fs::write(dir.path().join("src/b.txt"), "run 12\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "one"]);
        std::fs::write(dir.path().join("src/b.txt"), "gone\n").unwrap();
        let repo = Repo::discover(dir.path()).unwrap();
        let listed = |rev, query, matching, limit| {
            let matcher = Matcher::new(query, matching).unwrap().unwrap();
            (repo.lines_matching(rev, &matcher, &Within::default(), limit))
                .unwrap()
                .iter()
                .map(|at| format!("{}:{}:{}", at.path.display(), at.line, at.column))
                .collect::<Vec<_>>()
        };
        let case = Matching { case: true, ..ANY };
        let word = Matching { word: true, ..ANY };
        assert_eq!(listed(None, "run", case, 9), ["a.txt:1:3", "a.txt:2:2"]);
        assert_eq!(listed(None, "run", word, 9), ["a.txt:0:0", "a.txt:1:7"]);
        assert_eq!(listed(None, "run", word, 1), ["a.txt:0:0"]);
        assert_eq!(
            listed(None, "^r\\w+$", REGEX, 9),
            ["a.txt:0:0", "a.txt:2:0"]
        );
        // Read here rather than by git: its word boundaries differ.
        let bounds = "\\<run\\>";
        let near = |rev, query| {
            let matcher = Matcher::new(query, REGEX).unwrap().unwrap();
            let within = Within::default().near(Path::new("src/c.txt"));
            let found = repo.lines_matching(rev, &matcher, &within, 1).unwrap();
            found.into_iter().map(|at| at.path).collect::<Vec<_>>()
        };
        // The nearest are kept, by git's search and by the one here.
        for query in ["run", bounds] {
            assert_eq!(near(Some("HEAD"), query), [Path::new("src/b.txt")]);
        }
        assert_eq!(listed(None, bounds, REGEX, 9), ["a.txt:0:0", "a.txt:1:7"]);
        assert_eq!(
            listed(Some("HEAD"), bounds, REGEX, 9),
            ["a.txt:0:0", "a.txt:1:7", "src/b.txt:0:0"]
        );
        assert_eq!(listed(Some("HEAD"), bounds, REGEX, 1), ["a.txt:0:0"]);
        assert_eq!(listed(Some("HEAD"), "\\d+", REGEX, 9), ["src/b.txt:0:4"]);
    }
}
