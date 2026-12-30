//! `detente resolve` against real merges in throwaway repositories, with the user's and the
//! system's git config ignored.

use std::path::Path;
use std::process::Command as Std;

use assert_cmd::Command;
use predicates::prelude::*;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Std::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args([
            "-c",
            "init.defaultBranch=main",
            "-c",
            "merge.conflictStyle=merge",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap()
}

/// A repository mid-merge: `topic` and `main` each changed `file` from `base`.
fn conflicted(base: &str, ours: &str, theirs: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    std::fs::write(d.join("file"), base).unwrap();
    git(d, &["add", "file"]);
    git(d, &["commit", "-qm", "base"]);
    git(d, &["checkout", "-qb", "topic"]);
    std::fs::write(d.join("file"), theirs).unwrap();
    git(d, &["commit", "-qam", "theirs"]);
    git(d, &["checkout", "-q", "main"]);
    std::fs::write(d.join("file"), ours).unwrap();
    git(d, &["commit", "-qam", "ours"]);
    git(d, &["merge", "-q", "topic"]);
    assert_eq!(
        git(d, &["diff", "--name-only", "--diff-filter=U"]),
        "file\n"
    );
    dir
}

/// As [`conflicted`], in a repository that has git write markers of nine characters.
fn conflicted_with_long_markers(base: &str, ours: &str, theirs: &str) -> tempfile::TempDir {
    let dir = conflicted(base, ours, theirs);
    let d = dir.path();
    git(d, &["merge", "--abort"]);
    std::fs::write(d.join(".gitattributes"), "file conflict-marker-size=9\n").unwrap();
    git(d, &["merge", "-q", "topic"]);
    dir
}

fn detente(dir: &Path) -> Command {
    let mut cmd = Command::cargo_bin("detente").unwrap();
    cmd.current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    cmd
}

#[test]
fn resolves_word_level_changes_and_stages() {
    let dir = conflicted(
        "fn f(a: u32) -> u32 {}\n",
        "fn f(a: u64) -> u32 {}\n",
        "fn f(a: u32) -> u64 {}\n",
    );
    let d = dir.path();
    detente(d)
        .arg("resolve")
        .assert()
        .success()
        .stdout("file: resolved\n");
    assert_eq!(
        std::fs::read_to_string(d.join("file")).unwrap(),
        "fn f(a: u64) -> u64 {}\n"
    );
    assert_eq!(git(d, &["diff", "--name-only", "--diff-filter=U"]), "");
}

#[test]
fn leaves_real_conflicts_as_diff3_markers() {
    // One conflict the wand settles and one it can't: the file is rewritten with the rest.
    let dir = conflicted(
        "a b c\nkeep\nx = 1\n",
        "A b c\nkeep\nx = 2\n",
        "a b C\nkeep\nx = 3\n",
    );
    let d = dir.path();
    detente(d)
        .args(["resolve", "file"])
        .assert()
        .code(1)
        .stdout("file: 1 conflict left\n");
    assert_eq!(
        std::fs::read_to_string(d.join("file")).unwrap(),
        "A b C\nkeep\n<<<<<<< ours\nx = 2\n||||||| base\nx = 1\n=======\nx = 3\n>>>>>>> theirs\n"
    );
    assert_eq!(
        git(d, &["diff", "--name-only", "--diff-filter=U"]),
        "file\n"
    );
}

#[test]
fn markers_are_of_the_size_the_repository_asks_for() {
    let dir = conflicted_with_long_markers(
        "a b c\nkeep\nx = 1\n",
        "A b c\nkeep\nx = 2\n",
        "a b C\nkeep\nx = 3\n",
    );
    let d = dir.path();
    // One conflict, to git, for two this near each other.
    let listed = "file:1-9: HEAD <-> topic\n";
    detente(d).arg("conflicts").assert().code(1).stdout(listed);
    // A file given, from another directory.
    let outside = tempfile::tempdir().unwrap();
    detente(outside.path())
        .arg("conflicts")
        .arg(d.join("file"))
        .assert()
        .code(1)
        .stdout(predicate::str::ends_with("file:1-9: HEAD <-> topic\n"));
    detente(d)
        .args(["resolve", "file"])
        .assert()
        .code(1)
        .stdout("file: 1 conflict left\n");
    assert_eq!(
        std::fs::read_to_string(d.join("file")).unwrap(),
        "A b C\nkeep\n<<<<<<<<< ours\nx = 2\n||||||||| base\nx = 1\n=========\nx = 3\n\
         >>>>>>>>> theirs\n"
    );
    let listed = "file:3-9: ours <-> theirs\n";
    detente(d).arg("conflicts").assert().code(1).stdout(listed);
    // What it wrote itself is no edit by hand, nor what it wrote with markers of seven.
    detente(d).args(["resolve", "file"]).assert().code(1);
    let written = std::fs::read_to_string(d.join("file")).unwrap();
    let before = ["<", "|", "=", ">"].iter().fold(written, |text, mark| {
        text.replace(&mark.repeat(9), &mark.repeat(7))
    });
    std::fs::write(d.join("file"), before).unwrap();
    detente(d).args(["resolve", "file"]).assert().code(1);
    // One is an edit still.
    let edited = std::fs::read_to_string(d.join("file")).unwrap() + "more\n";
    std::fs::write(d.join("file"), edited).unwrap();
    detente(d).args(["resolve", "file"]).assert().code(2);
}

#[test]
fn a_file_with_nothing_resolved_keeps_gits_markers() {
    let dir = conflicted("x = 1\n", "x = 2\n", "x = 3\n");
    let d = dir.path();
    let before = std::fs::read_to_string(d.join("file")).unwrap();
    assert!(before.contains("<<<<<<< HEAD"), "{before}");
    detente(d)
        .args(["resolve", "file"])
        .assert()
        .code(1)
        .stdout("file: 1 conflict left\n");
    assert_eq!(std::fs::read_to_string(d.join("file")).unwrap(), before);
    assert_eq!(
        git(d, &["diff", "--name-only", "--diff-filter=U"]),
        "file\n"
    );
}

#[test]
fn dry_run_writes_nothing() {
    let dir = conflicted("a b c\n", "A b c\n", "a b C\n");
    let d = dir.path();
    let before = std::fs::read_to_string(d.join("file")).unwrap();
    detente(d)
        .args(["resolve", "--dry-run"])
        .assert()
        .success()
        .stdout("file: resolved\n");
    assert_eq!(std::fs::read_to_string(d.join("file")).unwrap(), before);
}

#[test]
fn reports_delete_modify_conflicts() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    std::fs::write(d.join("file"), "a\n").unwrap();
    git(d, &["add", "file"]);
    git(d, &["commit", "-qm", "base"]);
    git(d, &["checkout", "-qb", "topic"]);
    std::fs::write(d.join("file"), "b\n").unwrap();
    git(d, &["commit", "-qam", "theirs"]);
    git(d, &["checkout", "-q", "main"]);
    git(d, &["rm", "-q", "file"]);
    git(d, &["commit", "-qm", "ours"]);
    git(d, &["merge", "-q", "topic"]);
    detente(d).arg("resolve").assert().code(2).stderr(
        "error: file: deleted on our side and changed on theirs; keep a side with \
             `detente resolve --keep ours|theirs FILE`\n",
    );
}

/// A repository mid-merge where `text` conflicts and `gone`, deleted by us, was changed by them.
fn text_and_deleted() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    std::fs::write(d.join("text"), "a\n").unwrap();
    std::fs::write(d.join("gone"), "a\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "base"]);
    git(d, &["checkout", "-qb", "topic"]);
    std::fs::write(d.join("text"), "b\n").unwrap();
    std::fs::write(d.join("gone"), "b\n").unwrap();
    git(d, &["commit", "-qam", "theirs"]);
    git(d, &["checkout", "-q", "main"]);
    std::fs::write(d.join("text"), "c\n").unwrap();
    git(d, &["rm", "-q", "gone"]);
    git(d, &["commit", "-qam", "ours"]);
    git(d, &["merge", "-q", "topic"]);
    dir
}

fn unmerged(dir: &Path) -> String {
    git(dir, &["diff", "--name-only", "--diff-filter=U"])
}

#[test]
fn conflicts_without_files_lists_the_unmerged_ones() {
    let dir = text_and_deleted();
    let d = dir.path();
    detente(d)
        .arg("conflicts")
        .assert()
        .code(1)
        .stdout("text:1-5: HEAD <-> topic\n")
        .stderr("gone: not a text merge: deleted on our side and changed on theirs\n");
    // Nothing unmerged: nothing to say.
    git(d, &["merge", "--abort"]);
    detente(d).arg("conflicts").assert().success().stdout("");
}

#[test]
fn keep_takes_a_side_of_files_that_are_not_text_merges() {
    let dir = text_and_deleted();
    let d = dir.path();
    detente(d)
        .args(["resolve", "--keep", "theirs", "text"])
        .assert()
        .code(2)
        .stderr("error: text is a text conflict; resolve it without --keep\n");
    detente(d)
        .args(["resolve", "--keep", "theirs", "--dry-run", "gone"])
        .assert()
        .success()
        .stdout("gone: would keep their side\n");
    assert_eq!(unmerged(d), "gone\ntext\n");
    detente(d)
        .args(["resolve", "--keep", "theirs", "gone"])
        .assert()
        .success()
        .stdout("gone: kept their version\n");
    assert_eq!(std::fs::read_to_string(d.join("gone")).unwrap(), "b\n");
    assert_eq!(unmerged(d), "text\n");
    detente(d)
        .args(["resolve", "--keep", "ours"])
        .assert()
        .code(2);
}

#[test]
fn keep_deletes_what_that_side_deleted() {
    let dir = text_and_deleted();
    let d = dir.path();
    detente(d)
        .args(["resolve", "--keep", "ours", "gone"])
        .assert()
        .success()
        .stdout("gone: deleted, as ours did\n");
    assert!(!d.join("gone").exists());
    assert_eq!(unmerged(d), "text\n");
}

const EDITED: &str = "edited by hand, so left as it is; --force overwrites it";

#[test]
fn keeps_files_edited_by_hand_unless_forced() {
    let dir = conflicted("a b c\n", "A b c\n", "a b C\n");
    let d = dir.path();
    // Still has markers, and then does not.
    let merged = std::fs::read_to_string(d.join("file")).unwrap();
    for edit in [format!("{merged}more\n"), "by hand\n".to_owned()] {
        std::fs::write(d.join("file"), &edit).unwrap();
        for args in [&["resolve"][..], &["resolve", "--dry-run"]] {
            detente(d)
                .args(args)
                .assert()
                .code(2)
                .stdout("")
                .stderr(predicate::str::contains(EDITED));
        }
        assert_eq!(std::fs::read_to_string(d.join("file")).unwrap(), edit);
        assert_eq!(
            git(d, &["diff", "--name-only", "--diff-filter=U"]),
            "file\n"
        );
    }
    detente(d).args(["resolve", "--force"]).assert().success();
    assert_eq!(std::fs::read_to_string(d.join("file")).unwrap(), "A b C\n");
}

#[test]
fn takes_files_as_git_or_detente_wrote_them() {
    let (base, ours, theirs) = (
        "top\nx = 1\nend\n",
        "top\nx = 2\nend\n",
        "top\nx = 3\nend\n",
    );
    // Each side also changed lines git merged without a conflict.
    let clean = (
        "1\nk1\nx = 1\nk2\n3\n",
        "ONE\nk1\nx = 2\nk2\n3\n",
        "1\nk1\nx = 3\nk2\nTHREE\n",
    );
    for (base, ours, theirs) in [(base, ours, theirs), clean] {
        for style in ["merge", "diff3", "zdiff3"] {
            let dir = conflicted(base, ours, theirs);
            let d = dir.path();
            git(
                d,
                &["checkout", &format!("--conflict={style}"), "--", "file"],
            );
            detente(d).arg("resolve").assert().code(1);
            // What it just wrote.
            detente(d).arg("resolve").assert().code(1);
        }
    }

    // CRLF in the work tree only.
    let dir = conflicted(base, ours, theirs);
    let d = dir.path();
    let merged = std::fs::read_to_string(d.join("file")).unwrap();
    std::fs::write(d.join("file"), merged.replace('\n', "\r\n")).unwrap();
    detente(d).arg("resolve").assert().code(1);
}

#[test]
fn takes_a_file_git_was_told_not_to_merge() {
    let dir = conflicted("1\nx\n3\n", "1\nours\n3\n", "1\ntheirs\n3\n");
    let d = dir.path();
    std::fs::write(d.join("file"), "1\nours\n3\n").unwrap();
    // Without the attribute, someone took ours by hand.
    detente(d)
        .arg("resolve")
        .assert()
        .code(2)
        .stderr(predicate::str::contains(EDITED));
    std::fs::write(d.join(".gitattributes"), "file -merge\n").unwrap();
    detente(d)
        .arg("resolve")
        .assert()
        .code(1)
        .stdout("file: 1 conflict left\n");
}

#[test]
fn takes_lines_both_sides_replaced_as_one_conflict() {
    let ours = "A\n\nb\n\nc\n\nend\n";
    let dir = conflicted("a\n\nb\n\nc\n\nend\n", ours, "x\n\nend\n");
    let d = dir.path();
    detente(d)
        .arg("resolve")
        .assert()
        .code(1)
        .stdout("file: 1 conflict left\n");
    let written = std::fs::read_to_string(d.join("file")).unwrap();
    assert!(written.contains("A\n\nb\n\nc\n"), "{written}");
}

#[test]
fn takes_files_added_on_both_sides_as_git_wrote_them() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    git(d, &["commit", "-qm", "base", "--allow-empty"]);
    git(d, &["checkout", "-qb", "topic"]);
    std::fs::write(d.join("file"), "same\ntheirs\n").unwrap();
    git(d, &["add", "file"]);
    git(d, &["commit", "-qm", "theirs"]);
    git(d, &["checkout", "-q", "main"]);
    std::fs::write(d.join("file"), "same\nours\n").unwrap();
    git(d, &["add", "file"]);
    git(d, &["commit", "-qm", "ours"]);
    git(d, &["merge", "-q", "topic"]);

    detente(d)
        .arg("resolve")
        .assert()
        .code(1)
        .stdout("file: 1 conflict left\n");
}

#[cfg(unix)]
#[test]
fn leaves_conflicted_symlinks_and_what_they_point_to_alone() {
    use std::os::unix::fs::symlink;

    let outside = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(outside.path(), "precious\n").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let link = |to: &Path| {
        let _ = std::fs::remove_file(d.join("link"));
        symlink(to, d.join("link")).unwrap();
        git(d, &["add", "link"]);
    };
    git(d, &["init", "-q"]);
    link(Path::new("base"));
    git(d, &["commit", "-qm", "base"]);
    git(d, &["checkout", "-qb", "topic"]);
    link(Path::new("theirs"));
    git(d, &["commit", "-qm", "theirs"]);
    git(d, &["checkout", "-q", "main"]);
    link(outside.path());
    git(d, &["commit", "-qm", "ours"]);
    git(d, &["merge", "-q", "topic"]);

    detente(d)
        .arg("resolve")
        .assert()
        .code(2)
        .stderr(predicate::str::contains("link: "))
        .stderr(predicate::str::contains("symbolic link"));
    assert_eq!(
        std::fs::read_to_string(outside.path()).unwrap(),
        "precious\n"
    );
    assert_eq!(std::fs::read_link(d.join("link")).unwrap(), outside.path());
}

#[test]
fn rejects_files_that_are_not_unmerged() {
    let dir = conflicted("x = 1\n", "x = 2\n", "x = 3\n");
    let d = dir.path();
    std::fs::write(d.join("other"), "").unwrap();
    detente(d)
        .args(["resolve", "other"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("other: not an unmerged file"));
}
