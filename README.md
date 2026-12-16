# detente

A native GUI for reviewing and exploring code beside a coding agent: the agent drives the window
over MCP (or `detente agent` from the shell) to show files, diffs, and pull requests, ask
questions anchored to code, and walk through its findings, and the user reviews, resolves
conflicts, and works with GitHub pull requests across repositories.

It is early development. The docs describe what is built; `spec/` lists what is planned.

## Install

With Homebrew (macOS and Linux), from this repository as a tap:

```sh
brew tap jaemk/detente https://github.com/jaemk/detente
brew trust jaemk/detente
brew install detente          # the binary
brew install --cask detente   # or, on macOS, Detente.app with `detente` on the PATH
```

Or with cargo (Rust 1.100 or later): `cargo install detente`.

## Usage

```sh
detente                     # open the GUI
detente conflicts FILE...   # list the conflict hunks in files with git conflict markers
detente resolve             # apply every obvious resolution to the unmerged files
detente open src/lib.rs:40  # show a file in the running app, starting it if needed
detente review 12           # show a GitHub pull request in the running app
detente mcp                 # the MCP server agents drive the window with
detente agent TOOL ARGS     # the same tools from the shell, for agents without MCP
```

For Claude Code: `claude mcp add detente -- detente mcp`. Without MCP, install the `detente` skill (`skills/detente`, or `mind meld jaemk/detente`), which calls the same tools through `detente agent`.

Docs: <https://jaemk.github.io/detente/>. See `spec/` for what is built and planned.

## Testing

`bash scripts/ci.sh` runs the checks CI runs. On Linux, `bash scripts/acceptance.sh` runs the
real app on a virtual X display, drives it, and saves screenshots to `local/acceptance/`; see
`.claude/skills/gui/SKILL.md` for the setup and for driving the app by hand with
`scripts/gui.sh`.

## Releasing

Merging a version bump to `main` is the release: set `version` in `Cargo.toml` (and the
`detente-*` pins under `[workspace.dependencies]`) to a stable version and add its
`## [X.Y.Z]` section to `CHANGELOG.md`. `.github/workflows/release.yml` then runs the checks,
builds the binaries for macOS and Linux (arm64 and x86_64) and the universal `Detente.app`
(`spec/macos-packaging.md`), creates the `vX.Y.Z` release with them, and waits for a required
reviewer to approve the `release` environment (Review deployments on the run). The approved job
publishes the crates through crates.io trusted publishing, writes `Formula/detente.rb` for the
release's binaries and `Casks/detente.rb` for the app, and moves `main` to the next `-dev`
version.

## License

MIT or Apache-2.0, at your option.
