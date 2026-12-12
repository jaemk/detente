//! The pull requests viewed lately (REVIEW-1), kept in `$XDG_STATE_HOME/detente/recent.json`,
//! or `~/.local/state/detente/recent.json` without it, or the file `DETENTE_RECENT` names.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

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
                updated_at: String::new(),
                url: pull.url.clone(),
            },
        },
    )
}

fn put(path: &Path, new: Viewed) -> Result<(), String> {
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
    let mut viewed = load(path);
    viewed.retain(|v| {
        !(v.repository.eq_ignore_ascii_case(&new.repository) && v.pull.number == new.pull.number)
    });
    viewed.insert(0, new);
    viewed.truncate(KEPT);
    let text = serde_json::to_string_pretty(&viewed).map_err(|e| e.to_string())?;
    // Written beside the file and renamed, so a reader never sees half of it.
    let partial = path.with_extension("json.partial");
    std::fs::write(&partial, text).map_err(failed)?;
    std::fs::rename(&partial, path).map_err(failed)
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
                draft: false,
                updated_at: String::new(),
                url: "u".into(),
            },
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
            let repository = Repository {
                owner: owner.into(),
                name: name.into(),
            };
            of(&path, &repository).iter().map(|p| p.number).collect()
        };
        assert_eq!(numbers("o/n"), [1, 2], "viewed again moves it first");
        assert_eq!(numbers("o/other"), [1]);
        // GitHub's names ignore case: a remote may spell them otherwise.
        put(&path, viewed("O/N", 2)).unwrap();
        assert_eq!(numbers("O/n"), [2, 1]);
        assert!(
            Repository {
                owner: "Ann".into(),
                name: "Tool".into()
            }
            .same(&Repository {
                owner: "ann".into(),
                name: "TOOL".into()
            })
        );

        for number in 10..70 {
            put(&path, viewed("o/n", number)).unwrap();
        }
        let all = load(&path);
        assert_eq!(all.len(), 50);
        assert_eq!(all[0].pull.number, 69);

        std::fs::write(&path, "not json").unwrap();
        assert!(load(&path).is_empty(), "a broken file reads as none");
        put(&path, viewed("o/n", 3)).unwrap();
        assert_eq!(numbers("o/n"), [3]);
    }
}
