//! Opening a repository (WORKSP-14): `detente PATH` on a repository without conflicts shows its
//! current state in a workspace window, and lists its pull requests when it has a `github.com`
//! remote.

use std::path::{Path, PathBuf};

use detente_core::git::Repo;
use gpui::{App, Context, Task, Window};

use crate::workspace::Workspace;

impl Workspace {
    /// Shows `repo`'s current state: `file` (from the root) when given, else the work tree's
    /// changes from `HEAD` when there are any, else its README (or the first file listed).
    /// Lists its pull requests when something is shown and it has a `github.com` remote.
    pub fn open_repository(
        &mut self,
        repo: Repo,
        file: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match file {
            Some(path) => {
                self.open(repo.clone(), None, path, None, None, window, cx)?;
            }
            None => {
                let diff =
                    self.open_diff(repo.clone(), None, "HEAD".into(), None, None, window, cx);
                if diff.is_err() {
                    let files = repo.files(None).map_err(|e| e.to_string())?;
                    let path = readme(&files)
                        .or_else(|| files.first())
                        .ok_or_else(|| format!("{} has no files", repo.root().display()))?
                        .clone();
                    self.open(repo.clone(), None, path, None, None, window, cx)?;
                }
            }
        }
        if repo.github().is_ok() {
            self.toggle_list(None, window, cx)?;
        }
        Ok(())
    }
}

impl Workspace {
    /// Asks for a file, or a folder when `folder`, in the system's dialog, then opens it here
    /// ([`Workspace::open_path`]).
    pub fn choose_and_open(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let path = match chosen.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |ws, cx| {
                        ws.notice = Some(format!("could not show the open dialog: {error:#}"));
                        cx.notify();
                    });
                    None
                }
            };
            if let Some(path) = path {
                let _ = this.update_in(cx, |ws, window, cx| ws.open_path(&path, window, cx));
            }
        })
        .detach();
    }

    /// Opens `path` (a file, or a folder in a repository) as `detente PATH` does: in this window,
    /// or in a conflict window when its repository has conflicts. What stops it is shown here.
    pub fn open_path(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let failed = match crate::Start::for_path(path) {
            crate::Start::Workspace(repo, file) => {
                self.open_repository(repo, file, window, cx).err()
            }
            crate::Start::Message(message) => Some(message),
            conflicts @ crate::Start::Conflicts(..) => {
                let opening = conflicts.open(cx);
                cx.spawn(async move |_, _| {
                    if let Err(error) = opening.await {
                        log::error!("could not open a window: {error:#}");
                    }
                })
                .detach();
                None
            }
        };
        self.notice = failed;
        cx.notify();
    }
}

/// `file`'s path from `repo`'s root, when it is inside it.
pub fn within(repo: &Repo, file: &Path) -> Option<PathBuf> {
    let file = std::fs::canonicalize(file).ok()?;
    let root = std::fs::canonicalize(repo.root()).ok()?;
    file.strip_prefix(root).ok().map(Path::to_path_buf)
}

/// The top-level README among `files`, if any.
fn readme(files: &[PathBuf]) -> Option<&PathBuf> {
    files.iter().find(|path| {
        path.components().count() == 1
            && path
                .file_stem()
                .is_some_and(|stem| stem.eq_ignore_ascii_case("readme"))
    })
}

/// Opens a workspace window showing `repo`'s current state, or `file` of it. When nothing can
/// be shown (e.g. a repository without files) the window stays open and says why.
pub fn open_window(repo: Repo, file: Option<PathBuf>, cx: &mut App) -> Task<Result<(), String>> {
    cx.spawn(async move |cx| {
        let target = crate::instance::new_window(cx).await?;
        let workspace = target.workspace.clone();
        cx.update(|cx| {
            target.handle.update(cx, |_, window, cx| {
                workspace.update(cx, |ws, cx| {
                    if let Err(error) = ws.open_repository(repo, file, window, cx) {
                        log::info!("{error}");
                        ws.notice = Some(error);
                        cx.notify();
                    }
                })
            })
        })
        .map_err(|e| e.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
