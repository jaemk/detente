//! `detente update` (CLI-18): the newer release the window offers (WORKSP-16), from a terminal.

use std::io::{BufRead, IsTerminal as _, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use detente_core::update::{self, Install, RELEASES_URL, Release, Version};
use detente_core::wait::Wait;

#[derive(Debug, clap::Args)]
pub struct Args {
    /// Print whether there is a newer release, and change nothing.
    #[arg(long)]
    check: bool,
    /// Update without asking.
    #[arg(short, long)]
    yes: bool,
    /// The release to update to (e.g. 0.18.0), instead of the latest. Not one that is older.
    #[arg(long, value_name = "VERSION", value_parser = released)]
    to: Option<Version>,
}

/// The release `text` names.
fn released(text: &str) -> Result<Version, String> {
    (Version::parse(text).filter(|v| v.is_release()))
        .ok_or_else(|| "not a release like 0.18.0".to_owned())
}

/// The detente that is updated, and what updating it takes.
struct Running<'a> {
    version: Version,
    install: Install,
    /// The releases newer than it, newest first.
    newer: &'a dyn Fn() -> Result<Vec<Release>, String>,
    /// Installs the release.
    update: &'a dyn Fn(&Release) -> Result<(), String>,
    /// Whether an app answers, which goes on as the version it was started as.
    open: &'a dyn Fn() -> bool,
    /// Whether there is a terminal to ask at.
    asks: bool,
}

pub fn run(args: &Args) -> Result<(), String> {
    let exe = update::program();
    // Homebrew has a link to it on the `PATH`.
    let exe = exe.canonicalize().unwrap_or(exe);
    let install = Install::of(&exe);
    let update = |release: &Release| match &install {
        Install::Cargo => {
            let mut command = cargo(&exe, release.version);
            match command.status() {
                Ok(status) if status.success() => Ok(()),
                Ok(status) => Err(format!("{} failed ({status})", shown(&command))),
                Err(error) => Err(format!("could not run cargo: {error}")),
            }
        }
        install => {
            let wait = Wait::default();
            while_saying(&wait, || {
                wait.during(|| install.update(&exe, release)).map(drop)
            })
        }
    };
    let running = Running {
        version: Version::running().ok_or("this build has no version")?,
        install: install.clone(),
        newer: &|| crate::say::while_reading("the releases", update::check),
        update: &update,
        open: &open,
        asks: std::io::stdin().is_terminal(),
    };
    let how = |release: &Release| how(&install, &exe, release.version);
    let (mut input, mut out) = (std::io::stdin().lock(), std::io::stdout().lock());
    update_with(args, &running, &how, &mut input, &mut out)
}

/// Updates `running` as `args` say, asking on `input` and `out` first; `how` says what another
/// program does for a release.
fn update_with(
    args: &Args,
    running: &Running,
    how: &dyn Fn(&Release) -> Option<String>,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> Result<(), String> {
    let current = running.version;
    let mut say = |text: String| {
        (out.write_all(text.as_bytes()).and_then(|()| out.flush()))
            .map_err(|e| format!("could not write to stdout: {e}"))
    };
    if let Some(to) = args.to
        && to < current
    {
        return Err(format!(
            "detente {current} is newer than {to}: an older one is not installed"
        ));
    }
    if args.to == Some(current) {
        return say(format!("detente {current} is the one installed\n"));
    }
    let releases = (running.newer)()?;
    let release = match args.to {
        Some(to) => (releases.iter().find(|r| r.version == to))
            .ok_or_else(|| format!("there is no release {to}: see {RELEASES_URL}"))?,
        None => match releases.first() {
            Some(latest) => latest,
            None => return say(format!("detente {current}: there is no newer release\n")),
        },
    };
    let (version, latest) = (release.version, releases[0].version);
    let page = format!("{RELEASES_URL}/tag/v{version}");
    if args.check {
        return say(format!(
            "detente {current}: {version} is there, see {page}\n"
        ));
    }
    match running.install {
        Install::Homebrew { .. } if version != latest => {
            return Err(format!(
                "Homebrew has the latest release only, which is {latest}"
            ));
        }
        Install::App(_) | Install::Binary(_) if !running.install.updates(release) => {
            return Err(format!(
                "detente {version} has no file for this machine: see {page}"
            ));
        }
        _ => {}
    }
    if !args.yes {
        if !running.asks {
            return Err("not at a terminal: --yes updates without asking".into());
        }
        let how = how(release).map_or(String::new(), |how| format!(" with {how}"));
        say(format!(
            "What changed: {page}\nUpdate detente {current} to {version}{how}? [y/N] "
        ))?;
        let mut answer = String::new();
        (input.read_line(&mut answer)).map_err(|e| format!("could not read the answer: {e}"))?;
        if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
            return say("not updated\n".into());
        }
    }
    (running.update)(release).map_err(|error| format!("not updated: {error}"))?;
    say(format!("updated detente {current} to {version}\n"))?;
    if (running.open)() {
        say(format!(
            "The detente that is open is still {current} until you quit it and start it again\n"
        ))?;
    }
    Ok(())
}

/// What another program does to update `install`, at `exe`, to `version`.
fn how(install: &Install, exe: &Path, version: Version) -> Option<String> {
    match install {
        Install::Cargo => Some(format!(
            "{}, which builds it for some minutes",
            shown(&cargo(exe, version))
        )),
        install => install.command().map(|command| format!("`{command}`")),
    }
}

/// The command that has cargo put `version` in place of `exe`, which it installed.
fn cargo(exe: &Path, version: Version) -> Command {
    let mut command = Command::new("cargo");
    command.args(["install", "detente", "--locked", "--version"]);
    command.arg(version.to_string());
    // ROOT/bin/detente
    if let Some(root) = exe.ancestors().nth(2) {
        command.arg("--root").arg(root);
    }
    if cfg!(not(feature = "gui")) {
        command.arg("--no-default-features");
    }
    command
}

/// `command` as it is typed.
fn shown(command: &Command) -> String {
    let words = std::iter::once(command.get_program()).chain(command.get_args());
    let words: Vec<String> = (words.map(|word| word.to_string_lossy()))
        .map(|word| shlex::try_quote(&word).map_or(word.to_string(), |quoted| quoted.into_owned()))
        .collect();
    format!("`{}`", words.join(" "))
}

/// Runs `work`, showing on a terminal's stderr how far `wait` is meanwhile.
fn while_saying<T>(wait: &Wait, work: impl FnOnce() -> T) -> T {
    if !std::io::stderr().is_terminal() {
        return work();
    }
    let (working, ended) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            use std::sync::mpsc::RecvTimeoutError::Timeout;

            // Goes to the start of the line and clears it.
            const AGAIN: &str = "\r\x1b[K";
            while ended.recv_timeout(Duration::from_millis(200)) == Err(Timeout) {
                let far = wait.progress().unwrap_or_default();
                let _ = write!(std::io::stderr(), "{AGAIN}updating... {far}");
            }
            let _ = write!(std::io::stderr(), "{AGAIN}");
        });
        // Dropped once it is done, or panics.
        let _working = working;
        work()
    })
}

/// Whether an app answers on the socket.
#[cfg(unix)]
fn open() -> bool {
    use detente_core::ipc::{self, Client};

    ipc::socket_path().is_ok_and(|path: PathBuf| Client::connect(&path).is_ok())
}

#[cfg(not(unix))]
fn open() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn release(text: &str) -> Release {
        Release {
            version: version(text),
            notes: String::new(),
            url: String::new(),
            assets: Vec::new(),
        }
    }

    fn brew() -> Install {
        Install::Homebrew {
            brew: "/opt/homebrew/bin/brew".into(),
            cask: false,
        }
    }

    /// What a run printed, how it ended, and the releases it installed.
    #[derive(Debug, PartialEq)]
    struct Ran {
        out: String,
        end: Result<(), String>,
        updated: Vec<String>,
    }

    /// Runs `detente update ARGS` as 0.18.0 with 0.19.0 and 0.20.0 out, answered with `typed`,
    /// or not at a terminal when `None`.
    fn ran(args: &[&str], install: Install, typed: Option<&str>) -> Ran {
        ran_with(args, install, typed, &["0.20.0", "0.19.0"], &|_| Ok(()))
    }

    fn ran_with(
        args: &[&str],
        install: Install,
        typed: Option<&str>,
        newer: &[&str],
        update: &dyn Fn(&Release) -> Result<(), String>,
    ) -> Ran {
        #[derive(clap::Parser)]
        struct Cli {
            #[command(flatten)]
            args: Args,
        }
        let args = std::iter::once("update").chain(args.iter().copied());
        let args = <Cli as clap::Parser>::try_parse_from(args).unwrap().args;
        let updated = RefCell::new(Vec::new());
        let running = Running {
            version: version("0.18.0"),
            install: install.clone(),
            newer: &|| Ok(newer.iter().map(|v| release(v)).collect()),
            update: &|release| {
                updated.borrow_mut().push(release.version.to_string());
                update(release)
            },
            open: &|| false,
            asks: typed.is_some(),
        };
        let how = |release: &Release| how(&install, Path::new("/c/bin/detente"), release.version);
        let mut out = Vec::new();
        let mut input = typed.unwrap_or_default().as_bytes();
        let end = update_with(&args, &running, &how, &mut input, &mut out);
        Ran {
            out: String::from_utf8(out).unwrap(),
            end,
            updated: updated.into_inner(),
        }
    }

    const PAGE: &str = "https://github.com/jaemk/detente/releases/tag/";

    #[test]
    fn it_asks_then_updates_to_the_latest() {
        let asked = format!(
            "What changed: {PAGE}v0.20.0\nUpdate detente 0.18.0 to 0.20.0 with `brew upgrade detente`? [y/N] "
        );
        for yes in ["y\n", "Yes\n"] {
            let ran = ran(&[], brew(), Some(yes));
            assert_eq!(
                ran.out,
                format!("{asked}updated detente 0.18.0 to 0.20.0\n")
            );
            assert_eq!((ran.end, ran.updated), (Ok(()), vec!["0.20.0".to_owned()]));
        }
        for no in ["n\n", "\n", ""] {
            let ran = ran(&[], brew(), Some(no));
            assert_eq!(ran.out, format!("{asked}not updated\n"));
            assert_eq!((ran.end, ran.updated), (Ok(()), vec![]));
        }
    }

    #[test]
    fn without_a_terminal_it_takes_yes() {
        let refused = ran(&[], brew(), None);
        let why = "not at a terminal: --yes updates without asking";
        assert_eq!((refused.end, refused.updated), (Err(why.into()), vec![]));
        let ran = ran(&["--yes"], brew(), None);
        assert_eq!(ran.out, "updated detente 0.18.0 to 0.20.0\n");
        assert_eq!(ran.updated, ["0.20.0"]);
    }

    #[test]
    fn a_check_changes_nothing() {
        let checked = ran(&["--check", "--yes"], Install::Cargo, None);
        let said = format!("detente 0.18.0: 0.20.0 is there, see {PAGE}v0.20.0\n");
        assert_eq!((checked.out, checked.end), (said, Ok(())));
        assert_eq!(checked.updated, Vec::<String>::new());
        let latest = ran_with(&["--yes"], brew(), None, &[], &|_| Ok(()));
        assert_eq!(latest.out, "detente 0.18.0: there is no newer release\n");
        assert_eq!((latest.end, latest.updated), (Ok(()), vec![]));
    }

    #[test]
    fn a_release_is_chosen_but_no_older_one() {
        let cargo = |args: &[&str]| ran(args, Install::Cargo, None);
        assert_eq!(cargo(&["-y", "--to", "v0.19.0"]).updated, ["0.19.0"]);
        let refused = [
            (
                "0.17.0",
                "detente 0.18.0 is newer than 0.17.0: an older one is not installed",
            ),
            (
                "0.19.5",
                "there is no release 0.19.5: see https://github.com/jaemk/detente/releases",
            ),
        ];
        for (to, why) in refused {
            let ran = cargo(&["-y", "--to", to]);
            assert_eq!((ran.end, ran.updated), (Err(why.into()), vec![]), "{to}");
        }
        let same = cargo(&["-y", "--to", "0.18.0"]);
        assert_eq!(same.out, "detente 0.18.0 is the one installed\n");
        assert_eq!(same.updated, Vec::<String>::new());
        // Homebrew installs what its formula says.
        let brewed = ran(&["-y", "--to", "0.19.0"], brew(), None);
        let why = "Homebrew has the latest release only, which is 0.20.0";
        assert_eq!((brewed.end, brewed.updated), (Err(why.into()), vec![]));
        for text in ["", "latest", "0.19", "0.19.0-dev", "../0.19.0"] {
            assert!(released(text).is_err(), "{text}");
        }
    }

    #[test]
    fn what_cannot_be_done_says_so() {
        // The releases here have no files.
        let ran = ran(&["-y"], Install::Binary("/x/detente".into()), None);
        let why = format!("detente 0.20.0 has no file for this machine: see {PAGE}v0.20.0");
        assert_eq!((ran.end, ran.updated), (Err(why), vec![]));
        let failed = ran_with(&["-y"], brew(), None, &["0.19.0"], &|_| {
            Err("no space".into())
        });
        assert_eq!(failed.end, Err("not updated: no space".into()));
        assert_eq!(failed.out, "");
    }

    #[test]
    fn an_open_app_is_told_of() {
        let running = Running {
            version: version("0.18.0"),
            install: brew(),
            newer: &|| Ok(vec![release("0.19.0")]),
            update: &|_| Ok(()),
            open: &|| true,
            asks: false,
        };
        let args = Args {
            check: false,
            yes: true,
            to: None,
        };
        let mut out = Vec::new();
        update_with(&args, &running, &|_| None, &mut "".as_bytes(), &mut out).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "updated detente 0.18.0 to 0.19.0\n\
             The detente that is open is still 0.18.0 until you quit it and start it again\n"
        );
    }

    #[test]
    fn cargo_installs_where_it_did() {
        let said = how(
            &Install::Cargo,
            Path::new("/my tools/bin/detente"),
            version("0.19.0"),
        );
        let features = match cfg!(feature = "gui") {
            true => "",
            false => " --no-default-features",
        };
        assert_eq!(
            said.unwrap(),
            format!(
                "`cargo install detente --locked --version 0.19.0 --root '/my tools'{features}`, \
                 which builds it for some minutes"
            )
        );
        assert_eq!(
            how(
                &Install::Binary("/x".into()),
                Path::new("/x"),
                version("0.19.0")
            ),
            None
        );
    }
}
