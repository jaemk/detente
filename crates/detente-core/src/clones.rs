//! Cloning a repository of GitHub's to where the settings keep clones (REVIEW-11): a blobless
//! partial clone, which has every commit and gets a file's contents when they are first read.

use std::path::{Path, PathBuf};

use crate::git::{self, Repo};
use crate::github::{self, Repository};
use crate::settings::{Clones, Settings};

/// What github.com has pages of its own under, which no account can be named.
const NOT_OWNERS: [&str; 24] = [
    "about",
    "account",
    "apps",
    "codespaces",
    "collections",
    "copilot",
    "customer-stories",
    "enterprise",
    "enterprises",
    "features",
    "login",
    "marketplace",
    "notifications",
    "organizations",
    "orgs",
    "resources",
    "search",
    "security",
    "settings",
    "solutions",
    "sponsors",
    "stars",
    "topics",
    "users",
];

/// The repository `arg` names: `OWNER/NAME`, `HOST/OWNER/NAME`, or its URL or one below it.
pub fn parse_repository(arg: &str) -> Option<Repository> {
    let arg = arg.trim();
    let path = match arg.split_once("://") {
        Some(("https" | "http", path)) => path.split(['?', '#']).next()?,
        Some(_) => return github::parse_remote(arg),
        None if arg.starts_with("git@") => return github::parse_remote(arg),
        None => arg,
    };
    let url = path.len() < arg.len();
    let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    let (host, owner, name) = match parts[..] {
        [owner, name] if !url => (github::GITHUB, owner, name),
        [host, owner, name] => (host, owner, name),
        [host, owner, name, ..] if url => (host, owner, name),
        _ => return None,
    };
    let repository = Repository {
        host: match host.eq_ignore_ascii_case(github::GITHUB) {
            true => github::GITHUB.to_owned(),
            false => host.to_owned(),
        },
        owner: owner.to_owned(),
        name: name.strip_suffix(".git").unwrap_or(name).to_owned(),
    };
    let page = repository.host == github::GITHUB && NOT_OWNERS.contains(&owner);
    (host.contains('.') && is_plain(&repository) && !page).then_some(repository)
}

/// Whether each part of `repository`'s name is one GitHub gives, so that it can be part of a
/// path and of a git command.
fn is_plain(repository: &Repository) -> bool {
    [&repository.host, &repository.owner, &repository.name]
        .iter()
        .all(|part| {
            let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
            !part.is_empty()
                && !part.starts_with('-')
                && part.chars().all(plain)
                && !part.chars().all(|c| c == '.')
        })
}

/// Where `repository` is cloned to under `dir`: `OWNER/NAME`, with `HOST/` before it for a host
/// other than github.com. `None` for a name GitHub does not give.
pub fn folder(dir: &Path, repository: &Repository) -> Option<PathBuf> {
    is_plain(repository).then(|| dir.join(repository.to_string()))
}

impl Clones {
    /// Where `repository` is cloned to.
    pub fn folder_of(&self, repository: &Repository) -> Result<PathBuf, String> {
        folder(&self.folder()?, repository).ok_or_else(|| not_a_name(repository))
    }

    /// Clones `repository` to `to`, or finds it there. The URL these settings prefer is tried
    /// first, and the other (ssh for https) when that fails, as a private repository's does
    /// without a credential helper.
    pub fn clone_to(&self, repository: &Repository, to: &Path) -> Result<Repo, String> {
        if !is_plain(repository) {
            return Err(not_a_name(repository));
        }
        let https = format!("{}.git", repository.url());
        let ssh = format!(
            "git@{}:{}/{}.git",
            repository.host, repository.owner, repository.name
        );
        let urls = match self.ssh {
            true => [ssh, https],
            false => [https, ssh],
        };
        clone_from(&urls, to, |repo| repo.remote_naming(repository).is_some())
    }
}

fn not_a_name(repository: &Repository) -> String {
    format!("{repository}: not a repository's name")
}

/// What the settings file says of clones.
pub fn configured() -> Result<Clones, String> {
    match crate::settings::path() {
        Some(path) => Settings::load(&path).map(|settings| settings.clone),
        None => Ok(Clones::default()),
    }
}

/// The folders a pull request or link of `repository` may belong in: those opened lately, then
/// its clone, when there is one.
pub fn known(repository: Option<&Repository>) -> Vec<PathBuf> {
    let mut folders = (crate::recent::folders_path())
        .map(|path| crate::recent::load_folders(&path))
        .unwrap_or_default();
    let cloned = repository.and_then(|repository| configured().ok()?.folder_of(repository).ok());
    folders.extend(cloned.filter(|folder| folder.is_dir()));
    folders
}

/// Clones the first of `urls` that can be to `to`. A folder already there is used when it is a
/// repository that `is` the one wanted, and else left alone.
fn clone_from(urls: &[String], to: &Path, is: impl Fn(&Repo) -> bool) -> Result<Repo, String> {
    let shown = to.display();
    let failed = |e: std::io::Error| format!("{shown}: {e}");
    let taken = std::fs::read_dir(to).is_ok_and(|mut entries| entries.next().is_some());
    if taken || to.is_file() {
        let there = Repo::discover(to).ok();
        let same = |repo: &Repo| to.canonicalize().is_ok_and(|to| repo.root() == to);
        return (there.filter(|repo| same(repo) && is(repo)))
            .ok_or_else(|| format!("{shown} is there and is not a clone of it"));
    }
    let (Some(parent), Some(name)) = (to.parent(), to.file_name()) else {
        return Err(format!("{shown}: not a folder's path"));
    };
    std::fs::create_dir_all(parent).map_err(failed)?;
    // Beside it until it is whole: git leaves part of one behind when it is killed.
    let partial = Partial::new(parent, &name.to_string_lossy()).map_err(failed)?;
    let mut errors = Vec::new();
    for (at, url) in urls.iter().enumerate() {
        let into = partial.0.join(at.to_string());
        match git::clone(url, &into) {
            Ok(()) => {
                std::fs::rename(&into, to).map_err(failed)?;
                return Repo::discover(to).map_err(|e| e.to_string());
            }
            Err(error) if error.message == crate::wait::CANCELLED => return Err(error.message),
            Err(error) => errors.push(format!("{url}: {}", error.message)),
        }
    }
    Err(errors.join("\n"))
}

/// A folder of its own for a clone being made, removed with what is left in it.
struct Partial(PathBuf);

impl Partial {
    fn new(parent: &Path, name: &str) -> std::io::Result<Partial> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let nanos = now.unwrap_or_default().as_nanos();
        let folder = parent.join(format!(".{name}-{}-{nanos}", std::process::id()));
        // Fails for one that is there, which is not this clone's to remove.
        std::fs::create_dir(&folder).map(|()| Partial(folder))
    }
}

impl Drop for Partial {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repository_is_named_by_path_or_url() {
        let named = |arg| parse_repository(arg).map(|r| r.to_string());
        for arg in [
            "o/n",
            " o/n ",
            "github.com/o/n",
            "https://github.com/o/n",
            "https://GitHub.com/o/n.git",
            "https://github.com/o/n/pull/4/files?w=1#top",
            "git@github.com:o/n.git",
            "ssh://git@github.com/o/n.git",
        ] {
            assert_eq!(named(arg).as_deref(), Some("o/n"), "{arg}");
        }
        let on = "https://ghe.example.com/o/n/tree/main";
        assert_eq!(named(on).as_deref(), Some("ghe.example.com/o/n"));
        for arg in [
            "",
            "o",
            "o/n/x",
            "o/",
            "/n",
            "../n",
            "o/..",
            "-o/n",
            "o/n m",
            "o\\/n",
            "https://github.com/o",
            "file:///o/n",
        ] {
            assert_eq!(named(arg), None, "{arg}");
        }
    }

    #[test]
    fn a_clone_goes_by_its_name_and_never_out_of_the_folder() {
        let at = |r: &Repository| folder(Path::new("/src"), r);
        assert_eq!(at(&Repository::new("o", "n")), Some("/src/o/n".into()));
        let mut on = Repository::new("o", "n");
        on.host = "ghe.example.com".into();
        assert_eq!(at(&on), Some("/src/ghe.example.com/o/n".into()));
        for (owner, name) in [
            ("..", "n"),
            ("o", "."),
            ("o", "a/b"),
            ("", "n"),
            ("-o", "n"),
        ] {
            assert_eq!(at(&Repository::new(owner, name)), None, "{owner}/{name}");
        }
    }

    #[test]
    fn a_clone_is_made_whole_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let there = root.join("there");
        std::fs::create_dir(&there).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .current_dir(&there)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {out:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "uploadpack.allowFilter", "true"]);
        std::fs::write(there.join("a"), "one\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "one"]);

        // The second URL is tried when the first fails.
        let url = |path: &Path| format!("file://{}", path.display());
        let urls = [url(&root.join("none")), url(&there)];
        let to = root.join("src/o/n");
        let repo = clone_from(&urls, &to, |_| true).unwrap();
        assert_eq!(repo.root(), to);
        assert_eq!(std::fs::read_to_string(to.join("a")).unwrap(), "one\n");
        let filter = repo.git(&["config", "remote.origin.partialclonefilter"]);
        assert_eq!(filter.unwrap(), b"blob:none\n");
        let left = || {
            let entries = std::fs::read_dir(root.join("src/o")).unwrap();
            let mut names: Vec<_> = entries.map(|e| e.unwrap().file_name()).collect();
            names.sort();
            names
        };
        assert_eq!(left(), ["n"]);

        // One already there is used, and what is not it is left alone.
        std::fs::write(to.join("mine"), "").unwrap();
        clone_from(&[], &to, |_| true).unwrap();
        assert!(to.join("mine").exists());
        let refused = clone_from(&urls, &to, |_| false).unwrap_err();
        assert!(refused.contains("not a clone of it"), "{refused}");

        // Neither a failure nor a cancelled clone leaves anything.
        let other = root.join("src/o/other");
        let failed = clone_from(&urls[..1], &other, |_| true).unwrap_err();
        assert!(failed.contains("none"), "{failed}");
        let wait = crate::wait::Wait::default();
        wait.cancel();
        let ended = wait.during(|| clone_from(&urls, &other, |_| true));
        assert_eq!(ended.unwrap_err(), crate::wait::CANCELLED);
        assert_eq!(left(), ["n"]);
    }
}
