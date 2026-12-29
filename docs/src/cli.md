# Command line

| Command | Does |
|---------|------|
| [`detente [PATH]`](#detente-path) | open the app on a repository, a file, or a link |
| [`review`](#review), [`diff`](#diff), [`open`](#open) | show a pull request, changes, or files in the app |
| [`issues`](#issues), [`clone`](#clone) | list issues, clone a repository |
| [`conflicts`, `resolve`](#conflicts-and-resolve) | list and settle merge conflicts |
| [`auth`](#auth), [`config`](#config) | sign in to GitHub, and the settings file |
| [`mcp`, `agent`, `wait`, `link`](#for-agents) | for agents |
| [`completions`, `man`, `install-desktop`](#set-up) | set up the shell and the desktop |
| [`update`](#update) | update detente to its latest release |

A command that shows something starts the app when it is not running. `detente help COMMAND` has every option.

## `detente [PATH]`

Opens the app on the repository containing PATH (the current directory by default): its merge conflicts if it has any, else the tabs it had when it was open last, else its uncommitted changes, else its README or first file. With a GitHub remote it lists its pull requests too. Outside a repository it shows a welcome page.

PATH may be a file, which is shown unless the repository has conflicts, or a [link](views.md#links): GitHub's or `detente://`. A directory named like a command is given as `./issues`. With nothing at PATH it exits 2 and opens no window.

## open

```sh
detente open [--rev REV] [--window ID | --new-window] PATH[:LINE[-END]]...
```

Opens files, as they are in the work tree or at a revision, in the window focused last, a given one, or a new one. Lines get a highlight. A link opens as with `detente` alone.

Prints `PATH: window W, view V` per file, and `, highlight H` after it when lines were given. Exits 2 when a path is outside a repository, a file is missing at the revision, or no app answers. An app that a command started writes its errors to `serve.log` beside the socket (`detente config socket` prints its path).

## diff

```sh
detente diff [--window ID | --new-window] [BASE [REV]] [-- PATH]
```

Shows the files changed from BASE to REV, or only those within PATH. BASE defaults to `HEAD` and REV to the work tree.

| BASE | Shows |
|------|-------|
| `main` | from `main` to the work tree |
| `A..B` | from A to B, an empty side being `HEAD` |
| `A...B` | from the merge base of A and B to B: `main...` is what the branch changed |
| `reviewed` | what changed since [Mark Work Tree Reviewed](views.md#review-snapshots) |

Prints `window W, view V`. Exits 2 when nothing changed, a revision is unknown, or no app answers.

## review

```sh
detente review [--window ID | --new-window] [PR]
```

Opens a [pull request](review.md). `PR` is `N` or `#N` of the current repository's GitHub remote (`upstream` first, then `origin`), `OWNER/NAME#N`, `HOST/OWNER/NAME#N`, or a URL. Without one, lists the pull requests asking for your review and your own, then those you opened lately. Needs a [GitHub token](github-token.md). Exits 2 when it can't be read, fetched, or shown. Says on stderr that it waits when GitHub takes more than 2 s, as `detente issues` does.

## clone

```sh
detente clone [--open] REPOSITORY [FOLDER]
```

Clones a GitHub repository (`OWNER/NAME` or a URL) to `~/src/OWNER/NAME` and prints the folder, or finds the clone already there. `[clone] dir` in the [settings](settings.md) changes `~/src`. The clone has every commit, and gets a file's contents when they are first read (a blobless partial clone). `--open` then opens it. `git`'s own credentials apply: https is tried, then ssh.

## issues

```sh
detente issues [--closed | --all] [QUERY...]
```

Lists up to 100 of the current repository's open issues (closed ones with `--closed`, both with `--all`), most recently updated first, e.g. `detente issues label:bug crash`. QUERY is GitHub's search syntax. Needs a [GitHub token](github-token.md).

## conflicts and resolve

```sh
detente conflicts [FILE...]
detente resolve [--dry-run] [--force] [--keep ours|theirs] [FILE...]
```

`conflicts` prints each conflict hunk in the files as `PATH:START-END: OURS <-> THEIRS`. Without files, reads the repository's unmerged text files and names the others on stderr, or says `no unmerged files` there. Exits 0 when there are none, 1 when there are, 2 on an unreadable file or malformed markers.

`resolve` applies the [magic wand](conflicts.md#the-magic-wand) to the repository's unmerged files, or the given ones, and stages those that have no conflict left. `--dry-run` writes nothing, and `--force` also rebuilds files edited by hand since the merge. Exits 0 when everything resolved, 1 when conflicts remain, 2 on errors.

With `--keep ours|theirs` and the files named, takes those that are not text merges (deleted on one side, binary, a symbolic link, or a submodule) and keeps that side of each, deleting the file when that side did.

## auth

| Command | Does |
|---------|------|
| `detente auth login` | sign in through detente's GitHub App |
| `detente auth logout`, `detente auth clear-token` | remove the token from the system keychain |
| `detente auth set-token` | store a personal access token |
| `detente auth status [--offline]` | print where the token comes from and whose it is; with `--offline` without asking GitHub |

`--host HOST` is for a host listed in `[github.hosts]`. See [GitHub token](github-token.md).

## config

| Command | Does |
|---------|------|
| `detente config`, `detente config show` | print the [settings file](settings.md); exits 1 when there is none |
| `detente config edit` | open it in `$VISUAL`, else `$EDITOR`, else `vi`; writes one with every option commented out when there is none |
| `detente config path` | print its path, whether or not it exists |
| `detente config check` | exit 1 with what is wrong in it, e.g. a key it does not know (the app says which key bindings cannot be made) |
| `detente config keys` | print the default [key bindings](keys.md) on this platform (context, keys, action), the actions without any, then the settings file's `[keys]` |
| `detente config socket` | print the path of the [app's socket](settings.md#socket); exits 2 when the setting `socket` is not usable |

## For agents

See [Working with an agent](agents.md).

```sh
detente mcp
detente agent [--session NAME] TOOL [ARGS]
detente wait (question | tour | patch) ID --window W [--timeout SECONDS]
detente wait message [--window W] [--timeout SECONDS]
detente link [--to github|web|desktop] URL...
```

`mcp` runs the agents' tools as an MCP server on standard input and output.

`agent` calls one [tool](agents.md#tools) with ARGS, a JSON object (`-` reads it from standard input), and prints its result as JSON. Calls with the same session name share a window. `detente agent tools` lists the tools, `detente agent tools TOOL` prints one's arguments, and `detente agent end` ends the session. Exits 0 with the result, 1 when the tool fails, 2 for an unknown tool or arguments that are not a JSON object.

`wait` waits for you to answer a question, finish a tour, or decide on a patch in the window, then prints the result as JSON. `wait message` waits until you have sent a message from the window (the focused one without `--window`) and says how many wait; `get_messages` reads them. An agent runs it in the background. When you close the window or quit the app first, the result is `cancelled`, with the `reason`. Exits 0 when settled, 1 when `--timeout` passes first (the pending result is printed), 2 when the app refuses or none is running (it does not start one).

`link` prints the link to give for each page on GitHub, as [`[agent] links`](agents.md#links-to-github) in the settings says.

## Set up

```sh
detente completions SHELL
detente man [--dir DIR]
detente install-desktop [--remove]
```

`completions` prints a completion script for `bash`, `zsh`, `fish`, `elvish`, or `powershell`. `man` prints the man page, or with `--dir` writes it and a page per command into DIR. Homebrew installs both; see [Install](install.md#completions-and-man-pages) for other installs.

`install-desktop`, on Linux, writes the desktop entry and icon that list detente among the applications and open `detente://` links with it, and prints their paths. `--remove` deletes them.

## `update`

```sh
detente update [--check] [--yes] [--to VERSION]
```

Updates detente to its latest release, or to VERSION, the way it was installed: a binary from a release and `Detente.app` are replaced after the download's checksum is checked, for Homebrew it runs `brew upgrade`, and for cargo `cargo install`, which builds it for some minutes. It asks first, but not with `--yes`. An older release is refused, and Homebrew has the latest one only.

`--check` prints whether there is a newer release, and changes nothing. `self-update` is the same command. Exits 2 when it is not updated for an error. The window offers [updates](install.md#updates) too.

## Environment

| Variable | Does |
|----------|------|
| `DETENTE_CONFIG` | the [settings](settings.md) file to use |
| `DETENTE_SOCKET` | the socket the app listens on and commands connect to, over the setting [`socket`](settings.md#socket) |
| `DETENTE_SESSION` | the session name `detente agent` calls as, when there is no `--session` |
| `DETENTE_SHELL_ENV` | set to anything, the app does not ask your shell for its environment when [started without a terminal](install.md#started-without-a-terminal) |
| `RUST_LOG` | what the app writes to its standard error: `warn` (the default), `info`, or `debug`. That is `serve.log` beside the socket when a command started the app |
| `DETENTE_RECENT` | the file of recently viewed pull requests (default `$XDG_STATE_HOME/detente/recent.json`); the [other files the app keeps](install.md#files-and-uninstalling) are beside it |
