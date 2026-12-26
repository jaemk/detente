# detente

detente is a desktop app for reviewing code changes and GitHub pull requests, on your own or with a coding agent. It moves through code as an editor does, and an agent can control all of it over MCP or from the shell. It runs on macOS and Linux. A separate [web app](web.md) reviews pull requests on a phone.

![An agent's review of a diff: the findings it listed in the side panel, beside the diff and the changed files](images/findings.png)

Files of the work tree can be edited, staged, and committed in it, or opened in [your own editor](settings.md#your-editor).

## What you do with it

| To | See |
|----|-----|
| Read what you or an agent changed, and commit it | [Code and diffs](views.md#diff-view), [Git](git.md#stage-and-commit) |
| Review a pull request, comment, approve, and merge | [Pull requests](review.md) |
| Look around in the code: definitions, references, search | [Code and diffs](views.md) |
| Settle the conflicts of a merge or a rebase | [Merge conflicts](conflicts.md) |
| Have an agent show, ask, explain, and propose | [Working with an agent](agents.md) |
| Review on a phone | [Web app](web.md) |

[Install](install.md) it, then start with the [quickstart](quickstart.md).

## With an agent

1. Connect it once: `claude mcp add detente -- detente mcp` for Claude Code, [others](agents.md) alike.
2. Ask it to review a branch or a pull request. It opens the diff in a window of its own and lists findings, or walks you through the change step by step.
3. Tick the findings you agree with, and answer its questions in the side panel. Select lines and press `secondary-alt-m` to write to it about them (`secondary` is cmd on macOS and ctrl elsewhere).
4. Have it fix the ticked findings with "Ask the agent to fix N" under them, or put them in the pull request's review and submit it.

## One app, many windows

One detente process holds every window. `detente open`, `detente review`, and each agent's session talk to it over a local socket, and start it when it is not running. Each agent's session has its own window, and a window can hold views of several repositories.

It is in early development. These pages describe what is built, and `spec/` in the repository lists what is planned.
