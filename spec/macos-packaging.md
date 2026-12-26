# macOS Packaging

The app bundle, its icon, the Homebrew cask, and the release build. Built by the `xtask` crate
(`cargo xtask ...`); tests: `xtask/tests/xtask.rs` and the unit tests in `xtask/src`.

## MACOSP-1 Bundle

`cargo xtask bundle --binary PATH [--out DIR]` writes `DIR/Detente.app` (default `DIR` is
`target/bundle`), replacing any existing bundle once `PATH` has been read (so `PATH` may be
inside it, and a missing `PATH` leaves it in place):

| Path | Contents |
|------|----------|
| `Contents/Info.plist` | MACOSP-2 |
| `Contents/PkgInfo` | `APPL????` |
| `Contents/MacOS/detente` | a copy of `PATH`, mode 0755 |
| `Contents/Resources/detente.icns` | MACOSP-3 |
| `Contents/Resources/LICENSE-MIT`, `LICENSE-APACHE` | the licenses |

On macOS the bundle is signed as a whole without a certificate (`codesign --sign -`). With the
linker's signature of the program alone, macOS calls a downloaded bundle damaged and offers no way to
open it.

The bundle runs the same `detente` binary as the CLI; with no arguments it opens the window
(CLI-1).

## MACOSP-2 Info.plist

An XML property list with `CFBundleIdentifier` `io.github.jaemk.detente`, `CFBundleName` and
`CFBundleDisplayName` `Detente`, `CFBundleExecutable` `detente`, `CFBundleIconFile` `detente`,
`CFBundlePackageType` `APPL`, `CFBundleShortVersionString` and `CFBundleVersion` set to the
workspace version without a pre-release suffix (`0.1.2-dev` -> `0.1.2`),
`LSMinimumSystemVersion` `10.15.7`, `NSHighResolutionCapable` true, and
`LSApplicationCategoryType` `public.app-category.developer-tools`.

## MACOSP-3 Icon

`crates/detente/assets/icon.svg` is the app icon: two lines joining into one on a rounded square. `cargo xtask
icon [--out DIR]` renders it to `DIR/detente.icns` (default `target/bundle`), with PNG images in
the ten iconset slots (16, 32, 128, 256 and 512 points at 1x and 2x), and to a 1024 pixel
`DIR/detente.png`. The bundle (MACOSP-1) renders the `.icns` the same way.

## MACOSP-4 Homebrew cask

`cargo xtask cask --url URL --sha256 HEX --homepage URL` prints a Homebrew cask `detente` for a
zip of the bundle at `URL`: a header saying it is generated, the workspace version, the
checksum, `app "Detente.app"`, and `binary` linking `detente` on the PATH from inside the
bundle. A checksum that is not 64 hex digits, or a value containing `"`, `\`, `#`, or a control
character, is an error. With `--app PATH` it also links the bundle's completion scripts (`bash_completion`,
`zsh_completion`, `fish_completion`) and each of its man pages (`manpage`), which
`cargo xtask bundle` writes into `Contents/Resources/completions` and `Contents/Resources/man` by
running the bundled binary's `completions` and `man --dir` (CLI-11).

The repository is its own Homebrew tap: `Casks/detente.rb` is the cask for the latest release,
byte-for-byte what `cargo xtask cask` prints for that release's zip URL, checksum, and version.
After each release the `publish` job (MACOSP-5) commits the new cask to `main`. The tap also has
a `detente` formula for the plain binary (`Formula/detente.rb`, written by
`scripts/update-formula.sh`):

```
brew tap jaemk/detente https://github.com/jaemk/detente
brew trust jaemk/detente
brew install --cask detente
```

## MACOSP-5 Release build

The `app` job of `.github/workflows/release.yml` runs on a macOS runner: it builds `detente` for
`aarch64-apple-darwin` and `x86_64-apple-darwin`, joins them with `lipo`, bundles them
(MACOSP-1), zips the bundle with `ditto` as `Detente-vX.Y.Z.zip` with a build provenance
attestation, and prints the cask (MACOSP-4) for the zip's `vX.Y.Z` release URL. The `release`
job attaches the zip and cask to the GitHub release, and the `publish` job commits the cask to
`Casks/detente.rb` on `main` unless it is already current. The bundle is not
notarized, so Gatekeeper refuses the first launch until it is allowed in System Settings.

## MACOSP-6 Unverified on macOS

Not yet checked on a Mac: the icon in Finder and the Dock, and `brew install --cask detente`
from the tap.
