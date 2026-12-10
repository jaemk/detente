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
    config(&path, &[])
        .assert()
        .code(1)
        .stderr(format!("no settings file at {}\n", path.display()));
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
    config(&path, &["edit"])
        .env("EDITOR", "false")
        .assert()
        .failure();
    config(&path, &["edit"])
        .env("EDITOR", "detente-no-such-editor")
        .assert()
        .code(2);
}
