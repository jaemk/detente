# detente

GitHub PR review, git merge conflict resolution, and code navigation, as a CLI and a GUI.

Early development; nothing usable yet.

## Usage

```sh
detente                     # open the GUI
detente conflicts FILE...   # list the conflict hunks in files with git conflict markers
detente resolve             # apply every obvious resolution to the unmerged files
```

See `spec/` for what is built and planned.

## Releasing

Merging a version bump to `main` is the release: set `version` in `Cargo.toml` (and the
`detente-*` pins under `[workspace.dependencies]`) to a stable version and add its
`## [X.Y.Z]` section to `CHANGELOG.md`. `.github/workflows/release.yml` then runs the checks,
creates the `vX.Y.Z` release, publishes the crates through crates.io trusted publishing, and
moves `main` to the next `-dev` version. The first release publishes with a
`CARGO_REGISTRY_TOKEN` secret on the `release` environment instead; delete it once each crate
has a trusted publisher.

## License

MIT or Apache-2.0, at your option.
