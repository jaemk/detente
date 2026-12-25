//! The scripts a release runs.
#![cfg(unix)]

use std::path::Path;
use std::process::Command;

#[test]
fn release_notes_have_each_item_on_a_line() {
    let changelog = "\
# Changelog

## [0.2.0] - 2026-12-25

### Added

- One `thing`
  over lines
  and more.
- Another.
  1. Of
     two.
  2. Parts.

A paragraph
goes on.

```toml
a = 1
  b = 2
```

## [0.1.0]

- The first.
";
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("CHANGELOG.md");
    std::fs::write(&file, changelog).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/changelog-section.sh");
    let section = |version: &str| {
        let of = [script.as_path(), Path::new(version), &file];
        Command::new("bash").args(of).output().unwrap()
    };
    let notes = "\
### Added

- One `thing` over lines and more.
- Another.
  1. Of two.
  2. Parts.

A paragraph goes on.

```toml
a = 1
  b = 2
```
";
    let made = section("0.2.0");
    assert!(made.status.success());
    assert_eq!(String::from_utf8(made.stdout).unwrap(), notes);
    assert_eq!(section("0.1.0").stdout, b"- The first.\n");
    assert!(!section("0.3.0").status.success());
}
