//! Opening a repository (WORKSP-14): `detente PATH` on a repository without conflicts shows its
//! current state in a workspace window, and lists its pull requests when it has a GitHub
//! remote.

use std::path::{Path, PathBuf};

use detente_core::git::Repo;
use gpui::{App, AppContext, Context, Task, Window};

use crate::workspace::{READING_CHANGES, View, Workspace};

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

/// What a repository opens on, read from git.
pub(crate) enum First {
    /// The work tree's changes from `HEAD`.
    Changes(Box<crate::diff::Read>),
    /// A file, with its text unless it can not be read.
    File(PathBuf, Option<String>),
}

impl First {
    /// The changes when there are any, else the README, else the first file listed.
    pub(crate) fn read(repo: &Repo) -> Result<Self, String> {
        if let Ok(changes) = crate::diff::Read::new(repo, "HEAD", None, None) {
            return Ok(First::Changes(Box::new(changes)));
        }
        let files = repo.files(None).map_err(|e| e.to_string())?;
        let path = readme(&files)
            .or_else(|| files.first())
            .ok_or_else(|| format!("{} has no files", repo.root().display()))?;
        Ok(First::File(path.clone(), repo.read(None, path).ok()))
    }
}

impl Workspace {
    /// Shows `repo`'s current state: `file` (from the root) when given, else, in a window
    /// without tabs, those kept for it, else what [`First`] reads off the UI thread, whose
    /// error is shown. Lists its pull requests when something is shown and it has a GitHub
    /// remote.
    pub fn open_repository(
        &mut self,
        repo: Repo,
        file: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(path) = file {
            self.open(repo.clone(), None, path, None, None, window, cx)?;
            return self.list_pulls_opened(&repo, window, cx);
        }
        let keeps = self.keeps_tabs(repo.root(), cx);
        if keeps && self.restore_tabs(repo.root(), window, cx) {
            self.keep_tabs_of(repo.root(), cx);
            return self.list_pulls_opened(&repo, window, cx);
        }
        let (read, here) = (repo.clone(), self.shown());
        let reading = crate::busy::read(READING_CHANGES, cx, async move { First::read(&read) });
        cx.spawn_in(window, async move |this, cx| {
            let first = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let shown = first.and_then(|first| {
                    this.keep_front(here, window, cx, |this, window, cx| {
                        this.show_first(&repo, first, window, cx)
                    })?;
                    if keeps {
                        this.keep_tabs_of(repo.root(), cx);
                    }
                    this.list_pulls_opened(&repo, window, cx)
                });
                if let Err(error) = shown {
                    log::info!("{error}");
                    this.tell(error, cx);
                }
            });
        })
        .detach();
        Ok(())
    }

    /// [`Self::open_repository`] without a file, with what it opens on read already.
    pub(crate) fn open_repository_on(
        &mut self,
        repo: &Repo,
        first: Result<First, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let keeps = self.keeps_tabs(repo.root(), cx);
        if !(keeps && self.restore_tabs(repo.root(), window, cx)) {
            self.show_first(repo, first?, window, cx)?;
        }
        if keeps {
            self.keep_tabs_of(repo.root(), cx);
        }
        self.list_pulls_opened(repo, window, cx)
    }

    /// Whether the folder at `root` the user opens here has its tabs kept: a window opened on a
    /// file, or an agent's, does not keep them, nor does a second one on the repository.
    fn keeps_tabs(&self, root: &Path, cx: &Context<Self>) -> bool {
        let own = cx.entity_id();
        self.tabs().next().is_none()
            && self.session.is_none()
            && crate::settings::settings(cx).restore_tabs
            && !(crate::instance::workspaces(cx).iter())
                .filter(|other| other.entity_id() != own)
                .any(|other| other.read(cx).keeps_tabs_of(root))
    }

    fn show_first(
        &mut self,
        repo: &Repo,
        first: First,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let repo = repo.clone();
        match first {
            First::Changes(read) => {
                let base = "HEAD".to_owned();
                self.open_diff_read(repo, None, base, None, Some(*read), None, window, cx)?;
            }
            First::File(path, text) => {
                let preview = detente_core::markdown::is_markdown(&path);
                self.open_text(repo, None, path, text, None, None, window, cx)?;
                if let Some(code) = self.active_view().and_then(View::code).filter(|_| preview) {
                    code.clone()
                        .update(cx, |code, cx| code.toggle_preview(window, cx));
                }
            }
        }
        Ok(())
    }

    /// Lists the pull requests of `repo`, which was just opened, when it has a GitHub remote.
    fn list_pulls_opened(
        &mut self,
        repo: &Repo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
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
        let finding = finding(path.to_path_buf(), cx);
        cx.spawn_in(window, async move |this, cx| {
            let start = finding.await;
            let _ = this.update_in(cx, |this, window, cx| this.open_start(start, window, cx));
        })
        .detach();
    }

    /// Opens what [`finding`] found.
    pub(crate) fn open_start(
        &mut self,
        start: crate::Start,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let failed = match start {
            crate::Start::Workspace(repo, file) => {
                self.open_repository(repo, file, window, cx).err()
            }
            crate::Start::Welcome(why) => why,
            crate::Start::Link { link, .. } => return self.follow_link(&link, window, cx),
            crate::Start::Conflicts(session, repo) => {
                record_recent(repo.root(), cx);
                if self.conflicts_elsewhere(repo.root(), cx) {
                    return;
                }
                self.open_conflicts(session, Some(repo), window, cx).err()
            }
        };
        self.notice = failed;
        cx.notify();
    }
}

/// What `path` is, found off the UI thread.
pub(crate) fn finding(path: PathBuf, cx: &App) -> Task<crate::Start> {
    let name = path.file_name().unwrap_or(path.as_os_str());
    let label = format!("Opening {}...", name.to_string_lossy());
    crate::busy::spawn(label, cx, async move { crate::Start::for_path(&path) })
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

/// Shows the work tree in `folder`: brings the window that shows it forward, else opens one.
pub(crate) fn show_folder(folder: PathBuf, cx: &mut App) -> Task<Result<(), String>> {
    let shows = |window: &&crate::instance::WorkspaceWindow| {
        let shown = window.workspace.read(cx).shown_repo(cx);
        shown.is_some_and(|repo| repo.root() == folder)
    };
    let windows = &cx.global::<crate::instance::Instance>().windows;
    match windows.iter().find(shows).map(|window| window.handle) {
        Some(handle) => {
            let shown = handle.update(cx, |_, window, cx| {
                window.activate_window();
                cx.activate(true);
            });
            Task::ready(shown.map_err(|e| e.to_string()))
        }
        None => open_window(Repo::at(folder), None, cx),
    }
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
