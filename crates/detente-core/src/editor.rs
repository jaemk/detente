//! Opening a file in the user's own editor (WORKSP-19): the command that does, told the line.

use std::path::Path;

use crate::rebase::quoted;

/// How an editor is told the line to show a file at.
#[derive(Clone, Copy)]
enum At {
    /// `+LINE FILE`
    Plus,
    /// `FILE:LINE`
    Colon,
    /// `-g FILE:LINE`
    Goto,
    /// A flag before the line: `--line LINE FILE`
    Flag(&'static str),
}

/// The editors known, by their program's name.
const EDITORS: &[(&[&str], At)] = &[
    (TERMINAL, At::Plus),
    (
        &["emacs", "emacsclient", "gvim", "mvim", "gedit", "bbedit"],
        At::Plus,
    ),
    (&["hx", "helix", "subl", "zed", "zeditor"], At::Colon),
    (
        &[
            "code",
            "code-insiders",
            "codium",
            "vscodium",
            "cursor",
            "windsurf",
        ],
        At::Goto,
    ),
    (
        &[
            "idea",
            "clion",
            "goland",
            "phpstorm",
            "pycharm",
            "rider",
            "rubymine",
            "rustrover",
            "studio",
            "webstorm",
        ],
        At::Flag("--line"),
    ),
    (&["kate", "mate"], At::Flag("-l")),
];

/// Those that have no window of their own and are told the line with a `+`.
const TERMINAL: &[&str] = &["vi", "vim", "nvim", "nano", "micro", "kak", "joe"];

/// A command that opens a file, for a shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opening {
    pub command: String,
    /// Whether it has no window of its own and needs a terminal.
    pub terminal: bool,
}

/// The command by which `editor` opens `file` at `line` (1-based). `editor` is a program with any
/// arguments, `file` going after them, with the line as those known take it; or it says where they
/// go as `{file}` and `{line}`.
pub fn opening(editor: &str, file: &Path, line: usize) -> Opening {
    let editor = editor.trim();
    let mut words = editor.split_whitespace();
    let program = Path::new(words.next().unwrap_or_default())
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Emacs has a window unless told not to.
    let plain = matches!(program.as_str(), "emacs" | "emacsclient")
        && words.any(|word| matches!(word, "-nw" | "-t" | "-tty" | "--tty" | "--no-window-system"));
    let terminal =
        plain || TERMINAL.contains(&program.as_str()) || matches!(program.as_str(), "hx" | "helix");
    let path = file.to_string_lossy();
    let command = match editor.contains("{file}") {
        true => editor
            .replace("{line}", &line.to_string())
            .replace("{file}", &quoted(&path)),
        false => {
            let known = (EDITORS.iter()).find(|(names, _)| names.contains(&program.as_str()));
            let place = match known.map(|(_, at)| *at) {
                Some(At::Plus) => format!("+{line} {}", quoted(&path)),
                Some(At::Colon) => quoted(&format!("{path}:{line}")),
                Some(At::Goto) => format!("-g {}", quoted(&format!("{path}:{line}"))),
                Some(At::Flag(flag)) => format!("{flag} {line} {}", quoted(&path)),
                None => quoted(&path),
            };
            format!("{editor} {place}")
        }
    };
    Opening { command, terminal }
}

/// The editor to use: the setting `editor`, else the first of `usual` (`$VISUAL` and `$EDITOR`)
/// that names one.
pub fn chosen(setting: &str, usual: &[Option<String>]) -> Result<String, String> {
    std::iter::once(setting)
        .chain(usual.iter().flatten().map(String::as_str))
        .map(str::trim)
        .find(|editor| !editor.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| {
            "no editor is set: name one as `editor` in the settings, e.g. \"code\"".to_owned()
        })
}

/// Runs `command` with the shell in `dir`, for a program with a window of its own. When it ends
/// at once with an error, that is returned; else it goes on by itself, also once detente quits.
pub fn run(dir: &Path, command: &str) -> Result<(), String> {
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    static RUN: AtomicU64 = AtomicU64::new(0);
    // Not a pipe, which would end with detente and the editor at its next message with it.
    let nth = RUN.fetch_add(1, Ordering::Relaxed);
    let said = std::env::temp_dir().join(format!("detente-editor-{}-{nth}", std::process::id()));
    let failed = |error: std::io::Error| format!("could not start the editor: {error}");
    let mut child = Command::new("sh")
        .args(["-c", command])
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create_new(&said).map_err(failed)?)
        .spawn()
        .map_err(failed)?;
    let since = Instant::now();
    let mut ended = None;
    while ended.is_none() && since.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(20));
        ended = child.try_wait().map_err(failed)?;
    }
    let text = std::fs::read_to_string(&said).unwrap_or_default();
    let _ = std::fs::remove_file(&said);
    match ended {
        Some(status) if !status.success() => {
            let why = text.lines().find(|line| !line.trim().is_empty());
            let why = why.unwrap_or("it ended with an error");
            Err(format!("could not open the editor: {why}"))
        }
        Some(_) => Ok(()),
        None => {
            // Waited for, so that it does not stay as a zombie once it is closed.
            std::thread::spawn(move || drop(child.wait()));
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_editor_is_told_the_line_as_it_takes_it() {
        let file = Path::new("/r/it's a.rs");
        let command = |editor: &str| {
            let opening = opening(editor, file, 7);
            (opening.command, opening.terminal)
        };
        let at = r"'/r/it'\''s a.rs:7'";
        let path = r"'/r/it'\''s a.rs'";
        for (editor, expected, terminal) in [
            ("nvim", format!("nvim +7 {path}"), true),
            (
                "/usr/bin/vim -p",
                format!("/usr/bin/vim -p +7 {path}"),
                true,
            ),
            ("hx", format!("hx {at}"), true),
            ("code --wait", format!("code --wait -g {at}"), false),
            ("zed", format!("zed {at}"), false),
            ("rustrover", format!("rustrover --line 7 {path}"), false),
            ("emacsclient -n", format!("emacsclient -n +7 {path}"), false),
            ("emacs -nw", format!("emacs -nw +7 {path}"), true),
            ("other", format!("other {path}"), false),
            (
                "kitty vim +{line} {file}",
                format!("kitty vim +7 {path}"),
                false,
            ),
            ("vim -c {line} {file}", format!("vim -c 7 {path}"), true),
        ] {
            assert_eq!(command(editor), (expected, terminal), "{editor}");
        }
    }

    #[test]
    fn the_setting_is_used_before_the_environment() {
        let usual = [Some(String::new()), Some("vim".to_owned())];
        assert_eq!(chosen("code", &usual).as_deref(), Ok("code"));
        assert_eq!(chosen(" ", &usual).as_deref(), Ok("vim"));
        assert!(chosen("", &[None]).unwrap_err().contains("`editor`"));
    }

    #[test]
    fn a_program_that_fails_at_once_says_why() {
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), "printf x > ran").unwrap();
        assert!(dir.path().join("ran").is_file(), "in the directory");
        let error = run(dir.path(), "echo not here >&2; exit 3").unwrap_err();
        assert_eq!(error, "could not open the editor: not here");
        let error = run(dir.path(), "exit 3").unwrap_err();
        assert!(error.contains("ended with an error"));
    }
}
