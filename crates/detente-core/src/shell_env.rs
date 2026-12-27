//! The environment of the user's shell (CLI-17), for an app that no shell started: the Dock,
//! desktop menus, and apps that start agents have a short `PATH`, on which there is no `gh`,
//! language server, or editor that the shell's startup files put there.

use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

/// The hidden command of `detente` that writes its environment, run by the shell.
pub const COMMAND: &str = "shell-env";

/// Set for a program that has the shell's environment, and for the shell while it is asked. A
/// program that finds it set does not ask.
pub const ASKED: &str = "DETENTE_SHELL_ENV";

/// How long a shell's startup files may take. The app opens without them then.
const LIMIT: Duration = Duration::from_secs(4);

/// Before and after the variables: the startup files may write to the output too.
const MARK: &[u8] = b"\0detente-env\0";

/// Variables that are about the shell itself, or the terminal it does not have.
const ITS_OWN: [&str; 6] = ["_", "OLDPWD", "PWD", "SHLVL", "TERM", ASKED];

/// Starts this program again, in this process, with the environment of the user's shell. Returns
/// when there is no need, as when it was started in a terminal, or with why it can't be done.
pub fn take() -> Result<(), String> {
    let var = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    if var("TERM").is_some() || var(ASKED).is_some() {
        return Ok(());
    }
    let Some(shell) = var("SHELL") else {
        return Ok(());
    };
    let program = crate::update::program();
    let vars = of(&shell, &program, LIMIT).map_err(|error| {
        let shell = shell.to_string_lossy();
        format!(
            "could not read the environment of {shell} ({error}): programs that only its startup \
             files put on the PATH are not found"
        )
    })?;
    let mut again = Command::new(&program);
    again.args(std::env::args_os().skip(1));
    let error = again.envs(vars).env(ASKED, "1").exec();
    Err(format!("{}: {error}", program.display()))
}

/// Makes this process, and what it starts, of no terminal. A signal to the group of processes it
/// was in is not for it any more either.
pub fn leave_terminal() {
    // Refused to one that leads a group: it is in one of its own then.
    let _ = rustix::process::setsid();
}

/// Writes this process's environment for [`take`] to read.
pub fn write(out: &mut impl Write) -> std::io::Result<()> {
    out.write_all(MARK)?;
    for (name, value) in std::env::vars_os() {
        for part in [name.as_bytes(), b"=", value.as_bytes(), b"\0"] {
            out.write_all(part)?;
        }
    }
    out.write_all(MARK)?;
    out.flush()
}

/// The variables that `shell` gives what it runs, as a login shell at a prompt: `program` is
/// `detente`, which writes them.
fn of(shell: &OsStr, program: &Path, limit: Duration) -> Result<Vec<(OsString, OsString)>, String> {
    let mut command = OsString::from("exec ");
    command.push(quoted(program.as_os_str()));
    command.push(format!(" {COMMAND}"));
    let mut child = Command::new(shell)
        .args(options(shell))
        .arg(command)
        .env(ASKED, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        // Its own group, to end what it started too.
        .process_group(0)
        .spawn()
        .map_err(|error| error.to_string())?;
    let (done, read) = std::sync::mpsc::channel();
    let output = child.stdout.take();
    let reading = std::thread::Builder::new().name("shell-env".into());
    let started = reading.spawn(move || done.send(output.and_then(read_from)));
    let vars = match started {
        Ok(_) => read.recv_timeout(limit),
        Err(error) => return Err(error.to_string()),
    };
    if !matches!(vars, Ok(Some(_))) {
        let group = i32::try_from(child.id()).ok();
        if let Some(group) = group.and_then(rustix::process::Pid::from_raw) {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
    }
    let ended = child.wait().map_err(|error| error.to_string())?;
    match vars {
        Ok(Some(vars)) => Ok(vars),
        Ok(None) => Err(format!("it gave none ({ended})")),
        Err(_) => Err(format!("nothing in {}s", limit.as_secs_f32())),
    }
}

/// What has `shell` read its startup files and run a command.
fn options(shell: &OsStr) -> &'static [&'static str] {
    match Path::new(shell).file_name().and_then(OsStr::to_str) {
        // They take `-l` only alone, and set `PATH` in the file they read for any shell.
        Some("tcsh" | "csh") => &["-i", "-c"],
        // zsh and bash read the files where `PATH` is often set only for a prompt.
        _ => &["-l", "-i", "-c"],
    }
}

/// What has `shell` read the startup files it reads for a login, where it can, and run a command.
pub(crate) fn login_options(shell: &OsStr) -> &'static [&'static str] {
    match options(shell) {
        ["-i", "-c"] => &["-c"],
        _ => &["-l", "-c"],
    }
}

/// `text` as one word for any shell.
fn quoted(text: &OsStr) -> OsString {
    let mut word = b"'".to_vec();
    for byte in text.as_bytes() {
        match byte {
            b'\'' => word.extend(b"'\\''"),
            byte => word.push(*byte),
        }
    }
    word.push(b'\'');
    OsString::from_vec(word)
}

/// Reads until all variables are there, not until the output ends: what the startup files left
/// running has it open too.
fn read_from(mut output: impl Read) -> Option<Vec<(OsString, OsString)>> {
    let (mut all, mut part) = (Vec::new(), [0; 8192]);
    loop {
        match output.read(&mut part) {
            Ok(0) => return None,
            Ok(read) => all.extend_from_slice(&part[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
        if let Some(vars) = parse(&all) {
            return Some(vars);
        }
    }
}

/// The variables between the two marks in `output`, once both are there.
fn parse(output: &[u8]) -> Option<Vec<(OsString, OsString)>> {
    let mark = |bytes: &[u8]| bytes.windows(MARK.len()).position(|at| at == MARK);
    let vars = &output[mark(output)? + MARK.len()..];
    let vars = &vars[..mark(vars)?];
    let var = |var: &[u8]| {
        // A name may start with `=` on some systems, never be empty.
        let at = var.iter().skip(1).position(|b| *b == b'=')? + 1;
        let of = |bytes: &[u8]| OsString::from_vec(bytes.to_vec());
        Some((of(&var[..at]), of(&var[at + 1..])))
    };
    let vars = vars.split(|b| *b == 0).filter_map(var);
    let own = |name: &OsStr| ITS_OWN.iter().any(|own| name == *own);
    Some(vars.filter(|(name, _)| !own(name)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::PathBuf;

    fn pair(name: &str, value: &str) -> (OsString, OsString) {
        (name.into(), value.into())
    }

    /// Script `text` as program `name` in `dir`, once it starts: a program another test is
    /// starting has the file open for writing for a moment too.
    fn script(dir: &Path, name: &str, text: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{text}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let busy = std::io::ErrorKind::ExecutableFileBusy;
        let starts = || Command::new(&path).arg("starts").output();
        while starts().is_err_and(|error| error.kind() == busy) {
            std::thread::yield_now();
        }
        path
    }

    /// A stand-in for `detente shell-env` in a folder whose name has to be quoted.
    fn writes_env(dir: &Path) -> PathBuf {
        let dir = dir.join("it's here");
        std::fs::create_dir_all(&dir).unwrap();
        let text = r#"[ "$1" = shell-env ] || exit 0
printf '\0detente-env\0PATH=%s\0ASKED=%s\0PWD=/x\0\0detente-env\0' "$PATH" "$DETENTE_SHELL_ENV""#;
        script(&dir, "detente", text)
    }

    #[test]
    fn what_is_written_is_read_back_without_the_shell_s_own() {
        let mut out = b"Welcome!\n".to_vec();
        write(&mut out).unwrap();
        out.extend(b"bye\n");
        let read = parse(&out).unwrap();
        let own = |name: &OsStr| ITS_OWN.iter().any(|own| name == *own);
        let vars: Vec<_> = std::env::vars_os().filter(|(name, _)| !own(name)).collect();
        assert!(!vars.is_empty());
        assert_eq!(read, vars);
        assert_eq!(parse(&out[..out.len() - 10]), None, "not all of it yet");

        let mut out = MARK.to_vec();
        out.extend(b"A=1=2\0B=line\nline\0C=\0TERM=dumb\0SHLVL=3\0nothing\0");
        out.extend(MARK);
        let read = parse(&out).unwrap();
        assert_eq!(
            read,
            [pair("A", "1=2"), pair("B", "line\nline"), pair("C", "")]
        );
    }

    #[test]
    fn a_shell_is_given_the_options_it_takes() {
        let of = |shell: &str| login_options(OsStr::new(shell)).join(" ");
        assert_eq!(of("/bin/zsh"), "-l -c");
        assert_eq!(of("fish"), "-l -c");
        assert_eq!(of("/bin/tcsh"), "-c");
        assert_eq!(of("/usr/bin/csh"), "-c");
    }

    #[test]
    fn a_shell_s_startup_files_say_what_the_path_is() {
        let dir = tempfile::tempdir().unwrap();
        let detente = writes_env(dir.path());
        // It says something, leaves a process that keeps the output open, and runs the command.
        let shell = script(
            dir.path(),
            "shell",
            r#"[ "$1 $2 $3" = "-l -i -c" ] || exit 1
echo "Last login: today"
sleep 5 &
PATH="/opt/tools:$PATH"; export PATH
eval "$4""#,
        );
        let start = std::time::Instant::now();
        let vars = of(shell.as_os_str(), &detente, Duration::from_secs(4)).unwrap();
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "not until it ends"
        );
        let path = std::env::var("PATH").unwrap();
        assert_eq!(
            vars,
            [
                pair("PATH", &format!("/opt/tools:{path}")),
                pair("ASKED", "1")
            ]
        );
    }

    #[test]
    fn tcsh_is_not_asked_to_be_a_login_shell() {
        let dir = tempfile::tempdir().unwrap();
        let detente = writes_env(dir.path());
        let text = r#"[ "$1 $2" = "-i -c" ] && eval "$3""#;
        for name in ["tcsh", "csh"] {
            let shell = script(dir.path(), name, text);
            let vars = of(shell.as_os_str(), &detente, Duration::from_secs(20)).unwrap();
            assert!(vars.contains(&pair("ASKED", "1")), "{name}");
        }
    }

    #[test]
    fn a_shell_that_fails_or_hangs_is_given_up_on() {
        let dir = tempfile::tempdir().unwrap();
        let detente = writes_env(dir.path());
        let ask = |shell: &Path, limit| of(shell.as_os_str(), &detente, limit).unwrap_err();
        let long = Duration::from_secs(20);

        let fails = script(dir.path(), "fails", "exit 3");
        let error = ask(&fails, long);
        assert!(
            error.contains("gave none") && error.contains('3'),
            "{error}"
        );

        let left = dir.path().join("left");
        let hangs = format!(
            "[ \"$1\" = starts ] && exit; (sleep 2; touch '{}') & sleep 20",
            left.display()
        );
        let hangs = script(dir.path(), "hangs", &hangs);
        let start = std::time::Instant::now();
        let error = ask(&hangs, Duration::from_millis(500));
        assert!(error.contains("0.5s"), "{error}");
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_secs(3));
        assert!(!left.exists(), "what it started is ended too");

        let error = ask(&dir.path().join("none"), long);
        assert!(error.contains("No such file"), "{error}");
    }

    #[test]
    fn a_word_is_quoted_for_a_shell() {
        assert_eq!(quoted(OsStr::new("/a b/$x")), "'/a b/$x'");
        assert_eq!(quoted(OsStr::new("it's")), r"'it'\''s'");
    }
}
