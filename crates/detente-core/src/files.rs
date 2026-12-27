//! Making, moving, copying, and trashing files of a work tree (WORKSP-18). Paths are from its
//! root; nothing is staged, and nothing there already is written over.

use std::borrow::Cow;
use std::io::{Seek as _, SeekFrom, Write as _};
use std::path::{Component, Path, PathBuf};

use crate::invisible;

/// The path typed as `text`, from the root of the work tree, or why it cannot be one.
pub fn typed_path(text: &str) -> Result<PathBuf, String> {
    let mut path = PathBuf::new();
    for part in Path::new(text.trim()).components() {
        match part {
            Component::CurDir => {}
            Component::Normal(name) if name.eq_ignore_ascii_case(".git") => {
                return Err("git's own files are not changed here".into());
            }
            Component::Normal(name) => path.push(name),
            _ => return Err(format!("{}: not a path in the repository", text.trim())),
        }
    }
    match path.as_os_str().is_empty() {
        true => Err("no name was given".into()),
        false => Ok(path),
    }
}

/// The path typed as `text` in place of `old`, as [`typed_path`]. The characters shown by their
/// numbers in `old` ([`invisible::name`]) are those characters.
pub fn typed_over(old: &Path, text: &str) -> Result<PathBuf, String> {
    let Some(name) = old.to_str() else {
        // What is not text in it is typed as this one, and would be written as this one.
        return match text.contains(char::REPLACEMENT_CHARACTER) {
            true => Err("the name has bytes that are not text: type other ones".into()),
            false => typed_path(text),
        };
    };
    let path = typed_path(text)?;
    Ok(match (invisible::name(name), path.to_str()) {
        (Cow::Owned(_), Some(typed)) => invisible::name_shown_as(typed).into(),
        _ => path,
    })
}

/// Whether something is at `path`, a broken symbolic link too.
fn is_there(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

fn failed(what: &str, path: &Path, error: std::io::Error) -> String {
    format!("could not {what} {}: {}", path.display(), said(&error))
}

/// What `error` says, without the system's number for it (`(os error 2)`).
pub fn said(error: &std::io::Error) -> String {
    let said = error.to_string();
    match said.rfind(" (os error ") {
        Some(at) => said[..at].to_owned(),
        None => said,
    }
}

/// Makes the directories `path` is to be in.
fn make_parents(root: &Path, path: &Path) -> Result<(), String> {
    match path.parent() {
        Some(parent) => {
            std::fs::create_dir_all(root.join(parent)).map_err(|e| failed("make", parent, e))
        }
        None => Ok(()),
    }
}

/// Refuses to make anything at `path` where something is, or in what is no directory.
pub fn refuse_taken(root: &Path, path: &Path) -> Result<(), String> {
    if is_there(&root.join(path)) {
        return Err(format!("{} is there already", path.display()));
    }
    let mut parents = path.ancestors().skip(1);
    match parents.find(|parent| is_there(&root.join(parent))) {
        Some(parent) if !root.join(parent).is_dir() => {
            Err(format!("{} is not a folder", parent.display()))
        }
        _ => Ok(()),
    }
}

/// Makes an empty file at `path`, with the directories it is in.
pub fn create_file(root: &Path, path: &Path) -> Result<(), String> {
    refuse_taken(root, path)?;
    make_parents(root, path)?;
    let made = std::fs::File::create_new(root.join(path));
    made.map(drop).map_err(|e| failed("make", path, e))
}

/// Makes a directory at `path`, with those it is in.
pub fn create_folder(root: &Path, path: &Path) -> Result<(), String> {
    refuse_taken(root, path)?;
    std::fs::create_dir_all(root.join(path)).map_err(|e| failed("make", path, e))
}

/// Writes `text` over the file at `path`, or makes it. What reads the file meanwhile never finds
/// it empty, and when there is no room for what `text` has more it stays as it was.
pub fn write_over(path: &Path, text: &str) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    let mut file = (options.write(true).create(true).truncate(false)).open(path)?;
    let was = file.metadata()?.len();
    let (start, more) = match usize::try_from(was) {
        Ok(was) if was < text.len() => text.as_bytes().split_at(was),
        _ => (text.as_bytes(), &[][..]),
    };
    let grown = (file.seek(SeekFrom::Start(start.len() as u64))).and_then(|_| file.write_all(more));
    if let Err(error) = grown {
        file.set_len(was)?;
        return Err(error);
    }
    file.rewind()?;
    file.write_all(start)?;
    file.set_len(text.len() as u64)
}

/// Refuses to move what is at `from` to `to` into itself, or to where [`refuse_taken`] does.
pub fn refuse_move(root: &Path, from: &Path, to: &Path) -> Result<(), String> {
    let (old, new) = (root.join(from), root.join(to));
    if to != from && to.starts_with(from) {
        return Err(format!("{} cannot go into itself", from.display()));
    }
    // Where case does not tell names apart, a name whose case changes is there already.
    let recased = from.parent() == to.parent()
        && from.as_os_str().eq_ignore_ascii_case(to.as_os_str())
        && old.canonicalize().ok() == new.canonicalize().ok();
    match recased {
        true => Ok(()),
        false => refuse_taken(root, to),
    }
}

/// Moves the file or directory at `from` to `to`, making the directories it is then in.
pub fn rename(root: &Path, from: &Path, to: &Path) -> Result<(), String> {
    refuse_move(root, from, to)?;
    make_parents(root, to)?;
    std::fs::rename(root.join(from), root.join(to)).map_err(|e| failed("move", from, e))
}

/// Copies the file at `from` to `to`, making the directories that is in.
pub fn copy(root: &Path, from: &Path, to: &Path) -> Result<(), String> {
    refuse_taken(root, to)?;
    make_parents(root, to)?;
    let copied = std::fs::copy(root.join(from), root.join(to));
    copied.map(drop).map_err(|e| failed("copy", from, e))
}

/// A name for a copy of the file at `path` that nothing has: `a copy.rs`, `a copy 2.rs`, ...
pub fn copy_name(root: &Path, path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    let dot = if extension.is_empty() { "" } else { "." };
    let mut n = 1;
    loop {
        let nth = if n == 1 {
            String::new()
        } else {
            format!(" {n}")
        };
        let name = path.with_file_name(format!("{stem} copy{nth}{dot}{extension}"));
        if !is_there(&root.join(&name)) {
            return name;
        }
        n += 1;
    }
}

/// Where `path` is once `from` moved to `to`, when it was `from` or in it.
pub fn moved(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    Some(match rest.as_os_str().is_empty() {
        true => to.to_path_buf(),
        false => to.join(rest),
    })
}

/// Moves the file or directory at `path` to the system's trash, `now` being the local time as
/// `YYYY-MM-DDThh:mm:ss`.
#[cfg(target_os = "macos")]
pub fn trash(path: &Path, _now: &str) -> Result<(), String> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let name = path.to_str().ok_or("its name is not text")?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(name));
    (NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, None))
        .map_err(|error| error.localizedDescription().to_string())
}

/// Moves the file or directory at `path` to the system's trash, `now` being the local time as
/// `YYYY-MM-DDThh:mm:ss`.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn trash(path: &Path, now: &str) -> Result<(), String> {
    let var = |name| std::env::var_os(name).map(PathBuf::from);
    let data = (var("XDG_DATA_HOME").filter(|dir| dir.is_absolute()))
        .or_else(|| var("HOME").map(|home| home.join(".local/share")))
        .ok_or("HOME is not set")?;
    freedesktop::trash(path, &data.join("Trash"), now)
}

/// The trash of Linux desktops, by the freedesktop.org Trash specification.
#[cfg(all(unix, not(target_os = "macos")))]
mod freedesktop {
    use std::fs::{DirBuilder, OpenOptions};
    use std::io::{ErrorKind, Write as _};
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, PermissionsExt as _};
    use std::path::{Path, PathBuf};

    /// Moves `path` to the trash `home`, or when that is on another file system, to the one at
    /// the top of its own.
    pub(super) fn trash(path: &Path, home: &Path, now: &str) -> Result<(), String> {
        let error = |e: std::io::Error| e.to_string();
        // Its own name, however the directory holding it is reached.
        let name = path.file_name().ok_or("it has no name")?;
        let parent = path.parent().ok_or("it is in no directory")?;
        let path = parent.canonicalize().map_err(error)?.join(name);
        match put(&path, &path, home, now) {
            Err(e) if e.kind() == ErrorKind::CrossesDevices => {
                let (top, trash) = of_device(&path).map_err(error)?;
                let from_top = path.strip_prefix(&top).unwrap_or(&path);
                put(&path, from_top, &trash, now).map_err(error)
            }
            done => done.map_err(error),
        }
    }

    /// The top directory of the file system `path` is on, and the user's trash there.
    fn of_device(path: &Path) -> std::io::Result<(PathBuf, PathBuf)> {
        let device = path.symlink_metadata()?.dev();
        let top = (path.ancestors().skip(1))
            .take_while(|dir| dir.metadata().is_ok_and(|meta| meta.dev() == device))
            .last()
            .unwrap_or(path)
            .to_path_buf();
        let user = rustix::process::getuid().as_raw();
        // One shared by all users counts when it is a directory with the sticky bit.
        let shared = top.join(".Trash");
        let trash = match shared.symlink_metadata() {
            Ok(meta) if meta.is_dir() && meta.permissions().mode() & 0o1000 != 0 => {
                shared.join(user.to_string())
            }
            _ => top.join(format!(".Trash-{user}")),
        };
        Ok((top, trash))
    }

    /// Moves `path` into `trash`, noted as having been at `origin`.
    fn put(path: &Path, origin: &Path, trash: &Path, now: &str) -> std::io::Result<()> {
        let (files, info) = (trash.join("files"), trash.join("info"));
        for dir in [&files, &info] {
            DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        let name = path.file_name().unwrap_or_default();
        let note = format!(
            "[Trash Info]\nPath={}\nDeletionDate={now}\n",
            crate::github::percent_encoded(origin.as_os_str().as_bytes())
        );
        let mut n = 1;
        loop {
            let mut kept = name.to_owned();
            if n > 1 {
                kept.push(format!(".{n}"));
            }
            n += 1;
            let mut noted = kept.clone();
            noted.push(".trashinfo");
            let noted = info.join(noted);
            // The note is made first: making it claims the name.
            let mut file = match OpenOptions::new().write(true).create_new(true).open(&noted) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                made => made?,
            };
            let kept = files.join(kept);
            if kept.symlink_metadata().is_ok() {
                // Something without a note has it.
                std::fs::remove_file(&noted)?;
                continue;
            }
            let moved =
                (file.write_all(note.as_bytes())).and_then(|()| std::fs::rename(path, kept));
            if moved.is_err() {
                let _ = std::fs::remove_file(&noted);
            }
            return moved;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_typed_stays_in_the_work_tree() {
        let ok = |text: &str| typed_path(text).unwrap().display().to_string();
        assert_eq!(ok(" src/./new.rs "), "src/new.rs");
        assert_eq!(ok("src/"), "src");
        for text in ["", " ", ".", "/etc/passwd", "../up", "src/../../up"] {
            assert!(typed_path(text).is_err(), "{text:?}");
        }
        assert!(typed_path("sub/.Git/config").is_err());
        assert!(typed_path(".github/a.yml").is_ok());
    }

    #[test]
    fn a_name_with_hidden_characters_keeps_those_left_in_it() {
        let over = |old: &str, text: &str| typed_over(Path::new(old), text).unwrap();
        let old = "dir/a\nb.rs ";
        let shown = invisible::name(old);
        assert_eq!(over(old, &shown), Path::new(old));
        assert_eq!(over(old, "dir/a[U+000A]c.rs"), Path::new("dir/a\nc.rs"));
        assert_eq!(over("a.rs", "a[U+000A].rs"), Path::new("a[U+000A].rs"));
        assert!(typed_over(Path::new(old), ".git/a[U+000A]").is_err());

        #[cfg(target_os = "linux")]
        {
            use std::os::unix::ffi::OsStrExt as _;
            let old = Path::new(std::ffi::OsStr::from_bytes(b"caf\xe9.txt"));
            assert!(typed_over(old, &old.display().to_string()).is_err());
            assert_eq!(typed_over(old, "cafe.txt"), Ok("cafe.txt".into()));
        }
    }

    #[test]
    fn a_file_written_over_stays_the_one_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let [file, linked] = ["a.rs", "linked"].map(|name| dir.path().join(name));
        for text in ["one\ntwo\n", "one\ntwo and three\n", "one\n", "", "one\n"] {
            write_over(&file, text).unwrap();
            assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
            // Another name of the same file has the text too.
            if text.starts_with("one\ntwo\n") {
                std::fs::hard_link(&file, &linked).unwrap();
            }
            assert_eq!(std::fs::read_to_string(&linked).unwrap(), text);
        }
        assert!(write_over(dir.path(), "a").is_err());
        assert!(write_over(&dir.path().join("none/a.rs"), "a").is_err());
    }

    #[test]
    fn files_are_made_moved_and_copied_over_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = Path::new;
        let read = |at: &str| std::fs::read_to_string(root.join(at)).unwrap();

        create_file(root, path("src/deep/a.rs")).unwrap();
        assert_eq!(read("src/deep/a.rs"), "");
        std::fs::write(root.join("src/deep/a.rs"), "a").unwrap();
        let taken = Err("src/deep/a.rs is there already".to_owned());
        assert_eq!(create_file(root, path("src/deep/a.rs")), taken);
        assert_eq!(create_folder(root, path("src/deep/a.rs")), taken);
        let in_file = Err("src/deep/a.rs is not a folder".to_owned());
        assert_eq!(create_file(root, path("src/deep/a.rs/in/b.rs")), in_file);
        create_folder(root, path("empty/in")).unwrap();
        assert!(root.join("empty/in").is_dir());

        std::fs::write(root.join("b.rs"), "b").unwrap();
        assert_eq!(rename(root, path("b.rs"), path("src/deep/a.rs")), taken);
        assert_eq!(copy(root, path("b.rs"), path("src/deep/a.rs")), taken);
        assert_eq!(
            (read("src/deep/a.rs").as_str(), read("b.rs").as_str()),
            ("a", "b")
        );

        rename(root, path("b.rs"), path("B.rs")).unwrap();
        rename(root, path("src/deep"), path("lib/deep")).unwrap();
        assert_eq!(
            (read("lib/deep/a.rs").as_str(), read("B.rs").as_str()),
            ("a", "b")
        );
        let into = rename(root, path("lib"), path("lib/in"));
        assert_eq!(into, Err("lib cannot go into itself".into()));
        assert!(rename(root, path("gone"), path("x")).is_err());

        assert_eq!(copy_name(root, path("B.rs")), path("B copy.rs"));
        copy(root, path("B.rs"), path("B copy.rs")).unwrap();
        assert_eq!(copy_name(root, path("B.rs")), path("B copy 2.rs"));
        assert_eq!(
            copy_name(root, path("lib/Makefile")),
            path("lib/Makefile copy")
        );
        assert_eq!(copy_name(root, path(".env")), path(".env copy"));
    }

    #[test]
    fn what_was_in_a_moved_directory_moves_with_it() {
        let at = |path: &str| moved(Path::new(path), Path::new("a/b"), Path::new("c"));
        assert_eq!(at("a/b"), Some("c".into()));
        assert_eq!(at("a/b/d.rs"), Some("c/d.rs".into()));
        assert_eq!(at("a/bc"), None);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn the_trash_keeps_files_with_where_they_were() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let trash = root.join("data/Trash");
        let now = "2026-12-22T10:00:00";
        for text in ["one", "two"] {
            std::fs::write(root.join("a b.rs"), text).unwrap();
            freedesktop::trash(&root.join("a b.rs"), &trash, now).unwrap();
            assert!(!root.join("a b.rs").exists());
        }
        let read = |at: &str| std::fs::read_to_string(trash.join(at)).unwrap();
        assert_eq!(
            [read("files/a b.rs"), read("files/a b.rs.2")],
            ["one", "two"]
        );
        let note = format!(
            "[Trash Info]\nPath={}/a%20b.rs\nDeletionDate={now}\n",
            root.display()
        );
        assert_eq!(read("info/a b.rs.trashinfo"), note);
        assert_eq!(read("info/a b.rs.2.trashinfo"), note);

        // A directory goes whole; one not there leaves no note.
        create_file(&root, Path::new("d/e/f")).unwrap();
        freedesktop::trash(&root.join("d"), &trash, now).unwrap();
        assert!(trash.join("files/d/e/f").exists() && !root.join("d").exists());
        assert!(freedesktop::trash(&root.join("gone"), &trash, now).is_err());
        assert!(!trash.join("info/gone.trashinfo").exists());
    }
}
