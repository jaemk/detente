# Changelog

All notable changes to `detente` are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project aims to
follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Releases carry binaries for macOS and Linux (arm64 and x86_64) and a Homebrew formula: `brew tap jaemk/detente https://github.com/jaemk/detente`, then `brew install jaemk/detente/detente`.
- Releases carry a universal `Detente.app` for macOS and a Homebrew cask for it: `brew install --cask detente` from the tap.

## [0.1.1] - 2026-12-06

### Changed

- Publish releases to crates.io through trusted publishing.

## [0.1.0] - 2026-12-06

### Added

- `detente conflicts` lists the conflict hunks in files with git conflict markers.
- `detente resolve` applies the word-level magic wand to every unmerged file.
- Conflict view: the unmerged files beside aligned ours, result, and theirs rows, with the magic wand, accept actions and key bindings, result editing, and mark resolved.
- Continue, skip, and abort the merge, rebase, cherry-pick, or revert in progress from the conflict view.
- Code view: go to definition (secondary-click or F12) in any revision, a picker for several definitions, references (shift-F12), and back/forward history.
- Go to definition from conflict rows, in each side's revision.
- Edit and save work tree files in the code view.
