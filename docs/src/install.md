# Install

Use Homebrew if you have it, else the install script, which gets the binary of the latest release. Both are updated with [`detente update`](#updates). Building from source with cargo is for a system that neither works on.

## Homebrew

On macOS and Linux, with this repository as a tap:

```sh
brew tap jaemk/detente https://github.com/jaemk/detente
brew trust jaemk/detente
brew install detente
```

Or, on macOS, `Detente.app` with `detente` on the PATH:

```sh
brew tap jaemk/detente https://github.com/jaemk/detente
brew trust jaemk/detente
brew install --cask detente
```

The app is not notarized by Apple, so macOS refuses its first start. Allow it with Open Anyway in System Settings > Privacy & Security, or:

```sh
xattr -dr com.apple.quarantine /Applications/Detente.app
```

Notifications and `detente://` [links](views.md#links) need the app on macOS: a plain binary has neither.

Both install the man pages (`man detente`) and the bash, zsh, and fish completions.

## Install script

On macOS and Linux:

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://raw.githubusercontent.com/jaemk/detente/main/scripts/install.sh | sh
```

It downloads the latest release's binary, checks its checksum, and puts it in `~/.local/bin`. `DETENTE_INSTALL_DIR` chooses another directory and `DETENTE_VERSION` another release:

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://raw.githubusercontent.com/jaemk/detente/main/scripts/install.sh | DETENTE_INSTALL_DIR=~/bin DETENTE_VERSION=0.16.0 sh
```

## GitHub releases

Binaries for macOS and Linux (arm64 and x86_64) and a universal `Detente.app` are attached to each [release](https://github.com/jaemk/detente/releases).

## cargo

Builds detente from source, which takes some minutes and needs Rust 1.100 or later.

```sh
cargo install --locked detente
```

On Linux it also needs development packages, on Debian and Ubuntu:

```sh
sudo apt install libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libfontconfig1-dev libfreetype-dev libvulkan-dev
```

## Linux libraries

The Linux binaries need glibc 2.39 or later (e.g. Ubuntu 24.04, Debian 13; on an older system, install with [cargo](#cargo)), a Vulkan driver, and the X11 keyboard libraries. On Debian and Ubuntu:

```sh
sudo apt install libxcb1 libxkbcommon0 libxkbcommon-x11-0 libvulkan1 mesa-vulkan-drivers
```

## Check it works

```sh
detente --version
detente auth status    # where the GitHub token comes from; see "GitHub token"
```

Then go on with the [quickstart](quickstart.md), or [connect an agent](agents.md).

## Linux applications menu

```sh
detente install-desktop   # --remove undoes it
```

This writes `~/.local/share/applications/detente.desktop` and an icon, so detente is listed among the applications and opens `detente://` [links](views.md#links).

## Started without a terminal

From the Dock, a desktop menu, or an app that runs an agent, a program gets a short `PATH`, without what your shell's startup files add. detente then asks your shell (`$SHELL`, as a login shell at a prompt) for its environment at start, so it finds `gh`, language servers, and your editor as it does in a terminal. A shell that takes over 4 seconds is not waited for, and the first window says so. With `DETENTE_SHELL_ENV` set to anything it is not asked. The variable is also set for the shell while it is asked, so a startup file can leave out what is slow. `detente mcp` does the same when an app starts it.

## Updates

```sh
detente update            # --check only says whether there is a newer release
```

This updates detente the way it was installed, asking first; see [`update`](cli.md#update). A detente that is open stays the version it was until it is started again.

The window looks for a newer release once a day, and Help > Check for Updates... looks at once. When there is one, a panel shows your version, the latest one, and what changed:

- **Update** installs it, then offers to restart detente on the repositories that are open. An install from Homebrew is upgraded with `brew`; `Detente.app` and a binary from a release are replaced, after the download's checksum is checked. For an install from cargo the panel shows the command to run.
- **Later** closes the panel, and **Ignore** does not show that release again. Check for Updates... still does.

`[update] check = false` in the [settings](settings.md) turns the daily check off. It asks GitHub for the list of releases, without your token.

## Completions and man pages

Outside Homebrew, write them where your shell and `man` look, e.g.:

```sh
detente completions bash > ~/.local/share/bash-completion/completions/detente
detente completions zsh > ~/.zfunc/_detente      # with ~/.zfunc on fpath
detente completions fish > ~/.config/fish/completions/detente.fish
detente man --dir ~/.local/share/man/man1
```

## Files and uninstalling

| What | Where |
|------|-------|
| [Settings](settings.md) | `~/.config/detente/config.toml` |
| What the app keeps between runs (below) | `~/.local/state/detente/` |
| Files of revisions for language servers, repositories without a clone | `~/.cache/detente/`, on macOS `~/Library/Caches/detente/` |
| GitHub tokens | the system keychain, under `detente` |
| Commits of pull requests shown | the repository's own git objects, named under `refs/detente/` |

`XDG_CONFIG_HOME`, `XDG_STATE_HOME`, and `XDG_CACHE_HOME` move the first three. The second has:

| File | Holds |
|------|-------|
| `recent.json`, `folders.json` | the pull requests and the repositories shown lately |
| `pulls/` | copies of the last 100 pull requests read, where you left them, and the changes you marked read |
| `tabs/`, `layout.json` | each repository's tabs, and the last window's size and panels |
| `bookmarks/` | your highlights |
| `unsent.json`, `outbox.json` | text not sent and edits not saved, and what waits for a connection to GitHub |
| `avatars/` | pictures of authors |
| `update.json` | the last check for updates |
| `crash.log` | the backtraces of crashes |

To uninstall, run `detente auth logout` and on Linux `detente install-desktop --remove`, remove the program as it was installed (`brew uninstall detente`, `rm ~/.local/bin/detente`, or `cargo uninstall detente`), then delete the directories.
