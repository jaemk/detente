//! The pictures of github.com's accounts (REVIEW-1), kept in the directory `avatars` beside
//! [`crate::recent::path`]'s file, so that each is asked for once a week.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The largest picture read, in bytes.
const LIMIT: u64 = 256 << 10;
/// How long a kept picture is shown before it is asked for again.
const FRESH: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// How many pictures are kept.
const KEPT: usize = 500;

/// What a picture is encoded as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    Gif,
    Webp,
}

/// A picture, encoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Avatar {
    pub format: Format,
    pub bytes: Vec<u8>,
}

impl Avatar {
    /// The picture in `bytes`, by how they start; `None` when they are not one.
    fn new(bytes: Vec<u8>) -> Option<Avatar> {
        let format = match bytes.as_slice() {
            [0x89, b'P', b'N', b'G', ..] => Format::Png,
            [0xff, 0xd8, 0xff, ..] => Format::Jpeg,
            [b'G', b'I', b'F', b'8', ..] => Format::Gif,
            [
                b'R',
                b'I',
                b'F',
                b'F',
                _,
                _,
                _,
                _,
                b'W',
                b'E',
                b'B',
                b'P',
                ..,
            ] => Format::Webp,
            _ => return None,
        };
        Some(Avatar { format, bytes })
    }
}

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
    pub fn read(&self, login: &str) -> Result<Option<Avatar>, String> {
        let file = self.dir.as_ref().map(|dir| dir.join(login));
        // An empty file is of an account without a picture.
        let kept = file.as_ref().and_then(|file| {
            let age = std::fs::metadata(file).ok()?.modified().ok()?.elapsed();
            Some((age.unwrap_or_default(), std::fs::read(file).ok()?))
        });
        if let Some((age, bytes)) = &kept
            && *age < FRESH
        {
            return Ok(Avatar::new(bytes.clone()));
        }
        match (self.fetch)(login) {
            Ok(fetched) => {
                let avatar = fetched.and_then(Avatar::new);
                if let Some(dir) = &self.dir {
                    let bytes = avatar.as_ref().map_or(&[][..], |a| &a.bytes);
                    // Not kept, it is asked for again at the next start.
                    let _ = keep(dir, login, bytes);
                }
                Ok(avatar)
            }
            Err(e) => match kept {
                Some((_, bytes)) => Ok(Avatar::new(bytes)),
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

/// Asks github.com for `login`'s picture, without a token.
fn fetch(agent: &ureq::Agent, login: &str) -> Result<Option<Vec<u8>>, String> {
    let mut response = agent
        .get(format!("https://github.com/{login}.png?size=40"))
        .header("User-Agent", concat!("detente/", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| format!("could not reach GitHub: {e}"))?;
    let status = response.status();
    if status == 404 {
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
    fn a_picture_is_known_by_how_it_starts() {
        let format = |bytes: &[u8]| Avatar::new(bytes.to_vec()).map(|a| a.format);
        assert_eq!(format(PNG), Some(Format::Png));
        assert_eq!(format(&[0xff, 0xd8, 0xff, 0xe0]), Some(Format::Jpeg));
        assert_eq!(format(b"GIF89a"), Some(Format::Gif));
        assert_eq!(format(b"RIFF1234WEBPVP8 "), Some(Format::Webp));
        assert_eq!(format(b"<html>"), None);
        assert_eq!(format(b""), None);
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
        assert_eq!((ann.format, ann.bytes.as_slice()), (Format::Png, PNG));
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
