//! Stand-ins for repositories of GitHub's that are not on disk: an empty one with only its remote
//! (WORKSP-17), which is what showing an issue or a run of it takes.

use std::path::{Path, PathBuf};

use crate::clones;
use crate::git::Repo;
use crate::github::Repository;

/// The file in its git directory that tells a stand-in from a clone.
const MARK: &str = ".git/detente-stand-in";

/// Where stand-ins are kept, when a directory for them is known.
pub fn dir() -> Option<PathBuf> {
    Some(crate::hidden_trees::cache()?.join("stand-ins"))
}

/// The one for `repository` under `dir`, made when it is not there. Blocks.
pub fn of(repository: &Repository, dir: &Path) -> Result<Repo, String> {
    let root = clones::folder(dir, repository)
        .ok_or_else(|| format!("{repository}: not a repository's name"))?;
    let failed = |e: std::io::Error| format!("{}: {e}", root.display());
    if !root.join(MARK).is_file() {
        std::fs::create_dir_all(&root).map_err(failed)?;
        let repo = Repo::at(&root);
        let url = format!("{}.git", repository.url());
        for args in [
            &["init", "--quiet", "--template="][..],
            &["config", "remote.origin.url", &url],
        ] {
            repo.git(args).map_err(|e| e.to_string())?;
        }
        std::fs::write(root.join(MARK), "").map_err(failed)?;
    }
    Repo::discover(&root).map_err(|e| e.to_string())
}

/// Whether `repo` is a stand-in: it has no files or commits to show.
pub fn is(repo: &Repo) -> bool {
    repo.root().join(MARK).is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repository(host: &str, name: &str) -> Repository {
        Repository {
            host: host.into(),
            owner: "o".into(),
            name: name.into(),
        }
    }

    #[test]
    fn one_is_made_once_and_names_its_repository() {
        let dir = tempfile::tempdir().unwrap();
        let one = repository("github.com", "one");
        let repo = of(&one, dir.path()).unwrap();
        assert!(is(&repo));
        assert!(repo.github().unwrap().1.same(&one));
        assert_eq!(of(&one, dir.path()).unwrap().root(), repo.root());

        // One on another host is another.
        let other = repository("git.example.com", "one");
        let apart = of(&other, dir.path()).unwrap();
        assert_ne!(apart.root(), repo.root());

        let error = of(&repository("github.com", ".."), dir.path()).unwrap_err();
        assert!(error.contains("not a repository's name"), "{error}");
        let plain = tempfile::tempdir().unwrap();
        assert!(!is(&Repo::at(plain.path())));
    }
}
