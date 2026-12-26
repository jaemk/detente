# Install

## Install script

On macOS and Linux:

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://raw.githubusercontent.com/jaemk/detente/main/scripts/install.sh | sh
```

It downloads the latest release's binary, checks its checksum, and puts it in `~/.local/bin`. `DETENTE_INSTALL_DIR` chooses another directory and `DETENTE_VERSION` another release:

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://raw.githubusercontent.com/jaemk/detente/main/scripts/install.sh | DETENTE_INSTALL_DIR=~/bin DETENTE_VERSION=0.13.0 sh
```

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

## cargo

Needs Rust 1.100 or later.

```sh
cargo install --locked detente
```

On Linux it also needs development packages, on Debian and Ubuntu:

```sh
sudo apt install libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libfontconfig1-dev libfreetype-dev libvulkan-dev
```

## GitHub releases

Binaries for macOS and Linux (arm64 and x86_64) and a universal `Detente.app` are attached to each [release](https://github.com/jaemk/detente/releases).

## Linux libraries

The Linux binaries need glibc 2.39 or later (e.g. Ubuntu 24.04, Debian 13; on an older system, install with [cargo](#cargo)), a Vulkan driver, and the X11 keyboard libraries. On Debian and Ubuntu:

```sh
sudo apt install libxcb1 libxkbcommon0 libxkbcommon-x11-0 libvulkan1 mesa-vulkan-drivers
```

## Linux applications menu

```sh
detente install-desktop   # --remove undoes it
```

This writes `~/.local/share/applications/detente.desktop` and an icon, so detente is listed among the applications and opens `detente://` [links](views.md#links).

## Started without a terminal

From the Dock, a desktop menu, or an app that runs an agent, a program gets a short `PATH`, without what your shell's startup files add. detente then asks your shell (`$SHELL`, as a login shell at a prompt) for its environment at start, so it finds `gh`, language servers, and your editor as it does in a terminal. A shell that takes over 4 seconds is not waited for, and the first window says so. With `DETENTE_SHELL_ENV` set to anything it is not asked. The variable is also set for the shell while it is asked, so a startup file can leave out what is slow. `detente mcp` does the same when an app starts it.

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

## Files and uninstalling

| What | Where |
|------|-------|
| [Settings](settings.md) | `~/.config/detente/config.toml` |
| Recent pull requests and folders, tabs, layout, highlights, text not sent, the crash log | `~/.local/state/detente/` |
| Files of revisions for language servers, repositories without a clone | `~/.cache/detente/`, on macOS `~/Library/Caches/detente/` |
| GitHub tokens | the system keychain, under `detente` |
| Commits of pull requests shown | the repository's own git objects, named under `refs/detente/` |

`XDG_CONFIG_HOME`, `XDG_STATE_HOME`, and `XDG_CACHE_HOME` move the first three. To uninstall, run `detente auth logout` and on Linux `detente install-desktop --remove`, remove the program as it was installed (`rm ~/.local/bin/detente`, `brew uninstall detente`, or `cargo uninstall detente`), then delete the directories.

## Check it works

```sh
detente --version
detente auth status    # where the GitHub token comes from; see "GitHub token"
```

To let an agent drive the window, see [Working with an agent](agents.md).
