//! What a crash leaves behind: each panic is written to `crash.log` beside `recent.json`, and one
//! on the thread that draws, which ends the app, leaves a mark for the next start to tell of.

use std::io::Write as _;
use std::path::{Path, PathBuf};

/// The size past which the log starts again, in bytes.
const LARGEST: u64 = 1024 * 1024;

/// The log's file.
pub fn path() -> Option<PathBuf> {
    crate::recent::path().map(|p| p.with_file_name("crash.log"))
}

/// The mark beside the log at `log` that the app ended in a panic.
fn mark(log: &Path) -> PathBuf {
    log.with_extension("ended")
}

/// Has panics written to the file at `log` too, with their backtraces, from now on.
pub fn install(log: PathBuf) {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        before(panic);
        let thread = std::thread::current();
        let text = format!(
            "detente {} at {}, thread {}: {panic}\n{}\n",
            env!("CARGO_PKG_VERSION"),
            crate::recent::now(),
            thread.name().unwrap_or("unnamed"),
            std::backtrace::Backtrace::force_capture(),
        );
        // Nothing is left to tell of a failure here.
        let _ = write(&log, &text);
        let caught = panic.location().is_some_and(|at| is_caught(at.file()));
        if crate::ui_thread::is_current() && !caught {
            let _ = std::fs::write(mark(&log), "");
        }
    }));
}

/// Whether those who call what is in the source `file` go on after it panics: the `markdown` crate
/// does on some texts, such as a list in which code is not ended before a list of another kind.
fn is_caught(file: &str) -> bool {
    file.ends_with("to_mdast.rs")
}

/// Adds `text` to the end of the file at `log`, for the user alone, starting it again when it is
/// large.
fn write(log: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if log.metadata().is_ok_and(|m| m.len() > LARGEST) {
        std::fs::remove_file(log)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(log)?.write_all(text.as_bytes())
}

/// Whether the app's last run ended in a panic written to the file at `log`, asked once: the mark
/// is taken away.
pub fn ended(log: &Path) -> bool {
    std::fs::remove_file(mark(log)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Not a test: what `a_panic_is_logged_and_told_of_once` runs in a process of its own, as the
    /// hook and the claimed thread are the process's.
    #[test]
    #[ignore = "run by another test"]
    fn panics() {
        let Some(log) = std::env::var_os("DETENTE_TEST_CRASH_LOG") else {
            return;
        };
        install(log.into());
        if std::env::var_os("DETENTE_TEST_CRASH_UI").is_some() {
            crate::ui_thread::claim();
        }
        if std::env::var_os("DETENTE_TEST_CRASH_CAUGHT").is_some() {
            let read = || markdown::to_mdast("1) ```\n- ", &markdown::ParseOptions::gfm());
            assert!(std::panic::catch_unwind(read).is_err(), "it reads it now");
            return;
        }
        panic!("it broke");
    }

    #[test]
    fn one_that_is_caught_is_not_told_of() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("crash.log");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child
            .args(["--exact", "crash::tests::panics", "--ignored"])
            .env("DETENTE_TEST_CRASH_LOG", &log)
            .env("DETENTE_TEST_CRASH_UI", "1")
            .env("DETENTE_TEST_CRASH_CAUGHT", "1");
        assert!(child.output().unwrap().status.success());
        assert!(log.exists(), "still logged");
        assert!(!ended(&log), "the app goes on");
    }

    fn crash(log: &Path, ui: bool) {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child
            .args(["--exact", "crash::tests::panics", "--ignored"])
            .env("DETENTE_TEST_CRASH_LOG", log);
        if ui {
            child.env("DETENTE_TEST_CRASH_UI", "1");
        }
        assert!(!child.output().unwrap().status.success());
    }

    #[test]
    fn a_panic_is_logged_and_told_of_once() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("state").join("crash.log");
        assert!(!ended(&log), "none yet");
        crash(&log, false);
        assert!(!ended(&log), "the app outlives another thread's");
        crash(&log, true);
        let text = std::fs::read_to_string(&log).unwrap();
        assert_eq!(text.matches("it broke").count(), 2, "{text}");
        assert!(text.contains("crash.rs"), "says where: {text}");
        assert!(ended(&log));
        assert!(!ended(&log), "told of already");
    }

    #[test]
    fn a_large_log_starts_again() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("crash.log");
        std::fs::write(&log, vec![b'x'; LARGEST as usize + 1]).unwrap();
        write(&log, "new\n").unwrap();
        write(&log, "newer\n").unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "new\nnewer\n");
    }
}
