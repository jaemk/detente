# Install

## Homebrew

On macOS and Linux, with this repository as a tap:

```sh
brew tap jaemk/detente https://github.com/jaemk/detente
brew trust jaemk/detente
brew install detente          # the binary
brew install --cask detente   # or, on macOS, Detente.app with `detente` on the PATH
```

Both install the man pages (`man detente`) and the bash, zsh, and fish completions.

## cargo

Needs Rust 1.100 or later.

```sh
cargo install detente
```

## GitHub releases

Binaries for macOS and Linux (arm64 and x86_64) and a universal `Detente.app` are attached to each [release](https://github.com/jaemk/detente/releases).

## Linux applications menu

```sh
detente install-desktop   # --remove undoes it
```

This writes `~/.local/share/applications/detente.desktop` and an icon, so detente is listed among the applications and opens `detente://` [links](views.md#links).

## Updates

detente looks for a newer release once a day, and Help > Check for Updates... looks at once. When there is one, a panel shows your version, the latest one, and what changed:

- **Update** installs it, then offers to restart detente on the repositories that are open. An install from Homebrew is upgraded with `brew`; `Detente.app` and a binary from a release are replaced, after the download's checksum is checked. For an install from cargo the panel shows the command to run.
- **Ignore** does not show that release again. Check for Updates... still does.

`[update] check = false` in the [settings](settings.md) turns the daily check off. It asks GitHub for the list of releases, without your token.

## Completions and man pages

Outside Homebrew, write them where your shell and `man` look, e.g.:

```sh
detente completions bash > ~/.local/share/bash-completion/completions/detente
detente completions zsh > ~/.zfunc/_detente      # with ~/.zfunc on fpath
detente completions fish > ~/.config/fish/completions/detente.fish
detente man --dir ~/.local/share/man/man1
```

## Check it works

```sh
detente --version
detente auth status    # where the GitHub token comes from; see "GitHub token"
```

To let an agent drive the window, see [Working with an agent](agents.md).
