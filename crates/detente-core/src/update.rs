//! Finding a newer release of detente on GitHub, and putting it in place of the one running, the
//! way that one was installed (WORKSP-16).

use std::fmt;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::wait::{CANCELLED, Wait};

/// The version running.
pub const RUNNING: &str = env!("CARGO_PKG_VERSION");

/// Where the releases are listed for people.
pub const RELEASES_URL: &str = "https://github.com/jaemk/detente/releases";

const RELEASES_API: &str = "https://api.github.com/repos/jaemk/detente/releases?per_page=30";

/// How long after a check the app looks again on its own.
pub const EVERY_SECS: i64 = 24 * 60 * 60;

/// The most a release file is read, in bytes.
const LARGEST: u64 = 500 << 20;

/// A version like `0.12.1`, or `0.12.2-dev`, which comes before `0.12.2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    numbers: (u64, u64, u64),
    released: bool,
}

impl Version {
    /// The version `text` names, with or without a `v` before it.
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.trim();
        let text = text.strip_prefix('v').unwrap_or(text);
        // Build metadata does not order versions.
        let text = text.split('+').next()?;
        let (numbers, pre) = match text.split_once('-') {
            Some((numbers, pre)) => (numbers, Some(pre)),
            None => (text, None),
        };
        let mut parts = numbers.split('.').map(|n| n.parse().ok());
        let numbers = (parts.next()??, parts.next()??, parts.next()??);
        (parts.next().is_none() && pre != Some("")).then_some(Version {
            numbers,
            released: pre.is_none(),
        })
    }

    /// The version running.
    pub fn running() -> Option<Version> {
        Version::parse(RUNNING)
    }

    /// Whether it is a release, not a build made between two.
    pub fn is_release(self) -> bool {
        self.released
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (major, minor, patch) = self.numbers;
        let pre = if self.released { "" } else { "-dev" };
        write!(f, "{major}.{minor}.{patch}{pre}")
    }
}

/// A file of a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    /// The SHA-256 GitHub computed when the file was uploaded, in hex.
    pub sha256: Option<String>,
}

/// A release on GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// What changed, in Markdown.
    pub notes: String,
    /// Its page.
    pub url: String,
    pub assets: Vec<Asset>,
}

/// The releases in GitHub's answer `listed` that are newer than `running`, newest first, without
/// drafts and pre-releases.
fn newer(listed: &Value, running: Version) -> Vec<Release> {
    let mut releases: Vec<Release> = (listed.as_array().into_iter().flatten())
        .filter(|r| r["draft"] != true && r["prerelease"] != true)
        .filter_map(|r| {
            let version = Version::parse(r["tag_name"].as_str()?)?;
            let text = |key: &str| r[key].as_str().unwrap_or_default().to_owned();
            let assets = r["assets"].as_array().into_iter().flatten();
            let assets = assets.filter_map(|a| {
                Some(Asset {
                    name: a["name"].as_str()?.to_owned(),
                    url: a["browser_download_url"].as_str()?.to_owned(),
                    sha256: (a["digest"].as_str())
                        .and_then(|d| d.strip_prefix("sha256:"))
                        .map(str::to_ascii_lowercase),
                })
            });
            Some(Release {
                version,
                notes: text("body"),
                url: text("html_url"),
                assets: assets.collect(),
            })
        })
        .filter(|r| r.version.released && r.version > running)
        .collect();
    releases.sort_by_key(|r| std::cmp::Reverse(r.version));
    releases
}

/// The releases newer than the version running, newest first. Asked without a token.
pub fn check() -> Result<Vec<Release>, String> {
    crate::ui_thread::waits("a request to GitHub");
    let running = Version::running().ok_or("this build has no version")?;
    let mut response = crate::github::agent()
        .get(RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", concat!("detente/", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| crate::github::unreached_for(&e))?;
    let status = response.status();
    let listed = crate::github::json_of(&mut response)?;
    if !status.is_success() {
        let message = listed["message"].as_str().unwrap_or("no message");
        return Err(format!("GitHub answered {status}: {message}"));
    }
    Ok(newer(&listed, running))
}

/// How the detente running was installed, which says how it is updated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Install {
    /// By Homebrew: the program at `brew`, from the cask or the formula.
    Homebrew { brew: PathBuf, cask: bool },
    /// By `cargo install`.
    Cargo,
    /// A `Detente.app` at this path.
    App(PathBuf),
    /// The executable at this path, on its own.
    Binary(PathBuf),
}

/// Where Homebrew is on macOS, on Apple Silicon and on Intel.
const PREFIXES: [&str; 2] = ["/opt/homebrew", "/usr/local"];

impl Install {
    /// How the executable at `exe` was installed.
    pub fn of(exe: &Path) -> Install {
        Install::among(exe, &PREFIXES.map(PathBuf::from))
    }

    /// [`Install::of`], with Homebrew's casks looked for under `prefixes`.
    fn among(exe: &Path, prefixes: &[PathBuf]) -> Install {
        let brew = |prefix: &Path, cask| Install::Homebrew {
            brew: prefix.join("bin/brew"),
            cask,
        };
        // PREFIX/Cellar/detente/VERSION/bin/detente
        let cellar = (exe.ancestors()).find(|p| p.ends_with("Cellar/detente"));
        if let Some(prefix) = cellar.and_then(|p| p.ancestors().nth(2)) {
            return brew(prefix, false);
        }
        // Detente.app/Contents/MacOS/detente
        let app = exe.ancestors().nth(3).filter(|app| {
            exe.parent().is_some_and(|p| p.ends_with("Contents/MacOS"))
                && app.extension().is_some_and(|e| e == "app")
        });
        if let Some(app) = app {
            let cask = (prefixes.iter()).find(|p| p.join("Caskroom/detente").is_dir());
            return match cask {
                Some(prefix) => brew(prefix, true),
                None => Install::App(app.to_owned()),
            };
        }
        // Cargo lists what it installed beside its `bin`.
        let listed = (exe.ancestors().nth(2))
            .and_then(|root| std::fs::read_to_string(root.join(".crates.toml")).ok());
        match listed.is_some_and(|l| l.contains("\"detente ")) {
            true => Install::Cargo,
            false => Install::Binary(exe.to_owned()),
        }
    }

    /// The command that updates it, when that is another program's to do.
    pub fn command(&self) -> Option<String> {
        match self {
            Install::Homebrew { cask: false, .. } => Some("brew upgrade detente".into()),
            Install::Homebrew { cask: true, .. } => Some("brew upgrade --cask detente".into()),
            Install::Cargo => Some("cargo install detente --locked".into()),
            Install::App(_) | Install::Binary(_) => None,
        }
    }

    /// Whether [`Install::update`] can do it: not for cargo, which builds for minutes and
    /// needs its toolchain, nor where `release` has no file for this machine.
    pub fn updates(&self, release: &Release) -> bool {
        match self {
            Install::Homebrew { .. } => true,
            Install::Cargo => false,
            Install::App(_) | Install::Binary(_) => self.asset(release).is_some(),
        }
    }

    /// The file of `release` that replaces it.
    fn asset<'a>(&self, release: &'a Release) -> Option<&'a Asset> {
        let version = release.version;
        let name = match self {
            Install::App(_) => format!("Detente-v{version}.zip"),
            Install::Binary(_) => format!("detente-{version}-{}.tar.gz", target()?),
            _ => return None,
        };
        release.assets.iter().find(|a| a.name == name)
    }

    /// Updates it to `release`, saying how far the download is to the [`Wait`] this runs in.
    /// Answers with the executable to start in place of `exe`, the one running.
    pub fn update(&self, exe: &Path, release: &Release) -> Result<PathBuf, String> {
        let wait = Wait::current().unwrap_or_default();
        self.update_with(exe, release, &wait, &download)
    }

    /// [`Install::update`], fetching files with `download`.
    fn update_with(
        &self,
        exe: &Path,
        release: &Release,
        wait: &Wait,
        download: &Download,
    ) -> Result<PathBuf, String> {
        crate::ui_thread::waits("an update");
        let version = release.version;
        match self {
            Install::Homebrew { brew, cask } => {
                run(Command::new(brew).arg("update"))?;
                let kind = if *cask { "--cask" } else { "--formula" };
                run(Command::new(brew).args(["upgrade", kind, "detente"]))?;
                // The formula's executable is in a directory of its version, which is gone.
                let started = match cask {
                    true => exe.to_owned(),
                    false => brew.with_file_name("detente"),
                };
                match version_of(&started)? >= version {
                    true => Ok(started),
                    false => Err(format!(
                        "Homebrew does not have detente {version} yet: try again later"
                    )),
                }
            }
            Install::Cargo => Err("run `cargo install detente --locked`".into()),
            Install::App(place) | Install::Binary(place) => {
                let asset = (self.asset(release))
                    .ok_or_else(|| format!("detente {version} has no file for this machine"))?;
                let beside = place.parent().ok_or("detente is in no directory")?;
                let work = Work::new(beside)?;
                let archive = work.0.join("download");
                download(asset, &archive, wait)?;
                if wait.is_cancelled() {
                    return Err(CANCELLED.into());
                }
                let new = work.0.join("new");
                std::fs::create_dir(&new).map_err(|e| format!("{}: {e}", new.display()))?;
                let is_app = matches!(self, Install::App(_));
                match is_app {
                    // Keeps what a zip of a bundle holds beyond its files.
                    true => run(Command::new("ditto")
                        .args(["-x", "-k"])
                        .args([&archive, &new]))?,
                    false => run(Command::new("tar")
                        .arg("-xzf")
                        .arg(&archive)
                        .arg("-C")
                        .arg(&new)
                        .arg("detente"))?,
                };
                let new = new.join(if is_app { "Detente.app" } else { "detente" });
                let inside = Path::new(if is_app { "Contents/MacOS/detente" } else { "" });
                // It may not run here, e.g. for want of a library.
                let found = version_of(&joined(&new, inside))?;
                if found != version {
                    return Err(format!("the file of detente {version} is detente {found}"));
                }
                swap(&new, place, &work.0.join("old"))?;
                Ok(joined(place, inside))
            }
        }
    }
}

/// `path` with `inside` under it, when it is not empty: joining an empty path adds a slash.
fn joined(path: &Path, inside: &Path) -> PathBuf {
    match inside.as_os_str().is_empty() {
        true => path.to_owned(),
        false => path.join(inside),
    }
}

/// Fetches a release's file to a path.
type Download = dyn Fn(&Asset, &Path, &Wait) -> Result<(), String>;

/// The target the release's executable for this machine was built for.
fn target() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some("aarch64-apple-darwin"),
        ("macos", "x86_64") => Some("x86_64-apple-darwin"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-gnu"),
        ("linux", "x86_64") => Some("x86_64-unknown-linux-gnu"),
        _ => None,
    }
}

/// A directory to work in beside what is replaced, so that moving there is a rename; removed
/// when dropped.
struct Work(PathBuf);

/// What a [`Work`]'s name starts with, before the id of its process.
const WORK: &str = ".detente-update-";

/// Removes the [`Work`]s in `beside` that were left by a process that was killed, as by ctrl-c.
fn clear_left(beside: &Path) {
    for entry in std::fs::read_dir(beside).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let of = (name.to_str().and_then(|name| name.strip_prefix(WORK)))
            .and_then(|id| id.parse::<u32>().ok());
        if of.is_some_and(|id| id == std::process::id() || !runs(id)) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Whether process `id` runs.
#[cfg(unix)]
fn runs(id: u32) -> bool {
    use rustix::process::{Pid, test_kill_process};

    let id = i32::try_from(id).ok().and_then(Pid::from_raw);
    id.is_some_and(|id| test_kill_process(id) != Err(rustix::io::Errno::SRCH))
}

#[cfg(not(unix))]
fn runs(_: u32) -> bool {
    true
}

impl Work {
    fn new(beside: &Path) -> Result<Work, String> {
        clear_left(beside);
        let dir = beside.join(format!("{WORK}{}", std::process::id()));
        std::fs::create_dir(&dir)
            .map_err(|e| format!("cannot write to {}: {e}", beside.display()))?;
        Ok(Work(dir))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Puts `new` at `place`, whose file or directory goes to `old`; on a failure that comes back.
fn swap(new: &Path, place: &Path, old: &Path) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("could not replace {}: {e}", place.display());
    std::fs::rename(place, old).map_err(failed)?;
    std::fs::rename(new, place).map_err(|error| {
        let _ = std::fs::rename(old, place);
        failed(error)
    })
}

/// Runs `command`, failing with the end of what it said.
fn run(command: &mut Command) -> Result<String, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let out = (command.stdin(std::process::Stdio::null()).output())
        .map_err(|e| format!("could not run {program}: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let lines: Vec<&str> = said.lines().filter(|l| !l.trim().is_empty()).collect();
    let last = lines[lines.len().saturating_sub(5)..].join("\n");
    Err(format!("{program} failed ({}): {last}", out.status))
}

/// The version the detente at `exe` says it is.
fn version_of(exe: &Path) -> Result<Version, String> {
    let said = run(Command::new(exe).arg("--version"))?;
    (said.split_whitespace().last().and_then(Version::parse))
        .ok_or_else(|| format!("{} said no version", exe.display()))
}

/// Downloads `asset` to `to`, failing unless it is what GitHub says it is.
fn download(asset: &Asset, to: &Path, wait: &Wait) -> Result<(), String> {
    let mut response = crate::github::agent()
        .get(&asset.url)
        .config()
        .timeout_global(Some(Duration::from_secs(30 * 60)))
        .build()
        .header("User-Agent", concat!("detente/", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| crate::github::unreached_for(&e))?;
    if !response.status().is_success() {
        return Err(format!("GitHub answered {}", response.status()));
    }
    let size = response.body().content_length();
    let from = response.body_mut().with_config().limit(LARGEST).reader();
    keep(from, size, asset, to, wait)
}

/// Writes the `size` bytes of `from` to `to`, checking them against `asset`'s SHA-256.
fn keep(
    mut from: impl std::io::Read,
    size: Option<u64>,
    asset: &Asset,
    to: &Path,
    wait: &Wait,
) -> Result<(), String> {
    let expected = (asset.sha256.as_deref())
        .ok_or_else(|| format!("GitHub gives no checksum for {}", asset.name))?;
    let failed = |e: std::io::Error| format!("could not download {}: {e}", asset.name);
    let mut file = std::fs::File::create(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut sum = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buffer = vec![0; 256 << 10];
    let mut got = 0u64;
    loop {
        if wait.is_cancelled() {
            return Err(CANCELLED.into());
        }
        let n = from.read(&mut buffer).map_err(failed)?;
        if n == 0 {
            break;
        }
        sum.update(&buffer[..n]);
        file.write_all(&buffer[..n]).map_err(failed)?;
        got += n as u64;
        wait.say(match size.filter(|size| *size > 0) {
            Some(size) => format!("{}%, {} MiB", got * 100 / size, got >> 20),
            None => format!("{} MiB", got >> 20),
        });
    }
    let sum: String = (sum.finish().as_ref().iter())
        .map(|b| format!("{b:02x}"))
        .collect();
    match sum == expected {
        true => Ok(()),
        false => Err(format!(
            "{} is not the file GitHub lists: its SHA-256 differs",
            asset.name
        )),
    }
}

/// The file this program was started from, or `detente` on `PATH` once an upgrade removed it.
/// The first call, at the start, reads it: Linux names a file replaced since "... (deleted)".
pub fn program() -> PathBuf {
    static STARTED: OnceLock<Option<PathBuf>> = OnceLock::new();
    present(
        STARTED
            .get_or_init(|| std::env::current_exe().ok())
            .as_deref(),
    )
}

fn present(started: Option<&Path>) -> PathBuf {
    started
        .filter(|exe| exe.is_file())
        .unwrap_or(Path::new("detente"))
        .to_owned()
}

/// Starts `exe` on each of `folders`, or on none, once this process has ended.
#[cfg(unix)]
pub fn start_after(exe: &Path, folders: &[PathBuf]) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt as _;

    (starting(std::process::id(), exe, folders)
        .process_group(0)
        .spawn())
    .map(drop)
}

/// The command that waits for process `ended`, then starts `exe` on `folders`. With folders the
/// app is started without a window first, by a command that returns once it answers: `exe` on a
/// folder is the app itself when none runs, and the next folder would wait for it to quit.
#[cfg(unix)]
fn starting(ended: u32, exe: &Path, folders: &[PathBuf]) -> Command {
    use std::process::Stdio;

    // One that ended but was not waited for, as by an agent that started it, is still there.
    const SCRIPT: &str = "while kill -0 \"$0\" 2>/dev/null; do
    case $(ps -o stat= -p \"$0\" 2>/dev/null) in Z*) break;; esac
    sleep 0.1
done
exe=$1; shift
[ $# -gt 0 ] || exec \"$exe\"
\"$exe\" agent get_layout
for folder; do \"$exe\" \"$folder\"; done";
    let mut command = Command::new("sh");
    command
        .args(["-c", SCRIPT, &ended.to_string()])
        .arg(exe)
        .args(folders)
        // Not a repository, so that without a folder the welcome page shows.
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// What the app remembers of its checks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    /// When GitHub was asked last, in unix seconds.
    pub checked: i64,
    /// The version the user chose to ignore, and those before it.
    pub ignored: Option<String>,
}

impl Seen {
    /// Whether to look again at `now`. A clock set back does not stop the checks.
    pub fn due(&self, now: i64) -> bool {
        !(0..EVERY_SECS).contains(&(now - self.checked))
    }

    /// Whether the user chose to ignore `version`.
    pub fn ignores(&self, version: Version) -> bool {
        let ignored = self.ignored.as_deref().and_then(Version::parse);
        ignored.is_some_and(|ignored| version <= ignored)
    }

    /// Where it is kept: `update.json` beside the other files of the app's state.
    pub fn path() -> Option<PathBuf> {
        crate::recent::path().map(|p| p.with_file_name("update.json"))
    }

    pub fn load(path: &Path) -> Seen {
        (std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let failed = |e: std::io::Error| format!("{}: {e}", path.display());
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(failed)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let partial = path.with_extension("json.partial");
        std::fs::write(&partial, text).map_err(failed)?;
        std::fs::rename(&partial, path).map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn versions_order_as_numbers_with_builds_between_releases_before_the_next() {
        let order = [
            "0.9.10",
            "0.12.1",
            "0.12.2-dev",
            "0.12.2",
            "0.13.0",
            "1.0.0",
        ];
        assert!(order.map(version).is_sorted_by(|a, b| a < b));
        assert_eq!(version("v0.12.1"), version("0.12.1"));
        assert_eq!(version("0.12.1+linux"), version("0.12.1"));
        assert_eq!(version("v0.12.2-dev").to_string(), "0.12.2-dev");
        for no in ["", "v", "1", "1.2", "1.2.3.4", "1.2.x", "latest", "1.2.3-"] {
            assert_eq!(Version::parse(no), None, "{no}");
        }
        assert!(Version::running().is_some());
    }

    #[test]
    fn only_newer_releases_are_listed_newest_first() {
        let release = |tag: &str| {
            json!({
                "tag_name": tag, "body": format!("notes of {tag}"), "html_url": "https://page",
                "assets": [{
                    "name": "a.zip", "browser_download_url": "https://a", "digest": "sha256:AB",
                }],
            })
        };
        let mut draft = release("v0.15.0");
        draft["draft"] = true.into();
        let mut pre = release("v0.16.0");
        pre["prerelease"] = true.into();
        let listed = json!([
            draft,
            pre,
            release("v0.17.0-rc.1"),
            release("nightly"),
            release("v0.12.2"),
            release("v0.13.0"),
            release("v0.12.1"),
        ]);
        let found = newer(&listed, version("0.12.1"));
        let versions: Vec<String> = found.iter().map(|r| r.version.to_string()).collect();
        assert_eq!(versions, ["0.13.0", "0.12.2"]);
        assert_eq!(found[0].notes, "notes of v0.13.0");
        assert_eq!(found[0].assets[0].sha256.as_deref(), Some("ab"));
        // A build made after 0.12.1 is behind 0.12.2.
        assert_eq!(newer(&listed, version("0.12.2-dev")).len(), 2);
        assert!(newer(&json!({"message": "no"}), version("0.1.0")).is_empty());
    }

    #[test]
    fn how_it_was_installed_is_told_by_where_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let prefix = dir.path().join("brew");
        let of = |exe: &str| Install::among(Path::new(exe), std::slice::from_ref(&prefix));
        let formula = of("/home/linuxbrew/.linuxbrew/Cellar/detente/0.12.1/bin/detente");
        let brew = PathBuf::from("/home/linuxbrew/.linuxbrew/bin/brew");
        assert_eq!(formula, Install::Homebrew { brew, cask: false });
        assert_eq!(formula.command().unwrap(), "brew upgrade detente");

        let app = "/Applications/Detente.app/Contents/MacOS/detente";
        assert_eq!(of(app), Install::App("/Applications/Detente.app".into()));
        std::fs::create_dir_all(prefix.join("Caskroom/detente")).unwrap();
        let brew = prefix.join("bin/brew");
        assert_eq!(of(app), Install::Homebrew { brew, cask: true });
        assert_eq!(of(app).command().unwrap(), "brew upgrade --cask detente");

        let exe = dir.path().join("cargo/bin/detente");
        let exe = exe.to_str().unwrap();
        assert_eq!(of(exe), Install::Binary(exe.into()));
        assert_eq!(of(exe).command(), None);
        std::fs::create_dir_all(dir.path().join("cargo")).unwrap();
        let listed = "[v1]\n\"detente 0.12.1 (registry)\" = [\"detente\"]\n";
        std::fs::write(dir.path().join("cargo/.crates.toml"), listed).unwrap();
        assert_eq!(of(exe), Install::Cargo);
    }

    /// A program that says it is detente `version`.
    #[cfg(unix)]
    fn program(path: &Path, version: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        script(path, &format!("echo detente {version}"));
    }

    /// Writes shell script `text` at `path` and runs it, without arguments, until it starts: a
    /// program another test is starting has the file open for writing for a moment too.
    #[cfg(unix)]
    fn script(path: &Path, text: &str) {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::write(path, format!("#!/bin/sh\n{text}\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let busy = std::io::ErrorKind::ExecutableFileBusy;
        while (Command::new(path).output()).is_err_and(|error| error.kind() == busy) {
            std::thread::yield_now();
        }
    }

    #[cfg(unix)]
    fn release_with(names: &[String]) -> Release {
        let asset = |name: &String| Asset {
            name: name.clone(),
            url: String::new(),
            sha256: None,
        };
        Release {
            version: version("9.9.9"),
            notes: String::new(),
            url: String::new(),
            assets: names.iter().map(asset).collect(),
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_executable_is_replaced_by_the_release_s_once_that_runs() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("bin/detente");
        program(&exe, "0.1.0");
        let install = Install::Binary(exe.clone());
        let Some(target) = target() else { return };
        let release = release_with(&[format!("detente-9.9.9-{target}.tar.gz")]);
        assert!(install.updates(&release));
        assert!(!install.updates(&release_with(&["detente-9.9.9-other.tar.gz".into()])));
        let packed = |version: &str| {
            let new = dir.path().join(version);
            program(&new.join("detente"), version);
            move |_: &Asset, to: &Path, _: &Wait| {
                run(Command::new("tar")
                    .arg("-czf")
                    .arg(to)
                    .arg("-C")
                    .arg(&new)
                    .arg("detente"))
                .map(drop)
            }
        };
        let update =
            |download: &Download| install.update_with(&exe, &release, &Wait::default(), download);

        // What is not the release, or was cancelled, or did not come leaves the one there is.
        let wrong = update(&packed("9.9.8")).unwrap_err();
        assert_eq!(wrong, "the file of detente 9.9.9 is detente 9.9.8");
        assert_eq!(update(&|_, _, _| Err("no".into())), Err("no".into()));
        assert_eq!(version_of(&exe).unwrap(), version("0.1.0"));

        assert_eq!(update(&packed("9.9.9")), Ok(exe.clone()));
        assert_eq!(version_of(&exe).unwrap(), version("9.9.9"));
        let left: Vec<_> = std::fs::read_dir(dir.path().join("bin")).unwrap().collect();
        assert_eq!(left.len(), 1, "{left:?}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_is_replaced_by_the_release_s() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Applications/Detente.app");
        let inside = "Contents/MacOS/detente";
        program(&app.join(inside), "0.1.0");
        std::fs::write(app.join("Contents/old"), "").unwrap();
        let new = dir.path().join("new/Detente.app");
        program(&new.join(inside), "9.9.9");
        let download = move |_: &Asset, to: &Path, _: &Wait| {
            run(Command::new("ditto")
                .args(["-c", "-k", "--keepParent"])
                .arg(&new)
                .arg(to))
            .map(drop)
        };
        let release = release_with(&["Detente-v9.9.9.zip".into()]);
        let install = Install::App(app.clone());
        let exe = app.join(inside);
        let updated = install.update_with(&exe, &release, &Wait::default(), &download);
        assert_eq!(updated, Ok(exe.clone()));
        assert_eq!(version_of(&exe).unwrap(), version("9.9.9"));
        assert!(!app.join("Contents/old").exists());
    }

    #[cfg(unix)]
    #[test]
    fn what_a_killed_update_left_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let mut ended = Command::new("true").spawn().unwrap();
        ended.wait().unwrap();
        let mut runs = Command::new("sleep").arg("60").spawn().unwrap();
        let own = std::process::id();
        let work = |id: &str| d.join(format!("{WORK}{id}"));
        let (left, other) = (work(&ended.id().to_string()), work(&runs.id().to_string()));
        for dir in [&left, &other, &work(&own.to_string()), &work("mine")] {
            std::fs::create_dir(dir).unwrap();
            std::fs::write(dir.join("download"), "x").unwrap();
        }
        let begun = Work::new(d).unwrap();
        assert!(!left.exists());
        assert_eq!(std::fs::read_dir(&begun.0).unwrap().count(), 0);
        assert!(other.join("download").exists(), "one that is under way");
        assert!(work("mine").exists(), "not one of these");
        drop(begun);
        assert!(!work(&own.to_string()).exists());
        runs.kill().unwrap();
        runs.wait().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn homebrew_updates_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let exe = dir.path().join("Cellar/detente/0.1.0/bin/detente");
        program(&exe, "0.1.0");
        program(&bin.join("detente"), "0.1.0");
        let brew = bin.join("brew");
        let install = Install::of(&exe);
        assert_eq!(
            install,
            Install::Homebrew {
                brew: brew.clone(),
                cask: false
            }
        );
        let brew_does = |text: &str| {
            script(&brew, text);
            install.update(&exe, &release_with(&[]))
        };
        let error = brew_does("echo no such tap >&2; exit 1").unwrap_err();
        assert!(error.ends_with("no such tap"), "{error}");
        let error = brew_does("exit 0").unwrap_err();
        assert!(error.contains("does not have detente 9.9.9 yet"), "{error}");
        let new = "[ \"$*\" = 'upgrade --formula detente' ] || exit 0
printf '#!/bin/sh\\necho detente 9.9.9\\n' > \"$(dirname \"$0\")/detente\"";
        assert_eq!(brew_does(new), Ok(bin.join("detente")));
    }

    #[test]
    fn a_download_that_is_not_the_file_listed_fails() {
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("a");
        let mut asset = Asset {
            name: "a.zip".into(),
            url: String::new(),
            // Of "abc".
            sha256: Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into()),
        };
        let wait = Wait::default();
        assert_eq!(keep(&b"abc"[..], Some(3), &asset, &to, &wait), Ok(()));
        assert_eq!(std::fs::read(&to).unwrap(), b"abc");
        assert_eq!(wait.progress().as_deref(), Some("100%, 0 MiB"));
        let error = keep(&b"abd"[..], None, &asset, &to, &wait).unwrap_err();
        assert!(error.contains("SHA-256 differs"), "{error}");
        wait.cancel();
        let ended = keep(&b"abc"[..], None, &asset, &to, &wait);
        assert_eq!(ended, Err(CANCELLED.into()));
        asset.sha256 = None;
        let error = keep(&b"abc"[..], None, &asset, &to, &Wait::default()).unwrap_err();
        assert!(error.contains("no checksum"), "{error}");
    }

    #[test]
    fn what_cannot_be_put_in_place_leaves_the_old() {
        let dir = tempfile::tempdir().unwrap();
        let (place, old) = (dir.path().join("a"), dir.path().join("old"));
        std::fs::write(&place, "old").unwrap();
        assert!(swap(&dir.path().join("missing"), &place, &old).is_err());
        assert_eq!(std::fs::read_to_string(&place).unwrap(), "old");
    }

    #[cfg(unix)]
    #[test]
    fn it_starts_on_each_folder_once_the_old_one_ended() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("detente");
        program(&exe, "9.9.9");
        let log = dir.path().join("log");
        // On a folder it stays, as the app, unless one answers.
        let script = format!(
            "#!/bin/sh\necho \"$# $1\" >> '{0}'\n\
             case $1 in agent) touch '{0}.runs';; /*) [ -e '{0}.runs' ] || sleep 60;; esac\n",
            log.display()
        );
        std::fs::write(&exe, script).unwrap();
        // It ended, and nothing waited for it.
        let mut old = Command::new("true").spawn().unwrap();
        let ended = old.id();
        let started = |folders: &[&str]| {
            let folders: Vec<PathBuf> = folders.iter().map(PathBuf::from).collect();
            assert!((starting(ended, &exe, &folders).status().unwrap()).success());
            let said = std::fs::read_to_string(&log).unwrap();
            std::fs::remove_file(&log).unwrap();
            said
        };
        assert_eq!(started(&["/a b", "/c"]), "2 agent\n1 /a b\n1 /c\n");
        assert_eq!(started(&[]), "0 \n");
        old.wait().unwrap();
    }

    #[test]
    fn a_check_is_due_a_day_after_the_last() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state/update.json");
        assert_eq!(Seen::load(&path), Seen::default());
        let now = 1_800_000_000;
        assert!(Seen::default().due(now));
        let seen = Seen {
            checked: now,
            ignored: Some("0.13.0".into()),
        };
        seen.save(&path).unwrap();
        assert_eq!(Seen::load(&path), seen);
        assert!(!seen.due(now + EVERY_SECS - 1));
        assert!(seen.due(now + EVERY_SECS));
        assert!(seen.due(now - 1));
        assert!(seen.ignores(version("0.13.0")) && seen.ignores(version("0.12.9")));
        assert!(!seen.ignores(version("0.13.1")));
        assert!(!Seen::default().ignores(version("0.13.0")));
    }
}
