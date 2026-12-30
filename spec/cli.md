# CLI

The `detente` binary (`crates/detente/src/main.rs`). Tests: `crates/detente/tests/`.

Control characters in what it prints, as in a title or a path, are written as JSON escapes
(`\u001b`), so that no text of others drives the terminal (`crates/detente/src/say.rs`). A reader that is
gone (`| head`) is no error; stdout that can not be written to is one, with exit status 2.

## CLI-1 `detente [PATH]`

Opens the GUI on the repository containing PATH (the current directory by default; a file
is shown itself). With conflicts it shows them; otherwise a workspace window shows the tabs
it had, else the work tree's changes, else the README or first file, and lists the repository's pull requests when it has a
GitHub remote (WORKSP-14). Without PATH, outside a repository (as when started from its
icon), it shows the welcome page (WORKSP-14). When an app already answers on the socket, it asks that app to
open the window (the `start` command, `crates/detente-gui/tests/workspace.rs`) and returns;
else it runs the app until its windows close. With nothing at PATH it opens no window: it prints
an error, naming the command most like PATH when that is one word, and exits 2
(`crates/detente/tests/cli.rs`). A build without the `gui` feature prints an error and exits 2.

`detente help` lists the commands with those a person runs first, and ends with examples. The help
of a command, an argument, and an option says what it is and cites no part of this spec, as the man
pages and completions are made from it.

## CLI-2 `detente conflicts [FILE...]`

Prints each conflict hunk in the files as `PATH:START-END: OURS <-> THEIRS` (CONFLI-8), by markers of
the size git gives them there (`conflict-marker-size`). Without files, reads the repository's unmerged text files, with paths from its root; one that is not a
text merge is named on stderr and counts as a conflict, and `no unmerged files` is said there when
there is none. Exits 0 when there are none, 1 when
there are, 2 when a file can't be read or its markers are malformed
(`crates/detente/tests/cli.rs`, `resolve.rs`).

## CLI-3 `detente resolve [--dry-run] [--force] [--keep ours|theirs] [FILE...]`

Applies the magic wand (CONFLI-3) to the repository's unmerged files, or the given ones, from
their index stages (a conflicted symbolic link or submodule is an error and is left as it is). A file with no conflicts left is written and staged and prints
`PATH: resolved`; any other prints `PATH: N conflicts left` (`1 conflict left`) and, when the wand settled any of
its conflicts, is rewritten with the rest as diff3-style markers of the size git gives them there (one it settled nothing in keeps
git's markers, labels, and style). `--dry-run` writes and stages nothing. Exits 0 when everything
resolved, 1 when conflicts remain, 2 on errors (including a FILE that is not unmerged).

A work tree file that is neither what git's merge wrote (in any conflict style) nor what the magic
wand writes has been edited by hand: it is an error and is left as it is, also with `--dry-run`.
`--force` overwrites it. Line endings and conflict marker labels are not compared.

`--keep ours|theirs` takes files, and keeps that side's version of each one that is not a text
merge (CONFLI-7), or deletes it when that side did, and stages it; a text conflict is refused.
With `--dry-run` it says which side it would keep.

## CLI-4 `detente review [--window ID | --new-window] PR`

Opens a pull request in the running app (REVIEW-1), starting it as `detente open` does (CLI-5). `PR`
is `N` or `#N` of the current repository's GitHub remote (`upstream` first, then `origin`),
`OWNER/NAME#N`, or a URL. The pull request is read with the token of ARCH-3, and its commits are
fetched into the current repository when missing. With a URL of a comment it is gone to then
(`Command::Follow`). Prints `#N TITLE: window W, view V`; exits 2 when it can't be read, fetched, or
shown (`crates/detente/tests/open.rs`). After 2 s without an answer from GitHub, says on stderr what
is being read, as `detente review` without a pull request and `detente issues` do
(`say::while_reading`, `crates/detente/tests/auth.rs`).

## CLI-5 `detente open [--rev REV] [--window ID | --new-window] PATH[:LINE[-END]]...`

Opens files at a revision in the running app (ARCH-6): in the most recently focused window, a
given one, or a new one, each file as a tab with the cursor on its first line; later files go to
the window the first opened in. A file already open at that revision reuses its tab, and the
lines get a focus highlight (WORKSP-4). A link (`links::is_url`) is followed instead (AGENT-12). When no
app answers on the socket, runs `detente serve --detached` (hidden: the app with no window, in a session of its
own, away from this terminal) and waits up to 10s for it. Prints `PATH: window W, view V` per file opened, with `, highlight H` when it
has lines. Exits 0 when every file opened, 2
otherwise (a path outside a repository, a file missing at the revision, no app), with an error
that names the file once and what is missing: `PATH: no such file`, `PATH: no such file in REV`,
`PATH: no revision REV` (`git::Error::unread`). Tests:
`crates/detente/tests/open.rs`, `crates/detente-gui/tests/workspace.rs`.

## CLI-6 `detente mcp`

Runs the agent API's MCP server on stdin and stdout (AGENT-1). Exits 0 when stdin ends. A line that is not UTF-8 is answered with a parse error (-32700) and
the server goes on. While a call waits (`timeout_seconds`), the messages that arrive are kept
and answered after it, and a `notifications/cancelled` for the waiting request ends the wait,
returning the status as it stands (`crates/detente-core/src/mcp.rs`).

## CLI-7 `detente send [--window ID | --new-window] JSON`

Hidden; for scripts and the acceptance suite (`scripts/acceptance.sh`). Sends one command of
ARCH-6, written as its JSON (e.g. `{"command":"get_layout"}`), to the running app, starting it
as `detente open` does, and prints the outcome as JSON. Exits 2 when the JSON is not a command,
the app refuses it, or no app answers (`crates/detente/tests/open.rs`).

## CLI-8 `detente wait (question | tour | patch | message) [ID] [--window W] [--timeout SECONDS]`

Waits for the user to answer question `ID`, finish tour `ID`, or accept or reject proposed patch
`ID` in window `W`, checking every 200 ms, then prints the result as JSON (what `get_answer`,
`get_tour`, or `get_proposal` gives). For an agent to run in the background after `ask`, `tour`,
or `propose_patch` (AGENT-4). When the window was closed, or the app quit while it waited, it prints
the result as `cancelled`, with the `reason`. When only its connection dropped, it connects once more
and goes on waiting. A patch that was accepted and could not be applied
ends it as `failed`. Exits 0 when it is settled, 1 when `--timeout` passes first (the
pending result is printed), 2 when the app refuses or no app answers. A question, tour, or patch
needs its `ID` and window.

`detente wait message` waits for messages the user sends from window `W` (the focused one without
it) and prints `N messages waiting; read them with get_messages`. It counts them
(`count_messages`) and leaves them for `get_messages` (AGENT-9), so none is lost when it is killed.
A closed window has no result: it exits 2, saying so
(`crates/detente/tests/wait.rs`).

## CLI-9 `detente config [show | edit | path | check | socket | keys]`

Works on the settings file (WORKSP-12): `DETENTE_CONFIG`, else
`$XDG_CONFIG_HOME/detente/config.toml`, else `~/.config/detente/config.toml`. `show` (the
default) prints the file; it exits 1 when there is none. `path` prints the path, whether or not
the file exists. `check` reads it as the app does (`Settings::load`) and exits 1 with what is
wrong in it, or 0 when it is fine or there is none. `edit` creates the file's directory and runs the editor `$VISUAL` names, else
`$EDITOR`, else `vi` (it may carry arguments, as in `code --wait`, and quotes) on the file, and exits with
the editor's status. `socket` prints the app's socket path in effect (ARCH-6), creating its
directory, for allowing it in a sandbox. All exit 2 when no settings directory is known, the
editor can't run, or the socket path can't be used (`crates/detente/tests/config.rs`,
`crates/detente/tests/socket.rs`).

## CLI-10 `detente issues [--closed | --all] [QUERY...]`

Prints the issues of the current repository's GitHub remote that are open (closed with
`--closed`, either with `--all`) and match QUERY, in GitHub's search syntax, as
`#N TITLE (LOGIN) [LABEL]... N comments` lines, most recently updated first, up to 100
(`Client::items`, `Item::line`); `no issues` when none match. Exits 2 when they can't be read.

## CLI-11 `detente completions SHELL`, `detente man [--dir DIR]`

`completions` prints a completion script for bash, zsh, fish, elvish, or powershell
(`clap_complete`). `man` prints the man page `detente(1)` as roff, or with `--dir` writes it and a
`detente-COMMAND(1)` page for each command that is not hidden into DIR (`clap_mangen`). The
Homebrew formula (`scripts/update-formula.sh`) installs both with
`generate_completions_from_executable` and `man1.install`; the cask links the copies in the app
bundle (MACOSP-4). Built: `crates/detente/src/main.rs` (`crates/detente/tests/cli.rs`).

## CLI-12 `detente agent [--session NAME] TOOL [ARGS]`

Calls one tool of the agent API (AGENT-1 to AGENT-9) as named session NAME (AGENT-10), for
agents that cannot add an MCP server, and prints its result as JSON on one line. ARGS is the
tool's arguments as a JSON object (`{}` when omitted); `-` reads it from standard input. NAME is
`--session`, else `DETENTE_SESSION`, else the name of the repository containing the working
directory. Each call first reads the window NAME holds (`session_window`), so calls with the same
NAME share a window, made by the first that needs one; `list_pull_requests`, `list_issues`,
`get_issue`, `get_checks`, `get_check_log`, and `get_pull_request` read GitHub only and do not
start the app. `detente agent end` ends the session (`end_session`), printing the
window it marked disconnected; with no app running it starts none and prints no window.
`detente agent tools` lists the tools with the first sentence of
each description, and `detente agent tools TOOL` prints its description and the JSON schema of
its arguments, without the app. `set_label` is not a tool here: a named session's label is its
name. Exits 0 with the result, 1 when the tool fails (its error on standard error), and 2 for an
unknown tool or arguments that are not a JSON object. Built: `crates/detente/src/main.rs`
(`crates/detente/tests/agent.rs`, and the `agent` scenario of `scripts/acceptance.sh`).

## CLI-13 `detente diff [--window ID | --new-window] [BASE [REV]] [-- PATH]`

Shows the files changed from BASE to REV (WORKSP-8) in the running app, as `open_diff`, starting
it as CLI-5 does: BASE defaults to `HEAD` and REV to the work tree. BASE may be `A..B`, from A
to B, or `A...B`, from their merge base to B, an empty side being `HEAD`; it is split only when
it is not itself a revision, and REV is then refused. BASE `reviewed` is the last
review snapshot (WORKSP-9); PATH limits it to a file or directory. The repository is the one
containing the working directory. Prints `window W, view V`; exits 2 when nothing changed, a
revision is unknown, or no app answers (`crates/detente/tests/open.rs`).

## CLI-14 `detente clone [--open] REPOSITORY [FOLDER]`

Clones a repository (REVIEW-11), named as `OWNER/NAME`, `HOST/OWNER/NAME`, or a GitHub URL, to
FOLDER or the place the settings give it, and prints the folder; a clone already there is found.
`--open` opens it as CLI-1 does. Exits 2 when it can't be cloned (`crates/detente/tests/cli.rs`).

## CLI-15 `detente install-desktop [--remove]`

Linux and FreeBSD. Writes `applications/detente.desktop` and
`icons/hicolor/scalable/apps/detente.svg` under `$XDG_DATA_HOME` (`~/.local/share`), makes the entry
the handler of `detente://` (WORKSP-17) with `xdg-mime`, and prints both paths. The entry's name is
the windows' app id, so a dock groups them under it. It runs the `detente` on `PATH` when that is a
link to this binary, which outlasts an upgrade, else this binary's path. `--remove` deletes both
(`crates/detente/src/desktop.rs`, `crates/detente/tests/cli.rs`).

## CLI-16 `detente link [--to github|web|desktop] URL...`

Prints, a line for each, the link to give for a page on GitHub as the setting `[agent] links` says
(AGENT-12), or as `--to` does. A page the site or the app does not show is printed as it was.
Exits 2 when the settings file cannot be read (`crates/detente/tests/config.rs`).

## CLI-17 The app's environment

`detente [PATH]` and `detente serve` open windows, so on Linux and FreeBSD they refuse with exit status 2
when neither `WAYLAND_DISPLAY` nor `DISPLAY` is set; a command that starts the app prints that
(`crates/detente/tests/cli.rs`).

Without `TERM`, as from the Dock, a desktop menu, or an app that runs an agent, no shell started the app,
and its `PATH` lacks what the shell's startup files add. It then runs `$SHELL -l -i -c 'exec detente
shell-env'`, whose hidden command writes its environment between two marks (the startup files may write to the
output too, and leave processes that hold it open), and starts itself again in the same process with those
variables, but for the shell's own (`PWD`, `SHLVL`, ...). A shell that fails, or takes over 4 seconds, is
ended with what it started, and the app opens with the environment it had and a warning on stderr and
in the first window (`crates/detente-gui/tests/workspace.rs`). tcsh and csh, which take `-l` only alone,
are run without it. `detente mcp` does the same before it reads its input.
`DETENTE_SHELL_ENV` is set for the shell and the app started again, and with it set nothing is asked
(`detente_core::shell_env`, tests there).

## CLI-18 `detente update [--check] [-y|--yes] [--to VERSION]`

Updates detente as the window does (WORKSP-16, `detente_core::update`), to the latest release or to VERSION; `self-update`
is an alias. It gives the release's page and asks `[y/N]`; without a terminal it refuses, but for `--yes`. A VERSION that is older
than the one running, no release, or not the latest for Homebrew is refused. For a cargo install, where the window
shows the command, it runs `cargo install detente --locked --version VERSION --root ROOT` in the terminal, where its
output shows. When an app answers on the socket it says that one is still the old version. `--check` prints whether there is a newer
release and exits 0 either way. Exits 2 on an error.

Built: `crates/detente/src/update.rs` (tests there and in `crates/detente/tests/cli.rs`). An update that was killed, as by
ctrl-c, leaves its download in `.detente-update-PID` beside the program, which the next one removes.
