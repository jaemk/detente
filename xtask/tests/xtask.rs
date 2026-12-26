use std::ffi::OsString;
use std::fs;
use std::io::Cursor;
use std::path::Path;

use assert_cmd::Command;
use icns::{IconFamily, Image};
use plist::Value;
use predicates::prelude::*;

fn run(args: &[&str]) -> Result<String, String> {
    let mut out = Vec::new();
    let args = std::iter::once("xtask")
        .chain(args.iter().copied())
        .map(OsString::from);
    xtask::run(args, &mut out).map(|()| String::from_utf8(out).unwrap())
}

fn path(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn check_icns(bytes: &[u8]) {
    let family = IconFamily::read(Cursor::new(bytes)).unwrap();
    assert_eq!(family.available_icons().len(), xtask::ICON_SLOTS.len());
    for (slot, size) in xtask::ICON_SLOTS {
        let image = family.get_icon_with_type(slot).unwrap();
        assert_eq!((image.width(), image.height()), (size, size), "{slot:?}");
    }
}

/// A stand-in `detente` that prints a completion script naming its shell and `mark`, and writes
/// one man page holding `mark`.
fn fake_detente(mark: &str) -> Vec<u8> {
    format!(
        "#!/bin/sh\ncase \"$1\" in\n  completions) echo \"$2 {mark}\" ;;\n  man) mkdir -p \"$3\" && echo {mark} > \"$3/detente.1\" ;;\n  *) exit 3 ;;\nesac\n"
    )
    .into_bytes()
}

#[cfg(unix)]
fn executable(path: &Path, bytes: &[u8]) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[test]
fn bundle_layout() {
    let tmp = tempfile::tempdir().unwrap();
    let binary = tmp.path().join("detente-built");
    executable(&binary, &fake_detente("first"));
    let out = tmp.path().join("out");

    let printed = run(&["bundle", "--binary", path(&binary), "--out", path(&out)]).unwrap();
    let app = out.join("Detente.app");
    assert_eq!(printed, format!("{}\n", app.display()));

    let contents = app.join("Contents");
    let exe = contents.join("MacOS/detente");
    assert_eq!(fs::read(&exe).unwrap(), fake_detente("first"));
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&exe).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }
    // The bundled binary's completion scripts and man pages, for the cask to link.
    for (shell, name) in xtask::COMPLETIONS {
        let script = fs::read_to_string(contents.join("Resources/completions").join(name)).unwrap();
        assert_eq!(script, format!("{shell} first\n"));
    }
    assert_eq!(xtask::man_pages(&app).unwrap(), ["detente.1"]);
    assert_eq!(fs::read(contents.join("PkgInfo")).unwrap(), b"APPL????");
    check_icns(&fs::read(contents.join("Resources/detente.icns")).unwrap());
    for (name, text) in xtask::LICENSES {
        let p = contents.join("Resources").join(name);
        assert_eq!(fs::read_to_string(p).unwrap(), text, "{name}");
    }

    let plist = Value::from_file(contents.join("Info.plist")).unwrap();
    assert_eq!(plist, xtask::info_plist());
    let text = fs::read_to_string(contents.join("Info.plist")).unwrap();
    assert!(text.starts_with("<?xml"), "{text}");

    // Sealed, or macOS calls a downloaded one damaged.
    #[cfg(target_os = "macos")]
    {
        let checked = std::process::Command::new("codesign")
            .args(["--verify", "--strict"])
            .arg(&app)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&checked.stderr);
        assert!(checked.status.success(), "{said}");
    }

    // A second run replaces the bundle.
    fs::write(contents.join("stale"), b"").unwrap();
    executable(&binary, &fake_detente("new"));
    run(&["bundle", "--binary", path(&binary), "--out", path(&out)]).unwrap();
    assert!(!contents.join("stale").exists());
    assert_eq!(fs::read(&exe).unwrap(), fake_detente("new"));

    // The binary may come from the bundle being replaced.
    run(&["bundle", "--binary", path(&exe), "--out", path(&out)]).unwrap();
    assert_eq!(fs::read(&exe).unwrap(), fake_detente("new"));

    // A missing binary leaves the existing bundle alone.
    let missing = tmp.path().join("missing");
    run(&["bundle", "--binary", path(&missing), "--out", path(&out)]).unwrap_err();
    assert_eq!(fs::read(&exe).unwrap(), fake_detente("new"));

    // A binary that fails to print its completions fails the bundle.
    executable(&binary, b"#!/bin/sh\necho broken >&2\nexit 1\n");
    let e = run(&["bundle", "--binary", path(&binary), "--out", path(&out)]).unwrap_err();
    assert!(e.contains("broken"), "{e}");
}

#[test]
fn bundle_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("missing");
    let e = run(&[
        "bundle",
        "--binary",
        path(&missing),
        "--out",
        path(tmp.path()),
    ])
    .unwrap_err();
    assert!(e.starts_with(&format!("{}: ", missing.display())), "{e}");

    // The output directory is a file.
    let file = tmp.path().join("file");
    fs::write(&file, b"").unwrap();
    let e = run(&["bundle", "--binary", path(&file), "--out", path(&file)]).unwrap_err();
    assert!(e.contains("file/Detente.app/Contents/MacOS: "), "{e}");
    let e = run(&["icon", "--out", path(&file)]).unwrap_err();
    assert!(e.starts_with(&format!("{}: ", file.display())), "{e}");
}

#[test]
fn info_plist() {
    let plist = xtask::info_plist();
    let d = plist.as_dictionary().unwrap();
    let s = |k: &str| d[k].as_string().unwrap().to_owned();
    assert_eq!(s("CFBundleIdentifier"), "io.github.jaemk.detente");
    assert_eq!(s("CFBundleName"), "Detente");
    assert_eq!(s("CFBundleDisplayName"), "Detente");
    assert_eq!(s("CFBundleExecutable"), "detente");
    assert_eq!(s("CFBundleIconFile"), "detente");
    assert_eq!(s("CFBundlePackageType"), "APPL");
    let version = env!("CARGO_PKG_VERSION").split('-').next().unwrap();
    assert_eq!(s("CFBundleShortVersionString"), version);
    assert_eq!(s("CFBundleVersion"), version);
    assert_eq!(s("LSMinimumSystemVersion"), "10.15.7");
    assert_eq!(
        s("LSApplicationCategoryType"),
        "public.app-category.developer-tools"
    );
    assert_eq!(d["NSHighResolutionCapable"].as_boolean(), Some(true));
    let types = d["CFBundleURLTypes"].as_array().unwrap();
    let schemes = types[0].as_dictionary().unwrap()["CFBundleURLSchemes"].as_array();
    assert_eq!(schemes.unwrap(), &vec!["detente".into()]);
}

#[test]
fn icon_files() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("icons");
    let printed = run(&["icon", "--out", path(&dir)]).unwrap();
    assert_eq!(printed, format!("{}\n", dir.join("detente.icns").display()));
    check_icns(&fs::read(dir.join("detente.icns")).unwrap());
    let png = Image::read_png(Cursor::new(fs::read(dir.join("detente.png")).unwrap())).unwrap();
    assert_eq!((png.width(), png.height()), (1024, 1024));
    // Transparent outside the rounded square, opaque inside it.
    let px = |x: u32, y: u32| png.data()[((y * 1024 + x) * 4 + 3) as usize];
    assert_eq!(px(10, 10), 0);
    assert_eq!(px(512, 200), 255);
}

#[test]
fn cask() {
    let sha = "0123456789abcdef".repeat(4);
    let printed = run(&[
        "cask",
        "--url",
        "https://example.com/Detente.zip",
        "--sha256",
        &sha,
        "--homepage",
        "https://example.com",
    ])
    .unwrap();
    assert_eq!(
        printed,
        format!(
            r##"# Generated by `cargo xtask cask` and committed by .github/workflows/release.yml
# on each release; do not edit by hand.
cask "detente" do
  version "{}"
  sha256 "{sha}"

  url "https://example.com/Detente.zip"
  name "Detente"
  desc "Review code changes and GitHub pull requests, alone or with a coding agent"
  homepage "https://example.com"

  app "Detente.app"
  binary "#{{appdir}}/Detente.app/Contents/MacOS/detente"
end
"##,
            env!("CARGO_PKG_VERSION")
        )
    );
    let e = run(&["cask", "--url", "u", "--sha256", "nope", "--homepage", "h"]).unwrap_err();
    assert_eq!(e, "not a SHA-256 checksum: \"nope\"");
}

/// The value of `key "..."` on its own line in a cask.
fn cask_field<'a>(cask: &'a str, key: &str) -> &'a str {
    let prefix = format!("  {key} \"");
    cask.lines()
        .find_map(|l| l.strip_prefix(&prefix)?.strip_suffix('"'))
        .unwrap_or_else(|| panic!("no {key} in the cask"))
}

/// The committed tap cask is exactly what `cargo xtask cask` prints for its
/// release, so the workflow's update of it is a version and checksum diff.
/// There is none until the first release with an app.
#[test]
fn committed_cask() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Casks/detente.rb");
    let Ok(committed) = fs::read_to_string(path) else {
        return;
    };
    let version = cask_field(&committed, "version");
    let url = format!(
        "https://github.com/jaemk/detente/releases/download/v{version}/Detente-v{version}.zip"
    );
    // The man pages are the released binary's; casks before them link none.
    let pages: Vec<String> = committed
        .lines()
        .filter_map(|l| l.trim().strip_prefix("manpage \"")?.strip_suffix('"'))
        .filter_map(|p| Some(p.rsplit_once('/')?.1.to_string()))
        .collect();
    let regenerated = xtask::cask(
        version,
        &url,
        cask_field(&committed, "sha256"),
        "https://github.com/jaemk/detente",
        (!pages.is_empty()).then_some(pages.as_slice()),
    )
    .unwrap();
    assert_eq!(committed, regenerated);
}

#[test]
fn usage() {
    assert!(
        run(&["--help"])
            .unwrap()
            .contains("Packaging tasks for detente")
    );
    let e = run(&["frobnicate"]).unwrap_err();
    assert!(e.contains("frobnicate"), "{e}");
}

#[test]
fn binary_exit_codes() {
    Command::cargo_bin("xtask")
        .unwrap()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("bundle"));
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["cask", "--url", "u", "--sha256", "x", "--homepage", "h"])
        .assert()
        .failure()
        .stderr("not a SHA-256 checksum: \"x\"\n");
}
