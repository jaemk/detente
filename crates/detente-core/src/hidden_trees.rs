//! Hidden work trees: a commit's files checked out under the cache directory, apart from the
//! user's work tree, for a language server to read (NAVIGA-8). Each is a linked work tree of the
//! repository (`git worktree add`), so its commits are shared, not copied.
//!
//! Beside each stands a lock file, held by the process that uses the tree and naming its
//! repository. One whose lock nobody holds was left by a run that ended, and [`clean`] removes it.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{Read as _, Seek as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::git::{Error, Repo};

/// How many trees of a repository are used at once at most, over every process.
const MOST: usize = 32;

/// How often removing a tree is tried again, and how long after each time.
const REMOVALS: usize = 50;
const REMOVE_AGAIN: Duration = Duration::from_millis(200);

/// Where hidden trees are kept, when a directory for them is known.
pub fn dir() -> Option<PathBuf> {
    Some(cache()?.join("trees"))
}

/// What is kept of the app and can be made again: in `$XDG_CACHE_HOME`, else the system's own in
/// the home directory.
pub(crate) fn cache() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    let cache = match var("XDG_CACHE_HOME") {
        Some(dir) => PathBuf::from(dir),
        None => {
            let home = PathBuf::from(var("HOME")?);
            match cfg!(target_os = "macos") {
                true => home.join("Library").join("Caches"),
                false => home.join(".cache"),
            }
        }
    };
    Some(cache.join("detente"))
}

/// A hidden work tree in use. Dropped without [`HiddenTree::remove`], it is left for [`clean`].
#[derive(Debug)]
pub struct HiddenTree {
    repo: Repo,
    root: PathBuf,
    /// Held while the tree is used.
    lock: Lock,
}

/// A lock file, locked. Dropping it unlocks it for every process: one being started at that
/// moment has the file too until it runs, and would hold the lock with only this one closed.
#[derive(Debug)]
struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

impl HiddenTree {
    /// Checks `commit` of `repo` out into a tree of its own under `dir`. No hook runs, and files
    /// kept with Git LFS stay pointers. Blocks.
    pub fn check_out(repo: &Repo, commit: &str, dir: &Path) -> Result<HiddenTree, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        // As a language server and git name it, links followed.
        let dir = std::fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let name = name(repo.root());
        for n in 1..=MOST {
            let root = dir.join(format!("{name}-{n}"));
            let Some(mut lock) = take(&lock_of(&root)).map_err(|e| e.to_string())? else {
                continue;
            };
            // Left by a run that ended.
            remove(Some(repo), &root).map_err(|e| format!("{}: {e}", root.display()))?;
            (write_owner(&mut lock.0, repo.root()))
                .map_err(|e| format!("{}: {e}", root.display()))?;
            let tree = HiddenTree {
                repo: repo.clone(),
                root,
                lock,
            };
            return match tree.add(commit) {
                Ok(()) => Ok(tree),
                Err(error) => {
                    let _ = tree.remove();
                    Err(error.to_string())
                }
            };
        }
        Err(format!("{MOST} are checked out already"))
    }

    fn add(&self, commit: &str) -> Result<(), Error> {
        let commit = self.repo.revision("worktree add", commit)?;
        let root = self.root.to_string_lossy();
        git(
            &self.repo,
            &[
                "worktree", "add", "--quiet", "--force", "--detach", &root, commit,
            ],
        )
    }

    /// Checks `commit` out in place of the one there. Files git does not track stay, such as
    /// what a language server built. Blocks.
    pub fn switch(&self, commit: &str) -> Result<(), String> {
        let tree = Repo::at(&self.root);
        (tree.revision("checkout", commit))
            .and_then(|commit| {
                git(
                    &tree,
                    &["checkout", "--quiet", "--force", "--detach", commit],
                )
            })
            .map_err(|e| e.to_string())
    }

    /// The directory the files are in.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Removes the tree and all in it, or says what is left of it for [`clean`]. Blocks.
    pub fn remove(self) -> Result<(), String> {
        // What a server ran there (a build) writes on for a moment after the server ended, and
        // makes its directories again.
        for _ in 0..REMOVALS {
            let _ = remove(Some(&self.repo), &self.root);
            std::thread::sleep(REMOVE_AGAIN);
            if !self.root.exists() {
                break;
            }
        }
        remove(Some(&self.repo), &self.root).map_err(|e| not_removed(&self.root, &e))?;
        // Nothing for `clean` to do.
        self.lock.0.set_len(0).map_err(|e| e.to_string())
    }
}

fn not_removed(root: &Path, error: &std::io::Error) -> String {
    format!("{} not removed: {error}", root.display())
}

/// Removes the trees under `dir` no process uses. Returns why, for those it could not. Blocks.
pub fn clean(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut failed = Vec::new();
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.extension().is_none_or(|e| e != "lock") {
            continue;
        }
        let Ok(Some(mut lock)) = take(&path) else {
            continue;
        };
        // The lock file stays: another process may be opening it.
        let repo = owner(&mut lock.0).map(Repo::at);
        let root = path.with_extension("");
        match remove(repo.as_ref(), &root) {
            Ok(()) => drop(lock.0.set_len(0)),
            Err(error) => failed.push(not_removed(&root, &error)),
        }
    }
    failed
}

/// The name of the trees of the repository at `root`: its directory's, and what tells it from
/// others of that name.
fn name(root: &Path) -> String {
    let dir = root.file_name().unwrap_or_default().to_string_lossy();
    // As a file name, and not with a dot, which `Path::with_extension` would cut at.
    let dir = dir.replace(|c: char| !c.is_alphanumeric() && c != '-' && c != '_', "-");
    let hash = (root.as_os_str().as_encoded_bytes().iter())
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{dir}-{:08x}", hash as u32)
}

fn lock_of(root: &Path) -> PathBuf {
    root.with_extension("lock")
}

/// The lock file at `path`, made when there is none, held from here on; `None` when another
/// holds it.
fn take(path: &Path) -> std::io::Result<Option<Lock>> {
    let file = (OpenOptions::new().read(true).write(true))
        .create(true)
        .truncate(false)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Lock(file))),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(error)) => Err(error),
    }
}

fn write_owner(lock: &mut File, repo: &Path) -> std::io::Result<()> {
    lock.set_len(0)?;
    lock.rewind()?;
    lock.write_all(repo.as_os_str().as_encoded_bytes())
}

/// The repository the tree of `lock` is of, when it says one.
fn owner(lock: &mut File) -> Option<PathBuf> {
    let mut bytes = Vec::new();
    lock.read_to_end(&mut bytes).ok()?;
    #[cfg(unix)]
    let name: OsString = std::os::unix::ffi::OsStringExt::from_vec(bytes);
    #[cfg(not(unix))]
    let name: OsString = String::from_utf8(bytes).ok()?.into();
    (!name.is_empty()).then(|| PathBuf::from(name))
}

/// Removes the tree at `root` of `repo`, and what is left there when git does not know it or
/// the repository is gone.
fn remove(repo: Option<&Repo>, root: &Path) -> std::io::Result<()> {
    if !root.exists() {
        return Ok(());
    }
    if let Some(repo) = repo.filter(|repo| repo.root().is_dir()) {
        let path = root.to_string_lossy();
        // What it leaves, or a tree it does not know, is deleted below.
        let _ = git(repo, &["worktree", "remove", "--force", "--force", &path]);
    }
    match std::fs::remove_dir_all(root) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Runs `git args` in `repo` with no hooks, leaving out Git LFS's files.
fn git(repo: &Repo, args: &[&str]) -> Result<(), Error> {
    let args: Vec<&str> = (["-c", "core.hooksPath=/dev/null"].iter().chain(args))
        .copied()
        .collect();
    let env = [("GIT_LFS_SKIP_SMUDGE", Path::new("1"))];
    repo.git_with(&args, &env, b"").map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    /// A repository with two commits of `a.rs`, in a directory with a dot in its name, and
    /// where hidden trees go.
    fn repo() -> (tempfile::TempDir, Repo, [String; 2], PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("my.repo");
        std::fs::create_dir(&d).unwrap();
        run(&d, &["init", "-q", "-b", "main"]);
        let commits = ["one\n", "two\n"].map(|text| {
            std::fs::write(d.join("a.rs"), text).unwrap();
            run(&d, &["add", "."]);
            run(&d, &["commit", "-qm", "c"]);
            run(&d, &["rev-parse", "HEAD"])
        });
        let (repo, trees) = (Repo::discover(&d).unwrap(), dir.path().join("cache/trees"));
        (dir, repo, commits, trees)
    }

    fn text(tree: &HiddenTree) -> String {
        std::fs::read_to_string(tree.root().join("a.rs")).unwrap()
    }

    #[test]
    fn a_commit_is_checked_out_apart_and_removed() {
        let (_dir, repo, [one, two], trees) = repo();
        std::fs::write(repo.root().join("a.rs"), "mine\n").unwrap();
        // A hook of the repository's does not run.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let hook = repo.root().join(".git/hooks/post-checkout");
            std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
            std::fs::write(&hook, "#!/bin/sh\ntouch ran\n").unwrap();
            std::fs::set_permissions(&hook, PermissionsExt::from_mode(0o755)).unwrap();
        }
        let tree = HiddenTree::check_out(&repo, &one, &trees).unwrap();
        assert_eq!(text(&tree), "one\n");
        assert!(tree.root().starts_with(trees.canonicalize().unwrap()));

        // Another commit in its place keeps what git does not track, and drops edits.
        std::fs::write(tree.root().join("built"), "").unwrap();
        std::fs::write(tree.root().join("a.rs"), "edited\n").unwrap();
        tree.switch(&two).unwrap();
        assert_eq!(text(&tree), "two\n");
        assert!(tree.root().join("built").exists());
        assert!(!tree.root().join("ran").exists());

        // The user's work tree and branch are as they were.
        let mine = std::fs::read_to_string(repo.root().join("a.rs")).unwrap();
        assert_eq!(mine, "mine\n");
        assert_eq!(run(repo.root(), &["branch", "--show-current"]), "main");

        let root = tree.root().to_owned();
        tree.remove().unwrap();
        assert!(!root.exists());
        let listed = run(repo.root(), &["worktree", "list"]);
        assert_eq!(listed.lines().count(), 1, "{listed}");
    }

    #[test]
    fn trees_in_use_stay_and_those_left_are_cleaned() {
        let (_dir, repo, [one, two], trees) = repo();
        let used = HiddenTree::check_out(&repo, &one, &trees).unwrap();
        let left = HiddenTree::check_out(&repo, &two, &trees).unwrap();
        assert_ne!(used.root(), left.root());
        let left_root = left.root().to_owned();
        // As a run that is killed leaves it.
        drop(left);
        assert!(left_root.exists());
        assert_eq!(clean(&trees), [""; 0]);
        assert!(!left_root.exists());
        assert_eq!(text(&used), "one\n");

        // One left is replaced when its name is taken again.
        drop(HiddenTree::check_out(&repo, &one, &trees).unwrap());
        let again = HiddenTree::check_out(&repo, &two, &trees).unwrap();
        assert_eq!((again.root(), text(&again)), (&*left_root, "two\n".into()));

        // One whose repository is gone is removed too.
        drop(again);
        std::fs::remove_dir_all(repo.root()).unwrap();
        assert_eq!(clean(&trees), [""; 0]);
        assert!(!left_root.exists());
    }

    #[test]
    fn a_tree_still_written_to_is_removed_once_that_ends() {
        let (_dir, repo, [one, _], trees) = repo();
        let tree = HiddenTree::check_out(&repo, &one, &trees).unwrap();
        let root = tree.root().to_owned();
        let built = root.join("target");
        // As a build does: it makes its directories again as they go.
        let build = std::thread::spawn(move || {
            for n in 0..200 {
                let _ = std::fs::create_dir_all(&built);
                let _ = std::fs::write(built.join(n.to_string()), "");
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        tree.remove().unwrap();
        build.join().unwrap();
        clean(&trees);
        assert!(!root.exists());

        // One made again after that is cleaned, though its lock names no repository.
        std::fs::create_dir_all(root.join("target")).unwrap();
        assert_eq!(clean(&trees), [""; 0]);
        assert!(!root.exists());
    }

    #[test]
    fn what_is_no_commit_leaves_nothing() {
        let (_dir, repo, _, trees) = repo();
        for commit in ["nope", "--orphan", ""] {
            assert!(HiddenTree::check_out(&repo, commit, &trees).is_err());
        }
        let left: Vec<_> = std::fs::read_dir(&trees).unwrap().flatten().collect();
        assert!(left.iter().all(|e| e.path().is_file()), "{left:?}");
        assert_eq!(clean(&trees.join("none")), [""; 0]);
    }
}
