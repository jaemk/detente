#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Packaging tasks: the macOS app bundle, its icon, and the Homebrew cask
//! (`spec/macos-packaging.md`).

use std::ffi::OsString;
use std::fmt::Display;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use icns::{IconFamily, IconType, Image};
use plist::{Dictionary, Value};
use resvg::{tiny_skia, usvg};

/// A failure, as the message printed for it.
pub type Result<T> = std::result::Result<T, String>;

/// The app's display name and bundle directory stem.
pub const APP: &str = "Detente";
/// The bundle identifier.
pub const BUNDLE_ID: &str = "io.github.jaemk.detente";
/// The workspace version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The app icon's source.
pub const ICON_SVG: &str = include_str!("../../assets/icon.svg");

/// Icon slots written to the `.icns`, with their pixel sizes.
pub const ICON_SLOTS: [(IconType, u32); 10] = [
    (IconType::RGBA32_16x16, 16),
    (IconType::RGBA32_16x16_2x, 32),
    (IconType::RGBA32_32x32, 32),
    (IconType::RGBA32_32x32_2x, 64),
    (IconType::RGBA32_128x128, 128),
    (IconType::RGBA32_128x128_2x, 256),
    (IconType::RGBA32_256x256, 256),
    (IconType::RGBA32_256x256_2x, 512),
    (IconType::RGBA32_512x512, 512),
    (IconType::RGBA32_512x512_2x, 1024),
];

/// detente's licenses, copied into the bundle's `Resources`.
pub const LICENSES: [(&str, &str); 2] = [
    ("LICENSE-MIT", include_str!("../../LICENSE-MIT")),
    ("LICENSE-APACHE", include_str!("../../LICENSE-APACHE")),
];

#[derive(Debug, Parser)]
#[command(name = "xtask", about = "Packaging tasks for detente")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Write Detente.app around a built `detente` binary.
    Bundle {
        /// The `detente` binary to bundle.
        #[arg(long)]
        binary: PathBuf,
        /// Directory to write Detente.app into.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Write detente.icns and detente.png from assets/icon.svg.
    Icon {
        /// Directory to write the icon files into.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Print a Homebrew cask for a zip of Detente.app.
    Cask {
        /// Where the zip is downloaded from.
        #[arg(long)]
        url: String,
        /// SHA-256 of the zip, in hex.
        #[arg(long)]
        sha256: String,
        /// The project's home page.
        #[arg(long)]
        homepage: String,
    },
}

/// Runs the command line `args` (including the program name), printing to `out`.
pub fn run(args: impl IntoIterator<Item = OsString>, out: &mut impl Write) -> Result<()> {
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(e) if !e.use_stderr() => {
            return write!(out, "{}", e.render()).map_err(|e| e.to_string());
        }
        Err(e) => return Err(e.to_string()),
    };
    let default_out = || Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/bundle");
    let printed = match cli.command {
        Command::Bundle { binary, out: dir } => {
            let app = bundle(&binary, &dir.unwrap_or_else(default_out))?;
            format!("{}\n", app.display())
        }
        Command::Icon { out: dir } => {
            let dir = dir.unwrap_or_else(default_out);
            write_icon(&dir)?;
            format!("{}\n", dir.join("detente.icns").display())
        }
        Command::Cask {
            url,
            sha256,
            homepage,
        } => cask(VERSION, &url, &sha256, &homepage)?,
    };
    out.write_all(printed.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|e| e.to_string())
}

/// The bundle's `Info.plist` (MACOSP-2).
pub fn info_plist() -> Value {
    let mut d = Dictionary::new();
    for (key, value) in [
        ("CFBundleIdentifier", BUNDLE_ID),
        ("CFBundleName", APP),
        ("CFBundleDisplayName", APP),
        ("CFBundleExecutable", "detente"),
        ("CFBundleIconFile", "detente"),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleInfoDictionaryVersion", "6.0"),
        ("CFBundleShortVersionString", bundle_version()),
        ("CFBundleVersion", bundle_version()),
        ("LSMinimumSystemVersion", "10.15.7"),
        (
            "LSApplicationCategoryType",
            "public.app-category.developer-tools",
        ),
    ] {
        d.insert(key.into(), value.into());
    }
    d.insert("NSHighResolutionCapable".into(), true.into());
    d.into()
}

/// The workspace version without its pre-release suffix (`0.1.2-dev` ->
/// `0.1.2`): bundle versions are period-separated integers.
pub fn bundle_version() -> &'static str {
    version_core(VERSION)
}

fn version_core(version: &str) -> &str {
    version.split_once('-').map_or(version, |(core, _)| core)
}

/// Renders the icon (MACOSP-3) as a square PNG of `size` pixels.
pub fn icon_png(size: u32) -> Result<Vec<u8>> {
    let tree = usvg::Tree::from_str(ICON_SVG, &usvg::Options::default())
        .map_err(|e| format!("cannot parse the icon: {e}"))?;
    let mut pixmap =
        tiny_skia::Pixmap::new(size, size).ok_or_else(|| format!("bad icon size {size}"))?;
    let scale = size as f32 / tree.size().width();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap
        .encode_png()
        .map_err(|e| format!("cannot encode the icon PNG: {e}"))
}

/// The icon (MACOSP-3) as an `.icns` file.
pub fn icns() -> Result<Vec<u8>> {
    let mut family = IconFamily::new();
    for (slot, size) in ICON_SLOTS {
        let image = Image::read_png(Cursor::new(icon_png(size)?))
            .map_err(|e| format!("cannot read the icon PNG: {e}"))?;
        family
            .add_icon_with_type(&image, slot)
            .map_err(|e| format!("cannot add the icon slot: {e}"))?;
    }
    let mut bytes = Vec::new();
    family
        .write(&mut bytes)
        .map_err(|e| format!("cannot write the icon family: {e}"))?;
    Ok(bytes)
}

/// Writes `detente.icns` and a 1024 pixel `detente.png` into `dir`.
pub fn write_icon(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir).map_err(|e| context(dir, e))?;
    write(&dir.join("detente.icns"), &icns()?)?;
    write(&dir.join("detente.png"), &icon_png(1024)?)
}

/// Writes `dir/Detente.app` around `binary` (MACOSP-1) and returns its path.
pub fn bundle(binary: &Path, dir: &Path) -> Result<PathBuf> {
    // Read the binary before removing the old bundle, which may hold it.
    let exe_bytes = fs::read(binary).map_err(|e| context(binary, e))?;
    let app = dir.join(format!("{APP}.app"));
    if app.exists() {
        fs::remove_dir_all(&app).map_err(|e| context(&app, e))?;
    }
    let contents = app.join("Contents");
    let macos = contents.join("MacOS");
    let resources = contents.join("Resources");
    for d in [&macos, &resources] {
        fs::create_dir_all(d).map_err(|e| context(d, e))?;
    }
    let exe = macos.join("detente");
    write(&exe, &exe_bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755))
            .map_err(|e| context(&exe, e))?;
    }
    let mut plist = Vec::new();
    info_plist()
        .to_writer_xml(&mut plist)
        .map_err(|e| format!("cannot encode Info.plist: {e}"))?;
    write(&contents.join("Info.plist"), &plist)?;
    write(&contents.join("PkgInfo"), b"APPL????")?;
    write(&resources.join("detente.icns"), &icns()?)?;
    for (name, text) in LICENSES {
        write(&resources.join(name), text.as_bytes())?;
    }
    Ok(app)
}

/// A Homebrew cask for version `version` of a zip of the bundle (MACOSP-4).
pub fn cask(version: &str, url: &str, sha256: &str, homepage: &str) -> Result<String> {
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("not a SHA-256 checksum: {sha256:?}"));
    }
    for (name, s) in [("version", version), ("url", url), ("homepage", homepage)] {
        if s.contains(['"', '\\', '#']) || s.chars().any(char::is_control) {
            return Err(format!("{name} cannot be quoted in a cask: {s:?}"));
        }
    }
    let sha256 = sha256.to_ascii_lowercase();
    Ok(format!(
        r##"# Generated by `cargo xtask cask` and committed by .github/workflows/release.yml
# on each release; do not edit by hand.
cask "detente" do
  version "{version}"
  sha256 "{sha256}"

  url "{url}"
  name "{APP}"
  desc "Code review GUI driven by coding agents over MCP"
  homepage "{homepage}"

  app "{APP}.app"
  binary "#{{appdir}}/{APP}.app/Contents/MacOS/detente"
end
"##
    ))
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::write(path, bytes).map_err(|e| context(path, e))
}

fn context(path: &Path, e: impl Display) -> String {
    format!("{}: {e}", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_are_validated() {
        let ok = "AB".repeat(32);
        let c = cask("1.0.0", "https://x/y.zip", &ok, "https://x").unwrap();
        assert!(
            c.contains(&format!("sha256 \"{}\"", "ab".repeat(32))),
            "{c}"
        );
        assert!(cask("1", "u", "ab", "h").is_err());
        assert!(cask("1", "u", &"g".repeat(64), "h").is_err());
    }

    #[test]
    fn values_must_quote() {
        let ok = "0".repeat(64);
        for bad in ["a\"b", "a\\b", "a#{b}", "a\nb"] {
            let e = cask(bad, "u", &ok, "h").unwrap_err();
            assert!(e.starts_with("version "), "{e}");
            let e = cask("1", bad, &ok, "h").unwrap_err();
            assert!(e.starts_with("url "), "{e}");
            let e = cask("1", "u", &ok, bad).unwrap_err();
            assert!(e.starts_with("homepage "), "{e}");
        }
    }

    #[test]
    fn bundle_versions_drop_the_prerelease() {
        assert_eq!(version_core("0.1.2-dev"), "0.1.2");
        assert_eq!(version_core("1.0.0-rc.1"), "1.0.0");
        assert_eq!(version_core("0.1.1"), "0.1.1");
    }

    #[test]
    fn bad_icon_size() {
        assert_eq!(icon_png(0).unwrap_err(), "bad icon size 0");
    }
}
