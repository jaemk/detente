//! The pull requests viewed lately (REVIEW-1), kept in `$XDG_STATE_HOME/detente/recent.json`,
//! or `~/.local/state/detente/recent.json` without it, or the file `DETENTE_RECENT` names.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::command::Direction;
use crate::github::{PullRequest, PullSummary, Repository};

/// The variable naming the file instead.
pub const RECENT_ENV: &str = "DETENTE_RECENT";
/// How many pull requests are kept.
const KEPT: usize = 50;

/// A pull request that was opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Viewed {
    /// `OWNER/NAME`.
    pub repository: String,
    #[serde(flatten)]
    pub pull: PullSummary,
    /// When it was, in seconds since 1970; 0 when the file does not say.
    #[serde(default)]
    pub viewed_at: u64,
}

/// Where the file is, when a directory for it is known.
pub fn path() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    if let Some(path) = var(RECENT_ENV) {
        return Some(PathBuf::from(path));
    }
    let dir = var("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| var("HOME").map(|home| PathBuf::from(home).join(".local").join("state")))?;
    Some(dir.join("detente").join("recent.json"))
}

/// The pull requests in the file at `path`, most recently viewed first; none when the file is
/// missing or not what `record` writes.
pub fn load(path: &Path) -> Vec<Viewed> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Those of `repository` in the file at `path` (its name in any case, as GitHub takes it),
/// most recently viewed first.
pub fn of(path: &Path, repository: &Repository) -> Vec<PullSummary> {
    let repository = repository.to_string();
    load(path)
        .into_iter()
        .filter(|v| v.repository.eq_ignore_ascii_case(&repository))
        .map(|v| v.pull)
        .collect()
}

/// Puts `pull` first in the file at `path`, dropping its earlier entry and all but the latest
/// 50.
pub fn record(path: &Path, pull: &PullRequest) -> Result<(), String> {
    put(
        path,
        Viewed {
            repository: pull.repository.to_string(),
            pull: PullSummary {
                number: pull.number,
                title: pull.title.clone(),
                author: pull.author.clone(),
                draft: pull.draft,
                url: pull.url.clone(),
                ..PullSummary::default()
            },
            viewed_at: now(),
        },
    )
}

/// The seconds since 1970; 0 with a clock set before then.
pub(crate) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// How many folders are kept.
pub const FOLDERS_KEPT: usize = 10;

/// The file the folders opened lately are kept in: `folders.json` beside the pull requests'.
pub fn folders_path() -> Option<PathBuf> {
    path().map(|p| p.with_file_name("folders.json"))
}

/// The file the app keeps the id of its last window in (`window` beside [`path`]'s).
pub fn window_path() -> Option<PathBuf> {
    path().map(|p| p.with_file_name("window"))
}

/// The window id in the file at `path`; 0 when it is missing or not one.
pub fn load_window(path: &Path) -> u64 {
    (std::fs::read_to_string(path).ok())
        .and_then(|id| id.trim().parse().ok())
        .unwrap_or(0)
}

/// Writes window id `id` to the file at `path`, making its directory.
pub fn save_window(path: &Path, id: u64) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, format!("{id}\n")).map_err(|e| format!("{}: {e}", path.display()))
}

/// The size and place of the window that changed last, and the widths of its panels, for new
/// windows to open with (WORKSP-1).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// The side panel's width, once it was dragged.
    #[serde(default)]
    pub side_width: Option<f32>,
    /// The file tree's width, once it was dragged.
    #[serde(default)]
    pub tree_width: Option<f32>,
    /// The conflict view's file list's width, once it was dragged.
    #[serde(default)]
    pub conflicts_width: Option<f32>,
    /// Whether the file tree was hidden.
    #[serde(default)]
    pub tree_hidden: bool,
    /// Whether the side panel was hidden.
    #[serde(default)]
    pub side_hidden: bool,
    /// Whether the window was maximized; the size and place are those it goes back to.
    #[serde(default)]
    pub maximized: bool,
    /// The sections of a pull request's conversation folded to their headings.
    #[serde(default)]
    pub folded: Folded,
}

/// A section of a pull request's conversation that folds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Description,
    /// The pull requests it is stacked with.
    Stack,
    Checks,
    /// The milestone, links, and notifications.
    Details,
    Threads,
}

/// The sections folded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folded {
    pub description: bool,
    pub stack: bool,
    pub checks: bool,
    pub details: bool,
    pub threads: bool,
}

impl Folded {
    pub fn is(mut self, section: Section) -> bool {
        *self.of(section)
    }

    /// Folds `section`, or shows it again.
    pub fn toggle(&mut self, section: Section) {
        let folded = self.of(section);
        *folded = !*folded;
    }

    fn of(&mut self, section: Section) -> &mut bool {
        match section {
            Section::Description => &mut self.description,
            Section::Stack => &mut self.stack,
            Section::Checks => &mut self.checks,
            Section::Details => &mut self.details,
            Section::Threads => &mut self.threads,
        }
    }
}

/// The file the layout is kept in: `layout.json` beside [`path`]'s.
pub fn layout_path() -> Option<PathBuf> {
    path().map(|p| p.with_file_name("layout.json"))
}

/// The layout in the file at `path`; `None` when it is missing or not what [`save_layout`]
/// writes.
pub fn load_layout(path: &Path) -> Option<Layout> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Writes `layout` to the file at `path`, making its directory.
pub fn save_layout(path: &Path, layout: &Layout) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    let text = serde_json::to_string_pretty(layout).map_err(|e| e.to_string())?;
    // Written beside the file and renamed, so a reader never sees half of it.
    let partial = path.with_extension("json.partial");
    std::fs::write(&partial, text).map_err(failed)?;
    std::fs::rename(&partial, path).map_err(failed)
}

/// What a tab showed, enough to show it again (WORKSP-2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "view", rename_all = "snake_case")]
pub enum Reopen {
    /// A file at `rev` (the work tree when `None`), with the cursor on line `line`, from 0.
    Code {
        root: PathBuf,
        rev: Option<String>,
        path: PathBuf,
        line: usize,
    },
    /// The changes from `base` to `rev` (the work tree when `None`) within `scope`.
    Diff {
        root: PathBuf,
        scope: Option<PathBuf>,
        base: String,
        rev: Option<String>,
    },
    /// A pull request, whose commits are in the work tree `root`.
    Pull {
        root: PathBuf,
        repository: Repository,
        number: u64,
    },
    /// An issue of the repository of the work tree `root`.
    Issue { root: PathBuf, number: u64 },
    /// A GitHub Actions run.
    Run {
        root: PathBuf,
        repository: Repository,
        id: u64,
    },
}

/// A tab kept between runs: what it showed, and its title until it shows it again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTab {
    pub what: Reopen,
    pub title: String,
}

/// A window's panes and tabs kept between runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SavedNode {
    Split {
        split: Direction,
        children: Vec<SavedNode>,
        /// How wide or high each child was, in pixels; empty when they share alike.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sizes: Vec<u32>,
    },
    /// The tabs of a pane and the index of the shown one.
    Pane { tabs: Vec<SavedTab>, active: usize },
}

impl SavedNode {
    /// Whether no pane has a tab.
    pub fn is_empty(&self) -> bool {
        match self {
            SavedNode::Split { children, .. } => children.iter().all(SavedNode::is_empty),
            SavedNode::Pane { tabs, .. } => tabs.is_empty(),
        }
    }
}

/// The tabs of the window that showed the repository at `root` last (WORKSP-1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTabs {
    pub root: PathBuf,
    pub layout: SavedNode,
    /// The focused pane, counted depth first.
    #[serde(default)]
    pub focused: usize,
    /// The directories open in the file tree, from the root.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expanded: Vec<PathBuf>,
}

/// How many repositories' tabs are kept.
const TABS_KEPT: usize = 50;

/// The directory tabs are kept in: `tabs` beside [`path`]'s file.
pub fn tabs_dir() -> Option<PathBuf> {
    path().map(|p| p.with_file_name("tabs"))
}

/// The file in `dir` for the repository at `root`, named by the root's FNV-1a hash.
pub(crate) fn root_file(dir: &Path, root: &Path) -> PathBuf {
    let hash = (root.as_os_str().as_encoded_bytes().iter())
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
        });
    dir.join(format!("{hash:016x}.json"))
}

/// The tabs kept in `dir` for the repository at `root`; `None` when there are none, or the file
/// is not what [`save_tabs`] writes.
pub fn load_tabs(dir: &Path, root: &Path) -> Option<SavedTabs> {
    let bytes = std::fs::read(root_file(dir, root)).ok()?;
    let saved: SavedTabs = serde_json::from_slice(&bytes).ok()?;
    // Another root can have the same hash.
    (saved.root == root).then_some(saved)
}

/// Writes `saved` to its repository's file in `dir`, removing the file when there is nothing to
/// keep, and then the files written longest ago past 50.
pub fn save_tabs(dir: &Path, saved: &SavedTabs) -> Result<(), String> {
    let file = root_file(dir, &saved.root);
    let failed = |e: std::io::Error| format!("{}: {e}", file.display());
    if saved.layout.is_empty() && saved.expanded.is_empty() {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(failed(e)),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(dir).map_err(failed)?;
    let text = serde_json::to_string_pretty(saved).map_err(|e| e.to_string())?;
    let partial = file.with_extension("json.partial");
    std::fs::write(&partial, text).map_err(failed)?;
    std::fs::rename(&partial, &file).map_err(failed)?;
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .map_err(failed)?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            (path.extension().is_some_and(|e| e == "json"))
                .then(|| Some((entry.metadata().ok()?.modified().ok()?, path)))?
        })
        .collect();
    files.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    for (_, old) in files.into_iter().skip(TABS_KEPT) {
        // Another process may have removed it.
        let _ = std::fs::remove_file(old);
    }
    Ok(())
}

/// The folders in the file at `path`, most recently opened first; none when it is missing or
/// not what `record_folder` writes.
pub fn load_folders(path: &Path) -> Vec<PathBuf> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Puts `folder` first in the file at `path`, dropping its earlier entry and all but the
/// latest 10, and returns the list written.
pub fn record_folder(path: &Path, folder: &Path) -> Result<Vec<PathBuf>, String> {
    update(path, load_folders, |folders: &mut Vec<PathBuf>| {
        folders.retain(|f| f != folder);
        folders.insert(0, folder.to_path_buf());
        folders.truncate(FOLDERS_KEPT);
    })
}

fn put(path: &Path, new: Viewed) -> Result<(), String> {
    update(path, load, |viewed: &mut Vec<Viewed>| {
        viewed.retain(|v| {
            !(v.repository.eq_ignore_ascii_case(&new.repository)
                && v.pull.number == new.pull.number)
        });
        viewed.insert(0, new);
        viewed.truncate(KEPT);
    })
    .map(drop)
}

/// Reads the list in the file at `path` with `read`, changes it with `change`, and writes it
/// back, one process at a time.
fn update<T: Serialize>(
    path: &Path,
    read: fn(&Path) -> Vec<T>,
    change: impl FnOnce(&mut Vec<T>),
) -> Result<Vec<T>, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    // Each agent session is a process of its own: one at a time reads and writes the file.
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("json.lock"))
        .map_err(failed)?;
    // Released when the file closes, on return.
    lock.lock().map_err(failed)?;
    let mut list = read(path);
    change(&mut list);
    let text = serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?;
    // Written beside the file and renamed, so a reader never sees half of it.
    let partial = path.with_extension("json.partial");
    std::fs::write(&partial, text).map_err(failed)?;
    std::fs::rename(&partial, path).map_err(failed)?;
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewed(repository: &str, number: u64) -> Viewed {
        Viewed {
            repository: repository.into(),
            pull: PullSummary {
                number,
                title: format!("T{number}"),
                author: Some("a".into()),
                url: "u".into(),
                ..PullSummary::default()
            },
            viewed_at: 0,
        }
    }

    #[test]
    fn views_recorded_at_the_same_time_are_all_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("recent.json");
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let path = &path;
                scope.spawn(move || {
                    for number in 0..10 {
                        put(path, viewed("o/n", thread * 100 + number)).unwrap();
                    }
                });
            }
        });
        assert_eq!(load(&path).len(), 40);
    }

    #[test]
    fn the_latest_viewed_are_kept_latest_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state").join("recent.json");
        assert!(load(&path).is_empty(), "no file yet");
        for number in [1, 2, 1] {
            put(&path, viewed("o/n", number)).unwrap();
        }
        put(&path, viewed("o/other", 1)).unwrap();
        let numbers = |repository: &str| -> Vec<u64> {
            let (owner, name) = repository.split_once('/').unwrap();
            let repository = Repository::new(owner, name);
            of(&path, &repository).iter().map(|p| p.number).collect()
        };
        assert_eq!(numbers("o/n"), [1, 2], "viewed again moves it first");
        assert_eq!(numbers("o/other"), [1]);
        // GitHub's names ignore case: a remote may spell them otherwise.
        put(&path, viewed("O/N", 2)).unwrap();
        assert_eq!(numbers("O/n"), [2, 1]);
        assert!(Repository::new("Ann", "Tool").same(&Repository::new("ann", "TOOL")));

        for number in 10..70 {
            put(&path, viewed("o/n", number)).unwrap();
        }
        let all = load(&path);
        assert_eq!(all.len(), 50);
        assert_eq!(all[0].pull.number, 69);

        std::fs::write(
            &path,
            r#"[{"repository": "o/n", "number": 4, "title": "T",
            "author": null, "draft": false, "url": "u"}]"#,
        )
        .unwrap();
        assert_eq!(
            load(&path)[0].viewed_at,
            0,
            "written before the time was kept"
        );
        let repository = Repository::new("o", "n");
        record(&path, &PullRequest::unread(repository, 5)).unwrap();
        assert!(load(&path)[0].viewed_at > 1_700_000_000);

        std::fs::write(&path, "not json").unwrap();
        assert!(load(&path).is_empty(), "a broken file reads as none");
        put(&path, viewed("o/n", 3)).unwrap();
        assert_eq!(numbers("o/n"), [3]);
    }

    #[test]
    fn layouts_are_written_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("state").join("layout.json");
        assert_eq!(load_layout(&file), None, "no file yet");
        let layout = Layout {
            x: 10.,
            y: 20.,
            width: 1200.,
            height: 800.,
            side_width: Some(420.),
            tree_width: None,
            conflicts_width: Some(300.),
            tree_hidden: true,
            side_hidden: false,
            maximized: true,
            folded: Folded {
                checks: true,
                ..Folded::default()
            },
        };
        save_layout(&file, &layout).unwrap();
        assert_eq!(load_layout(&file), Some(layout));
        std::fs::write(&file, r#"{"x": 1, "y": 2, "width": 3, "height": 4}"#).unwrap();
        assert_eq!(
            load_layout(&file).map(|l| (l.width, l.side_width)),
            Some((3., None)),
            "widths are optional"
        );
        std::fs::write(&file, "not json").unwrap();
        assert_eq!(load_layout(&file), None);
    }

    #[test]
    fn tabs_are_kept_by_repository() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("state").join("tabs");
        assert_eq!(load_tabs(&dir, Path::new("/r")), None, "no file yet");
        let saved = |root: &str| SavedTabs {
            root: root.into(),
            layout: SavedNode::Split {
                split: Direction::Row,
                children: vec![
                    SavedNode::Pane {
                        tabs: vec![SavedTab {
                            what: Reopen::Code {
                                root: root.into(),
                                rev: None,
                                path: "a.rs".into(),
                                line: 3,
                            },
                            title: "a.rs".into(),
                        }],
                        active: 0,
                    },
                    SavedNode::Pane {
                        tabs: vec![SavedTab {
                            what: Reopen::Pull {
                                root: root.into(),
                                repository: Repository::new("o", "n"),
                                number: 7,
                            },
                            title: "#7 T".into(),
                        }],
                        active: 0,
                    },
                ],
                sizes: vec![300, 700],
            },
            focused: 1,
            expanded: vec!["src".into(), "src/a".into()],
        };
        save_tabs(&dir, &saved("/r")).unwrap();
        assert_eq!(load_tabs(&dir, Path::new("/r")), Some(saved("/r")));
        assert_eq!(load_tabs(&dir, Path::new("/other")), None);

        let mut empty = SavedTabs {
            layout: SavedNode::Pane {
                tabs: Vec::new(),
                active: 0,
            },
            ..saved("/r")
        };
        save_tabs(&dir, &empty).unwrap();
        let open = load_tabs(&dir, Path::new("/r")).unwrap().expanded;
        assert_eq!(open, saved("/r").expanded, "the open directories stay");
        empty.expanded.clear();
        save_tabs(&dir, &empty).unwrap();
        assert_eq!(load_tabs(&dir, Path::new("/r")), None, "no tabs, no file");
        save_tabs(&dir, &empty).unwrap();

        for n in 0..52 {
            save_tabs(&dir, &saved(&format!("/r{n}"))).unwrap();
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 50);
    }

    #[test]
    fn folders_are_kept_most_recent_first() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("state").join("folders.json");
        assert!(load_folders(&file).is_empty());
        for n in 0..12 {
            record_folder(&file, Path::new(&format!("/r{n}"))).unwrap();
        }
        let again = record_folder(&file, Path::new("/r5")).unwrap();
        assert_eq!(again.len(), 10);
        assert_eq!(
            again[..3],
            [PathBuf::from("/r5"), "/r11".into(), "/r10".into()]
        );
        assert_eq!(load_folders(&file), again);
    }
}
