//! Opening a repository (WORKSP-14): `detente PATH` on a repository without conflicts shows its
//! current state in a workspace window, and lists its pull requests when it has a `github.com`
//! remote.

use detente_core::git::Repo;
use gpui::{App, Context, Window};

use crate::workspace::Workspace;

impl Workspace {
    /// Shows `repo`'s current state: the work tree's changes from `HEAD` when there are any,
    /// else its README (or the first file listed). Lists its pull requests when it has a
    /// `github.com` remote.
    pub fn open_repository(
        &mut self,
        repo: Repo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let changes = self.open_diff(repo.clone(), None, "HEAD".into(), None, None, window, cx);
        if changes.is_err() {
            let files = repo.files(None).map_err(|e| e.to_string())?;
            let path = readme(&files)
                .or_else(|| files.first())
                .ok_or_else(|| format!("{} has no files", repo.root().display()))?
                .clone();
            self.open(repo.clone(), None, path, None, None, window, cx)?;
        }
        if repo.github().is_ok() {
            self.toggle_list(None, window, cx)?;
        }
        Ok(())
    }
}

/// The top-level README among `files`, if any.
fn readme(files: &[std::path::PathBuf]) -> Option<&std::path::PathBuf> {
    files.iter().find(|path| {
        path.components().count() == 1
            && path
                .file_stem()
                .is_some_and(|stem| stem.eq_ignore_ascii_case("readme"))
    })
}

/// Opens a workspace window showing `repo`'s current state.
pub fn open_window(repo: Repo, cx: &mut App) -> Result<(), String> {
    let target = crate::instance::new_window(cx)?;
    let workspace = target.workspace.clone();
    target
        .handle
        .update(cx, |_, window, cx| {
            workspace.update(cx, |ws, cx| ws.open_repository(repo, window, cx))
        })
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn the_readme_is_a_top_level_file_named_so() {
        let files: Vec<PathBuf> = ["docs/README.md", "src/a.rs", "Readme.txt", "z"]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        assert_eq!(readme(&files), Some(&PathBuf::from("Readme.txt")));
        assert_eq!(readme(&files[..2]), None);
    }
}
