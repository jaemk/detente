//! The pictures of github.com's accounts (REVIEW-1), kept in the directory `avatars` beside
//! [`crate::recent::path`]'s file, so that each is asked for once a week.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::pictures::Picture;

/// The largest picture read, in bytes.
const LIMIT: u64 = 256 << 10;
/// How long a kept picture is shown before it is asked for again.
const FRESH: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// How many pictures are kept.
const KEPT: usize = 500;

/// The login in `name`, `LOGIN` or `LOGIN (NAME)`, in lower case; `None` when it is not one,
/// e.g. a git author's name or a bot's `NAME[bot]`.
pub fn login(name: &str) -> Option<String> {
    let login = name.split(" (").next()?;
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    ((1..=39).contains(&login.len()) && login.chars().all(plain))
        .then(|| login.to_ascii_lowercase())
}

/// Asks for the picture of a login; `Ok(None)` when it has none.
type Fetch = dyn Fn(&str) -> Result<Option<Vec<u8>>, String> + Send + Sync;

/// The pictures, asked for once and then read from their directory.
pub struct Avatars {
    dir: Option<PathBuf>,
    fetch: Box<Fetch>,
}

impl Avatars {
    /// Those of github.com, kept in `dir` when there is one.
    pub fn new(dir: Option<PathBuf>) -> Avatars {
        let agent = crate::github::agent();
        Avatars::with(dir, move |login| fetch(&agent, login))
    }

    /// Those `fetch` answers with, kept in `dir` when there is one.
    pub fn with(
        dir: Option<PathBuf>,
        fetch: impl Fn(&str) -> Result<Option<Vec<u8>>, String> + Send + Sync + 'static,
    ) -> Avatars {
        Avatars {
            dir,
            fetch: Box::new(fetch),
        }
    }

    /// The picture of `login`, as [`login`] gives it: the kept one, asked for again after a
    /// week. `Ok(None)` when the account has none. A kept one is given when a new one cannot
    /// be read.
    pub fn read(&self, login: &str) -> Result<Option<Picture>, String> {
        let file = self.dir.as_ref().map(|dir| dir.join(login));
        // An empty file is of an account without a picture.
        let kept = file.as_ref().and_then(|file| {
            let age = std::fs::metadata(file).ok()?.modified().ok()?.elapsed();
            Some((age.unwrap_or_default(), std::fs::read(file).ok()?))
        });
        if let Some((age, bytes)) = &kept
            && *age < FRESH
        {
            return Ok(Picture::new(bytes.clone()));
        }
        match (self.fetch)(login) {
            Ok(fetched) => {
                let avatar = fetched.and_then(Picture::new);
                if let Some(dir) = &self.dir {
                    let bytes = avatar.as_ref().map_or(&[][..], |a| &a.bytes);
                    // Not kept, it is asked for again at the next start.
                    let _ = keep(dir, login, bytes);
                }
                Ok(avatar)
            }
            Err(e) => match kept {
                Some((_, bytes)) => Ok(Picture::new(bytes)),
                None => Err(e),
            },
        }
    }
}

/// The directory they are kept in, when one is known.
pub fn dir() -> Option<PathBuf> {
    crate::recent::path().map(|path| path.with_file_name("avatars"))
}

/// Writes `bytes` as `login`'s in `dir`, dropping the oldest past [`KEPT`].
fn keep(dir: &Path, login: &str, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    // Renamed into place, as other windows' processes read it. No login has a dot.
    let part = dir.join(format!("{login}.{}", std::process::id()));
    std::fs::write(&part, bytes)?;
    std::fs::rename(&part, dir.join(login))?;
    let mut files: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(dir)?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            Some((entry.metadata().ok()?.modified().ok()?, entry.path()))
        })
        .collect();
    let extra = files.len().saturating_sub(KEPT);
    files.sort();
    for (_, file) in files.into_iter().take(extra) {
        std::fs::remove_file(file)?;
    }
    Ok(())
}

/// Asks github.com for the picture at `login`'s name, or that of the app of the name, whose own name
/// leads to no picture. Without a token.
fn fetch(agent: &ureq::Agent, login: &str) -> Result<Option<Vec<u8>>, String> {
    picture_of(login, |url| get(agent, url))
}

/// The picture of `login`, by what `get` answers for an address: `None` for one with nothing there.
fn picture_of(
    login: &str,
    get: impl Fn(&str) -> Result<Option<Vec<u8>>, String>,
) -> Result<Option<Vec<u8>>, String> {
    // Copilot is assigned by a name that no account has, and writes by one that is a user's.
    let copilot = matches!(login, "copilot" | "copilot-swe-agent");
    if !copilot {
        let of_account = get(&format!("https://github.com/{login}.png?size=40"))?;
        if of_account.is_some() {
            return Ok(of_account);
        }
    }
    let app = if copilot { "copilot-swe-agent" } else { login };
    let app = get(&format!("https://api.github.com/users/{app}%5Bbot%5D"))?;
    let app: serde_json::Value = match app {
        Some(app) => serde_json::from_slice(&app).map_err(|e| format!("not an account: {e}"))?,
        None => return Ok(None),
    };
    match app["avatar_url"].as_str() {
        Some(url) if url.starts_with("https://avatars.githubusercontent.com/") => {
            let more = if url.contains('?') { '&' } else { '?' };
            get(&format!("{url}{more}s=40"))
        }
        _ => Ok(None),
    }
}

/// What is at `url` of GitHub's; `None` for nothing, or a web page: that of a product, for some
/// names.
fn get(agent: &ureq::Agent, url: &str) -> Result<Option<Vec<u8>>, String> {
    let mut response = agent
        .get(url)
        .header("User-Agent", concat!("detente/", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| format!("could not reach GitHub: {e}"))?;
    let status = response.status();
    let page = (response.headers().get("content-type"))
        .is_some_and(|kind| kind.as_bytes().starts_with(b"text/html"));
    if status == 404 || status.is_success() && page {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(format!("GitHub answered {status}"));
    }
    (response.body_mut().with_config().limit(LIMIT).read_to_vec())
        .map(Some)
        .map_err(|e| format!("the picture was not read: {e}"))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 1];

    /// Makes `login`'s file in `dir` older than [`FRESH`].
    fn age(dir: &Path, login: &str) {
        let old = SystemTime::now() - FRESH - Duration::from_secs(60);
        let file = std::fs::File::options()
            .write(true)
            .open(dir.join(login))
            .unwrap();
        file.set_modified(old).unwrap();
    }

    #[test]
    fn a_login_is_read_from_a_name() {
        assert_eq!(login("Ann").as_deref(), Some("ann"));
        assert_eq!(login("ann-b (Ann B)").as_deref(), Some("ann-b"));
        assert_eq!(login("ann_corp").as_deref(), Some("ann_corp"));
        for name in ["", "Ann B", "a/b", "..", "renovate[bot]", "org/team", "é"] {
            assert_eq!(login(name), None, "{name}");
        }
        assert_eq!(login(&"a".repeat(40)), None);
    }

    #[test]
    fn a_picture_is_asked_for_once_a_week() {
        let dir = tempfile::tempdir().unwrap();
        let kept = dir.path().join("avatars");
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        let avatars = Avatars::with(Some(kept.clone()), move |login| {
            count.fetch_add(1, Ordering::SeqCst);
            Ok((login == "ann").then(|| PNG.to_vec()))
        });
        let ann = avatars.read("ann").unwrap().unwrap();
        assert_eq!(
            (ann.format, ann.bytes.as_slice()),
            (crate::pictures::Format::Png, PNG)
        );
        assert_eq!(avatars.read("ann").unwrap(), Some(ann));
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        // That an account has none is kept too.
        assert_eq!(avatars.read("bob").unwrap(), None);
        assert_eq!(avatars.read("bob").unwrap(), None);
        assert_eq!(asked.load(Ordering::SeqCst), 2);
        age(&kept, "ann");
        avatars.read("ann").unwrap();
        avatars.read("ann").unwrap();
        assert_eq!(asked.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn an_app_without_an_account_of_its_name_has_its_own_picture() {
        let user = |url: &str| format!(r#"{{"login": "ci[bot]", "avatar_url": "{url}"}}"#);
        let at = |login: &str, url: &str| {
            let asked = std::cell::RefCell::new(Vec::new());
            let found = picture_of(login, |address| {
                asked.borrow_mut().push(address.to_owned());
                Ok(match address {
                    "https://github.com/ann.png?size=40" => Some(PNG.to_vec()),
                    "https://api.github.com/users/ci%5Bbot%5D"
                    | "https://api.github.com/users/copilot-swe-agent%5Bbot%5D" => {
                        Some(user(url).into_bytes())
                    }
                    a if a.starts_with("https://avatars.") => Some(PNG.to_vec()),
                    _ => None,
                })
            });
            (found.unwrap().is_some(), asked.into_inner())
        };
        let app = "https://avatars.githubusercontent.com/in/7?v=4";
        assert_eq!(at("ann", app).1.len(), 1);
        let (found, asked) = at("ci", app);
        assert!(found);
        assert_eq!(asked[2..], [format!("{app}&s=40")]);
        assert_eq!(
            at("copilot", app),
            (
                true,
                vec![
                    "https://api.github.com/users/copilot-swe-agent%5Bbot%5D".to_owned(),
                    format!("{app}&s=40"),
                ]
            )
        );
        // Neither, and an address that is not GitHub's.
        let (found, asked) = at("nobody", app);
        assert!(!found && asked.len() == 2);
        let (found, asked) = at("ci", "https://example.com/7");
        assert!(!found && asked.len() == 2);
        let limited = picture_of("ci", |_| Err("GitHub answered 403".into()));
        assert!(limited.is_err());
    }

    #[test]
    fn a_kept_picture_outlives_a_failure() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ann"), PNG).unwrap();
        age(dir.path(), "ann");
        let avatars = Avatars::with(Some(dir.path().to_owned()), |_| Err("no network".into()));
        assert!(avatars.read("ann").unwrap().is_some());
        assert_eq!(avatars.read("bob"), Err("no network".into()));
        assert!(!dir.path().join("bob").exists());
    }

    #[test]
    fn the_oldest_pictures_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..KEPT {
            std::fs::write(dir.path().join(format!("u{i}")), PNG).unwrap();
        }
        age(dir.path(), "u7");
        keep(dir.path(), "ann", PNG).unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), KEPT);
        assert!(!dir.path().join("u7").exists());
        assert!(dir.path().join("ann").exists());
    }
}
