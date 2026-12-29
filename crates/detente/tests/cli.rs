use assert_cmd::Command;
use predicates::prelude::*;

fn detente() -> Command {
    Command::cargo_bin("detente").unwrap()
}

#[test]
fn conflicts_lists_hunks_and_exits_1() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "x\n<<<<<<< HEAD\na\n=======\nb\n>>>>>>> topic\n").unwrap();
    detente()
        .arg("conflicts")
        .arg(&path)
        .assert()
        .code(1)
        .stdout(predicate::str::ends_with("a.txt:2-6: HEAD <-> topic\n"));
}

/// A merged branch's name comes from others, and could move a terminal's cursor.
#[test]
fn escapes_of_a_terminal_are_printed_as_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(
        &path,
        "<<<<<<< HEAD\na\n=======\nb\n>>>>>>> \u{1b}[2Jtopic\n",
    )
    .unwrap();
    detente()
        .arg("conflicts")
        .arg(&path)
        .assert()
        .code(1)
        .stdout(predicate::str::ends_with(
            "a.txt:1-5: HEAD <-> \\u001b[2Jtopic\n",
        ));
}

/// As with `| head`.
#[test]
fn a_reader_that_is_gone_is_no_error() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "<<<<<<< HEAD\na\n=======\nb\n>>>>>>> topic\n").unwrap();
    let ran = std::process::Command::new(env!("CARGO_BIN_EXE_detente"))
        .arg("conflicts")
        .arg(&path)
        .stdout(writer)
        .stderr(std::process::Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(ran.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&ran.stderr), "");
}

#[test]
fn conflicts_clean_file_exits_0() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clean.txt");
    std::fs::write(&path, "nothing here\n").unwrap();
    detente()
        .arg("conflicts")
        .arg(&path)
        .assert()
        .success()
        .stdout("");
}

#[test]
fn conflicts_reports_malformed_and_missing_files() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.txt");
    std::fs::write(&bad, "<<<<<<< HEAD\na\n").unwrap();
    detente()
        .arg("conflicts")
        .arg(&bad)
        .arg(dir.path().join("missing.txt"))
        .assert()
        .code(2)
        .stderr(predicate::str::contains(
            "bad.txt: line 1: conflict has no closing",
        ))
        .stderr(predicate::str::contains("missing.txt"));
}

#[test]
fn a_path_with_nothing_there_is_an_error_here_not_a_window() {
    let dir = tempfile::tempdir().unwrap();
    let mut command = detente();
    // An app that is reached would open a window.
    command
        .arg("status")
        .current_dir(dir.path())
        .env("DETENTE_SOCKET", dir.path().join("none.sock"))
        .assert()
        .code(2)
        .stdout("")
        .stderr(predicate::str::contains("status: no such file, folder,"));
}

#[test]
fn commands_of_a_repository_say_when_there_is_none() {
    let dir = tempfile::tempdir().unwrap();
    for command in [&["conflicts"][..], &["resolve"], &["review"], &["issues"]] {
        detente()
            .args(command)
            .current_dir(dir.path())
            .assert()
            .code(2)
            .stderr("error: not in a git repository\n");
    }
    let init = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir.path())
        .status();
    assert!(init.unwrap().success());
    for command in ["conflicts", "resolve"] {
        detente()
            .arg(command)
            .current_dir(dir.path())
            .assert()
            .success()
            .stdout("")
            .stderr("no unmerged files\n");
    }
}

#[test]
fn completions_and_man_pages_cover_the_commands() {
    for shell in ["bash", "zsh", "fish", "elvish", "powershell"] {
        detente()
            .args(["completions", shell])
            .assert()
            .success()
            .stdout(predicate::str::contains("resolve"));
    }
    detente().arg("man").assert().success().stdout(
        predicate::str::starts_with(".ie").and(predicate::str::contains("detente\\-resolve")),
    );
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("man1");
    detente()
        .args(["man", "--dir"])
        .arg(&out)
        .assert()
        .success();
    let mut pages: Vec<String> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    pages.sort();
    for page in ["detente.1", "detente-resolve.1", "detente-config-edit.1"] {
        assert!(pages.iter().any(|p| p == page), "{page} in {pages:?}");
    }
    // Hidden commands get no page.
    assert!(!pages.iter().any(|p| p == "detente-serve.1"), "{pages:?}");
}

#[test]
fn clone_prints_the_folder_and_finds_it_again() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let there = root.join("there");
    std::fs::create_dir(&there).unwrap();
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec![
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "one",
        ],
    ] {
        let git = std::process::Command::new("git")
            .args(args)
            .current_dir(&there)
            .status();
        assert!(git.unwrap().success());
    }
    // Stands in for github.com.
    let config = format!(
        "[url \"file://{}\"]\n\tinsteadOf = https://github.com/o/n.git\n",
        there.display()
    );
    std::fs::write(root.join("gitconfig"), config).unwrap();
    std::fs::write(root.join("config.toml"), "[clone]\ndir = \"~/code\"\n").unwrap();
    let clone = |args: &[&str]| {
        let mut command = detente();
        command
            .arg("clone")
            .args(args)
            .current_dir(&root)
            .env("HOME", &root)
            .env("XDG_STATE_HOME", root.join("state"))
            .env_remove("DETENTE_RECENT")
            .env("DETENTE_CONFIG", root.join("config.toml"))
            .env("GIT_CONFIG_GLOBAL", root.join("gitconfig"))
            .env("GIT_SSH_COMMAND", "false");
        command.assert()
    };
    let to = root.join("code/o/n");
    let printed = format!("{}\n", to.display());
    clone(&["o/n"]).success().stdout(printed.clone());
    assert!(to.join(".git").is_dir());
    let folders = std::fs::read_to_string(root.join("state/detente/folders.json")).unwrap();
    assert!(folders.contains("code/o/n"), "{folders}");
    clone(&["https://github.com/o/n/pull/3", "here"])
        .success()
        .stdout(format!("{}\n", root.join("here").display()));
    // Found without asking the remote.
    std::fs::write(root.join("gitconfig"), "").unwrap();
    clone(&["o/n"]).success().stdout(printed);
    clone(&["o"])
        .code(2)
        .stderr(predicate::str::contains("not a repository"));
}

/// What it refuses before it asks GitHub (CLI-18); the rest is tested in `src/update.rs`.
#[test]
fn update_takes_a_release_that_is_not_older() {
    for name in ["update", "self-update"] {
        let to = |version: &str| detente().args([name, "--yes", "--to", version]).assert();
        to("0.0.1").code(2).stderr(predicate::str::contains(
            "is newer than 0.0.1: an older one is not installed",
        ));
        (to("latest").code(2)).stderr(predicate::str::contains("not a release like 0.18.0"));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn install_desktop_writes_an_entry_that_runs_this_binary() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let mut command = detente();
        command
            .arg("install-desktop")
            .args(args)
            .env("HOME", dir.path())
            // No desktop's tools are run.
            .env("PATH", dir.path().join("bin"))
            .env_remove("XDG_DATA_HOME");
        command.assert().success()
    };
    let share = dir.path().join(".local/share");
    let (entry, icon) = (
        share.join("applications/detente.desktop"),
        share.join("icons/hicolor/scalable/apps/detente.svg"),
    );
    let both = format!("{}\n{}\n", entry.display(), icon.display());
    let exe = assert_cmd::cargo::cargo_bin("detente");
    let exec = |program: &std::path::Path| format!("Exec=\"{}\" %u\n", program.display());
    run(&[]).stdout(both.clone());
    let text = std::fs::read_to_string(&entry).unwrap();
    assert!(text.contains(&exec(&exe)), "{text}");
    assert!(text.contains("MimeType=x-scheme-handler/detente;\n"));
    assert!(std::fs::read_to_string(&icon).unwrap().contains("<svg"));

    // A link to it on the PATH is what the entry runs.
    std::fs::create_dir(dir.path().join("bin")).unwrap();
    let link = dir.path().join("bin/detente");
    std::os::unix::fs::symlink(&exe, &link).unwrap();
    run(&[]).stdout(both.clone());
    let text = std::fs::read_to_string(&entry).unwrap();
    assert!(text.contains(&exec(&link)), "{text}");

    run(&["--remove"]).stdout(both);
    assert!(!entry.exists() && !icon.exists());
    run(&["--remove"]).stdout("");
}

/// What the app reads through the user's shell (CLI-17).
#[cfg(unix)]
#[test]
fn the_environment_is_written_between_marks() {
    let out = detente()
        .arg("shell-env")
        .env_clear()
        .envs([("A", "1=2"), ("B", "two\nlines")])
        .assert()
        .success();
    let written = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    let vars = (written.strip_prefix("\0detente-env\0"))
        .and_then(|vars| vars.strip_suffix("\0detente-env\0"))
        .unwrap();
    // macOS gives every program one of its own.
    let own = |var: &&str| !var.starts_with("__CF_USER_TEXT_ENCODING=");
    let mut vars: Vec<&str> = vars.split_terminator('\0').filter(own).collect();
    vars.sort_unstable();
    assert_eq!(vars, ["A=1=2", "B=two\nlines"]);
}

#[cfg(all(target_os = "linux", feature = "gui"))]
#[test]
fn without_a_display_no_window_is_opened() {
    let dir = tempfile::tempdir().unwrap();
    for args in [&["serve"][..], &[]] {
        detente()
            .args(args)
            .current_dir(dir.path())
            .env("DETENTE_SOCKET", dir.path().join("detente.sock"))
            .env_remove("WAYLAND_DISPLAY")
            .env("DISPLAY", "")
            .assert()
            .code(2)
            .stderr(predicate::str::starts_with("error: no display to open"));
    }
}

/// Started as from a desktop menu, without `TERM`: this shell's startup files have no display, so
/// what is said tells whose environment was used. The app leads a session of its own by then.
#[cfg(all(target_os = "linux", feature = "gui"))]
#[test]
fn the_app_has_the_environment_of_the_user_s_shell() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let (shell, asked) = (dir.path().join("shell"), dir.path().join("asked"));
    let text = format!(
        "#!/bin/sh\necho \"$1 $2 $3\" $((PPID - $(cut -d ' ' -f 6 /proc/$$/stat))) >>'{}'\n\
         export DISPLAY=\neval \"$4\"\n",
        asked.display()
    );
    std::fs::write(&shell, text).unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    detente()
        .args(["serve", "--detached"])
        .env("DETENTE_SOCKET", dir.path().join("detente.sock"))
        .env("SHELL", &shell)
        .env("DISPLAY", ":nowhere")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DETENTE_SHELL_ENV")
        .env_remove("TERM")
        .assert()
        .code(2)
        .stderr(predicate::str::starts_with("error: no display to open"));
    let asked = std::fs::read_to_string(asked).unwrap();
    assert_eq!(asked, "-l -i -c 0\n", "once");
}
