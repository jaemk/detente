# detente

A desktop app for reviewing code changes and GitHub pull requests, on your own or with a coding
agent. It moves through code as an editor does, and an agent can control all of it over MCP or
from the shell. It runs on macOS and Linux.

[Docs](https://jaemk.github.io/detente/) | [Web app for phones](https://detente.sh)

![An agent's review of a diff: its findings in the side panel, beside the diff and the changed files](https://raw.githubusercontent.com/jaemk/detente/main/docs/src/images/findings.png)

- **Review changes**: the work tree, a commit, or a branch, with the changed words and moved code
  marked. Tick files as you read them, and see only what changed since you last looked.
- **Review pull requests**: without a checkout, with the conversation, checks, and threads beside
  the code. Comment, suggest changes, approve, and merge.
- **Find your way**: definitions, references, hover, and problems from the language's server,
  search by name where there is none, split panes, a file tree, and a vim mode. Files of the work
  tree can be edited.
- **Use git**: stage, commit, push, branch, stash, and rebase. The magic wand settles the obvious
  merge conflicts, and you step through the rest.
- **Work with an agent**: it opens code and diffs in a window of its own, marks lines, asks
  questions about them, walks you through a change, lists findings, and proposes patches. What you
  select, answer, and write goes back to it.

## Install

With Homebrew, on macOS and Linux:

```sh
brew tap jaemk/detente https://github.com/jaemk/detente
brew trust jaemk/detente
brew install detente
```

Or the binary of the latest release, into `~/.local/bin`:

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://raw.githubusercontent.com/jaemk/detente/main/scripts/install.sh | sh
```

`detente update` updates either. [Install](https://jaemk.github.io/detente/guide/install.html) has
`Detente.app` for macOS, the libraries Linux needs, and how to build it from source with cargo.

## Start

```sh
detente                     # open the app on the repository of the current directory
detente diff                # show its uncommitted changes
detente auth login          # sign in to GitHub; not needed when `gh` is signed in
detente review 12           # show a pull request
detente open src/lib.rs:40  # show a file at a line
```

The [quickstart](https://jaemk.github.io/detente/guide/quickstart.html) goes on from there.

## Connect an agent

For Claude Code:

```sh
claude mcp add detente -- detente mcp
```

Then ask it to show you a diff, or to review a pull request with you. An agent without MCP calls the
same tools with `detente agent TOOL ARGS`, which the skill in `skills/detente` describes to it. See
[Working with an agent](https://jaemk.github.io/detente/guide/agents.html).

## Web app

<https://detente.sh> reviews pull requests in a phone's browser, with nothing to install:
read the diffs, comment on lines, resolve threads, approve, and merge. Sign in with GitHub there. It
is separate from the desktop app and does not reach your work tree or an agent. See
[Web app](https://jaemk.github.io/detente/guide/web.html).

## Status

It is in early development. The docs describe what is built, and `spec/` lists what is planned. See
[CONTRIBUTING.md](https://github.com/jaemk/detente/blob/main/CONTRIBUTING.md) for the tests and the
release.

## License

MIT or Apache-2.0, at your option.
