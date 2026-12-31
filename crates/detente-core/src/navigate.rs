//! Name-based code navigation over any revision (ARCH-4, NAVIGA-1, NAVIGA-8): definitions found
//! by `git grep` for declaration keywords, so no checkout or language server is needed.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;

use crate::declarations;
use crate::git::{Error, LOST_NAME, NOT_TEXT, Repo, has_lost_name};
use crate::matching::{Matcher, Matching};
use crate::within::Within;

/// A place in a file of some revision.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Location {
    /// Relative to the repository root.
    pub path: PathBuf,
    /// 0-based.
    pub line: usize,
    /// 0-based, in chars.
    pub column: usize,
}

/// What a search everywhere found (see [`Repo::find`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// Files whose path matches, best first.
    pub files: Vec<PathBuf>,
    /// Lines that match, by path and line.
    pub text: Vec<Location>,
}

/// A declaration found in the repository (see [`Repo::symbols`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declared {
    pub at: Location,
    /// The keyword declaring it (`fn`, `struct`, `class`, ...), or the kind of symbol a
    /// language server names (`function`, `method`, ...).
    pub kind: String,
    pub name: String,
}

/// Keywords that introduce a definition in common languages.
const KEYWORDS: &[&str] = &[
    "fn",
    "struct",
    "enum",
    "trait",
    "type",
    "union",
    "mod",
    "macro_rules!",
    "impl",
    "class",
    "interface",
    "def",
    "func",
    "function",
    "const",
    "static",
    "let",
    "var",
    "val",
    "define",
];

/// Keywords of [`KEYWORDS`] that declare locals, left out of an outline.
const LOCALS: &[&str] = &["let", "var", "val"];

/// Words that may come before a declaration's keyword.
const MODIFIERS: &[&str] = &[
    "pub",
    "async",
    "unsafe",
    "extern",
    "default",
    "export",
    "public",
    "private",
    "protected",
    "internal",
    "abstract",
    "final",
    "override",
    "open",
    "inline",
    "data",
    "sealed",
    "declare",
];

/// A declaration in a file (NAVIGA-6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    /// The line of its name, 0-based.
    pub line: usize,
    /// Of the name, 0-based, in chars.
    pub column: usize,
    /// The first line it takes, 0-based: before its name's for C's `typedef struct { .. } Name;`.
    pub start: usize,
    /// The last line it takes, 0-based.
    pub end: usize,
    /// The keyword declaring it: `fn`, `struct`, `class`, ...
    pub kind: &'static str,
    /// Its name; for an `impl`, what it is of (`Display for Token`).
    pub name: String,
    /// How many of the symbols before it it is inside.
    pub depth: usize,
}

impl Symbol {
    /// Whether the line `line` is one of its.
    pub fn holds(&self, line: usize) -> bool {
        (self.start..=self.end).contains(&line)
    }

    /// Where its name is, in the file at `path`.
    fn at(&self, path: &std::path::Path) -> Location {
        Location {
            path: path.into(),
            line: self.line,
            column: match self.kind {
                "impl" => self.column,
                // The last part of `Box::later`.
                _ => {
                    let before = &self.name[..self.name.len() - last_name(&self.name).len()];
                    self.column + before.chars().count()
                }
            },
        }
    }
}

/// The most files parsed to answer one search by name; the rest are read by their lines.
const PARSED: usize = 400;

/// The most files named to one git command, whose arguments have a limit.
const NAMED: usize = 500;

/// Whether `text` is not parsed to answer a search by name: a bundle or generated, by its size
/// or the length of its lines. One can take longer to parse than all the other files.
fn bundled(text: &str) -> bool {
    text.len() > 400_000 || text.len() / 500 > text.lines().count()
}

/// The name a declaration of `name` is used by: `later` of C++'s `Box::later`.
fn last_name(name: &str) -> &str {
    name.rsplit(|c| !is_word(c)).next().unwrap_or_default()
}

/// `text` as a search for `query` compares it: its case is ignored unless `query` has an uppercase
/// letter.
fn folded(text: &str, query: &str) -> String {
    match query.chars().any(char::is_uppercase) {
        true => text.to_owned(),
        false => text.to_lowercase(),
    }
}

/// The declarations `found` for `query`, best first: exact names, then those starting with it, then
/// those holding it, then the rest, shorter names first in each. Cut to `limit`.
pub fn ranked(found: Vec<Declared>, query: &str, limit: usize) -> Vec<Declared> {
    let rank = |declared: &Declared| {
        let name = folded(&declared.name, query);
        let last = folded(last_name(&declared.name), query);
        let tier = match () {
            _ if name == query || (declared.kind != "impl" && last == query) => 0,
            _ if name.starts_with(query) => 1,
            _ if name.contains(query) => 2,
            _ => 3,
        };
        (tier, declared.name.chars().count())
    };
    let mut found: Vec<_> = found.into_iter().map(|d| (rank(&d), d)).collect();
    found.sort_by(|(a, x), (b, y)| (a, &x.at).cmp(&(b, &y.at)));
    found.truncate(limit);
    found.into_iter().map(|(_, declared)| declared).collect()
}

/// The declarations in `text`, by line, without knowing its language: each line starting (after modifiers such as `pub` or
/// `export`) with a keyword of [`KEYWORDS`], other than those of locals, and a name. A `const`
/// or `static` needs `:` or `=` after its name, so C's `static int f(` is not one. Each is inside
/// those indented less before it, and takes the lines to the next one indented no more.
pub(crate) fn outline_lines(text: &str) -> Vec<Symbol> {
    let mut symbols: Vec<Symbol> = Vec::new();
    // The indentation of each declaration around the line, and its place in `symbols`.
    let mut open: Vec<(usize, usize)> = Vec::new();
    for (line, content) in text.lines().enumerate() {
        let Some((column, kind, name)) = declaration(content) else {
            continue;
        };
        let indent: usize = content
            .chars()
            .take_while(|c| c.is_whitespace())
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum();
        while let Some((_, ended)) = open.pop_if(|(around, _)| *around >= indent) {
            symbols[ended].end = line - 1;
        }
        open.push((indent, symbols.len()));
        symbols.push(Symbol {
            line,
            column,
            start: line,
            end: line,
            kind,
            name,
            depth: open.len() - 1,
        });
    }
    let last = text.lines().count().saturating_sub(1);
    for (_, ended) in open {
        symbols[ended].end = last;
    }
    symbols
}

/// The declaration `line` starts: its name's char column, keyword, and name.
fn declaration(line: &str) -> Option<(usize, &'static str, String)> {
    let trimmed = line.trim_start();
    let mut rest = match trimmed.strip_prefix('#') {
        Some(after) if after.starts_with("define") => after,
        Some(_) => return None,
        None => trimmed,
    };
    let word_len = |s: &str| {
        s.find(|c: char| !(is_word(c) || c == '!'))
            .unwrap_or(s.len())
    };
    let kind = loop {
        let len = word_len(rest);
        let word = &rest[..len];
        rest = &rest[len..];
        if MODIFIERS.contains(&word) {
            // `pub(crate)`, `extern "C"`.
            if word == "pub" && rest.starts_with('(') {
                rest = &rest[rest.find(')')? + 1..];
            }
            rest = rest.trim_start();
            if word == "extern" && rest.starts_with('"') {
                rest = &rest[rest[1..].find('"')? + 2..];
            }
            rest = rest.trim_start();
            continue;
        }
        let kind = *KEYWORDS.iter().find(|k| **k == word)?;
        if LOCALS.contains(&kind) {
            return None;
        }
        // `const fn`, `static async function`: the last keyword declares it.
        let after = rest.trim_start();
        let next = &after[..word_len(after)];
        if matches!(kind, "const" | "static")
            && (KEYWORDS.contains(&next) || MODIFIERS.contains(&next))
        {
            rest = after;
            continue;
        }
        break kind;
    };
    // A generic list right after the keyword (`impl<T>`), then a Go receiver, then `mut`.
    if rest.starts_with('<') {
        let mut depth = 0;
        let mut prev = ' ';
        let end = rest.char_indices().find_map(|(i, c)| {
            match c {
                '<' => depth += 1,
                // Not the `>` of `->` (`impl<F: Fn() -> u8>`).
                '>' if prev != '-' => depth -= 1,
                _ => {}
            }
            prev = c;
            (depth == 0).then_some(i)
        })?;
        rest = &rest[end + 1..];
    }
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    rest = rest.trim_start();
    if kind == "func" && rest.starts_with('(') {
        rest = rest[rest.find(')')? + 1..].trim_start();
    }
    if let Some(after) = rest.strip_prefix("mut ") {
        rest = after.trim_start();
    }
    let column = line.len() - rest.len();
    let column = line[..column].chars().count();
    let name = if kind == "impl" {
        let end = [rest.find('{'), rest.find(" where")]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(rest.len());
        rest[..end].split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        let len = rest.find(|c: char| !is_word(c)).unwrap_or(rest.len());
        let name = &rest[..len];
        if matches!(kind, "const" | "static") && !rest[len..].trim_start().starts_with([':', '=']) {
            return None;
        }
        name.to_owned()
    };
    let first = name.chars().next()?;
    (!first.is_numeric()).then_some((column, kind, name))
}

/// Whether `c` can be part of an identifier.
pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The identifier around byte `offset` of `text`, with its byte range.
pub fn word_at(text: &str, offset: usize) -> Option<(Range<usize>, &str)> {
    if offset > text.len() || !text.is_char_boundary(offset) {
        return None;
    }
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(offset, |(i, _)| i);
    let end = text[offset..]
        .char_indices()
        .find(|(_, c)| !is_word(*c))
        .map_or(text.len(), |(i, _)| offset + i);
    let word = &text[start..end];
    let first = word.chars().next()?;
    (!first.is_numeric()).then_some((start..end, word))
}

/// The extended regex matching a definition of `name`.
fn pattern(name: &str) -> String {
    let keywords = KEYWORDS
        .iter()
        .map(|k| k.replace('!', "[!]"))
        .collect::<Vec<_>>()
        .join("|");
    // An optional generic list (`impl<T>`, nested up to twice), receiver (`func (r *T)`), or
    // `mut` may sit between the keyword and the name.
    let generics = "<([^<>]|<([^<>]|<[^<>]*>)*>)*>";
    format!(
        "(^|[^[:alnum:]_])({keywords})({generics})?[[:space:]]+(\\([^)]*\\)[[:space:]]*)?\
         (mut[[:space:]]+)?{name}([^[:alnum:]_]|$)"
    )
}

/// The char columns of each whole-word occurrence of `name` in `line`.
fn columns(line: &str, name: &str) -> Vec<usize> {
    line.match_indices(name)
        .filter(|(i, _)| {
            let before = line[..*i].chars().next_back();
            let after = line[i + name.len()..].chars().next();
            !before.is_some_and(is_word) && !after.is_some_and(is_word)
        })
        .map(|(i, _)| line[..i].chars().count())
        .collect()
}

/// The char column of `name` as a whole word in `line` after a keyword, else of its first
/// whole-word occurrence.
fn column_of(line: &str, name: &str) -> usize {
    let mut found = None;
    for (i, _) in line.match_indices(name) {
        let before = line[..i].chars().next_back();
        let after = line[i + name.len()..].chars().next();
        if before.is_some_and(is_word) || after.is_some_and(is_word) {
            continue;
        }
        let preceded = line[..i].trim_end();
        let keyword = KEYWORDS.iter().any(|k| preceded.ends_with(k))
            || preceded.ends_with(')')
            || preceded.ends_with('>');
        if keyword {
            found = Some(i);
            break;
        }
        found = found.or(Some(i));
    }
    found.map_or(0, |i| line[..i].chars().count())
}

impl Repo {
    /// The definitions of the identifier `name` in revision `rev` (any tree-ish, e.g. `HEAD`
    /// or `MERGE_HEAD`), or in the files of the work tree when `None`: the declarations
    /// of that name in the files holding it, and the lines a keyword declares it on.
    pub fn definitions(&self, rev: Option<&str>, name: &str) -> Result<Vec<Location>, Error> {
        if name.is_empty() || !name.chars().all(is_word) {
            return Ok(Vec::new());
        }
        let pattern = pattern(name);
        // Lines declaring it by a keyword, and whether as a local.
        let mut lines = Vec::new();
        self.grep_lines(
            rev,
            &["-E", "-e", &pattern],
            &Within::default(),
            |path, line, text| {
                let column = column_of(text, name);
                let before: String = text.chars().take(column).collect();
                let word = before.split_whitespace().rfind(|word| *word != "mut");
                let local = word.is_some_and(|word| {
                    let word = word.trim_start_matches(|c| !is_word(c));
                    LOCALS.contains(&word) || matches!(word, "const" | "static")
                });
                let at = Location {
                    path: path.into(),
                    line,
                    column,
                };
                lines.push((at, local));
            },
        )?;
        let mut files: Vec<PathBuf> = Vec::new();
        self.grep_lines(
            rev,
            &["-w", "-F", "-e", name],
            &Within::default(),
            |path, _, _| {
                if files.last().is_none_or(|last| last.as_os_str() != path) {
                    files.push(path.into());
                }
            },
        )?;
        // One naming it, but on no line a keyword declares it on, is not parsed for nothing.
        let declaring: HashSet<PathBuf> = lines.iter().map(|(at, _)| at.path.clone()).collect();
        files.retain(|path| !declarations::by_keyword(path) || declaring.contains(path));
        let parsed = self.parsed(rev, files)?;
        let mut found: Vec<Location> = (parsed.iter())
            .flat_map(|(path, symbols)| {
                let named =
                    (symbols.iter()).filter(|s| s.kind != "impl" && last_name(&s.name) == name);
                named.map(|s| s.at(path))
            })
            .collect();
        found.extend(lines.into_iter().filter_map(|(at, local)| {
            // Not in a comment or a string: a parsed file declares something on the line.
            let declares = (parsed.get(&at.path))
                .is_none_or(|symbols| symbols.iter().any(|s| s.line == at.line));
            (declares || local).then_some(at)
        }));
        found.sort();
        found.dedup_by(|a, b| a.path == b.path && a.line == b.line);
        Ok(found)
    }

    /// The declarations of those of `files` in revision `rev` that are in a language parsed
    /// ([`declarations`]), but for those past the first [`PARSED`] and those [`bundled`].
    fn parsed(
        &self,
        rev: Option<&str>,
        mut files: Vec<PathBuf>,
    ) -> Result<HashMap<PathBuf, Vec<Symbol>>, Error> {
        files.retain(|path| declarations::parses(path));
        files.truncate(PARSED);
        if files.is_empty() {
            return Ok(HashMap::new());
        }
        let texts = self.read_all(rev, &files)?;
        let read: Vec<(PathBuf, String)> = (files.into_iter().zip(texts))
            .filter_map(|(path, text)| Some((path, text?)))
            .filter(|(_, text)| !bundled(text))
            .collect();
        let parse = |(path, text): &(PathBuf, String)| {
            let symbols = declarations::outline(path, text);
            (path.clone(), symbols)
        };
        Ok(crate::threads::each(&read, parse).into_iter().collect())
    }

    /// Every whole-word occurrence of the identifier `name` in revision `rev`, or in the files
    /// of the work tree when `None` (NAVIGA-2).
    pub fn references(&self, rev: Option<&str>, name: &str) -> Result<Vec<Location>, Error> {
        if name.is_empty() || !name.chars().all(is_word) {
            return Ok(Vec::new());
        }
        let args = ["-w", "-F", "-e", name];
        self.search(rev, &args, &Within::default(), |text| columns(text, name))
    }

    /// What matches `query` in the files of `within`, in revision `rev` or in the work tree when
    /// `None`, for a search everywhere: the files whose path holds every word of `query` (those
    /// whose name does first), then the lines matching `query`. Case is ignored unless `matching`
    /// or an uppercase letter of `query` minds it; for a whole word or an expression, paths match
    /// as lines do. The lines are in the order of `within`. Each is cut to `limit` entries; a `query` of one character matches only paths.
    pub fn find(
        &self,
        rev: Option<&str>,
        query: &str,
        matching: Matching,
        within: &Within,
        limit: usize,
    ) -> Result<Found, Error> {
        let query = query.trim();
        let matching = matching.smart(query);
        let Some(matcher) = Matcher::new(query, matching)? else {
            return Ok(Found::default());
        };
        let as_lines = matching.word || matching.regex;
        let fold = |s: &str| match matching.case {
            true => s.to_owned(),
            false => s.to_lowercase(),
        };
        let words: Vec<String> = query.split_whitespace().map(fold).collect();
        let mut files: Vec<(u8, usize, usize, PathBuf)> = self
            .files(rev)?
            .into_iter()
            .filter_map(|path| {
                let shown = path.to_string_lossy();
                if !within.holds(&shown) {
                    return None;
                }
                if as_lines {
                    let matches = |text: &str| !matcher.places(text).is_empty();
                    let named = matches(&path.file_name()?.to_string_lossy());
                    let tier = if named { 0 } else { 1 };
                    let length = shown.len();
                    return (named || matches(&shown)).then_some((tier, 0, length, path));
                }
                let full = fold(&shown);
                let name = fold(&path.file_name()?.to_string_lossy());
                let (tier, spread) = path_match(&words, &shown, &full, &name)?;
                Some((tier, spread, full.len(), path))
            })
            .collect();
        files.sort();
        files.truncate(limit);
        let mut text = Vec::new();
        if query.chars().count() > 1 {
            text = self.lines_matching(rev, &matcher, within, limit)?;
        }
        Ok(Found {
            files: files.into_iter().map(|(_, _, _, path)| path).collect(),
            text,
        })
    }

    /// The declarations in revision `rev`, or in the work tree when `None`, whose name holds
    /// `query` (case ignored unless it has an uppercase letter), read by
    /// [`declarations::outline`] in the files `git grep` finds holding it: exact names first,
    /// then those starting with it, then the rest, shorter names first in each. Cut to `limit`.
    pub fn symbols(
        &self,
        rev: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Declared>, Error> {
        self.symbols_within(rev, query, &Within::default(), limit)
    }

    /// [`Repo::symbols`] in the files of `within`.
    pub fn symbols_within(
        &self,
        rev: Option<&str>,
        query: &str,
        within: &Within,
        limit: usize,
    ) -> Result<Vec<Declared>, Error> {
        let query = query.trim();
        if query.is_empty() || !query.chars().all(is_word) {
            return Ok(Vec::new());
        }
        let mut args = vec!["-F"];
        if !query.chars().any(char::is_uppercase) {
            args.push("-i");
        }
        args.extend(["-e", query]);
        // The declarations read from the lines found, by file, until the file is parsed.
        let mut files: Vec<(PathBuf, Vec<Symbol>)> = Vec::new();
        // Whether the last of them declares nothing.
        let mut prose = false;
        self.grep_lines(rev, &args, within, |path, line, text| {
            if (files.last()).is_none_or(|(last, _)| last.as_os_str() != path) {
                files.push((path.into(), Vec::new()));
                prose = declarations::is_prose(std::path::Path::new(path));
            }
            let declared = declaration(text).filter(|_| !prose);
            let declared = declared.map(|(column, kind, name)| Symbol {
                line,
                column,
                start: line,
                end: line,
                kind,
                name,
                depth: 0,
            });
            if let Some((_, symbols)) = files.last_mut() {
                symbols.extend(declared);
            }
        })?;
        let holds = |symbol: &Symbol| folded(&symbol.name, query).contains(query);
        let paths = (files.iter())
            .filter(|(path, lines)| !declarations::by_keyword(path) || lines.iter().any(holds))
            .map(|(path, _)| path.clone())
            .collect();
        let mut parsed = self.parsed(rev, paths)?;
        let mut found = Vec::new();
        for (path, lines) in files {
            let symbols = parsed.remove(&path).unwrap_or(lines);
            found.extend(symbols.into_iter().filter(holds).map(|symbol| Declared {
                at: symbol.at(&path),
                kind: symbol.kind.to_owned(),
                name: symbol.name,
            }));
        }
        Ok(ranked(found, query, limit))
    }

    /// Runs `git grep` with `pattern_args` over the files of `within` in `rev`, giving a location
    /// per column `columns` finds in each matching line.
    pub(crate) fn search(
        &self,
        rev: Option<&str>,
        pattern_args: &[&str],
        within: &Within,
        columns: impl Fn(&str) -> Vec<usize>,
    ) -> Result<Vec<Location>, Error> {
        let mut found = Vec::new();
        self.grep_lines(rev, pattern_args, within, |path, line, text| {
            found.extend(columns(text).into_iter().map(|column| Location {
                path: path.into(),
                line,
                column,
            }));
        })?;
        found.sort();
        Ok(found)
    }

    /// Runs `git grep` with `pattern_args` over the files of `within` in `rev`, calling `each`
    /// with the path, 0-based line, and text of each matching line.
    fn grep_lines(
        &self,
        rev: Option<&str>,
        pattern_args: &[&str],
        within: &Within,
        mut each: impl FnMut(&str, usize, &str),
    ) -> Result<(), Error> {
        // The output is parsed, so the user's `grep.column` must not shape it.
        let args = [&["-n", "--no-column"], pattern_args].concat();
        let out = self.grep_in(rev, &args, within)?;
        let prefix = rev.map(|r| format!("{r}:"));
        for record in String::from_utf8_lossy(&out).lines() {
            let mut fields = record.splitn(3, '\0');
            let (Some(path), Some(line), Some(text)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let path = match &prefix {
                Some(p) => match path.strip_prefix(p.as_str()) {
                    Some(path) => path,
                    None => continue,
                },
                None => path,
            };
            let Some(line) = line.parse::<usize>().ok().and_then(|l| l.checked_sub(1)) else {
                continue;
            };
            each(path, line, text);
        }
        Ok(())
    }

    /// The output of `git grep` with `args`, over the files of `within` in `rev`, or in the work
    /// tree when `None`: those [`Repo::files`] lists, so also the ones not in git yet. Binary
    /// files and submodules are passed over.
    pub(crate) fn grep_in(
        &self,
        rev: Option<&str>,
        args: &[&str],
        within: &Within,
    ) -> Result<Vec<u8>, Error> {
        let rev = rev.map(|rev| self.revision("grep", rev)).transpose()?;
        let grep = |untracked: bool, specs: &[String]| {
            let mut all = vec!["grep", "-I", "-z", "--no-color", "--no-recurse-submodules"];
            if untracked {
                all.push("--untracked");
            }
            all.extend(args);
            all.extend(rev);
            all.push("--");
            all.extend(specs.iter().map(String::as_str));
            self.grep(&all)
        };
        let mut out = grep(rev.is_none(), &within.pathspecs())?;
        if rev.is_some() {
            return Ok(out);
        }
        // `--untracked` passes over all that is ignored, tracked files too.
        let args = [
            "ls-files",
            "-z",
            "--cached",
            "--ignored",
            "--exclude-standard",
        ];
        let specs: Vec<String> = (String::from_utf8_lossy(&self.git(&args)?).split('\0'))
            .filter(|path| !path.is_empty() && within.holds(path))
            .map(|path| format!(":(top,literal){path}"))
            .collect();
        for specs in specs.chunks(NAMED) {
            out.extend(grep(false, specs)?);
        }
        Ok(out)
    }

    /// The ref holding "theirs" of the operation in progress: `MERGE_HEAD`, `CHERRY_PICK_HEAD`,
    /// `REVERT_HEAD`, or `REBASE_HEAD`, whichever exists first.
    pub fn their_head(&self) -> Option<&'static str> {
        [
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "REBASE_HEAD",
        ]
        .into_iter()
        .find(|r| self.git(&["rev-parse", "-q", "--verify", r]).is_ok())
    }

    /// The text of `path` in revision `rev`, or in the work tree when `None`.
    pub fn read(&self, rev: Option<&str>, path: &std::path::Path) -> Result<String, Error> {
        String::from_utf8(self.read_bytes(rev, path)?)
            .map_err(|_| Error::unread(path.display(), NOT_TEXT))
    }

    /// The bytes of `path` at `rev` (the work tree when `None`).
    pub fn read_bytes(&self, rev: Option<&str>, path: &std::path::Path) -> Result<Vec<u8>, Error> {
        let shown = path.to_string_lossy();
        Ok(match rev {
            Some(rev) => {
                let rev = self.revision("cat-file", rev)?;
                // Not `show`, which lists a folder.
                (self.git(&["cat-file", "blob", &format!("{rev}:{shown}")]))
                    .map_err(|e| e.unread_at(rev, &shown))?
            }
            None => {
                let file = self.root().join(path);
                // A device or a pipe may have no end. A symbolic link of the repository can lead
                // to one.
                let odd = |meta: std::fs::Metadata| !meta.is_file() && !meta.is_dir();
                if file.metadata().is_ok_and(odd) {
                    return Err(Error::unread(&shown, "not a file"));
                }
                std::fs::read(file).map_err(|e| match e.kind() {
                    std::io::ErrorKind::NotFound if has_lost_name(path) => {
                        Error::unread(&shown, LOST_NAME)
                    }
                    _ => Error::unread_as(&shown, &e),
                })?
            }
        })
    }

    /// The size in bytes of `path` at `rev` (the work tree when `None`); `None` when it
    /// cannot be told.
    pub fn size(&self, rev: Option<&str>, path: &std::path::Path) -> Option<u64> {
        let Some(rev) = rev else {
            return std::fs::metadata(self.root().join(path))
                .ok()
                .map(|meta| meta.len());
        };
        let rev = self.revision("cat-file", rev).ok()?;
        let object = format!("{rev}:{}", path.to_string_lossy());
        let size = self.git(&["cat-file", "-s", &object]).ok()?;
        String::from_utf8(size).ok()?.trim().parse().ok()
    }

    /// The text of `path` at `rev` as a checkout would write it: through the repository's
    /// filters and line end conversion, e.g. a Git LFS file's content rather than its pointer.
    pub fn read_checked_out(&self, rev: &str, path: &std::path::Path) -> Result<String, Error> {
        let bytes = self.read_checked_out_bytes(rev, path)?;
        String::from_utf8(bytes).map_err(|_| {
            // The entries of a folder that was in its place are written too.
            let object = format!("{rev}:{}", path.to_string_lossy());
            let kind = self.git(&["cat-file", "-t", &object]);
            Error::unread(
                path.display(),
                match kind {
                    Ok(kind) if kind.trim_ascii() == b"tree" => "not a file",
                    _ => NOT_TEXT,
                },
            )
        })
    }

    /// [`Repo::read_checked_out`], as bytes.
    pub fn read_checked_out_bytes(
        &self,
        rev: &str,
        path: &std::path::Path,
    ) -> Result<Vec<u8>, Error> {
        let shown = path.to_string_lossy();
        let rev = self.revision("cat-file", rev)?;
        self.git(&["cat-file", "--filters", &format!("{rev}:{shown}")])
    }

    /// Whether a folder of work tree file `path` is a symbolic link: to git, no file is there.
    pub(crate) fn is_behind_link(&self, path: &std::path::Path) -> bool {
        let above = path.ancestors().skip(1);
        (above.take_while(|above| !above.as_os_str().is_empty()))
            .any(|above| self.root().join(above).is_symlink())
    }

    /// The text of work tree file `path` as git sees it: a symbolic link's target, rather than
    /// what it points to, and none of a file behind one.
    pub fn read_work_tree(&self, path: &std::path::Path) -> Result<String, Error> {
        if self.is_behind_link(path) {
            return Err(Error::unread(path.display(), "no such file"));
        }
        let full = self.root().join(path);
        let link = std::fs::symlink_metadata(&full).is_ok_and(|m| m.file_type().is_symlink());
        match link {
            true => std::fs::read_link(&full)
                .map(|target| target.to_string_lossy().into_owned())
                .map_err(|e| Error::unread_as(path.display(), &e)),
            false => self.read(None, path),
        }
    }
}

/// How `path` matches every one of `words` (already case-folded as `full`, the path, and `name`,
/// its end), best first: the tier (0 all in the file's name, 1 all in the path, each as written;
/// 2 and 3 the same with each word's characters in order but apart, see [`apart`]), then how far
/// the characters spread. `None` when a word is not in the path even apart.
fn path_match(words: &[String], path: &str, full: &str, name: &str) -> Option<(u8, usize)> {
    if words.iter().all(|w| name.contains(w.as_str())) {
        return Some((0, 0));
    }
    if words.iter().all(|w| full.contains(w.as_str())) {
        return Some((1, 0));
    }
    let starts = part_starts(match path.chars().count() == full.chars().count() {
        true => path,
        false => full,
    });
    let in_name = starts.len() - name.chars().count().min(starts.len());
    let spread = |hay: &str, starts: &[bool]| -> Option<usize> {
        words.iter().map(|w| apart(hay, starts, w)).sum()
    };
    if let Some(spread) = spread(name, &starts[in_name..]) {
        return Some((2, spread));
    }
    spread(full, &starts).map(|spread| (3, spread))
}

/// Whether each character of `path` starts a part of it: a directory, a word in a name, or a
/// capital after a small letter.
pub(crate) fn part_starts(path: &str) -> Vec<bool> {
    let mut last = '/';
    (path.chars())
        .map(|c| {
            let starts = c.is_alphanumeric()
                && (!last.is_alphanumeric() || c.is_uppercase() && !last.is_uppercase());
            last = c;
            starts
        })
        .collect()
}

/// How many characters of `hay` those of `word` spread over in order ([`subsequence_spread`]),
/// when that can be what was meant: they are near each other, or each run of them starts a part of
/// `hay`, as `starts` has it. The characters of a common word are in most long paths otherwise.
pub(crate) fn apart(hay: &str, starts: &[bool], word: &str) -> Option<usize> {
    let spread = subsequence_spread(hay, word)?;
    let near = 2 * word.chars().count() + 2;
    (spread <= near || at_starts(hay, starts, word)).then_some(spread)
}

/// Whether the characters of `word` are in `hay` in order, each next to the one before or at one
/// of its `starts`.
fn at_starts(hay: &str, starts: &[bool], word: &str) -> bool {
    let hay: Vec<char> = hay.chars().collect();
    // Where the character before was found.
    let mut last = vec![false; hay.len()];
    for (nth, c) in word.chars().enumerate() {
        let mut found = vec![false; hay.len()];
        let mut before = nth == 0;
        for i in 0..hay.len() {
            let next = i > 0 && last[i - 1];
            let start = before && starts.get(i) == Some(&true);
            found[i] = hay[i] == c && (next || start);
            before |= last[i];
        }
        last = found;
    }
    last.contains(&true)
}

/// How many characters of `hay` the characters of `needle`, in order, spread over at the
/// tightest of the greedy match's end: `None` when they are not all in `hay` in order.
pub fn subsequence_spread(hay: &str, needle: &str) -> Option<usize> {
    let hay: Vec<char> = hay.chars().collect();
    let needle: Vec<char> = needle.chars().collect();
    let mut at = 0;
    let mut end = None;
    for (i, c) in hay.iter().enumerate() {
        if needle.get(at) == Some(c) {
            at += 1;
            if at == needle.len() {
                end = Some(i);
                break;
            }
        }
    }
    let end = end?;
    // Back from the end, the latest start that still holds every character.
    let mut left = needle.len();
    let mut start = end;
    for i in (0..=end).rev() {
        if left > 0 && hay[i] == needle[left - 1] {
            left -= 1;
            start = i;
        }
    }
    Some(end + 1 - start)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        assert!(try_git(dir, args), "git {args:?}");
    }

    #[test]
    fn a_link_to_a_device_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        std::os::unix::fs::symlink("/dev/zero", d.join("endless")).unwrap();
        std::fs::write(d.join("one"), "one\n").unwrap();
        std::os::unix::fs::symlink("one", d.join("link")).unwrap();
        let repo = Repo::discover(d).unwrap();

        let error = repo.read(None, Path::new("endless")).unwrap_err();
        assert!(error.to_string().contains("not a file"), "{error}");
        assert_eq!(repo.read(None, Path::new("link")).unwrap(), "one\n");
    }

    #[test]
    fn work_tree_files_read_as_git_compares_them() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        // A filter keeping text upper case in the repository, lower case in the work tree.
        git(d, &["config", "filter.up.clean", "tr a-z A-Z"]);
        git(d, &["config", "filter.up.smudge", "tr A-Z a-z"]);
        std::fs::write(d.join(".gitattributes"), "*.up filter=up\n").unwrap();
        std::fs::write(d.join("a.up"), "hello\n").unwrap();
        std::fs::write(d.join("one.rs"), "one\n").unwrap();
        std::fs::write(d.join("two.rs"), "two\n").unwrap();
        std::os::unix::fs::symlink("one.rs", d.join("link")).unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        let repo = Repo::discover(d).unwrap();

        assert_eq!(
            repo.read(Some("HEAD"), Path::new("a.up")).unwrap(),
            "HELLO\n"
        );
        assert_eq!(
            repo.read_checked_out("HEAD", Path::new("a.up")).unwrap(),
            "hello\n",
            "as a checkout writes it"
        );
        assert_eq!(repo.read_work_tree(Path::new("a.up")).unwrap(), "hello\n");

        // A link is its target, as committed.
        assert_eq!(
            repo.read(Some("HEAD"), Path::new("link")).unwrap(),
            "one.rs"
        );
        std::fs::remove_file(d.join("link")).unwrap();
        std::os::unix::fs::symlink("two.rs", d.join("link")).unwrap();
        assert_eq!(repo.read_work_tree(Path::new("link")).unwrap(), "two.rs");
        std::fs::remove_file(d.join("link")).unwrap();
        std::os::unix::fs::symlink("gone.rs", d.join("link")).unwrap();
        assert_eq!(
            repo.read_work_tree(Path::new("link")).unwrap(),
            "gone.rs",
            "dangling"
        );
    }

    fn try_git(dir: &Path, args: &[&str]) -> bool {
        Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "init.defaultBranch=main"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap()
            .status
            .success()
    }

    fn at(path: &str, line: usize, column: usize) -> Location {
        Location {
            path: path.into(),
            line,
            column,
        }
    }

    #[test]
    fn word_at_finds_identifiers() {
        let text = "let foo_bar = baz(1);";
        assert_eq!(word_at(text, 4), Some((4..11, "foo_bar")));
        assert_eq!(word_at(text, 11), Some((4..11, "foo_bar")), "at the end");
        assert_eq!(word_at(text, 14), Some((14..17, "baz")));
        assert_eq!(word_at(text, 18), None, "a number");
        assert_eq!(word_at(text, 12), None, "between words");
        assert_eq!(word_at(text, 99), None);
        assert_eq!(word_at("é x", 1), None, "inside a char");
    }

    #[test]
    fn columns_prefer_the_declared_name() {
        assert_eq!(column_of("fn run(run: u8)", "run"), 3);
        assert_eq!(column_of("  impl<T> Run for X", "Run"), 10);
        assert_eq!(column_of("func (r *T) Run() {", "Run"), 12);
        assert_eq!(column_of("x = runner + run", "run"), 13, "whole words only");
    }

    #[test]
    fn symbols_across_the_repository_best_first() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        std::fs::write(
            d.join("lib.rs"),
            "pub struct Spinner;\n\nimpl Spinner {\n    pub fn spin(&self) {}\n}\nlet spin = 1;\n",
        )
        .unwrap();
        std::fs::write(d.join("app.py"), "def unspin():\n    spin()\n").unwrap();
        // Prose declares nothing, nor do the sections of a document count here.
        std::fs::write(d.join("notes.md"), "# Spin\ntype spin here\n").unwrap();
        std::fs::write(d.join("notes.txt"), "type spin here\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        let repo = Repo::discover(d).unwrap();
        let declared = |path: &str, line, column, kind: &str, name: &str| Declared {
            at: at(path, line, column),
            kind: kind.into(),
            name: name.into(),
        };

        assert_eq!(
            repo.symbols(None, "spin", 10).unwrap(),
            vec![
                declared("lib.rs", 3, 11, "fn", "spin"),
                declared("lib.rs", 0, 11, "struct", "Spinner"),
                declared("lib.rs", 2, 5, "impl", "Spinner"),
                declared("app.py", 0, 4, "def", "unspin"),
            ],
            "exact, then starting with it, then holding it; calls and locals left out"
        );
        assert_eq!(repo.symbols(None, "spin", 2).unwrap().len(), 2, "cut");
        assert_eq!(
            repo.symbols(None, "Spin", 10).unwrap().len(),
            2,
            "an uppercase letter matches case"
        );
        assert_eq!(repo.symbols(None, "a b", 10).unwrap(), vec![], "not a name");
        let within = |typed| (repo.symbols_within(None, "spin", &Within::read(typed), 10)).unwrap();
        assert!(
            within("*.rs")
                .iter()
                .all(|d| d.at.path.extension().unwrap() == "rs")
        );
        assert!(!within("*.rs").is_empty() && within("*.none").is_empty());

        std::fs::write(d.join("app.py"), "def spin_more():\n    pass\n").unwrap();
        assert_eq!(
            repo.symbols(None, "spin", 10).unwrap()[3],
            declared("app.py", 0, 4, "def", "spin_more"),
            "work tree, after the shorter names"
        );
        assert_eq!(
            repo.symbols(Some("HEAD"), "unspin", 10).unwrap().len(),
            1,
            "the committed revision"
        );
    }

    #[test]
    fn definitions_are_declarations_not_comments_or_strings() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        for (path, text) in [
            ("A.java", "class A {\n  int run() { return 1; }\n}\n"),
            ("a.cpp", "int Box::run() { return run(); }\n"),
            (
                "a.rs",
                "// the fn run is\nlet s = \"fn run\";\nfn f() { let run = 1; }\n",
            ),
            // Not in a language parsed: as its lines read.
            ("a.pl", "# fn run\n"),
        ] {
            std::fs::write(d.join(path), text).unwrap();
        }
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        let repo = Repo::discover(d).unwrap();
        for rev in [None, Some("HEAD")] {
            assert_eq!(
                repo.definitions(rev, "run").unwrap(),
                [
                    at("A.java", 1, 6),
                    at("a.cpp", 0, 9),
                    at("a.pl", 0, 5),
                    at("a.rs", 2, 13),
                ]
            );
            let symbols = repo.symbols(rev, "run", 10).unwrap();
            let names: Vec<_> = symbols.iter().map(|s| (&*s.kind, &*s.name)).collect();
            assert_eq!(names, [("method", "run"), ("function", "Box::run")]);
        }
    }

    #[test]
    fn definitions_in_the_work_tree_and_revisions() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        std::fs::create_dir(d.join("src")).unwrap();
        std::fs::write(
            d.join("src/lib.rs"),
            "pub struct Widget;\n\nimpl Widget {\n    pub fn spin(&self) {}\n}\n",
        )
        .unwrap();
        std::fs::write(
            d.join("main.go"),
            "package main\n\nfunc (w *Widget) spin() {}\n// spin is not a definition\n",
        )
        .unwrap();
        std::fs::write(d.join("app.py"), "def spinner():\n    spin()\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        let repo = Repo::discover(d).unwrap();
        assert_eq!(repo.their_head(), None, "nothing in progress");

        assert_eq!(
            repo.definitions(None, "spin").unwrap(),
            vec![at("main.go", 2, 17), at("src/lib.rs", 3, 11)]
        );
        assert_eq!(
            repo.definitions(None, "Widget").unwrap(),
            vec![at("src/lib.rs", 0, 11), at("src/lib.rs", 2, 5)]
        );
        assert_eq!(repo.definitions(None, "nothing").unwrap(), vec![]);
        assert_eq!(repo.definitions(None, "a.b").unwrap(), vec![], "not a name");

        std::fs::write(d.join("app.py"), "def spin():\n    pass\n").unwrap();
        assert_eq!(
            repo.definitions(None, "spin").unwrap().len(),
            3,
            "work tree"
        );
        assert_eq!(
            repo.definitions(Some("HEAD"), "spin").unwrap(),
            vec![at("main.go", 2, 17), at("src/lib.rs", 3, 11)],
            "the committed revision"
        );
        assert_eq!(
            repo.read(Some("HEAD"), Path::new("app.py")).unwrap(),
            "def spinner():\n    spin()\n"
        );
        assert_eq!(
            repo.read(None, Path::new("app.py")).unwrap(),
            "def spin():\n    pass\n"
        );
        assert!(repo.read(Some("HEAD"), Path::new("missing")).is_err());
    }

    #[test]
    fn find_matches_paths_by_word_and_lines_as_typed() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        std::fs::create_dir_all(d.join("src/parse")).unwrap();
        std::fs::write(
            d.join("src/parse/lexer.rs"),
            "let Token = 1;\nlet token = 2;\n",
        )
        .unwrap();
        std::fs::write(d.join("src/token.rs"), "// a token\n").unwrap();
        std::fs::write(d.join("README.md"), "tokens are made by the lexer\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        std::fs::write(d.join("a_new_token.rs"), "x\n").unwrap();
        let repo = Repo::discover(d).unwrap();
        let paths = |found: &Found| -> Vec<String> {
            found
                .files
                .iter()
                .map(|f| f.display().to_string())
                .collect()
        };

        // Without capitals case is ignored; names rank before directories, shorter first.
        let found = repo
            .find(None, "token", Matching::default(), &Within::default(), 50)
            .unwrap();
        assert_eq!(paths(&found), ["src/token.rs", "a_new_token.rs"]);
        assert_eq!(
            found.text,
            [
                at("README.md", 0, 0),
                at("src/parse/lexer.rs", 0, 4),
                at("src/parse/lexer.rs", 1, 4),
                at("src/token.rs", 0, 5),
            ]
        );
        // Every word has to be in the path, in any order.
        assert_eq!(
            paths(
                &repo
                    .find(
                        None,
                        "lexer parse",
                        Matching::default(),
                        &Within::default(),
                        50
                    )
                    .unwrap()
            ),
            ["src/parse/lexer.rs"]
        );
        // A capital makes it exact.
        let found = repo
            .find(None, "Token", Matching::default(), &Within::default(), 50)
            .unwrap();
        assert_eq!(found.text, [at("src/parse/lexer.rs", 0, 4)]);
        assert!(found.files.is_empty());
        // One character matches paths only; limits cut each list; revisions list their own.
        assert_eq!(
            repo.find(None, "x", Matching::default(), &Within::default(), 50)
                .unwrap()
                .text,
            []
        );
        assert_eq!(
            repo.find(None, "token", Matching::default(), &Within::default(), 1)
                .unwrap()
                .text
                .len(),
            1
        );
        assert_eq!(
            paths(
                &repo
                    .find(
                        Some("HEAD"),
                        "token",
                        Matching::default(),
                        &Within::default(),
                        50
                    )
                    .unwrap()
            ),
            ["src/token.rs"]
        );
        assert_eq!(
            repo.find(None, "  ", Matching::default(), &Within::default(), 50)
                .unwrap(),
            Found::default()
        );

        // A word's characters in order but apart match too, after those as written: in the
        // name before in the path, tighter first.
        assert_eq!(
            paths(
                &repo
                    .find(None, "lxr", Matching::default(), &Within::default(), 50)
                    .unwrap()
            ),
            ["src/parse/lexer.rs"]
        );
        assert_eq!(
            paths(
                &repo
                    .find(None, "srctok", Matching::default(), &Within::default(), 50)
                    .unwrap()
            ),
            ["src/token.rs"]
        );
        assert_eq!(
            paths(
                &repo
                    .find(None, "tkn", Matching::default(), &Within::default(), 50)
                    .unwrap()
            ),
            ["src/token.rs", "a_new_token.rs"]
        );
        assert_eq!(
            paths(
                &repo
                    .find(None, "rs", Matching::default(), &Within::default(), 50)
                    .unwrap()
            ),
            ["src/token.rs", "a_new_token.rs", "src/parse/lexer.rs"]
        );
        // Far apart they only do at the starts of the path's parts.
        assert_eq!(
            paths(
                &repo
                    .find(None, "spl", Matching::default(), &Within::default(), 50)
                    .unwrap()
            ),
            ["src/parse/lexer.rs"]
        );
        assert!(
            repo.find(None, "sarlx", Matching::default(), &Within::default(), 50)
                .unwrap()
                .files
                .is_empty()
        );
    }

    #[test]
    fn letters_apart_match_near_each_other_or_at_the_starts_of_parts() {
        let of = |path: &str, word: &str| {
            let (full, name) = (path.to_lowercase(), path.rsplit('/').next().unwrap());
            path_match(&[word.to_owned()], path, &full, &name.to_lowercase())
        };
        let gui = "crates/detente-gui/src/menu_bar.rs";
        assert_eq!(of(gui, "bar"), Some((0, 0)));
        assert_eq!(of(gui, "detente-gui"), Some((1, 0)));
        assert_eq!(of(gui, "mbar"), Some((2, 8)));
        assert_eq!(of(gui, "cdgm"), Some((3, 24)), "initials");
        assert_eq!(of("src/StringConcatFactory.java", "scf"), Some((2, 13)));
        let long = "acceptance/testdata/pr/pr-create-respects-user-colon-branch.txtar";
        assert_eq!(of(long, "return"), None);
        assert_eq!(of(long, "prcrub"), Some((2, 31)));
    }

    #[test]
    fn outlines_list_declarations_nested_by_indentation() {
        let text = "\
//! fn not_this
use std::fmt;

pub(crate) struct Token<T> {
    kind: T,
}

impl<T: fmt::Debug> fmt::Display for Token<T> where T: Clone {
    pub const fn new() -> Self {
        let local = 1;
        todo!()
    }
}

const LIMIT: usize = 3;
static int helper(void);
#define MAX 10
macro_rules! twice { () => {} }
export default async function render() {}
func (r *Repo) Read() {}
class Shape(Base):
    def area(self):
        pass
impl<F: Fn() -> u8> Run for F {}
";
        let got: Vec<(usize, usize, &str, String, usize)> = outline_lines(text)
            .into_iter()
            .map(|s| (s.line, s.column, s.kind, s.name, s.depth))
            .collect();
        let s = |line, column, kind, name: &str, depth| (line, column, kind, name.into(), depth);
        assert_eq!(
            got,
            [
                s(3, 18, "struct", "Token", 0),
                s(7, 20, "impl", "fmt::Display for Token<T>", 0),
                s(8, 17, "fn", "new", 1),
                s(14, 6, "const", "LIMIT", 0),
                s(16, 8, "define", "MAX", 0),
                s(17, 13, "macro_rules!", "twice", 0),
                s(18, 30, "function", "render", 0),
                s(19, 15, "func", "Read", 0),
                s(20, 6, "class", "Shape", 0),
                s(21, 8, "def", "area", 1),
                s(23, 20, "impl", "Run for F", 0),
            ]
        );
    }

    #[test]
    fn subsequences_spread_over_the_tightest_end() {
        assert_eq!(subsequence_spread("lexer.rs", "lxr"), Some(5));
        assert_eq!(subsequence_spread("aabc", "abc"), Some(3));
        assert_eq!(subsequence_spread("abc", "acb"), None);
        assert_eq!(subsequence_spread("héllo", "hl"), Some(3));
    }

    #[test]
    fn references_are_every_whole_word_occurrence() {
        assert_eq!(columns("a(a, ab, b_a, a)", "a"), [0, 2, 14]);
        assert_eq!(columns("é a", "a"), [2], "char columns");

        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        std::fs::write(d.join("a.rs"), "fn run() {}\nfn main() { run(); run() }\n").unwrap();
        std::fs::write(d.join("b.rs"), "// runner, run\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        let repo = Repo::discover(d).unwrap();
        let found = repo.references(None, "run").unwrap();
        assert_eq!(
            found,
            vec![
                at("a.rs", 0, 3),
                at("a.rs", 1, 12),
                at("a.rs", 1, 19),
                at("b.rs", 0, 11)
            ]
        );
        std::fs::write(d.join("b.rs"), "\n").unwrap();
        assert_eq!(repo.references(Some("HEAD"), "run").unwrap(), found);
        assert_eq!(repo.references(None, "run").unwrap().len(), 3);
        assert_eq!(repo.references(None, "a b").unwrap(), vec![]);
    }

    #[test]
    fn files_not_in_git_yet_are_searched_but_ignored_ones_are_not() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        std::fs::write(d.join(".gitignore"), "*.gen.rs\n").unwrap();
        for path in ["a.rs", "kept.gen.rs"] {
            std::fs::write(d.join(path), "fn run() {}\n").unwrap();
        }
        git(d, &["add", "-f", "."]);
        git(d, &["commit", "-qm", "one"]);
        for path in ["new.rs", "left.gen.rs"] {
            std::fs::write(d.join(path), "fn run() {}\n").unwrap();
        }
        // Git refuses to look in submodules and in files it does not have at once.
        git(d, &["config", "submodule.recurse", "true"]);
        let repo = Repo::discover(d).unwrap();
        let everywhere = |rev, typed| {
            let within = Within::read(typed);
            (repo.find(rev, "run", Matching::default(), &within, 9)).unwrap()
        };
        let work_tree = ["a.rs", "kept.gen.rs", "new.rs"].map(|path| at(path, 0, 3));
        assert_eq!(repo.definitions(None, "run").unwrap(), work_tree);
        assert_eq!(repo.references(None, "run").unwrap(), work_tree);
        assert_eq!(everywhere(None, "").text, work_tree);
        assert_eq!(everywhere(None, "!*.gen.rs, !a.rs").text, work_tree[2..]);
        let symbols = repo.symbols(None, "run", 9).unwrap();
        let places: Vec<Location> = symbols.into_iter().map(|found| found.at).collect();
        assert_eq!(places, work_tree);
        // A commit has its own files.
        assert_eq!(
            repo.references(Some("HEAD"), "run").unwrap(),
            work_tree[..2]
        );
        assert_eq!(everywhere(Some("HEAD"), "").text, work_tree[..2]);
    }

    #[test]
    fn the_user_s_grep_settings_do_not_change_what_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        std::fs::write(d.join("a.rs"), "fn run() {}\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        for (key, value) in [
            ("grep.column", "true"),
            ("grep.lineNumber", "false"),
            ("color.ui", "always"),
            ("color.grep", "always"),
        ] {
            git(d, &["config", key, value]);
        }
        let repo = Repo::discover(d).unwrap();
        for rev in [None, Some("HEAD")] {
            assert_eq!(repo.definitions(rev, "run").unwrap(), [at("a.rs", 0, 3)]);
            assert_eq!(repo.references(rev, "run").unwrap(), [at("a.rs", 0, 3)]);
        }
    }

    #[test]
    fn definitions_with_mut_and_nested_generics_are_found() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        std::fs::write(
            d.join("a.rs"),
            "static mut COUNT: u8 = 0;\nfn f() { let mut total = 0; }\nimpl<T: Into<String>> Widget for T {}\n",
        )
        .unwrap();
        git(d, &["add", "."]);
        let repo = Repo::discover(d).unwrap();
        for (name, line, column) in [("COUNT", 0, 11), ("total", 1, 17), ("Widget", 2, 22)] {
            assert_eq!(
                repo.definitions(None, name).unwrap(),
                [at("a.rs", line, column)],
                "{name}"
            );
        }
    }

    #[test]
    fn their_head_names_the_merged_commit() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        std::fs::write(d.join("f"), "1\n").unwrap();
        git(d, &["add", "f"]);
        git(d, &["commit", "-qm", "base"]);
        git(d, &["checkout", "-qb", "topic"]);
        std::fs::write(d.join("f"), "3\n").unwrap();
        git(d, &["commit", "-qam", "theirs"]);
        git(d, &["checkout", "-q", "main"]);
        std::fs::write(d.join("f"), "2\n").unwrap();
        git(d, &["commit", "-qam", "ours"]);
        assert!(!try_git(d, &["merge", "-q", "topic"]), "conflicts");
        let repo = Repo::discover(d).unwrap();
        assert_eq!(repo.their_head(), Some("MERGE_HEAD"));
        assert_eq!(
            repo.read(Some("MERGE_HEAD"), Path::new("f")).unwrap(),
            "3\n"
        );
    }
}
