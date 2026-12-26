# Quickstart

[Install](install.md) detente first. In keys, `secondary` is cmd on macOS and ctrl elsewhere.

## Open a repository

```sh
cd src/my-project
detente
```

The window has the files on the left, the code or a diff in the middle, and a side panel on the right with your pull requests and what an agent asks. Opened for the first time, a repository shows its merge conflicts, else its uncommitted changes, else its README or first file. Opened again it shows the tabs it had.

Outside a repository `detente` shows a welcome page, which also signs you in to GitHub and has the line that connects an agent.

`secondary-shift-p` opens the [command palette](views.md#command-palette), which finds every command by name and shows its key.

## Read changes

```sh
detente diff             # the uncommitted changes
detente diff main...     # what this branch changed since it left main
```

`f7` goes to the next change and `f8` to the next file. `secondary-click` an identifier to go to its definition, and `secondary-alt-left` to come back. A box beside each file [stages it](git.md#stage-and-commit). See [Code and diffs](views.md).

## Review a pull request

```sh
detente auth login       # once; not needed when `gh` is signed in
detente review           # list those that wait for you
detente review 12        # open one: a number, OWNER/NAME#12, or a link
```

`space` goes to the next change, `v` marks the file viewed and goes to the next one, `c` comments on the selected lines, and `secondary-shift-enter` finishes the review. See [Pull requests](review.md), and [GitHub token](github-token.md) for other ways to sign in.

## Settle merge conflicts

Run `detente` in a repository with a merge or a rebase that stopped. The magic wand (`secondary-shift-m`) settles the conflicts that merge cleanly word by word, and you take a side of the others. See [Merge conflicts](conflicts.md).

## Connect an agent

For Claude Code:

```sh
claude mcp add detente -- detente mcp
```

Then ask it to show you a diff, to explain a change as a tour, or to review a branch or a pull request. It opens a window of its own and works in it while you watch, answer its questions, and tick its findings. See [Working with an agent](agents.md).

## Settings

`secondary-,` opens them: themes, fonts, vim mode, keys, and the rest. See [Settings](settings.md).
