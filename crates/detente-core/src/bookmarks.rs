//! The user's own highlights kept between runs (WORKSP-4), a file for each repository.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::command::Lines;

/// Lines the user marked, with a note or not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    /// The commit they are in; the work tree when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
    /// From the repository's root.
    pub path: PathBuf,
    pub lines: Lines,
    /// The first of them, without the space around it, to find them again by in a file that
    /// changed; empty when it is not known.
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Bookmark {
    /// Where the lines are in `text`, what the file holds now: where they were when that still
    /// starts with the same line, else at the nearest line that is the same, else where they
    /// were.
    pub fn locate(&self, text: &str) -> Lines {
        let was = self.lines.start.saturating_sub(1);
        if self.text.is_empty() {
            return self.lines;
        }
        let nearest = (text.lines().enumerate())
            .filter(|(_, line)| line.trim() == self.text)
            .map(|(n, _)| n)
            .min_by_key(|n| n.abs_diff(was));
        match nearest {
            Some(start) => Lines {
                start: start + 1,
                end: start + 1 + self.lines.end.saturating_sub(self.lines.start),
            },
            None => self.lines,
        }
    }

    /// Whether `rev` always names the same files: the work tree, or a commit by its whole id.
    pub fn keeps(rev: Option<&str>) -> bool {
        rev.is_none_or(|rev| rev.len() >= 40 && rev.bytes().all(|b| b.is_ascii_hexdigit()))
    }
}

/// `line` as [`Bookmark::text`] holds it.
pub fn first_line(text: &str, line: usize) -> String {
    let line = text.lines().nth(line.saturating_sub(1));
    line.unwrap_or_default().trim().to_owned()
}

/// What a repository's file holds.
#[derive(Serialize, Deserialize)]
struct Kept {
    root: PathBuf,
    bookmarks: Vec<Bookmark>,
}

/// The directory they are kept in.
pub fn dir() -> Option<PathBuf> {
    crate::recent::path().map(|p| p.with_file_name("bookmarks"))
}

/// Those kept in `dir` for the repository at `root`: none when there is no file, an error when
/// it is not what [`save`] writes, so that it is not written over.
pub fn load(dir: &Path, root: &Path) -> Result<Vec<Bookmark>, String> {
    let file = crate::recent::root_file(dir, root);
    let failed = |e: String| format!("{}: {e}", file.display());
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(failed(e.to_string())),
    };
    let kept: Kept = serde_json::from_slice(&bytes).map_err(|e| failed(e.to_string()))?;
    match kept.root == root {
        true => Ok(kept.bookmarks),
        // Another root can have the same hash.
        false => Err(failed(format!("is of {}", kept.root.display()))),
    }
}

/// Writes `bookmarks` as those of the repository at `root`, removing the file with the last.
pub fn save(dir: &Path, root: &Path, bookmarks: Vec<Bookmark>) -> Result<(), String> {
    let file = crate::recent::root_file(dir, root);
    let failed = |e: std::io::Error| format!("{}: {e}", file.display());
    if bookmarks.is_empty() {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(failed(e)),
            _ => Ok(()),
        };
    }
    let root = root.to_path_buf();
    let text =
        serde_json::to_string_pretty(&Kept { root, bookmarks }).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(failed)?;
    // Written beside the file and renamed, so a reader never sees half of it.
    let partial = file.with_extension("json.partial");
    std::fs::write(&partial, text).map_err(failed)?;
    std::fs::rename(&partial, &file).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bookmark(start: usize, end: usize, text: &str) -> Bookmark {
        Bookmark {
            rev: None,
            path: "a.rs".into(),
            lines: Lines { start, end },
            text: text.into(),
            note: None,
        }
    }

    #[test]
    fn lines_are_found_again_by_the_first_of_them() {
        let lines = |start, end| Lines { start, end };
        let file = "a\n  }\nfn x() {\n  }\n";
        let at = |start, end, text: &str| bookmark(start, end, text).locate(file);
        assert_eq!(at(3, 4, "fn x() {"), lines(3, 4), "where they were");
        assert_eq!(at(9, 10, "fn x() {"), lines(3, 4), "moved up");
        assert_eq!(at(1, 1, "fn x() {"), lines(3, 3), "moved down");
        assert_eq!(at(4, 4, "}"), lines(4, 4), "not to another like it");
        assert_eq!(at(5, 5, "}"), lines(4, 4), "the nearest");
        assert_eq!(at(7, 8, "gone"), lines(7, 8));
        assert_eq!(at(7, 8, ""), lines(7, 8));
        assert_eq!(first_line(file, 2), "}");
        assert_eq!(first_line(file, 9), "");
    }

    #[test]
    fn only_a_whole_commit_id_or_the_work_tree_is_kept() {
        assert!(Bookmark::keeps(None));
        assert!(Bookmark::keeps(Some(&"0a".repeat(20))));
        assert!(!Bookmark::keeps(Some("main")) && !Bookmark::keeps(Some("0a0a0a0")));
    }

    #[test]
    fn each_repository_has_its_own_until_the_last_goes() {
        let dir = tempfile::tempdir().unwrap();
        let (dir, one, two) = (dir.path().join("b"), Path::new("/one"), Path::new("/two"));
        assert_eq!(load(&dir, one), Ok(Vec::new()));
        let mut noted = bookmark(1, 2, "x");
        noted.note = Some("why".into());
        noted.rev = Some("0a".repeat(20));
        save(&dir, one, vec![noted.clone(), bookmark(3, 3, "")]).unwrap();
        assert_eq!(load(&dir, one).unwrap(), [noted, bookmark(3, 3, "")]);
        assert_eq!(load(&dir, two), Ok(Vec::new()));
        save(&dir, one, Vec::new()).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        save(&dir, one, Vec::new()).unwrap();

        std::fs::write(crate::recent::root_file(&dir, two), "{").unwrap();
        assert!(load(&dir, two).is_err(), "not taken for none");
    }
}
