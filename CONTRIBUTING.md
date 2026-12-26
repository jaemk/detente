# Contributing

`spec/` says what is built and planned, by feature. `CHANGELOG.md` lists what changed.

## Testing

`bash scripts/ci.sh` runs the checks CI runs. On Linux, `bash scripts/acceptance.sh` runs the
real app on a virtual X display, drives it, and saves screenshots to `local/acceptance/`; see
`.claude/skills/gui/SKILL.md` for the setup and for driving the app by hand with
`scripts/gui.sh`. `bash scripts/perf.sh` times the release build (start, a large file, large
diffs) and fails when one is over its budget; run it before a release.

`bash scripts/monkey.sh [SEEDS] [STEPS]` does random things to the app (actions, keys, clicks,
window sizes) and fails when one panics or hangs. It runs without a network and cannot write to
your files (Linux, needs bubblewrap). `bash scripts/fuzz.sh` runs the randomized checks of the core.

## Docs

The guide is `docs/src/`, built with `mdbook build docs`, and the site's first page is
`docs/landing/`. `docs/src/keys.md` is written by
`DETENTE_BLESS=1 cargo test -p detente-gui --test keys`. `bash scripts/docs-shots.sh` takes the
screenshots.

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
