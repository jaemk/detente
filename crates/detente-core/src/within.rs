//! The part of a repository a search looks in (NAVIGA-5): folders, files, and patterns of them.

use std::cmp::Reverse;
use std::path::{Path, PathBuf};

/// Which files a search looks in: all of them, unless it was given patterns. And in which order:
/// by path, unless it was given a file they are near ([`Within::near`]).
///
/// Patterns are read as a `.gitignore` has them. One with a `/` in it is from the repository's
/// root, another one names a file or folder anywhere; a folder stands for what is in it. `*` and
/// `?` match within a name, `**` across folders, and case is ignored. One starting with `!`
/// leaves files out.
#[derive(Debug, Clone, Default)]
pub struct Within {
    only: Vec<Pattern>,
    not: Vec<Pattern>,
    near: Option<PathBuf>,
}

#[derive(Debug, Clone)]
struct Pattern {
    /// As git takes it, after its magic.
    spec: String,
    regex: regex::Regex,
}

impl Pattern {
    /// Reads `typed`, `None` when it names everything.
    fn read(typed: &str) -> Option<Pattern> {
        let typed = typed.strip_prefix("./").unwrap_or(typed);
        let named = typed.trim_end_matches('/');
        let rooted = named.contains('/');
        let mut parts: Vec<&str> = named.split('/').filter(|part| !part.is_empty()).collect();
        if matches!(parts[..], [] | ["."] | ["**"]) {
            return None;
        }
        if !rooted {
            parts.insert(0, "**");
        }
        let last = parts.len() - 1;
        let (mut spec, mut regex) = (String::new(), String::from("(?is)^"));
        for (n, part) in parts.into_iter().enumerate() {
            let slash = if n < last { "/" } else { "" };
            if part == "**" {
                spec.push_str(part);
                spec.push_str(slash);
                regex.push_str(if n < last { "(?:.*/)?" } else { ".*" });
                continue;
            }
            let mut before = None;
            for c in part.chars() {
                match c {
                    // Git reads two of them within a name as one.
                    '*' if before == Some('*') => continue,
                    '*' => {
                        spec.push('*');
                        regex.push_str("[^/]*");
                    }
                    '?' => {
                        spec.push('?');
                        regex.push_str("[^/]");
                    }
                    _ => {
                        if matches!(c, '[' | ']' | '\\') {
                            spec.push('\\');
                        }
                        spec.push(c);
                        regex.push_str(&regex::escape(c.encode_utf8(&mut [0; 4])));
                    }
                }
                before = Some(c);
            }
            spec.push_str(slash);
            regex.push_str(slash);
        }
        regex.push_str("(?:/.*)?$");
        let regex = regex::Regex::new(&regex).ok()?;
        Some(Pattern { spec, regex })
    }
}

impl Within {
    /// Reads patterns with commas between them, e.g. `src, *.rs, !*.snap`.
    pub fn read(typed: &str) -> Within {
        let mut within = Within::default();
        for typed in typed.split(',').map(str::trim) {
            match typed.strip_prefix('!') {
                Some(not) => within.not.extend(Pattern::read(not.trim())),
                None => within.only.extend(Pattern::read(typed)),
            }
        }
        within
    }

    /// The same files, those nearest to file `path` (from the repository's root) first: itself,
    /// then the rest of its folder, then of the folder that is in, and so on.
    pub fn near(self, path: &Path) -> Within {
        let near = Some(path.to_owned());
        Within { near, ..self }
    }

    /// Puts what was found in the files' order, given in that of the paths. Of files as near as
    /// each other those a dot hides come last.
    pub(crate) fn order<T>(&self, found: &mut [T], path: impl Fn(&T) -> &Path) {
        let Some(near) = &self.near else {
            return;
        };
        found.sort_by_cached_key(|found| {
            let path = path(found);
            let together = (path.components().zip(near.components()))
                .take_while(|(a, b)| a == b)
                .count();
            let hidden = (path.components().skip(together))
                .any(|part| part.as_os_str().as_encoded_bytes().starts_with(b"."));
            (Reverse(together), hidden)
        });
    }

    /// The pattern naming `path` (from the repository's root) alone.
    pub fn naming(path: &Path) -> String {
        let shown = path.to_string_lossy();
        match shown.contains('/') {
            true => shown.into_owned(),
            false => format!("/{shown}"),
        }
    }

    /// Whether it is all of the files.
    pub fn is_everything(&self) -> bool {
        self.only.is_empty() && self.not.is_empty()
    }

    /// Whether `path` (from the repository's root) is one of the files.
    pub fn holds(&self, path: &str) -> bool {
        let matches = |patterns: &[Pattern]| patterns.iter().any(|p| p.regex.is_match(path));
        (self.only.is_empty() || matches(&self.only)) && !matches(&self.not)
    }

    /// The files as git takes them after `--`.
    pub(crate) fn pathspecs(&self) -> Vec<String> {
        let specs = |patterns: &[Pattern], magic: &str| -> Vec<String> {
            // A pattern with `*` or `**` does not stand for what is in a folder, to git.
            (patterns.iter())
                .flat_map(|p| ["", "/**"].map(|rest| (&p.spec, rest)))
                .map(|(spec, rest)| format!(":(top,glob,icase{magic}){spec}{rest}"))
                .collect()
        };
        [specs(&self.only, ""), specs(&self.not, ",exclude")].concat()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Repo;
    use std::process::Command;

    const FILES: [&str; 9] = [
        "README.md",
        "app/[slug]/page.rs",
        "app/s/page.rs",
        "crates/core/src/lib.rs",
        "crates/core/tests/lib.rs",
        "crates/gui/src/a.snap",
        "docs/src/Views.md",
        "src/main.rs",
        "srcs.txt",
    ];

    #[test]
    fn names_and_patterns_choose_the_files_git_does() {
        let dir = tempfile::tempdir().unwrap();
        for path in FILES {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "held\n").unwrap();
        }
        for args in [&["init", "-q"][..], &["add", "."]] {
            let git = Command::new("git")
                .args(args)
                .current_dir(dir.path())
                .status();
            assert!(git.unwrap().success());
        }
        let repo = Repo::discover(dir.path()).unwrap();
        let all: Vec<usize> = (0..FILES.len()).collect();
        let cases: [(&str, &[usize]); 19] = [
            ("", &all),
            (" , / ", &all),
            ("./", &all),
            ("src", &[3, 5, 6, 7]),
            ("SRC/", &[3, 5, 6, 7]),
            ("/src", &[7]),
            ("./src/main.rs", &[7]),
            ("core/src", &[]),
            ("crates/core", &[3, 4]),
            ("crates/*/src", &[3, 5]),
            ("*.rs", &[1, 2, 3, 4, 7]),
            ("/*.md", &[0]),
            ("crates/**/lib.rs", &[3, 4]),
            ("docs/**", &[6]),
            ("**.md", &[0, 6]),
            ("ma?n.rs, docs", &[6, 7]),
            ("src, !*.snap, !/src", &[3, 6]),
            ("!*.rs", &[0, 5, 6, 8]),
            ("app/[slug]", &[1]),
        ];
        for (typed, expected) in cases {
            let within = Within::read(typed);
            let expected: Vec<&str> = expected.iter().map(|n| FILES[*n]).collect();
            let held: Vec<&str> = (FILES.into_iter().filter(|f| within.holds(f))).collect();
            assert_eq!(held, expected, "{typed:?}");
            let found = (repo
                .find(None, "held", Default::default(), &within, 99)
                .unwrap())
            .text;
            let found: Vec<_> = (found.iter()).map(|at| at.path.to_str().unwrap()).collect();
            assert_eq!(found, expected, "{typed:?}, as git has it");
            assert_eq!(within.is_everything(), expected.len() == FILES.len());
        }
    }

    #[test]
    fn the_nearest_files_come_first() {
        let paths = [
            ".github/a",
            "app/a",
            "app/src/.a",
            "app/src/a",
            "app/src/b",
            "app/src/c/a",
            "app/src/d",
            "app/tests/a",
            "b",
        ];
        let ordered = |near: Option<&str>| {
            let mut found = paths.map(PathBuf::from);
            let within = Within::default();
            let within = match near {
                Some(near) => within.near(Path::new(near)),
                None => within,
            };
            within.order(&mut found, |path| path);
            found.map(|path| path.to_string_lossy().into_owned())
        };
        assert_eq!(ordered(None), paths);
        let near = [
            "app/src/b",
            "app/src/a",
            "app/src/c/a",
            "app/src/d",
            "app/src/.a",
            "app/a",
            "app/tests/a",
            "b",
            ".github/a",
        ];
        assert_eq!(ordered(Some("app/src/b")), near);
        assert_eq!(ordered(Some(".github/b"))[0], ".github/a");
        let hidden = [".github/a", "app/src/.a"];
        assert_eq!(ordered(Some(""))[7..], hidden, "near no file");
    }

    #[test]
    fn a_path_of_the_tree_is_named_alone() {
        for (path, pattern) in [("src", "/src"), ("app/[slug]", "app/[slug]")] {
            assert_eq!(Within::naming(Path::new(path)), pattern);
            let within = Within::read(pattern);
            assert!(within.holds(&format!("{path}/x")));
            assert!(!within.holds(&format!("other/{path}/x")));
        }
    }
}
