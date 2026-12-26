//! Starting an agent in the system's terminal (AGENT-11): the script it runs, and the terminal
//! that runs it.

use std::path::Path;
use std::process::Command;

use crate::rebase::quoted;

/// Names the session `detente mcp` and `detente agent` are part of (AGENT-10).
pub const SESSION_ENV: &str = "DETENTE_SESSION";

/// The terminals looked for on Linux, in order, each with what goes before the command it runs.
#[cfg(any(not(target_os = "macos"), test))]
const TERMINALS: &[(&str, &[&str])] = &[
    ("xdg-terminal-exec", &[]),
    ("x-terminal-emulator", &["-e"]),
    ("ghostty", &["-e"]),
    ("kitty", &[]),
    ("alacritty", &["-e"]),
    ("wezterm", &["start", "--"]),
    ("foot", &[]),
    ("ptyxis", &["--"]),
    ("gnome-terminal", &["--"]),
    ("konsole", &["-e"]),
    ("xfce4-terminal", &["-x"]),
    ("xterm", &["-e"]),
];

/// The `sh` script that runs `command` in `dir` as session `session`: in the user's shell, so
/// with the `PATH` and aliases of their terminals, which stays when the command ends.
pub fn script(dir: &Path, session: &str, command: &str) -> String {
    format!(
        "cd {} || exit 1\nexport {SESSION_ENV}={}\n\"${{SHELL:-sh}}\" -ic {}\nexec \"${{SHELL:-sh}}\"\n",
        quoted(&dir.to_string_lossy()),
        quoted(session),
        quoted(command),
    )
}

/// The `sh` script that starts the user's shell in `dir`.
pub fn shell(dir: &Path) -> String {
    format!(
        "cd {} || exit 1\nexec \"${{SHELL:-sh}}\"\n",
        quoted(&dir.to_string_lossy())
    )
}

/// The `sh` script that runs `command` in `dir`, in the user's shell, and ends with it.
pub fn once(dir: &Path, command: &str) -> String {
    format!(
        "cd {} || exit 1\nexec \"${{SHELL:-sh}}\" -ic {}\n",
        quoted(&dir.to_string_lossy()),
        quoted(command)
    )
}

/// The command line of `terminal` that runs `script`: a program, with the arguments it takes
/// before a command unless it is one known here. When empty, `usual` (`$TERMINAL`), else the
/// first known one `installed`.
#[cfg(any(not(target_os = "macos"), test))]
fn line(
    terminal: &str,
    usual: Option<&str>,
    installed: impl Fn(&str) -> bool,
    script: &str,
) -> Result<Vec<String>, String> {
    let chosen = match terminal.trim() {
        "" => usual.map(str::trim).filter(|usual| !usual.is_empty()),
        terminal => Some(terminal),
    };
    let chosen = match chosen {
        Some(chosen) => chosen,
        None => (TERMINALS.iter().map(|(name, _)| *name))
            .find(|name| installed(name))
            .ok_or("no terminal was found: name one as `[agent] terminal` in the settings")?,
    };
    let mut line: Vec<String> = chosen.split_whitespace().map(str::to_owned).collect();
    if let [program] = line.as_slice() {
        let name = Path::new(program).file_name().unwrap_or_default();
        let before = (TERMINALS.iter()).find(|(known, _)| name == *known);
        let before = before.map_or(&["-e"][..], |(_, before)| before);
        line.extend(before.iter().map(|arg| (*arg).to_owned()));
    }
    line.extend(["sh".into(), "-c".into(), script.into()]);
    Ok(line)
}

/// Whether `program` is in a directory of `PATH`.
#[cfg(any(not(target_os = "macos"), test))]
fn installed(program: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|dir| dir.join(program).is_file())
}

/// Opens `terminal` (the setting; empty: the system's) running `script`.
#[cfg(not(target_os = "macos"))]
pub fn open(terminal: &str, script: &str) -> Result<(), String> {
    let usual = std::env::var("TERMINAL").ok();
    let line = line(terminal, usual.as_deref(), installed, script)?;
    let mut command = Command::new(&line[0]);
    command.args(&line[1..]);
    spawn(command, &line[0])
}

/// Opens `terminal` (the setting, an application's name; empty: the one that opens `.command`
/// files) running `script`.
#[cfg(target_os = "macos")]
pub fn open(terminal: &str, script: &str) -> Result<(), String> {
    let file = write_script(&std::env::temp_dir(), script).map_err(|e| e.to_string())?;
    let mut command = Command::new("open");
    if !terminal.trim().is_empty() {
        command.args(["-a", terminal.trim()]);
    }
    let done = command.arg(&file).output().map_err(|e| e.to_string())?;
    match done.status.success() {
        true => Ok(()),
        false => {
            let _ = std::fs::remove_file(&file);
            Err(String::from_utf8_lossy(&done.stderr).trim().to_owned())
        }
    }
}

/// Writes `script` to a new file in `dir` that a terminal runs, and which removes itself.
#[cfg(any(target_os = "macos", all(test, unix)))]
fn write_script(dir: &Path, script: &str) -> std::io::Result<std::path::PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    static WRITTEN: AtomicU64 = AtomicU64::new(0);
    let nth = WRITTEN.fetch_add(1, Ordering::Relaxed);
    let file = dir.join(format!(
        "detente-agent-{}-{nth}.command",
        std::process::id()
    ));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true).mode(0o700);
    write!(
        options.open(&file)?,
        "#!/bin/sh\nrm -f \"$0\"\nclear\n{script}"
    )?;
    Ok(file)
}

#[cfg(not(target_os = "macos"))]
fn spawn(mut command: Command, program: &str) -> Result<(), String> {
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("could not start {program}: {e}"))?;
    // Waited for, so that it does not stay as a zombie once it is closed.
    std::thread::spawn(move || drop(child.wait()));
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn the_script_runs_the_command_in_the_repository_as_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("it's a repo");
        std::fs::create_dir(&repo).unwrap();
        let command = "printf '%s|%s' \"$DETENTE_SESSION\" \"$(pwd -P)\" > ran";
        let done = Command::new("sh")
            .args(["-c", &script(&repo, "o'r 2", command)])
            .env("SHELL", "/bin/sh")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(done.status.success(), "{done:?}");
        let ran = std::fs::read_to_string(repo.join("ran")).unwrap();
        let root = std::fs::canonicalize(&repo).unwrap();
        assert_eq!(ran, format!("o'r 2|{}", root.display()));

        let gone = script(&dir.path().join("gone"), "s", "touch ran");
        let done = Command::new("sh").args(["-c", &gone]).output().unwrap();
        assert_eq!(done.status.code(), Some(1), "not run elsewhere");
    }

    #[test]
    fn a_shell_or_a_command_is_started_in_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("it's a folder");
        std::fs::create_dir(&folder).unwrap();
        let ran = |script: String| {
            let mut child = Command::new("sh")
                .args(["-c", &script])
                .env("SHELL", "/bin/sh")
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap();
            use std::io::Write;
            // A command given to the shell started; the other ends without reading it.
            let _ = child.stdin.take().unwrap().write_all(b"pwd -P\n");
            String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
        };
        let root = std::fs::canonicalize(&folder).unwrap();
        assert_eq!(ran(shell(&folder)).trim(), root.to_string_lossy());
        let said = ran(once(&folder, "printf '%s' \"in $(pwd -P)\""));
        assert_eq!(said, format!("in {}", root.display()));
    }

    #[test]
    fn the_terminal_is_the_setting_s_else_the_usual_else_one_installed() {
        let only = |name: &'static str| move |of: &str| of == name;
        let line = |terminal, usual, installed: &'static str| {
            line(terminal, usual, only(installed), "S").map(|line| line.join(" "))
        };
        assert_eq!(line("", None, "konsole").unwrap(), "konsole -e sh -c S");
        assert_eq!(
            line("", Some("/usr/bin/kitty"), "konsole").unwrap(),
            "/usr/bin/kitty sh -c S"
        );
        assert_eq!(
            line("wezterm", Some("kitty"), "").unwrap(),
            "wezterm start -- sh -c S"
        );
        assert_eq!(line("other", None, "").unwrap(), "other -e sh -c S");
        assert_eq!(
            line("tmux new-window", None, "").unwrap(),
            "tmux new-window sh -c S",
            "with arguments, as it is"
        );
        assert!(line("", Some(" "), "").unwrap_err().contains("[agent]"));
        assert!(installed("sh") && !installed("no-such-terminal"));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_terminal_is_started_with_the_script() {
        let dir = tempfile::tempdir().unwrap();
        let ran = dir.path().join("ran");
        let script = format!("echo \"$KIND\" > {0}.new && mv {0}.new {0}", ran.display());
        open("env KIND=terminal", &script).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !ran.exists() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(std::fs::read_to_string(&ran).unwrap(), "terminal\n");
        let error = open("no-such-terminal", "").unwrap_err();
        assert!(error.starts_with("could not start no-such-terminal: "));
    }

    #[test]
    fn a_script_s_file_runs_once() {
        let dir = tempfile::tempdir().unwrap();
        let file = write_script(dir.path(), "echo ran\n").unwrap();
        let other = write_script(dir.path(), "").unwrap();
        assert_ne!(file, other);
        // A process another test starts has the file open for writing too until it runs.
        let done = loop {
            match Command::new(&file).env("TERM", "dumb").output() {
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    std::thread::yield_now();
                }
                done => break done.unwrap(),
            }
        };
        assert!(String::from_utf8_lossy(&done.stdout).ends_with("ran\n"));
        assert!(!file.exists());
    }
}
