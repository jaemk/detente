//! Opening a repository (WORKSP-14): `detente PATH` on a repository without conflicts shows its
//! current state in a workspace window, and lists its pull requests when it has a GitHub
//! remote.

use std::path::{Path, PathBuf};

use detente_core::git::Repo;
use gpui::{App, AppContext, Context, Task, Window};

use crate::workspace::{View, Workspace};

/// The repositories shown lately, most recent first, for the welcome page, and the file they are
/// kept in. Only the app loads and keeps them (`init_recent`); in tests there are none unless a
/// test sets them.
#[derive(Default, Clone)]
pub struct RecentFolders {
    pub file: Option<PathBuf>,
    pub folders: Vec<PathBuf>,
}

impl gpui::Global for RecentFolders {}

/// How many recent folders the welcome page lists.
pub const RECENT_SHOWN: usize = 5;

/// Loads the recent folders from their file (`detente_core::recent::folders_path`).
pub fn init_recent(cx: &mut App) {
    let file = detente_core::recent::folders_path();
    let folders = (file.as_deref())
        .map(detente_core::recent::load_folders)
        .unwrap_or_default();
    cx.set_global(RecentFolders { file, folders });
    cx.set_menus(crate::menus(cx));
}

/// Puts `root` first among the recent folders, writing their file off the UI thread.
pub fn record_recent(root: &Path, cx: &mut App) {
    if record_recent_folder(root, cx) {
        // The system menu bar's Open Recent (macOS).
        cx.set_menus(crate::menus(cx));
    }
}

/// `path` with the home directory as `~`.
pub fn home_relative(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match home.as_deref().and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// Puts `root` first, unless it is: whether the list changed.
fn record_recent_folder(root: &Path, cx: &mut App) -> bool {
    let Some(recent) = cx.try_global::<RecentFolders>() else {
        return false;
    };
    if recent.folders.first().map(PathBuf::as_path) == Some(root) {
        return false;
    }
    let file = recent.file.clone();
    let recent = cx.global_mut::<RecentFolders>();
    recent.folders.retain(|f| f != root);
    recent.folders.insert(0, root.to_path_buf());
    recent.folders.truncate(detente_core::recent::FOLDERS_KEPT);
    let Some(file) = file else {
        return true;
    };
    // The writes run on other threads, so one can finish after a later one: it then records
    // the latest folder again, to keep it first.
    static LATEST: std::sync::Mutex<(u64, Option<PathBuf>)> = std::sync::Mutex::new((0, None));
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let order = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = root.to_path_buf();
    cx.background_spawn(async move {
        let mut latest = LATEST.lock().unwrap_or_else(|e| e.into_inner());
        let mut result = detente_core::recent::record_folder(&file, &root);
        match &latest.1 {
            Some(newer) if latest.0 > order => {
                result = result.and(detente_core::recent::record_folder(&file, newer));
            }
            _ => *latest = (order, Some(root)),
        }
        if let Err(error) = result {
            log::warn!("{error}");
        }
    })
    .detach();
    true
}

impl Workspace {
    /// Shows `repo`'s current state: `file` (from the root) when given, else, in a window
    /// without tabs, those kept for it, else the work tree's changes from `HEAD` when there are
    /// any, else its README (or the first file listed). Lists its pull requests when something
    /// is shown and it has a GitHub remote.
    pub fn open_repository(
        &mut self,
        repo: Repo,
        file: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        // A window opened on a folder by the user keeps its tabs for it; one opened on a file,
        // or an agent's, does not.
        let keeps = file.is_none()
            && self.tabs().next().is_none()
            && self.session.is_none()
            && crate::settings::settings(cx).restore_tabs;
        match file {
            Some(path) => {
                self.open(repo.clone(), None, path, None, None, window, cx)?;
            }
            None if keeps && self.restore_tabs(repo.root(), window, cx) => {}
            None => {
                let diff =
                    self.open_diff(repo.clone(), None, "HEAD".into(), None, None, window, cx);
                if diff.is_err() {
                    let files = repo.files(None).map_err(|e| e.to_string())?;
                    let path = readme(&files)
                        .or_else(|| files.first())
                        .ok_or_else(|| format!("{} has no files", repo.root().display()))?
                        .clone();
                    let preview = detente_core::markdown::is_markdown(&path);
                    self.open(repo.clone(), None, path, None, None, window, cx)?;
                    if let Some(code) = self.active_view().and_then(View::code).filter(|_| preview)
                    {
                        code.clone().update(cx, |code, cx| code.toggle_preview(cx));
                    }
                }
            }
        }
        if keeps {
            self.keep_tabs_of(repo.root(), cx);
        }
        if repo.github().is_ok() {
            // An open list lists the new repository's pull requests; toggling would close it.
            match self.pull_list.is_some() {
                true => self.refresh_list(window, cx)?,
                false => self.toggle_list(None, window, cx)?,
            }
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
    /// its conflicts in a tab when its repository has them. What stops it is shown here.
    pub fn open_path(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let failed = match crate::Start::for_path(path) {
            crate::Start::Workspace(repo, file) => {
                self.open_repository(repo, file, window, cx).err()
            }
            crate::Start::Welcome(why) => why,
            crate::Start::Link { link, .. } => return self.follow_link(&link, window, cx),
            crate::Start::Conflicts(session, repo) => {
                record_recent(repo.root(), cx);
                self.open_conflicts(session, Some(repo), window, cx).err()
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
