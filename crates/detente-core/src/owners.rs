//! Who owns a file (REVIEW-3), as the repository's `CODEOWNERS` says: GitHub asks them for a review
//! of a pull request that changes it.

use std::path::{Path, PathBuf};

use regex::Regex;

use crate::git::Repo;

/// Where GitHub looks for the file, in its order. It takes the first that is there.
const FILES: [&str; 3] = [".github/CODEOWNERS", "CODEOWNERS", "docs/CODEOWNERS"];

/// The rules of a `CODEOWNERS` file.
#[derive(Debug, Clone, Default)]
pub struct Owners(Vec<(Regex, Vec<String>)>);

impl Owners {
    /// Those of `repo` at `rev`: none without the file.
    pub fn at(repo: &Repo, rev: &str) -> Owners {
        let read = repo.read_all(Some(rev), &FILES.map(PathBuf::from));
        let text = read
            .ok()
            .and_then(|texts| texts.into_iter().flatten().next());
        text.map(|text| Owners::parse(&text)).unwrap_or_default()
    }

    /// Reads the rules of `text`. GitHub skips a line it does not take, and so does this.
    pub fn parse(text: &str) -> Owners {
        let rule = |line: &str| {
            let (pattern, owners) = split(line);
            let owners = owners.split_whitespace();
            let owners = owners.take_while(|owner| !owner.starts_with('#'));
            Some((matching(&pattern)?, owners.map(str::to_owned).collect()))
        };
        Owners(text.lines().filter_map(rule).collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The owners of the file at `path`: those of the last rule that matches it, which may name
    /// none. Each is `@user`, `@org/team`, or an email address.
    pub fn of(&self, path: &Path) -> &[String] {
        let path = path.to_string_lossy();
        let last = self.0.iter().rfind(|(pattern, _)| pattern.is_match(&path));
        last.map_or(&[], |(_, owners)| owners)
    }
}

/// The pattern of `line`, to the first space that has no backslash before it, and the rest.
fn split(line: &str) -> (String, &str) {
    let line = line.trim_start();
    let mut pattern = String::new();
    let mut chars = line.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' => pattern.extend(chars.next().map(|(_, c)| c)),
            c if c.is_whitespace() => return (pattern, &line[at..]),
            c => pattern.push(c),
        }
    }
    (pattern, "")
}

/// What `pattern` matches, paths from the repository's root: written as in `.gitignore`, without
/// `!` and `[ ]`. `None` for a comment, an empty line, and one that GitHub does not take.
fn matching(pattern: &str) -> Option<Regex> {
    if pattern.is_empty() || pattern.starts_with(['#', '!']) || pattern.contains(['[', ']']) {
        return None;
    }
    let folder = pattern.ends_with('/');
    let name = pattern.trim_end_matches('/');
    // With a slash before its end it is from the root, else in any folder.
    let mut matches = match name.contains('/') {
        true => String::from("^"),
        false => String::from("^(?:.*/)?"),
    };
    let mut rest = name.strip_prefix('/').unwrap_or(name);
    while let Some(c) = rest.chars().next() {
        let (taken, part) = match c {
            '*' if rest.starts_with("**/") => (3, "(?:.*/)?".to_owned()),
            '*' if rest.starts_with("**") => (2, ".*".to_owned()),
            '*' => (1, "[^/]*".to_owned()),
            '?' => (1, "[^/]".to_owned()),
            c => (c.len_utf8(), regex::escape(c.encode_utf8(&mut [0; 4]))),
        };
        matches.push_str(&part);
        rest = &rest[taken..];
    }
    matches.push_str(match folder {
        true => "/.*$",
        // `docs/*` is of the files right in it.
        false if name.ends_with("/*") => "$",
        // A folder's name is of all that is in it.
        false => "(?:/.*)?$",
    });
    Regex::new(&matches).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Who owns `path` as `text` says.
    fn of(text: &str, path: &str) -> String {
        Owners::parse(text).of(Path::new(path)).join(" ")
    }

    #[test]
    fn the_last_rule_that_matches_a_file_names_its_owners() {
        // From GitHub's own example.
        let text = "\
# a comment
*       @global-owner1 @global-owner2 # said after them

*.js    @js-owner #inline
*.go docs@example.com
/build/logs/ @doctocat
docs/* docs@example.com
apps/ @octocat
/docs/ @doctocat
/scripts/ @doctocat @octocat
**/logs @octo-org/octocats
/apps/github
!no.txt @nobody
[ab].txt @nobody
";
        for (path, owners) in [
            ("a.rs", "@global-owner1 @global-owner2"),
            ("src/deep/a.rs", "@global-owner1 @global-owner2"),
            ("src/a.js", "@js-owner"),
            ("a.go", "docs@example.com"),
            ("docs/a.md", "@doctocat"),
            ("docs/in/a.js", "@doctocat"),
            ("in/apps/a.rs", "@octocat"),
            ("apps/a.js", "@octocat"),
            ("scripts/a", "@doctocat @octocat"),
            ("build/logs/a.txt", "@octo-org/octocats"),
            ("deeply/nested/logs/a.txt", "@octo-org/octocats"),
            // Left without an owner.
            ("apps/github/a.rs", ""),
            ("no.txt", "@global-owner1 @global-owner2"),
            ("a.txt", "@global-owner1 @global-owner2"),
        ] {
            assert_eq!(of(text, path), owners, "{path}");
        }
        assert!(Owners::parse("# nothing\n\n").is_empty());
    }

    #[test]
    fn a_pattern_is_read_as_gitignore_s() {
        for (pattern, path, matches) in [
            // Right in the folder, not further down.
            ("docs/*", "docs/a.md", true),
            ("docs/*", "docs/in/a.md", false),
            ("docs/*", "in/docs/a.md", false),
            ("docs/**", "docs/in/a.md", true),
            ("a/**/b.rs", "a/b.rs", true),
            ("a/**/b.rs", "a/x/y/b.rs", true),
            ("src/lib.rs", "in/src/lib.rs", false),
            ("lib.rs", "src/lib.rs", true),
            ("lib.rs", "src/lib.rss", false),
            ("li?.rs", "lib.rs", true),
            ("a.b", "axb", false),
            ("logs/", "logs", false),
            ("/logs", "in/logs/a", false),
            (r"with\ space/", "with space/a", true),
            ("Lib.rs", "lib.rs", false),
        ] {
            let owned = of(&format!("{pattern} @o"), path) == "@o";
            assert_eq!(owned, matches, "{pattern} for {path}");
        }
    }

    #[test]
    fn the_first_file_github_looks_at_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let git = std::process::Command::new("git")
                .args(["-c", "user.name=a", "-c", "user.email=a@b", "-c"])
                .arg("commit.gpgsign=false")
                .args(args)
                .current_dir(dir.path())
                .output()
                .unwrap();
            assert!(git.status.success(), "{git:?}");
        };
        git(&["init", "-q"]);
        std::fs::write(dir.path().join("a"), "a\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "a"]);
        let repo = Repo::discover(dir.path()).unwrap();
        assert!(Owners::at(&repo, "HEAD").is_empty());

        for (folder, owner) in [("docs", "@docs"), (".github", "@hub")] {
            let folder = dir.path().join(folder);
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join("CODEOWNERS"), format!("* {owner}\n")).unwrap();
            git(&["add", "."]);
            git(&["commit", "-qm", owner]);
            assert_eq!(Owners::at(&repo, "HEAD").of(Path::new("a")), [owner]);
        }
        assert!(Owners::at(&repo, "HEAD~2").is_empty());
        assert!(Owners::at(&repo, "no-such").is_empty());
    }
}
