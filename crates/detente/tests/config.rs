//! `detente config` with the settings file in a temporary directory.

use assert_cmd::Command;

/// `detente config ARGS` with the settings file at `path` and no editor chosen.
fn config(path: &std::path::Path, args: &[&str]) -> Command {
    let mut cmd = Command::cargo_bin("detente").unwrap();
    cmd.arg("config")
        .args(args)
        .env("DETENTE_CONFIG", path)
        .env_remove("VISUAL")
        .env_remove("EDITOR");
    cmd
}

#[test]
fn path_and_show_name_the_settings_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    config(&path, &["path"])
        .assert()
        .success()
        .stdout(format!("{}\n", path.display()));
    config(&path, &[]).assert().code(1).stderr(format!(
        "no settings file at {}, so the defaults: `detente config edit` writes one\n",
        path.display()
    ));
    std::fs::write(&path, "theme = \"dark\"\n").unwrap();
    config(&path, &["show"])
        .assert()
        .success()
        .stdout("theme = \"dark\"\n");
    config(&path, &[])
        .assert()
        .success()
        .stdout("theme = \"dark\"\n");
}

#[test]
fn edit_runs_the_editor_on_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new").join("config.toml");
    // `echo` stands in for an editor: it prints what it was given.
    config(&path, &["edit"])
        .env("EDITOR", "echo opened")
        .assert()
        .success()
        .stdout(format!("opened {}\n", path.display()));
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(written.contains("\n# vim = false"), "{written}");
    std::fs::write(&path, "vim = true\n").unwrap();
    config(&path, &["edit"])
        .env("EDITOR", "true")
        .assert()
        .success();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "vim = true\n",
        "a file already there is kept"
    );
    config(&path, &["edit"])
        .env("EDITOR", "false")
        .env("VISUAL", "echo visual")
        .assert()
        .success()
        .stdout(format!("visual {}\n", path.display()));
    // A path with a space in it, in quotes.
    let editor = dir.path().join("my editor");
    std::fs::write(&editor, "#!/bin/sh\necho \"$# $1\"\n").unwrap();
    config(&path, &["edit"])
        .env("EDITOR", format!("sh '{}' --wait", editor.display()))
        .assert()
        .success()
        .stdout("2 --wait\n");
    config(&path, &["edit"])
        .env("EDITOR", "'left open")
        .assert()
        .code(2);
    config(&path, &["edit"])
        .env("EDITOR", "false")
        .assert()
        .failure();
    config(&path, &["edit"])
        .env("EDITOR", "detente-no-such-editor")
        .assert()
        .code(2);
}

#[test]
fn keys_lists_the_defaults_then_the_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let out = config(&path, &["keys"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let out = String::from_utf8(out).unwrap();
    // Without the GUI there are no defaults to list.
    if cfg!(feature = "gui") {
        let quit = out.lines().next().unwrap();
        assert!(
            quit.starts_with("global") && quit.ends_with("Quit"),
            "{quit}"
        );
        assert!(
            out.lines().any(|l| l.ends_with("vim::NextWord")),
            "vim's too"
        );
    } else {
        assert_eq!(out, "");
    }
    assert!(!out.contains("(settings)"));

    std::fs::write(&path, "[keys.Workspace]\n\"alt-o\" = \"OpenFolder\"\n").unwrap();
    let out = config(&path, &["keys"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let out = String::from_utf8(out).unwrap();
    assert_eq!(
        out.lines().last(),
        Some("Workspace  alt-o  OpenFolder  (settings)")
    );
}

#[test]
fn link_prints_what_the_setting_says() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let link = |args: &[&str]| {
        let mut cmd = Command::cargo_bin("detente").unwrap();
        cmd.arg("link").args(args).env("DETENTE_CONFIG", &path);
        cmd
    };
    let pull = "https://github.com/o/n/pull/12";
    let wiki = "https://github.com/o/n/wiki";
    // Without a file, GitHub's.
    link(&[pull]).assert().success().stdout(format!("{pull}\n"));
    std::fs::write(&path, "[agent]\nlinks = \"web\"\n").unwrap();
    link(&[pull, wiki])
        .assert()
        .success()
        .stdout(format!("https://detente.kominick.com/pr/o/n/12\n{wiki}\n"));
    link(&["--to", "desktop", pull])
        .assert()
        .success()
        .stdout("detente://pr/o/n/12\n");
    std::fs::write(&path, "[agent]\nlinks = \"elsewhere\"\n").unwrap();
    link(&[pull]).assert().code(2).stdout("");
}

#[test]
fn check_says_what_is_wrong_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let none = format!("no settings file at {}: the defaults\n", path.display());
    config(&path, &["check"]).assert().success().stdout(none);
    std::fs::write(&path, "vim = true\n").unwrap();
    config(&path, &["check"])
        .assert()
        .success()
        .stdout(format!("{}: ok\n", path.display()));
    std::fs::write(&path, "vim = true\nrasie = false\n").unwrap();
    let checked = config(&path, &["check"]).assert().code(1);
    let said = String::from_utf8(checked.get_output().stderr.clone()).unwrap();
    assert!(said.contains("line 2") && said.contains("rasie"), "{said}");
}
