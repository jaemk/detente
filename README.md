# detente

A native code review window for working beside a coding agent. It navigates code like an IDE,
reviews diffs and GitHub pull requests, and resolves merge conflicts, and an agent can drive all
of it over MCP (or `detente agent` from the shell) while you read along, answer, and steer.

[Docs](https://jaemk.github.io/detente/) | [Web app](https://detente.kominick.com)

It is early development. The docs describe what is built; `spec/` lists what is planned.

## What it does

- **Driven by agents**: an agent opens files, diffs, and pull requests, arranges panes,
  highlights and annotates lines, asks questions anchored to code, walks you through a change as
  a tour, lists findings for you to tick, proposes patches, writes and submits pull request
  reviews, replies to and resolves threads, and settles merge conflicts. Each agent session gets
  its own window, and your selections, answers, and messages go back to it.
- **IDE navigation**: a file tree with git status, go to definition, references, hover, and
  diagnostics from the language's server (rust-analyzer, gopls, pyright,
  typescript-language-server, clangd), falling back to a search by name at any revision. Also an
  outline, find everywhere, a command palette, split panes, back and forward, editing of work
  tree files, and a vim mode.
- **Code review**: word-level and side-by-side diffs, folded context, generated files collapsed,
  highlights with notes, and review snapshots that show only what changed since you last looked.
- **GitHub**: pull requests without a checkout, with files' viewed state synced, threads under
  their lines, pending reviews, suggestions, checks, the conversation, and review since your last
  one across force-pushes. Lists of the pull requests asking for your review, and issues.
- **Merge conflicts**: a magic wand settles the obvious ones by lines then by words; you step
  through the rest, keep a side of binary or deleted files, and continue the merge or rebase.

## Web app

<https://detente.kominick.com> reviews pull requests in a browser, with nothing to install. It is
made for a phone, and works on a wide screen too:

- read a pull request in one scroll: its description, checks, commits, conversation, and diffs
- comment on lines, suggest changes, resolve threads, approve or request changes, and merge
- see what changed since your last review, or one commit at a time
- read a run's logs, run it again, or approve a deployment
- browse issues, files, history, and releases

Sign in with GitHub there. It keeps no data and does not reach your work tree or an agent. See
[Web app](https://jaemk.github.io/detente/guide/web.html) in the docs.

## Install

On macOS and Linux:

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://raw.githubusercontent.com/jaemk/detente/main/scripts/install.sh | sh
```

With Homebrew, from this repository as a tap:

```sh
brew tap jaemk/detente https://github.com/jaemk/detente
brew trust jaemk/detente
brew install detente
```

On macOS, `brew install --cask detente` installs `Detente.app` instead, whose first start macOS
[asks you to allow](https://jaemk.github.io/detente/guide/install.html#homebrew). With cargo (Rust
1.100 or later): `cargo install --locked detente`. See
[Install](https://jaemk.github.io/detente/guide/install.html) for the rest.

## Usage

```sh
detente                     # open the GUI
detente conflicts FILE...   # list the conflict hunks in files with git conflict markers
detente resolve             # apply every obvious resolution to the unmerged files
detente open src/lib.rs:40  # show a file in the running app, starting it if needed
detente auth login          # sign in to GitHub; not needed when `gh` is signed in
detente review 12           # show a GitHub pull request in the running app
detente mcp                 # the MCP server agents drive the window with
detente agent TOOL ARGS     # the same tools from the shell, for agents without MCP
```

For Claude Code: `claude mcp add detente -- detente mcp`. Without MCP, install the `detente` skill (`skills/detente`, or `mind meld jaemk/detente`), which calls the same tools through `detente agent`.

See the [docs](https://jaemk.github.io/detente/) for the rest, and `spec/` for what is built and
planned.

## Testing

`bash scripts/ci.sh` runs the checks CI runs. On Linux, `bash scripts/acceptance.sh` runs the
real app on a virtual X display, drives it, and saves screenshots to `local/acceptance/`; see
`.claude/skills/gui/SKILL.md` for the setup and for driving the app by hand with
`scripts/gui.sh`. `bash scripts/perf.sh` times the release build (start, a large file, large
diffs) and fails when one is over its budget; run it before a release.

`bash scripts/monkey.sh [SEEDS] [STEPS]` does random things to the app (actions, keys, clicks,
window sizes) and fails when one panics or hangs. It runs without a network and cannot write to
your files (Linux, needs bubblewrap). `bash scripts/fuzz.sh` runs the randomized checks of the core.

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
