# Quickstart

```sh
detente                     # open the GUI
detente open src/lib.rs:40  # show a file in the running app, starting it if needed
detente auth login          # sign in to GitHub; not needed when `gh` is signed in
detente review 12           # show a GitHub pull request
detente conflicts FILE...   # list the conflict hunks in files with git conflict markers
detente resolve             # apply every obvious resolution to the unmerged files
detente mcp                 # the MCP server agents drive the window with
detente agent TOOL ARGS     # the same tools from the shell, for agents without MCP
```

## Let an agent drive it

For Claude Code:

```sh
claude mcp add detente -- detente mcp
```

Then ask the agent to open a diff, tour a change, or review a branch or pull request. It opens a window of its own and works in it while you watch, answer its questions, and tick its findings. See [Working with an agent](agents.md).

## Look at some code

```sh
detente open src/main.rs:10-20
```

The file opens with lines 10 to 20 highlighted. `secondary-click` an identifier to go to its definition (`secondary` is cmd on macOS and ctrl elsewhere), and use `secondary-alt-left` and `secondary-alt-right` to go back and forward.

## Review a pull request

```sh
detente auth login   # once; not needed when `gh` is signed in
detente review 12
```

`12` is a number in the current repository's GitHub remote. `OWNER/NAME#12` and a URL work too. The pull request opens as a diff with its description, files, and review threads; see [Pull requests](review.md). See [GitHub token](github-token.md) for the other ways to sign in.

## Settings

`~/.config/detente/config.toml` (or `$XDG_CONFIG_HOME/detente/config.toml`) applies as soon as it changes. See [Settings](settings.md).
