# Settings

Settings live in `$XDG_CONFIG_HOME/detente/config.toml`, or `~/.config/detente/config.toml` without it. `DETENTE_CONFIG` names another file. `detente config edit` opens it in your editor, and in the app detente > Open Settings File opens it in the system's editor for `.toml` files; either starts a new file with every option commented out. `detente config path` prints where it is. The file is read at start and again within a second of changing, so edits apply without a restart.

![The settings tab](images/settings.png)

detente > Settings (`secondary-,`) shows the settings in a tab, by section: the theme, syntax color schemes, and fonts with their lists, each theme's colors with a picker, switches for the on and off ones, boxes for the texts, where the GitHub token comes from, and lists of GitHub Enterprise hosts, of repositories with a test command of their own, of language servers, and of [key bindings](#key-bindings).

`secondary-f` finds settings by name, by what they do, or by their key in the file, which hovering a name shows too. A bar marks each setting the file changes. Changed shows only those, and Default puts one back.

A change there is written to the file, which keeps your comments: a text with `enter`, or once you go to another box or close the tab. One that cannot be written says why under its box. `detente config check` says what is wrong in a file edited by hand.

A missing file is the defaults. With a file that does not parse, or has a key it does not know, the settings in effect stay, and a bar over the window says what is wrong.

The keys of the first part, such as `theme` and `vim`, go above the first `[table]`: below one they would be the table's.

```toml
theme = "system"     # or "light", "dark"
raise = true         # false: the agent's windows ask for attention instead of coming forward
follow_agent = true  # false: the agent's moves wait while you are using the window
vim = false          # true: code views are modal, with vim's keys
relative_line_numbers = false  # true: lines are numbered from the cursor's
wrap_lines = true    # false: long lines of code scroll sideways
tab_width = 4        # columns between the tab stops of code, 1 to 16
editor = ""          # Open in Your Editor, e.g. "code"; "": $VISUAL or $EDITOR; see "Your editor"
restore_tabs = true  # false: a repository opens on its changes, not the tabs it had
display = "auto"     # Linux, read at start: "wayland", "x11", or X11 on GNOME while raise is on
socket = ""          # the app's socket, e.g. "~/.detente/detente.sock"; "": the default place
leader = "\\"         # the key <leader> stands for in [keys], e.g. "space"

[font]               # see "Fonts"
family = ""          # the window's font; "": the code font
size = 13
code_family = ""     # the code's font; "": the system's monospace font
code_size = 13

[notify]             # desktop notifications
agent = true         # a question, tour, patch, or findings from the agent
checks = true        # the checks of the pull request in front, or tests you ran, finished
reviews = true       # your review is asked for, someone replied in a thread of yours or mentioned
                     # you, or reviewed or commented on your pull request

[diff]
side_by_side = false # true: diffs open with the old and new versions side by side
all_files = false    # true: diffs open with every file in one scroll

[web]                # the web app that shows a pull request in a browser ("Copy Web App Link")
url = "https://detente.kominick.com" # "": none

[update]
check = true         # false: GitHub is not asked once a day for a newer release; see "Install"

[clone]              # where Clone and `detente clone` put a repository: OWNER/NAME in dir
dir = "~/src"
ssh = false          # true: ssh is tried before https; the other is tried when one fails

[agent]              # Start Agent Here; see "Working with an agent"
command = "claude"   # what starts it, run by your shell in the repository
terminal = ""        # e.g. "kitty", or "iTerm" on macOS; "": the system's
links = "github"     # what agents give in place of GitHub links: "web" (the site above) or "desktop" (this app)

[tests]              # Run Tests; see "Running the tests" in "Pull requests"
command = ""         # run by your shell at the repository's root; "": by its files (cargo test)

[tests.repositories] # a repository's own, by its name on GitHub or its directory's
"owner/name" = "make test"

[tickets]            # links to another tracker's tickets: what one starts with, and its page
"PROJ-" = "https://example.atlassian.net/browse/PROJ-<num>"

[github]
token = "auto"       # or "gh", "env", "keychain"; see "GitHub token"
token_env = "GITHUB_TOKEN"
read_ahead = true    # false: pull requests asking for your review, and your own you opened before, are read only when opened
avatars = true       # false: a letter in place of the pictures of accounts on github.com
searches = []        # kept beside the choices of For You: ["org:acme label:bug"]

[github.hosts."ghe.example.com"]  # a GitHub Enterprise host; see "GitHub token"
token = "auto"       # or "gh", "env" (which needs token_env), "keychain"
token_env = "GHE_TOKEN"

[lsp]
enabled = true       # false: no language servers; definitions are searched for by name
dont_ask = []        # servers not installed that are not offered: ["gopls"]

[lsp.settings.rust]  # what the language's server is configured with
rust-analyzer.check.command = "clippy"

[lsp.servers]        # by language: rust, go, python, typescript, javascript, c, cpp
rust = ["rust-analyzer"]
python = []          # no server for the language

[colors.dark]        # or colors.light; each color is #rgb, #rrggbb, or #rrggbbaa
background = "#1e1e2e"
foreground = "#cdd6f4"
focus = "#89b4fa"    # and info, warning, error, added, removed
syntax_scheme = "nord"

[colors.dark.syntax] # by token kind, over the scheme's
keyword = "#cba6f7"
string = "#a6e3a1"

[keys.Diff]          # by key context
j = "LineDown"
k = "LineUp"
down = ""            # removes the bindings of this key in this context
```

## Theme and colors

![A diff in the dark theme](images/dark.png)

View > Appearance > Theme... chooses the system's theme, light, or dark, and Syntax Colors... beside it the syntax colors of the theme shown. Moving through either list shows each one, and `escape` brings the old one back. A choice is written to the settings file, whose comments and other settings stay as they are.

`theme = "system"` follows each window's appearance and switches when it changes. `[colors.light]` and `[colors.dark]` override theme colors and, under `.syntax`, syntax colors by token kind. A value that is not a color, or a token kind that does not exist, is an error like an unknown key.

`syntax_scheme` picks the syntax colors of a built-in scheme for that theme, and `.syntax` colors apply over it:

| Dark | Light |
| --- | --- |
| `catppuccin-mocha`, `dracula`, `gruvbox-dark`, `monokai`, `nord`, `one-dark`, `solarized-dark`, `tokyo-night` | `catppuccin-latte`, `github-light`, `gruvbox-light`, `one-light`, `solarized-light` |

The token kinds under `.syntax` are `attribute`, `boolean`, `comment`, `comment.doc`, `constant`, `constructor`, `embedded`, `emphasis`, `emphasis.strong`, `enum`, `function`, `hint`, `keyword`, `label`, `link_text`, `link_uri`, `number`, `operator`, `predictive`, `preproc`, `primary`, `property`, `punctuation`, `punctuation.bracket`, `punctuation.delimiter`, `punctuation.list_marker`, `punctuation.special`, `string`, `string.escape`, `string.regex`, `string.special`, `string.special.symbol`, `tag`, `tag.doctype`, `text.code.span`, `text.literal`, `title`, `type`, `variable`, `variable.special`, and `variant`. One with a dot is quoted: `"comment.doc" = "#6c7086"`.

`default` (or no `syntax_scheme`) keeps the theme's own. Any scheme works in either theme, but each is made for its background; set `background` too to match it.

## Fonts

View > Appearance > Code Font... and Window Font... list the installed fonts (type to filter them, e.g. `mono`), and Code Font Size... and Window Font Size... the sizes. A choice is written to the settings file, as a theme is. Or set them in the file:

```toml
[font]
family = "Inter"              # the window's font; "" (the default): the code font
size = 14                     # pixels; 13 by default
code_family = "JetBrains Mono" # the code's font; "" (the default): the system's monospace font
code_size = 14
```

Families are names as the system lists them (`fc-list : family` on Linux). For a family that is not installed the system picks a font in its place, and a bar over the window says so. Changes apply when the file is saved.

View > Zoom In (`secondary-=`) and Zoom Out (`secondary--`) add or take a point from both sizes in every window until the app quits, between 6 and 72; Actual Size (`secondary-0`) goes back to the sizes set here.

## Key bindings

`[keys.CONTEXT]` maps keystrokes, including multi-key sequences such as `g g` and `] a`, to actions. The contexts are `Workspace`, `FileTree`, `Code`, `Conflicts`, `ResultEditor`, `Diff`, `DiffRows`, `DiffFind`, `Picker`, `Question`, `PullList`, `PullSearch`, `Inbox`, `CommitGraph`, `Rebase`, `TestRun`, `Settings`, `Update`, `VimNormal`, `VimVisual`, `VimOperator`, `VimComment`, `VimInsert`, `VimReplace`, `VimPending`, `VimSearch`, `VimDiff`, `VimList`, `VimPicker`, `VimTree`, and `VimConflicts`, or `global`. `<leader>` in the keys stands for the `leader` setting (`\` by default, as in vim).

[Key bindings](keys.md) lists every default, and `detente config keys` prints them for this platform. The command palette (`secondary-shift-p`) shows each action's title and current key. An action goes by its name there, e.g. `FindEverywhere` or `vim::NextWord`; both list the actions without a default key last. An empty string removes the bindings of a key. File bindings take precedence over the defaults in the same context. A binding that cannot be made (an unknown action or keystroke, or a context that does not parse) is skipped, the others apply, and a bar over the window says which, with a button to open the file. It also says when a context has a name that is none of those above.

The settings tab lists the file's bindings, and finds the others by what is typed over them: an action, keys, or a context. Change takes the keys you press until Stop or Save (or type them), and Add Keys gives an action more. Unbind has a default binding do nothing, and Remove takes out what the file says, which gives a default back.

A sequence waits a second for its next key; a key that does not continue it ends it, and keys it started that bind nothing are typed. For example:

```toml
leader = "space"

[keys.VimInsert]
"j k" = "vim::Normal"           # jk leaves insert mode; j then another key types both

[keys.VimNormal]
"<leader> f" = "FindEverywhere"
"<leader> p" = "CommandPalette"
"<leader> w" = "Save"

[keys.Diff]
j = "LineDown"                  # without vim mode
k = "LineUp"
```

## Language servers

Showing a work tree file starts its language's server (see [Code and diff views](views.md#language-servers)). `[lsp.servers]` replaces a language's default command, by the language's name; an empty list starts none. A language name it does not know is an error like an unknown key. A server that fails to start is logged and not tried again until Restart Language Server or the next start of the app; one that stops is started again, at most 3 times in 5 minutes. Changes apply to servers started after them.

`[lsp.settings.NAME]` configures the server of a language, in the names its documentation uses, e.g. `rust-analyzer.check.command = "clippy"` under `[lsp.settings.rust]`. The table is sent as JSON when the server starts and answers its `workspace/configuration` requests by section. Restart Language Server applies a change to a running server. rust-analyzer is given `workspace.symbol.search` with `kind = "all_symbols"` and `limit = 500` for [Go to symbol](views.md#code-view), unless the table sets them. Settings... beside a language in the settings tab edits its table.

`lsp.dont_ask` lists programs that are not offered to be installed. Don't Ask Again in the bar adds to it, and Offer Again in the settings tab takes one out.

## Agent behavior

- `raise = false`: an agent's `raise` marks the window as wanting attention (the urgency hint or dock bounce) without taking focus.
- `follow_agent = false`: while a key or button was pressed in the window in the last 5 seconds, the agent's opens, focus changes, and scrolls are held. A bar at the top says where it moved. `alt-g` (`cmd-ctrl-g` on macOS) goes there.

## Notifications

A window that is not active sends a desktop notification when the agent asks a question, starts a tour, proposes a patch, or adds findings in it, and when the checks of the pull request in front, or tests you ran, pass or fail. Clicking one activates the window and shows what it is about.

While the app runs it also asks GitHub every 3 minutes what others did, and sends a notification when a pull request asks for your review, when someone replies in a thread you wrote in or mentions you, and when a pull request of yours is reviewed or commented on. Clicking one opens the pull request, at what was written. Nothing is sent for the pull request you are looking at, nor for what happened before the app started. GitHub is the host of the repository in front, else github.com.

`[notify]` turns each kind off.

While checks run, a window in the background asks GitHub about them every 5 minutes, and reads the pull request again once it is active. On Linux notifications go through the desktop's notification service. On macOS they need the app to run from an app bundle.

## Line numbers

`relative_line_numbers = true` numbers the lines of code views by their distance from the cursor's line, which shows its own number, as vim's `number` with `relativenumber`. It works with or without `vim`, and counts such as `5j` read straight off it.

## Your editor

Open in Your Editor (`ctrl-k e`, `cmd-k e` on macOS, and in right-click menus) opens the shown file in another editor, at the cursor's line. `editor` names it, with any arguments; without one it is `$VISUAL` or `$EDITOR`. The line is given to VS Code and its relatives, Zed, Sublime Text, the JetBrains IDEs, vim, Emacs, nano, Helix, and others. Another editor gets the file alone, unless the setting says where both go:

```toml
editor = "kitty nvim +{line} {file}"
```

vim, nano, Helix, and other editors without a window run in the terminal of `[agent] terminal`, as does the shell of Open Terminal Here (`ctrl-k t`, `cmd-k t`).

## Socket

The app listens on a Unix socket that `detente open`, `detente review`, `detente agent`, `detente wait`, and `detente mcp` connect to, and that plain `detente` uses to hand its repository to an app already running. By default it is `$XDG_RUNTIME_DIR/detente/detente.sock`, or a `detente-UID` directory in the temporary directory without one. `socket` fixes it, as an absolute path or one under `~/`, so a sandbox can allow it (see [In a sandbox](agents.md#in-a-sandbox)). Its directory is created private to you, and one that others can open is refused, so give it a directory of its own. The app reads `socket` when it starts, and each command when it runs; `DETENTE_SOCKET` overrides it. `detente config socket` prints the path in effect.

## Display (Linux)

On GNOME, a Wayland window can't raise itself without a recent key press, so while `raise` is on the app connects to the X server (Xwayland) instead. `display` overrides that.
