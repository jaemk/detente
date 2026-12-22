//! The file tree: a repository's files as the rows of a collapsible tree.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// A row of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The path from the repository root.
    pub path: PathBuf,
    /// The last component of `path`.
    pub name: String,
    /// How many directories `path` is inside.
    pub depth: usize,
    pub dir: bool,
    /// Whether a directory is expanded. Always false for a file.
    pub open: bool,
}

#[derive(Default)]
struct Dir {
    dirs: BTreeMap<String, Dir>,
    files: Vec<String>,
}

/// The rows to show for `files` and the directories `dirs`, which may hold none of them (paths
/// from the repository root): directories before files, each sorted by name, with the contents
/// of only the directories in `expanded`.
pub fn rows(files: &[PathBuf], dirs: &[PathBuf], expanded: &HashSet<PathBuf>) -> Vec<Row> {
    let mut root = Dir::default();
    for path in dirs {
        let mut dir = &mut root;
        for part in path.components() {
            let name = part.as_os_str().to_string_lossy().into_owned();
            dir = dir.dirs.entry(name).or_default();
        }
    }
    for file in files {
        let parts: Vec<String> = file
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        let Some((name, parents)) = parts.split_last() else {
            continue;
        };
        let mut dir = &mut root;
        for part in parents {
            dir = dir.dirs.entry(part.clone()).or_default();
        }
        dir.files.push(name.clone());
    }
    let mut out = Vec::new();
    walk(&root, Path::new(""), 0, expanded, &mut out);
    out
}

fn walk(dir: &Dir, at: &Path, depth: usize, expanded: &HashSet<PathBuf>, out: &mut Vec<Row>) {
    for (name, child) in &dir.dirs {
        let path = at.join(name);
        let open = expanded.contains(&path);
        out.push(Row {
            path: path.clone(),
            name: name.clone(),
            depth,
            dir: true,
            open,
        });
        if open {
            walk(child, &path, depth + 1, expanded, out);
        }
    }
    let mut files: Vec<&String> = dir.files.iter().collect();
    files.sort();
    for name in files {
        out.push(Row {
            path: at.join(name),
            name: name.clone(),
            depth,
            dir: false,
            open: false,
        });
    }
}

/// The directories `path` is inside, outermost first: what to expand to show it.
pub fn parents(path: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = path
        .ancestors()
        .skip(1)
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .collect();
    out.reverse();
    out
}

/// Every directory holding one of `files`.
pub fn directories(files: &[PathBuf]) -> HashSet<PathBuf> {
    files.iter().flat_map(|f| parents(f)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(rows: &[Row]) -> Vec<(String, usize, bool, bool)> {
        rows.iter()
            .map(|r| (r.path.display().to_string(), r.depth, r.dir, r.open))
            .collect()
    }

    fn files(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn directories_come_first_and_only_expanded_ones_show_their_contents() {
        let all = files(&["z.md", "src/lib.rs", "src/ui/a.rs", "a.md", "docs/x.md"]);
        let none = HashSet::new();
        assert_eq!(
            paths(&rows(&all, &[], &none)),
            [
                ("docs".to_string(), 0, true, false),
                ("src".to_string(), 0, true, false),
                ("a.md".to_string(), 0, false, false),
                ("z.md".to_string(), 0, false, false),
            ]
        );

        let open: HashSet<PathBuf> = ["src", "src/ui"].iter().map(PathBuf::from).collect();
        assert_eq!(
            paths(&rows(&all, &[], &open)),
            [
                ("docs".to_string(), 0, true, false),
                ("src".to_string(), 0, true, true),
                ("src/ui".to_string(), 1, true, true),
                ("src/ui/a.rs".to_string(), 2, false, false),
                ("src/lib.rs".to_string(), 1, false, false),
                ("a.md".to_string(), 0, false, false),
                ("z.md".to_string(), 0, false, false),
            ]
        );

        // An empty directory shows, and one with files once.
        let shown = rows(&files(&["src/lib.rs"]), &files(&["src", "a/b"]), &none);
        let expected = [
            ("a".to_string(), 0, true, false),
            ("src".to_string(), 0, true, false),
        ];
        assert_eq!(paths(&shown), expected);
    }

    #[test]
    fn a_path_is_inside_its_directories() {
        assert_eq!(
            parents(Path::new("a/b/c.rs")),
            [PathBuf::from("a"), PathBuf::from("a/b")]
        );
        assert!(parents(Path::new("c.rs")).is_empty());
        let all = directories(&files(&["a/b/c.rs", "a/d.rs", "e.rs"]));
        assert_eq!(all.len(), 2);
        assert!(all.contains(Path::new("a")) && all.contains(Path::new("a/b")));
    }
}
