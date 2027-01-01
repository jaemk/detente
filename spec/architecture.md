# Architecture

## ARCH-1 Crates

- `detente-core`: everything that is not drawing. Conflict parsing and merging, git and GitHub
  access, code intelligence. No gpui dependency; all logic is tested here.
- `detente-gui`: the gpui window (GPUI Kit, as in sirene). Views over `detente-core` state.
- `detente`: the binary. With no command it opens the GUI (feature `gui`, on by default);
  commands (CLI-*) run headless.

## ARCH-2 Git access

Git operations run the `git` executable (`detente_core::git`), so hooks, config, credential
helpers, signing, and every merge/rebase/stash behavior match what the user gets in a terminal.
Reads that run often (status, blobs at a revision, diffs of large trees) may move to `gix`
*(planned)* where profiling shows process spawning matters; writes stay on `git`.

## ARCH-3 GitHub access

GitHub only: github.com and the GitHub Enterprise hosts the settings list. The GraphQL API covers pull requests, review threads (including
resolve/unresolve), reviews, and the timeline; REST fills gaps (`Client::rest`: an Actions job's
log, `Client::check_log`, which needs read access to Actions, and running a run's failed jobs
again, `Client::rerun_failed_jobs`, which needs write access). The token comes from `gh auth token`, an environment variable, or the platform
keychain, as the settings choose. The keychain holds a personal access token (`detente auth
set-token`) or the user token of a GitHub App (`detente auth login`: the device flow, through
detente's app on github.com, or `--client-id`'s), kept as json with its expiry and refresh token
and renewed when two minutes or less are left, without the app's secret
(`detente_core::github_app`). A refresh token works once, so one renews at a time: threads
wait for each other and programs hold `renew.lock` in the state directory; one whose renewal
is refused uses the token another stored meanwhile, and a renewed token the keychain will not
store is used until the program ends. A sign in that cannot be renewed is an error, not a
reason to use `gh`'s token. A connection keeps each host's token for 5 minutes, and sends a
request GitHub answers 401 once more with a token read anew (`Connection::sent`). Refused again, the error
names `detente auth login`, for which the window has a button. The remote's
URL on github.com or a listed host picks the repository; an ssh remote with another host counts
when `ssh -G HOST` (two seconds at most, asked once per run) names one of those (or
`ssh.github.com`) as its `hostname`, so aliases in ssh's configuration work.

Requests follow `HTTPS_PROXY`, `ALL_PROXY`, and `NO_PROXY`, and trust the certificate
authorities the system does (`crates/detente-core/tests/proxy.rs`).

Built so far (`detente_core::github`; tests there): the repository from the `upstream`, else
`origin`, else another remote on GitHub; pull requests named as `N`, `#N`, `OWNER/NAME#N`,
`HOST/OWNER/NAME#N`, or a URL; the token (below); and a GraphQL client (`ureq`
with rustls on ring) reading a pull request's overview and every page of its changed files
with their viewed state; and fetching a pull request's base and head commits into the work
tree (by commit, else by `refs/pull/N/head` and the base branch) and finding the merge base,
which a shallow clone is given more history for (`--deepen=200`, then `--unshallow`).
`cargo run -p detente-core --example pull -- OWNER/NAME#N` prints one. The client also reads
review threads, the pending review, checks, reviewers, labels, and the timeline, lists the
pull requests asking for review and the viewer's own, and writes: viewed files, replies,
resolving, comments, reviews, and commits of suggestions to the head branch (REVIEW-*).

The settings file's `[github]` table (WORKSP-12) picks the token: `token = "auto"` (the
default) tries the keychain, then `gh auth token`, then the variable `token_env` names
(`GITHUB_TOKEN` by default); `"gh"`, `"env"`, and `"keychain"` use only that one and say what is missing.
`detente auth set-token` stores a token in the keychain (the platform's: Keychain Services,
the Credential Manager, or the Secret Service, through `keyring`), from a hidden prompt or
standard input; `detente auth clear-token` (or `logout`) removes it, and says that a GitHub
App stays authorized on GitHub; `detente auth status` names where the
token comes from without printing it (`detente_core::github::find_token`), says of a keychain
token whether it is a personal one or the GitHub App's (`kept_token`), with when it is next
renewed and whether the app is installed anywhere, then asks GitHub
whose it is (`viewer_login`) and exits 1 when GitHub refuses it; `--offline` does not ask, and
not reaching GitHub is not a failure (tests in `github.rs` and
`crates/detente/tests/auth.rs`).

`detente auth login` prints the code, copies it to the clipboard when the system has a
command for that, opens the browser, and waits (`github_app::wait`): a poll that does not
reach GitHub is tried again until the code expires. It says when it replaces a stored
personal access token. An error of "Resource not accessible by integration" (what GitHub
answers a GitHub App's token where the app is not installed, or lacks the permission) is
reported with where to install the app (`github::explained`).

Review > "Sign In to GitHub..." (`SignIn`) does the same for github.com in a panel over the
window (`detente_gui::sign_in`): the code, with buttons to copy it and open GitHub, then the
install page until the app is installed somewhere, each step off the UI thread. Escape or
Cancel ends it. An error naming `detente auth login` for github.com (in the list panel, a
pull request's header, or the window's notice) is shown without its commands and with a button
that opens the panel. Once signed in, the connection is made anew (no token read before is
used) and what failed for want of a token is read again: the lists, and the pull requests, issues, and
runs that are open. With `token = "gh"` or `"env"`,
whose token a sign in would not change, the panel says so instead (tests in
`crates/detente-gui/tests/sign_in.rs`).

An error naming where to install the GitHub App shows a button for that in its place, and Use
gh's Token when the token used is the keychain's and `gh` has one (it sets `token = "gh"`, and
what failed is read again), else Use Another Token..., which opens the docs on what to use where
the app cannot be installed (`github::OTHER_TOKENS`). So does the panel's install page.

A permission added to the GitHub App works only where someone accepted it since. The
installations not given every permission detente uses (`github::Lacking`, from
`/user/installations`) are read with the account: the login in the list is in the warning color
with them in its tooltip, and the settings tab and an error naming where to install the app have
Accept Permissions on NAME... for each, which opens its page on GitHub. While there are any they
are read again when a list, a pull request, or the settings tab is shown, and when the window is
come back to on that tab. `detente auth status` prints them. An error of a list, a check's log, or a pull request that did not
open has Open on GitHub, which goes to its page there.

Whose token github.com is asked with (`github::account`: the login, where the token comes from,
and whether it is the GitHub App's) is read once the list of pull requests, a pull request, or
the settings tab is shown, and again when the token changes (`detente_gui::account`). Then every window
reads again what failed for want of a token (`sign_in::everywhere`). The list's
header shows the login, which opens the settings tab, and that says where the token comes from,
with Sign Out... for one in the keychain (`SignOut`, also Review > "Sign Out of GitHub...",
which asks first), else Sign In to GitHub... (tests in `crates/detente-gui/tests/account.rs`).

A GitHub Enterprise host has a `[github.hosts."HOST"]` table with its own `token` and
`token_env` (no variable by default), and `detente auth --host HOST`. Its token comes from
`gh auth token --hostname HOST` (without `GH_TOKEN` and `GITHUB_TOKEN` in gh's environment),
the keychain entry of that host, or its variable, never from github.com's sources; a host
without a table has no token, so a URL naming one gets nothing sent to it.

A listed host's APIs are `https://HOST/api/graphql` and `https://HOST/api/v3`. Each request goes
to the host of its repository, with that host's token; a `Client` refuses a repository of
another host. Data residency hosts (`*.ghe.com`), whose API is on `api.HOST`, are not handled.

## ARCH-4 Code intelligence

- Syntax highlighting from tree-sitter grammars (gpui-kit's highlighter). Each paragraph of a Markdown
  file is read by itself (`markdown::color_by_paragraph`), not all of its text as one. Declarations (the
  outline, a fold's name, and the search by name) from the same grammars
  (`detente_core::declarations`): Rust, Python, JavaScript, TypeScript, Go, C, C++, C#, Java,
  Kotlin, Scala, Swift, Ruby, PHP, Lua, and shell. Other languages, and texts over 2 MB, are read
  by lines and indentation (`navigate::outline_lines`).
- Go to definition, references, hover, and workspace symbols from language servers (LSP) when
  one is installed for the language, started per work tree when one of its files is shown
  (NAVIGA-8), their diagnostics in the code view (NAVIGA-10), and their rename and code actions
  (NAVIGA-11). A server whose program is not on `PATH` is offered
  to install in a bar over each window (`lsp::Missing`): the default server's install command
  (`Language::install`), run on Install, which then starts the server for the file that asked
  for it, or says why it failed; Copy Command copies it; the close button stops asking until
  the app restarts. Cancel ends the install command's process group and offers it again. Don't
  Ask Again adds the program to `lsp.dont_ask`, whose servers are not offered. A server the
  system's package manager installs (clangd), or a command from the settings, is described
  (`Language::how`) without an Install button.
- `lsp.settings.NAME` is the configuration of a language's server: sent as
  `initializationOptions` and in `workspace/didChangeConfiguration`, and answered to
  `workspace/configuration` with the value at each item's dotted `section`, `null` where there
  is none (`crates/detente-core/src/lsp/tests.rs`). rust-analyzer's has a default (NAVIGA-6).
- The code view's status bar names the shown work tree file's server and its state
  (`Servers::state`): starting, busy with the oldest `$/progress` work it has not ended
  (`Client::busy`), ready, or failed or stopped with why. Clicking it opens Restart
  (`RestartLanguageServer`, also View > Restart Language Server) and Show Problems. Restart
  forgets the server (`Servers::remove`), which ends its process, and starts another; views give
  it their text again (`crates/detente-gui/tests/lsp.rs`).
- A language server is told of files that change on disk under its root
  (`workspace/didChangeWatchedFiles`), so its answers follow a commit, a checkout, or an agent's
  edit. A work tree's `HEAD` and changed files (`DiskState`) are read off the UI thread every 3
  seconds while the app has a focused window, when a window is focused, and before the server is
  asked; `changes_since` names what differs. Files open in the server are left out, since it
  holds their text (test: `servers_are_told_of_files_changed_on_disk_before_they_are_asked` in
  `crates/detente-gui/tests/lsp.rs`).
- Without a language server, definition and reference queries are answered by name: `git grep`
  finds the revision's files holding it (NAVIGA-1 and NAVIGA-2), and their declarations are
  parsed. No index is kept.
- Any revision is browsable without a checkout: files are read from git objects, so the base,
  ours, theirs, and PR head trees can be explored while the work tree is mid-merge (NAVIGA-8).

## ARCH-5 Scale

Built for pull requests of thousands of files and files of 100k+ lines: file lists and diff
views are virtualized, diffs are computed per file on demand and off the UI thread, and GitHub
data is paged and cached per pull request.

A pull request is read with one request for its overview and the first page of each list, then
the later pages of its files, checks, review threads, and timeline at the same time, each list's
in order. Each page of files, threads, and timeline carries the head it was read at: when it
moved, the pull request is read again once, then refused as changed while it was read
(`Client::pull_request` in `crates/detente-core/src/github.rs`).

The conflict view's rows are a gpui `list`: only rows within the viewport plus 1200px each side
are built and measured, and moving to an off-screen conflict scrolls by row (test:
`large_files_build_only_rows_in_view` in `crates/detente-gui/tests/conflicts.rs`). File lists
(`uniform_list`) and diff rows (`list`) are virtualized too, and a file chosen in a diff view's
window is diffed off the UI thread (WORKSP-8). Commands read git off the UI thread before
they reach a window (`instance::run`): `open` reads the file once and the view takes that text,
`open_diff` and `open_pr` list the changed files and diff the first, a conflict command finds
its repository and reads its unmerged files, `ask`, `tour`, and `add_findings` check the places
they name, `propose_patch` checks the patch and reads its diff (accepting or saving one runs
git off the thread too), opening a file from the tree, showing a tour step's, finding's, or
option's place or patch, and committing a suggestion read there as well (a later one asked for
replaces one still being read), and `mark_reviewed` (and Review > Mark
Work Tree Reviewed) builds its snapshot there. GitHub data is read in pages. The app keeps the
last 16 pull requests closed, as their views had them, by work tree; one opened again from the
list (REVIEW-1) shows at once from that copy, when no tab shows it, while it is read again,
then takes the fresh read (`crates/detente-gui/tests/pull_list.rs`). The last 100 pull requests
read, of every repository, are also kept on disk with their merge bases, so one shows from its
copy after a restart too: `pulls/OWNER/NAME/N.json` beside `recent.json` (REVIEW-1; `N.at`
with it is where the user left it, REVIEW-7), in
directories and files only the user can read, none over 8 MiB, and one another version wrote
that no longer reads is passed over (`detente_core::saved`, with its tests;
`crates/detente-gui/src/diff/opening.rs`).

A work tree is watched by looking at it again. What follows one (a work tree diff, the file tree's
marks) takes its pulse first (`Repo::pulse`, `crates/detente-core/src/pulse.rs`): one `git status`,
the commits of the revisions it is compared with, and the size, times, and inode of the changed files and
of the files in git's directory that say what is in progress. It is read in full, which takes ten git
commands and more, only when that differs from the pulse of the last look that left nothing to do, or
after a minute (`crates/detente-gui/src/looks.rs`). After a look that took long the next one waits five
times that, up to 15 seconds. (Tests: `a_work_tree_is_read_in_full_only_once_it_is_another` in
`crates/detente-gui/tests/staging.rs`, and the marks' in `crates/detente-gui/tests/workspace.rs`.)

What is written and not sent is kept in `unsent.json` beside `recent.json`, readable by the user
only, half a second after it changes and off the UI thread: a pull request's review summary,
comments, and replies, an issue's comment, edits of a title, a description, or a comment on GitHub,
each with the text it was made to (REVIEW-5), the forms for a new pull request or issue, and the
messages the agent has not read, with the one being written. So are the texts of files with unsaved
edits (NAVIGA-9), looked at once a second, each with the text it was read as; a file over 1 MiB is
not kept. A window closed or an app quit
asks before it loses them (WORKSP-1) and leaves none, so the file has something at a start only
after a crash, a kill, a power cut, or an end that did not ask, as when the user logs out. Each text is then put back when the place it was written
in is opened, which a pull request says; those for the agent are put back in the first window on
their repository (`detente_core::unsent`, `crates/detente-gui/src/unsent.rs`; tests:
`crates/detente-gui/tests/unsent.rs`). A file opened, or shown again with its window's tabs, has its
edits back as unsaved ones, which the status bar says, and that the file changed on disk since when it is
no longer what they were made to: saving then asks as after any such change (`CodeView::take_back`).
Edits a file has by now are dropped. While there are some, the notice of the first window has Open Files, which
opens each, also one deleted or of another repository, and Discard Edits..., which asks first. That notice names what is still kept, and goes
once all is back. Edits of a merge's message and of the results of conflicts are not kept. What was sent but did not reach GitHub is kept apart, in
`outbox.json` (REVIEW-13).

A panic is added to `crash.log` there, with the version, the thread, and a backtrace; the log
starts again past 1 MiB. One on the thread that draws ends the app, and the next one's first
window says "detente quit unexpectedly." with Open Log, and where unsent text is kept
(`detente_core::crash`).

## ARCH-6 Commands and the app instance

Every action in a window is a command: a request and result type in `detente-core`
(serializable as JSON, no gpui) that `detente-gui` executes against a window. Key bindings,
toolbar buttons, the CLI (CLI-5), and the agent API (AGENT-*) all issue commands, and the GUI
tests drive the same commands.

One app process runs per user. It listens on a Unix socket only the user can reach
(`$XDG_RUNTIME_DIR/detente/detente.sock`, or the user's temporary directory where there is no
runtime directory) for newline-delimited JSON: a client says who it is (CLI, or an agent
session) and which window it targets, then sends commands and receives results and events.
`detente` with no command, or a client finding no socket, starts the app. Apps starting at once take turns binding
the socket, through a lock file beside it, so one app serves it.

An app and a client of different versions may not know all of each other's commands and results.
The client then asks the app's version (`ping`), and its error says which of the two is older and
what to restart. A client that runs on after an upgrade starts the app, and names `detente` in what
it answers, by the path it was started from, or as `detente` on `PATH` when nothing is there
anymore (`detente_core::update::program`; tests in `crates/detente-core/src/ipc.rs` and
`crates/detente/tests/mcp.rs`).

Built so far: the command types (`detente_core::command`); the socket, its server, and its
client (`detente_core::ipc`; tests in `crates/detente-core/src/ipc.rs`); and the app serving it
(`detente_gui::instance`): connection threads hand requests to the app's thread, which runs
them against workspace windows (WORKSP-1) one at a time. A socket file nobody answers on is
replaced. The setting `socket` (WORKSP-12) fixes the path, as an absolute path or one under `~/` whose directory is made private to the user, so a sandbox can allow it; `DETENTE_SOCKET` overrides both (`detente_core::settings::configured_socket`, `ipc::socket_path`; tests in `crates/detente/tests/socket.rs`). A client the socket refuses (`EPERM` or `EACCES`, as a sandbox gives) does not start an app; its error names Claude Code's `sandbox.network.allowUnixSockets` and `allowAllUnixSockets`. `detente` with no command serves the socket
unless another app already does, but still opens its own window. A request carries its agent
session's label, and the window it runs in belongs to that session's connection (AGENT-1). The
commands are the variants of `detente_core::command::Command` (AGENT-2 to AGENT-9). A client
waits for the user with one `await` request: the app runs its check (`get_answer`, `get_tour`,
`get_proposal`, or `get_conflicts`) every 50ms and answers once the outcome is no longer
pending (a question unanswered, a tour or proposed patch open, a conflict window's step
running) or the request's `timeout_ms` passes, or ends it unanswered within a second once the client is
gone, as when it is killed (`ipc::Peer::gone`, `instance::connection_gone`), so that nothing counts as
told that nobody heard. It is held beside the requests after it, which
run meanwhile, as are questions for a language server and links that are read from GitHub, so one
client's slow request does not hold up the others. `detente wait` holds one for up to 30s at a time, and the MCP server for up to
1s, looking for the call's cancellation between (`crates/detente-gui/tests/questions.rs`,
`crates/detente/tests/wait.rs`, `crates/detente-core/src/mcp.rs`).
