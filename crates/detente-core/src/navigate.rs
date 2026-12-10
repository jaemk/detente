//! Name-based code navigation over any revision (ARCH-4, NAVIGA-1, NAVIGA-8): definitions found
//! by `git grep` for declaration keywords, so no checkout or language server is needed.

use std::ops::Range;
use std::path::PathBuf;

use crate::git::{Error, Repo};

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
    /// or `MERGE_HEAD`), or in the tracked files of the work tree when `None`.
    pub fn definitions(&self, rev: Option<&str>, name: &str) -> Result<Vec<Location>, Error> {
        if name.is_empty() || !name.chars().all(is_word) {
            return Ok(Vec::new());
        }
        let pattern = pattern(name);
        self.search(rev, &["-E", "-e", &pattern], |text| {
            vec![column_of(text, name)]
        })
    }

    /// Every whole-word occurrence of the identifier `name` in revision `rev`, or in the
    /// tracked files of the work tree when `None` (NAVIGA-2).
    pub fn references(&self, rev: Option<&str>, name: &str) -> Result<Vec<Location>, Error> {
        if name.is_empty() || !name.chars().all(is_word) {
            return Ok(Vec::new());
        }
        self.search(rev, &["-w", "-F", "-e", name], |text| columns(text, name))
    }

    /// Runs `git grep` with `pattern_args` in `rev`, giving a location per column `columns`
    /// finds in each matching line.
    fn search(
        &self,
        rev: Option<&str>,
        pattern_args: &[&str],
        columns: impl Fn(&str) -> Vec<usize>,
    ) -> Result<Vec<Location>, Error> {
        // The output is parsed, so the user's `color.grep` and `grep.column` must not shape it.
        let mut args = vec!["grep", "-n", "-I", "-z", "--no-color", "--no-column"];
        args.extend(pattern_args);
        args.extend(rev);
        args.push("--");
        let out = self.grep(&args)?;
        let prefix = rev.map(|r| format!("{r}:"));
        let mut found = Vec::new();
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
            found.extend(columns(text).into_iter().map(|column| Location {
                path: path.into(),
                line,
                column,
            }));
        }
        found.sort();
        Ok(found)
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
        let shown = path.to_string_lossy();
        let bytes = match rev {
            Some(rev) => self.git(&["show", &format!("{rev}:{shown}")])?,
            None => std::fs::read(self.root().join(path)).map_err(|e| Error {
                command: format!("read {shown}"),
                message: e.to_string(),
            })?,
        };
        String::from_utf8(bytes).map_err(|_| Error {
            command: format!("read {shown}"),
            message: "not UTF-8 text".into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        assert!(try_git(dir, args), "git {args:?}");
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
