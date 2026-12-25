//! Copies of the pull requests read lately (ARCH-5), each a JSON file `OWNER/NAME/N.json`
//! (`OWNER@HOST/NAME/N.json` for a host other than github.com) under `pulls/` beside
//! `recent.json`, so one opens at once as it was read last. Only the user can
//! read them: they hold what a private repository's pull requests say. What is marked in the diffs of
//! work trees is in `.trees/` among them ([`TreeMarks`]).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::diff::StableHash;
use crate::git::Repo;
use crate::github::{self, Client, PullRequest, PullSummary, Repository};

/// How many copies are kept, of every repository.
const KEPT: usize = 100;
/// The largest copy written, in bytes.
const LARGEST: usize = 8 * 1024 * 1024;
/// The extension of the file with where the user was ([`Left`]), beside the copy.
const LEFT: &str = "at";
/// The extension of the file with the hunks marked read ([`ReadHunk`]), beside it too.
const READ: &str = "read";

/// A pull request as it was read last.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedPull {
    pub pull: PullRequest,
    /// The merge base its diff starts from.
    pub base: String,
}

/// Where the user was in a pull request when they left it, in the file `N.at` beside its copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Left {
    /// The head it was shown at.
    pub head: String,
    /// The file shown.
    pub path: PathBuf,
    /// The cursor's line in the old and the new version, those it is in.
    pub old: Option<usize>,
    pub new: Option<usize>,
}

/// A hunk of a diff marked read. A pull request's are in the file `N.read` beside its copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadHunk {
    pub path: PathBuf,
    /// Its number in the file ([`crate::diff::Diff::numbered_hunks`]).
    pub hunk: u64,
    /// How many lines it removes and adds.
    pub lines: usize,
}

/// The directory the copies are in, when one is known.
pub fn path() -> Option<PathBuf> {
    crate::recent::path().map(|p| p.with_file_name("pulls"))
}

/// The names `repository` is filed under, in lowercase as GitHub's names ignore case: its
/// owner (`OWNER@HOST` for a host other than github.com) and its name; `None` for a name
/// GitHub does not give, which could name another file.
pub(crate) fn names(repository: &Repository) -> Option<(String, String)> {
    let plain = |name: &str| {
        !name.starts_with('.')
            && !name.is_empty()
            && (name.chars()).all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    let host = repository.host.to_ascii_lowercase();
    let mut owner = repository.owner.to_ascii_lowercase();
    let named = plain(&owner) && plain(&repository.name) && plain(&host);
    // `@` is in no name, so no owner's copies are another host's.
    if host != github::GITHUB {
        owner = format!("{owner}@{host}");
    }
    named.then(|| (owner, repository.name.to_ascii_lowercase()))
}

/// The file in `dir` of pull request `number` of `repository` ([`names`]).
fn file(dir: &Path, repository: &Repository, number: u64) -> Option<PathBuf> {
    let (owner, name) = names(repository)?;
    Some(dir.join(owner).join(name).join(format!("{number}.json")))
}

/// How long the commits of a pull request that is closed stay named in its repository
/// ([`prune`]).
const CLOSED_KEPT: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 60 * 60);

/// Whether the commits of pull request `number` of `repository` need no longer be kept: it
/// has no copy in `dir` (it was read long ago, or never shown), or the copy is of one closed
/// or merged and was written over 30 days before `now`.
fn stale(dir: &Path, repository: &Repository, number: u64, now: SystemTime) -> bool {
    let Some(copy) = load(dir, repository, number) else {
        return true;
    };
    let written =
        file(dir, repository, number).and_then(|path| path.metadata().ok()?.modified().ok());
    let old = written.is_none_or(|at| now.duration_since(at).is_ok_and(|age| age > CLOSED_KEPT));
    copy.pull.state != github::PullState::Open && old
}

/// Removes from `repo` the refs kept of the pull requests fetched into it
/// ([`Repo::fetch_pull`]) that are [`stale`] by the copies in `dir`. Returns how many pull
/// requests'.
pub fn prune(dir: &Path, repo: &Repo) -> usize {
    let now = SystemTime::now();
    repo.prune_pulls(|repository, number| stale(dir, repository, number, now))
}

/// The copy in `dir` of pull request `number` of `repository`; `None` when there is none, or
/// another version wrote it and it no longer reads.
pub fn load(dir: &Path, repository: &Repository, number: u64) -> Option<SavedPull> {
    let bytes = std::fs::read(file(dir, repository, number)?).ok()?;
    let copy: SavedPull = serde_json::from_slice(&bytes).ok()?;
    (copy.pull.number == number && copy.pull.repository.same(repository)).then_some(copy)
}

/// Keeps `copy` in `dir`, in place of the one there, and drops all but the 100 copies written
/// last. One of more than 8 MiB is not kept.
pub fn save(dir: &Path, copy: &SavedPull) -> Result<(), String> {
    let pull = &copy.pull;
    let path = file(dir, &pull.repository, pull.number)
        .ok_or(format!("{}: not a repository's name", pull.repository))?;
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    let text = serde_json::to_vec(copy).map_err(|e| e.to_string())?;
    if text.len() > LARGEST {
        // The one there is older than what was read: better none.
        let _ = std::fs::remove_file(&path);
        return Ok(());
    }
    write(&path, &text).map_err(failed)?;
    drop_oldest(dir, KEPT);
    Ok(())
}

/// Keeps in `dir` where the user was in pull request `number` of `repository`.
pub fn leave(dir: &Path, repository: &Repository, number: u64, left: &Left) -> Result<(), String> {
    let path = file(dir, repository, number)
        .ok_or(format!("{repository}: not a repository's name"))?
        .with_extension(LEFT);
    let text = serde_json::to_vec(left).map_err(|e| e.to_string())?;
    write(&path, &text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Where the user was in pull request `number` of `repository` when they left it, as [`leave`]
/// kept it in `dir`.
pub fn left(dir: &Path, repository: &Repository, number: u64) -> Option<Left> {
    let path = file(dir, repository, number)?.with_extension(LEFT);
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Keeps in `dir` that `read` are the hunks marked read of pull request `number` of
/// `repository`.
pub fn keep_read(
    dir: &Path,
    repository: &Repository,
    number: u64,
    read: &[ReadHunk],
) -> Result<(), String> {
    let path = file(dir, repository, number)
        .ok_or(format!("{repository}: not a repository's name"))?
        .with_extension(READ);
    let text = serde_json::to_vec(read).map_err(|e| e.to_string())?;
    write(&path, &text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The hunks marked read of pull request `number` of `repository`, as [`keep_read`] kept them
/// in `dir`.
pub fn read_hunks(dir: &Path, repository: &Repository, number: u64) -> Vec<ReadHunk> {
    let path = file(dir, repository, number).map(|path| path.with_extension(READ));
    let bytes = path.and_then(|path| std::fs::read(path).ok());
    bytes
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// What is marked in the diff of a work tree from a base (WORKSP-8): the files viewed and the
/// hunks read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeMarks {
    /// The work tree's root.
    pub root: PathBuf,
    /// The revision the diff is from.
    pub base: String,
    /// The files marked viewed, each with the hash of its text then.
    pub viewed: Vec<(PathBuf, u64)>,
    pub read: Vec<ReadHunk>,
}

/// The file in `dir` of what is marked of the work tree at `root` from `base`. No owner's name
/// starts with a dot ([`names`]).
fn tree_file(dir: &Path, root: &Path, base: &str) -> PathBuf {
    let mut name = StableHash::default();
    name.add(root.as_os_str().as_encoded_bytes());
    name.add(&[0]);
    name.add(base.as_bytes());
    dir.join(".trees").join(format!("{:016x}.json", name.0))
}

/// Keeps `marks` in `dir`, or drops what was kept when nothing is marked. Those of the 100 diffs
/// marked last are kept.
pub fn keep_tree_marks(dir: &Path, marks: &TreeMarks) -> Result<(), String> {
    let path = tree_file(dir, &marks.root, &marks.base);
    if marks.viewed.is_empty() && marks.read.is_empty() {
        return write_list::<()>(&path, &[]);
    }
    let text = serde_json::to_vec(marks).map_err(|e| e.to_string())?;
    write(&path, &text).map_err(|e| format!("{}: {e}", path.display()))?;
    let trees = std::fs::read_dir(dir.join(".trees")).into_iter().flatten();
    let trees = trees.filter_map(|entry| {
        let path = entry.ok()?.path();
        Some((path.metadata().ok()?.modified().ok()?, path))
    });
    let mut trees: Vec<(SystemTime, PathBuf)> = trees.collect();
    trees.sort_by(|a, b| b.cmp(a));
    for (_, path) in trees.iter().skip(KEPT) {
        let _ = std::fs::remove_file(path);
    }
    Ok(())
}

/// What [`keep_tree_marks`] kept in `dir` of the work tree at `root` from `base`.
pub fn tree_marks(dir: &Path, root: &Path, base: &str) -> Option<TreeMarks> {
    let bytes = std::fs::read(tree_file(dir, root, base)).ok()?;
    let marks: TreeMarks = serde_json::from_slice(&bytes).ok()?;
    (marks.root == root && marks.base == base).then_some(marks)
}

/// Writes `bytes` to `path` for the user alone, in directories made for it.
pub(crate) fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        create_private(parent)?;
    }
    // Written beside the file and renamed, so a reader never sees half of it; under a name of
    // its own, as another thread or process may write the same one.
    static WRITES: AtomicU64 = AtomicU64::new(0);
    let write = WRITES.fetch_add(1, Ordering::Relaxed);
    let partial = path.with_extension(format!("{}-{write}.partial", std::process::id()));
    let written = write_private(&partial, bytes).and_then(|()| std::fs::rename(&partial, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}

/// The list in the JSON file at `path`; empty when it is missing or not what [`write_list`]
/// writes. Such a file is set aside as `NAME.broken`, as the next list is written over it.
pub(crate) fn read_list<T: serde::de::DeserializeOwned>(path: &Path) -> Vec<T> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        let mut aside = path.as_os_str().to_owned();
        aside.push(".broken");
        let _ = std::fs::rename(path, aside);
        Vec::new()
    })
}

/// Writes `list` to the JSON file at `path`, for the user alone, or removes it when there is
/// nothing in it.
pub(crate) fn write_list<T: Serialize>(path: &Path, list: &[T]) -> Result<(), String> {
    let written = match list {
        [] => match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
        _ => {
            let text = serde_json::to_vec(list).map_err(|e| e.to_string())?;
            write(path, &text)
        }
    };
    written.map_err(|e| format!("{}: {e}", path.display()))
}

/// Whether `dir` has a copy of pull request `number` of `repository`.
pub fn kept(dir: &Path, repository: &Repository, number: u64) -> bool {
    file(dir, repository, number).is_some_and(|path| path.is_file())
}

/// Whether the copy in `dir` of pull request `listed` of `repository` is as new as GitHub lists
/// it, and its commits are in `repo`.
pub fn current(dir: &Path, repo: &Repo, repository: &Repository, listed: &PullSummary) -> bool {
    load(dir, repository, listed.number).is_some_and(|copy| {
        copy.pull.updated_at.as_ref() == Some(&listed.updated_at)
            && [&copy.pull.base_oid, &copy.pull.head_oid]
                .iter()
                .all(|oid| repo.has_commit(oid))
    })
}

/// Reads pull request `number` of `repository` with `client`, fetches its commits into `repo`,
/// and keeps the copy in `dir`, for when the user opens it.
pub fn read_ahead(
    dir: &Path,
    repo: &Repo,
    repository: &Repository,
    number: u64,
    client: &mut Client,
) -> Result<(), String> {
    let read = github::read_pull(repo.root(), &format!("{repository}#{number}"), client)?;
    let loaded = read.fetch_ahead()?;
    let copy = SavedPull {
        pull: loaded.pull,
        base: loaded.base,
    };
    save(dir, &copy)
}

/// Removes the copies in `dir` but the `keep` written last. Best effort: another process may
/// remove them too.
fn drop_oldest(dir: &Path, keep: usize) {
    let entries = |dir: &Path| {
        let read = std::fs::read_dir(dir).into_iter().flatten().flatten();
        read.map(|entry| entry.path()).collect::<Vec<_>>()
    };
    let mut copies: Vec<(SystemTime, PathBuf)> = (entries(dir).iter())
        .flat_map(|owner| entries(owner))
        .flat_map(|name| entries(&name))
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .filter_map(|path| Some((path.metadata().ok()?.modified().ok()?, path)))
        .collect();
    if copies.len() <= keep {
        return;
    }
    copies.sort_by(|a, b| b.cmp(a));
    for (_, path) in &copies[keep..] {
        let _ = std::fs::remove_file(path);
        for beside in [LEFT, READ] {
            let _ = std::fs::remove_file(path.with_extension(beside));
        }
    }
}

/// Creates directory `dir` and those above it that are missing, for the user alone.
fn create_private(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Writes `bytes` to a new file at `path` only the user can read.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    std::io::Write::write_all(&mut options.open(path)?, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_marked_of_a_work_tree_is_kept_by_its_root_and_base() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let (root, other) = (Path::new("/r"), Path::new("/s"));
        let marks = |root: &Path, base: &str| TreeMarks {
            root: root.into(),
            base: base.into(),
            viewed: vec![("a.rs".into(), u64::MAX)],
            read: vec![ReadHunk {
                path: "b.rs".into(),
                hunk: 7,
                lines: 2,
            }],
        };
        assert_eq!(tree_marks(dir, root, "HEAD"), None);
        keep_tree_marks(dir, &marks(root, "HEAD")).unwrap();
        assert_eq!(tree_marks(dir, root, "HEAD"), Some(marks(root, "HEAD")));
        assert_eq!(tree_marks(dir, root, "main"), None);
        assert_eq!(tree_marks(dir, other, "HEAD"), None);
        // With nothing marked, nothing is left behind.
        let none = TreeMarks {
            viewed: Vec::new(),
            read: Vec::new(),
            ..marks(root, "HEAD")
        };
        keep_tree_marks(dir, &none).unwrap();
        keep_tree_marks(dir, &none).unwrap();
        let kept = || std::fs::read_dir(dir.join(".trees")).unwrap().count();
        assert_eq!(kept(), 0);
        for base in 0..KEPT + 5 {
            keep_tree_marks(dir, &marks(root, &base.to_string())).unwrap();
        }
        assert_eq!(kept(), KEPT);
        // The copies of pull requests are counted apart.
        save(dir, &copy(repository("o", "n"), 1)).unwrap();
        assert_eq!(kept(), KEPT);
    }

    fn repository(owner: &str, name: &str) -> Repository {
        Repository::new(owner, name)
    }

    fn copy(repository: Repository, number: u64) -> SavedPull {
        let mut pull = PullRequest::unread(repository, number);
        pull.title = format!("T{number}");
        SavedPull {
            pull,
            base: "b".into(),
        }
    }

    #[test]
    fn copies_are_read_back_by_repository_and_number() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("pulls");
        let repo = repository("Ann", "tool.rs");
        assert_eq!(load(&dir, &repo, 1), None, "none yet");
        let mut first = copy(repo.clone(), 1);
        save(&dir, &first).unwrap();
        assert_eq!(load(&dir, &repo, 1), Some(first.clone()));
        assert_eq!(load(&dir, &repo, 2), None);
        assert_eq!(load(&dir, &repository("ann", "other"), 1), None);
        // GitHub's names ignore case: a remote may spell them otherwise.
        assert_eq!(
            load(&dir, &repository("ann", "Tool.rs"), 1),
            Some(first.clone())
        );
        first.pull.title = "Again".into();
        save(&dir, &first).unwrap();
        assert_eq!(load(&dir, &repo, 1).unwrap().pull.title, "Again");

        let path = dir.join("ann").join("tool.rs").join("1.json");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
            assert_eq!((mode(&path), mode(&dir)), (0o600, 0o700));
        }
        std::fs::write(&path, r#"{"pull": {}}"#).unwrap();
        assert_eq!(load(&dir, &repo, 1), None, "another version's");
    }

    #[test]
    fn where_the_user_was_is_kept_beside_the_copy_and_goes_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let repo = repository("o", "n");
        assert_eq!(left(dir.path(), &repo, 1), None);
        let at = Left {
            head: "h".into(),
            path: "a.rs".into(),
            old: None,
            new: Some(7),
        };
        leave(dir.path(), &repo, 1, &at).unwrap();
        assert_eq!(left(dir.path(), &repo, 1), Some(at.clone()));
        assert!(!kept(dir.path(), &repo, 1), "it is no copy");
        let read = [ReadHunk {
            path: "a.rs".into(),
            hunk: u64::MAX,
            lines: 3,
        }];
        assert_eq!(read_hunks(dir.path(), &repo, 1), []);
        keep_read(dir.path(), &repo, 1, &read).unwrap();
        save(dir.path(), &copy(repo.clone(), 1)).unwrap();
        assert_eq!(left(dir.path(), &repo, 1), Some(at.clone()));
        assert_eq!(read_hunks(dir.path(), &repo, 1), read);
        drop_oldest(dir.path(), 0);
        assert_eq!(left(dir.path(), &repo, 1), None);
        assert_eq!(read_hunks(dir.path(), &repo, 1), []);
        assert!(leave(dir.path(), &repository("..", "n"), 1, &at).is_err());
    }

    #[test]
    fn copies_of_two_hosts_are_apart() {
        let dir = tempfile::tempdir().unwrap();
        let here = repository("o", "n");
        let mut there = here.clone();
        there.host = "ghe.example.com".into();
        save(dir.path(), &copy(here.clone(), 1)).unwrap();
        assert_eq!(load(dir.path(), &there, 1), None);
        save(dir.path(), &copy(there.clone(), 1)).unwrap();
        assert_eq!(load(dir.path(), &there, 1).unwrap().pull.repository, there);
        assert_eq!(load(dir.path(), &here, 1).unwrap().pull.repository, here);
        there.host = "..".into();
        assert!(save(dir.path(), &copy(there, 2)).is_err());
    }

    #[test]
    fn names_that_lead_elsewhere_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        for (owner, name) in [("..", "n"), ("o", ".."), ("o", "a/b"), ("", "n"), ("o", "")] {
            let repo = repository(owner, name);
            assert!(save(dir.path(), &copy(repo.clone(), 1)).is_err());
            assert_eq!(load(dir.path(), &repo, 1), None);
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn the_copies_written_last_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        for number in 1..=4 {
            let name = if number % 2 == 0 { "a" } else { "b" };
            save(dir.path(), &copy(repository("o", name), number)).unwrap();
            // Set apart, as files written at once can have the same time.
            let path = file(dir.path(), &repository("o", name), number).unwrap();
            let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(number);
            let written = std::fs::File::options().write(true).open(path).unwrap();
            written.set_modified(at).unwrap();
        }
        drop_oldest(dir.path(), 2);
        let left = |name, number| load(dir.path(), &repository("o", name), number).is_some();
        assert_eq!(
            [left("b", 1), left("a", 2), left("b", 3), left("a", 4)],
            [false, false, true, true]
        );
    }

    #[test]
    fn commits_are_kept_while_a_pull_request_is_open_or_lately_read() {
        let dir = tempfile::tempdir().unwrap();
        let repo = repository("o", "n");
        let now = SystemTime::now();
        let later = now + CLOSED_KEPT + std::time::Duration::from_secs(60);
        assert!(stale(dir.path(), &repo, 1, now), "no copy");
        let mut open = copy(repo.clone(), 1);
        open.pull.state = github::PullState::Open;
        save(dir.path(), &open).unwrap();
        assert!(!stale(dir.path(), &repo, 1, now) && !stale(dir.path(), &repo, 1, later));
        let mut merged = copy(repo.clone(), 2);
        merged.pull.state = github::PullState::Merged;
        save(dir.path(), &merged).unwrap();
        assert!(!stale(dir.path(), &repo, 2, now), "read lately");
        assert!(stale(dir.path(), &repo, 2, later));
    }

    #[test]
    fn a_copy_too_large_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let mut large = copy(repository("o", "n"), 1);
        save(dir.path(), &large).unwrap();
        large.pull.body = "x".repeat(LARGEST);
        save(dir.path(), &large).unwrap();
        assert_eq!(load(dir.path(), &large.pull.repository, 1), None);
    }
}
