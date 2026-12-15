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
