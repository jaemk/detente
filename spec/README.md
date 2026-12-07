# Specs

What detente does, one file per area. Each requirement has an ID (`CONFLI-3`) that code,
tests, and other specs refer to. A requirement marked *(planned)* is not built yet.

| File | Prefix | Area |
|------|--------|------|
| [architecture.md](architecture.md) | ARCH | crates, commands and the app instance, git and GitHub access, code intelligence |
| [workspace.md](workspace.md) | WORKSP | windows, panes, tabs, views, highlights, shared control, activity, appearance, settings and key bindings |
| [agent-api.md](agent-api.md) | AGENT | the MCP server agents drive the window with |
| [conflict-resolution.md](conflict-resolution.md) | CONFLI | merge conflicts and the magic wand |
| [code-navigation.md](code-navigation.md) | NAVIGA | click-through, search, and basic editing |
| [pr-review.md](pr-review.md) | REVIEW | GitHub pull request review |
| [git-operations.md](git-operations.md) | GITOPS | stage, commit, branch, merge, rebase, stash, ... (paused) |
| [cli.md](cli.md) | CLI | the `detente` command |
| [macos-packaging.md](macos-packaging.md) | MACOSP | the app bundle, its icon, the Homebrew cask, and the release build |
