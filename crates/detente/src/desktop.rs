//! `detente install-desktop` (CLI-15): the desktop entry and icon that put detente among a Linux
//! desktop's applications and open `detente://` links with it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The entry's name, which is the app id its windows carry.
const ENTRY: &str = "detente.desktop";
const ICON: &str = include_str!("../assets/icon.svg");

/// Where the two files go under the user's data directory.
fn files(data: &Path) -> [PathBuf; 2] {
    [
        data.join("applications").join(ENTRY),
        data.join("icons/hicolor/scalable/apps/detente.svg"),
    ]
}

/// `$XDG_DATA_HOME`, or `~/.local/share`.
fn data_dir() -> Result<PathBuf, String> {
    let var = |name| std::env::var_os(name).map(PathBuf::from);
    (var("XDG_DATA_HOME").filter(|dir| dir.is_absolute()))
        .or_else(|| var("HOME").map(|home| home.join(".local/share")))
        .ok_or_else(|| "HOME is not set".to_owned())
}

/// The path the entry runs: the `detente` on `PATH` when it is this one, as a package manager's
/// link there stays when it moves the binary, else this binary's own.
fn program() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let own = exe.canonicalize().ok();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let linked = std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("detente"))
        .find(|program| own.is_some() && program.canonicalize().ok() == own);
    Ok(linked.unwrap_or(exe))
}

/// The entry that runs `program`.
fn entry(program: &str) -> Result<String, String> {
    if program.contains(['\n', '\r', '=']) {
        return Err(format!("{program}: not a path a desktop entry can run"));
    }
    // Quoted as an argument, then escaped as a string, where `%` starts a field code.
    let mut quoted = String::new();
    for c in program.chars() {
        match c {
            '"' | '`' | '$' => quoted.extend(["\\\\".to_owned(), c.to_string()]),
            '\\' => quoted.push_str("\\\\\\\\"),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    Ok(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Detente\n\
         GenericName=Code Review\n\
         Comment=Review code, pull requests, and merge conflicts\n\
         Exec=\"{quoted}\" %u\n\
         Icon=detente\n\
         Terminal=false\n\
         Categories=Development;RevisionControl;\n\
         MimeType=x-scheme-handler/detente;\n\
         StartupWMClass=detente\n"
    ))
}

/// Writes the entry and the icon, and returns where.
pub fn install() -> Result<[PathBuf; 2], String> {
    let program = program()?;
    let program = program.to_str().ok_or("the path of detente is not UTF-8")?;
    let data = data_dir()?;
    let files = files(&data);
    for (file, text) in files.iter().zip([entry(program)?.as_str(), ICON]) {
        let failed = |e: std::io::Error| format!("{}: {e}", file.display());
        let dir = file.parent().unwrap_or(&data);
        std::fs::create_dir_all(dir).map_err(failed)?;
        std::fs::write(file, text).map_err(failed)?;
    }
    refresh(&data);
    tell(Command::new("xdg-mime").args(["default", ENTRY, "x-scheme-handler/detente"]));
    Ok(files)
}

/// Removes what [`install`] wrote, and returns what was there.
pub fn remove() -> Result<Vec<PathBuf>, String> {
    let data = data_dir()?;
    let mut removed = Vec::new();
    for file in files(&data) {
        match std::fs::remove_file(&file) {
            Ok(()) => removed.push(file),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", file.display())),
        }
    }
    refresh(&data);
    Ok(removed)
}

/// Has the desktop read the entries again.
fn refresh(data: &Path) {
    tell(Command::new("update-desktop-database").arg(data.join("applications")));
}

/// Runs a tool of the desktop's, which it works without: the entry is read at the next login.
fn tell(command: &mut Command) {
    let _ = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_is_quoted() {
        let exec = |program: &str| {
            let entry = entry(program).unwrap();
            let line = entry.lines().find_map(|line| line.strip_prefix("Exec="));
            line.unwrap().to_owned()
        };
        assert_eq!(exec("/usr/bin/detente"), r#""/usr/bin/detente" %u"#);
        assert_eq!(exec("/a b/100%/$x"), r#""/a b/100%%/\\$x" %u"#);
        assert_eq!(exec(r"/a\b"), r#""/a\\\\b" %u"#);
        assert!(entry("/a\nExec=evil").is_err());
    }
}
