# Command line

With no command, `detente [PATH]` opens the GUI on the repository containing PATH (the current
directory by default): its merge conflicts if it has any, else its uncommitted changes (or its
README) and, with a GitHub remote, its pull requests. PATH may be a file, which is shown. A directory named like a command (`issues`, `open`) is given as `./issues`. With nothing at PATH it exits 2 and opens no window.

PATH may also be a link, which opens in the window in front: `detente://pr/OWNER/NAME/N`, `detente://open?repo=OWNER/NAME&path=PATH&line=N` (`line=N-M` for lines, `rev=REV` for a revision, no `path` for the repository), `detente://issue/OWNER/NAME/N`, `detente://run/OWNER/NAME/ID`, `detente://commit/OWNER/NAME/SHA`, `detente://open?repo=OWNER/NAME&compare=A...B`, or GitHub's link to one of these. See [links](views.md#links).

## `detente open [--rev REV] [--window ID | --new-window] PATH[:LINE[-END]]...`

Opens files at a revision in the running app, starting it when none runs: in the most recently focused window, a given one, or a new one. Each file is a tab with the cursor on its first line, and lines get a focus highlight. A file already open at that revision reuses its tab. A link opens as with `detente` alone. Prints `PATH: window W, view V` per file, and `, highlight H` after it when lines were given (the id of their focus highlight). Exits 2 when a path is outside a repository, a file is missing at the revision, or no app answers. A started app writes its errors to `serve.log` beside the socket (`detente config socket` prints its path), and an app that exits while starting fails the command with them.

## `detente diff [--window ID | --new-window] [BASE [REV]] [-- PATH]`

Shows the files changed from BASE to REV in the running app, starting it when none runs. BASE defaults to `HEAD` and REV to the work tree. BASE may be `A..B` (from A to B) or `A...B` (from their merge base to B), an empty side being `HEAD`. BASE `reviewed` is the last snapshot from Mark Work Tree Reviewed. PATH limits the diff to a file or directory. Prints `window W, view V`. Exits 2 when nothing changed, a revision is unknown, or no app answers.

## `detente review [--window ID | --new-window] [PR]`

Opens a pull request in the running app, starting it when none runs. `PR` is `N` or `#N` of the current repository's GitHub remote (`upstream` first, then `origin`), `OWNER/NAME#N`, `HOST/OWNER/NAME#N`, or a URL. Without one, lists the pull requests asking for your review and your own, then those you opened lately (`--window` and `--new-window` need a `PR`). Needs a [GitHub token](github-token.md). Exits 2 when it can't be read, fetched, or shown.

## `detente clone [--open] REPOSITORY [FOLDER]`

Clones a GitHub repository (`OWNER/NAME` or a URL) to `~/src/OWNER/NAME` and prints the folder, or finds the clone already there. `[clone] dir` in the [settings](settings.md) changes `~/src`. The clone has every commit, and gets a file's contents when they are first read (a blobless partial clone). `--open` then opens it. `git`'s own credentials apply: https is tried, then ssh.

## `detente install-desktop [--remove]`

Linux: writes the desktop entry and icon that list detente among the applications and open `detente://` links with it, and prints their paths. `--remove` deletes them.

## `detente issues [--closed | --all] [QUERY...]`

Lists the current repository's open issues (closed ones with `--closed`, both with `--all`), most recently updated first, e.g. `detente issues label:bug crash`. QUERY is GitHub's search syntax. Needs a [GitHub token](github-token.md).

## `detente conflicts [FILE...]`

Prints each conflict hunk in the files as `PATH:START-END: OURS <-> THEIRS`. Without files, reads the repository's unmerged text files and names the others on stderr, or says `no unmerged files` there. Exits 0 when there are none, 1 when there are, 2 on an unreadable file or malformed markers.

## `detente resolve [--dry-run] [--force] [--keep ours|theirs] [FILE...]`

Applies the [magic wand](conflicts.md) to the repository's unmerged files, or the given ones. Exits 0 when everything resolved, 1 when conflicts remain, 2 on errors.

With `--keep ours|theirs`, takes files that are not text merges (deleted on one side, binary, a symbolic link, or a submodule) and keeps that side of each, deleting the file when that side did.

## `detente link [--to github|web|desktop] URL...`

Prints the link to give for each page on GitHub, as `[agent] links` in the [settings](settings.md) says; see [Working with an agent](agents.md#links-to-github).

## `detente mcp`

Runs the [agent API](agents.md) as an MCP server on stdin and stdout.

## `detente agent [--session NAME] TOOL [ARGS]`

Calls one [agent API](agents.md#without-mcp) tool with ARGS, a JSON object (`-` reads it from standard input), and prints its result as JSON. Calls with the same session name share a window. `detente agent tools` lists the tools, `detente agent tools TOOL` prints one's arguments, and `detente agent end` ends the session. Exits 0 with the result, 1 when the tool fails, 2 for an unknown tool or arguments that are not a JSON object.

## `detente wait (question | tour | patch) ID --window W [--timeout SECONDS]`, `detente wait message [--window W]`

Waits for you to answer a question, finish a tour, or decide on a proposed patch in the window, then prints the result as JSON. `wait message` waits until you have sent a message from the window (the focused one without `--window`) and says how many wait; `get_messages` reads them. For an agent to run in the background. When you close the window or quit the app first, the result is `cancelled`, with the `reason`. Exits 0 when settled, 1 when `--timeout` passes first (the pending result is printed), 2 when the app refuses or none is running (it does not start one).

## `detente auth (login | logout | set-token | clear-token | status)`

Signs in through detente's GitHub App, stores, removes, and checks the [GitHub token](github-token.md). `status --offline` only says where the token comes from. `--host HOST` is for the token of a host listed in `[github.hosts]`, and that host is asked whose it is.

## `detente config [show | edit | path | check | socket | keys]`

Works on the [settings file](settings.md). `show` (the default) prints it and exits 1 when there is none. `path` prints its path, whether or not it exists. `check` exits 1 with what is wrong in it, e.g. a key it does not know (the app says which key bindings cannot be made). `socket` prints the [app's socket](settings.md#socket) path in effect, and exits 2 when the setting `socket` is not a usable path. `keys` prints the default [key bindings](keys.md) on this platform, a line each (context, keys, action), then the settings file's `[keys]`. `edit` opens it in the editor `$VISUAL` names, else `$EDITOR`, else `vi`, and exits with the editor's status. When there is no file, it first writes one with every option commented out (creating its directory).

## `detente completions SHELL`, `detente man [--dir DIR]`

`completions` prints a completion script for `bash`, `zsh`, `fish`, `elvish`, or `powershell`. `man` prints the man page, or with `--dir` writes it and a page per command into DIR. Homebrew installs both; see [Install](install.md#completions-and-man-pages) for other installs.

## Environment

| Variable | Does |
|----------|------|
| `DETENTE_CONFIG` | the [settings](settings.md) file to use |
| `DETENTE_SOCKET` | the socket the app listens on and commands connect to, over the setting [`socket`](settings.md#socket) |
| `DETENTE_SESSION` | the session name `detente agent` calls as, when there is no `--session` |
| `DETENTE_SHELL_ENV` | set to anything, the app does not ask your shell for its environment when [started without a terminal](install.md#started-without-a-terminal) |
| `RUST_LOG` | what the app writes to its standard error: `warn` (the default), `info`, or `debug`. That is `serve.log` beside the socket when a command started the app |
| `DETENTE_RECENT` | the file of recently viewed pull requests (default `$XDG_STATE_HOME/detente/recent.json`); recently shown repositories are kept in `folders.json` beside it, and the last window's size, place, maximized state, panel widths, and hidden panels in `layout.json`, copies of the last 100 pull requests read, where you left them, and the changes you marked read, in `pulls/`, each repository's tabs in `tabs/` and bookmarks in `bookmarks/`, text not sent in `unsent.json` until it is, what you wrote on pull requests without a connection in `outbox.json` until GitHub has it, authors' pictures in `avatars/`, the last check for updates in `update.json`, and the backtraces of crashes in `crash.log` |
