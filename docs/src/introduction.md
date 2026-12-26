# detente

detente is a native code review window for working beside a coding agent. It navigates code like an IDE, reviews diffs and GitHub pull requests, and resolves merge conflicts, and an agent can drive all of it over MCP, or with `detente agent` from the shell, while you read along, answer, and steer.

It is early development. The pages here describe what is built; `spec/` in the repository lists what is planned.

![An agent's review of a diff: the findings it listed in the side panel, beside the diff and the file tree](images/findings.png)

## What it does

- **Driven by agents**: an agent opens files, diffs, and pull requests, arranges panes, highlights and annotates lines, asks questions anchored to code, walks you through a change as a tour, lists findings for you to tick, proposes patches, writes and submits pull request reviews, replies to and resolves threads, and settles merge conflicts. Each agent session gets its own window, and your selections, answers, and messages go back to it. See [Working with an agent](agents.md).
- **IDE navigation**: a file tree with git status, go to definition, references, hover, and diagnostics from the language's server, falling back to a search by name at any revision. Also an outline, find everywhere, a command palette, split panes, back and forward, editing of work tree files, and a [vim mode](vim.md). See [Code and diff views](views.md).
- **Code review**: word-level and side-by-side diffs, folded context, generated files collapsed, highlights with notes, and review snapshots that show only what changed since you last looked. See [Code and diff views](views.md#diff-view).
- **GitHub**: pull requests without a checkout, with files' viewed state synced, threads under their lines, pending reviews, suggestions, checks, the conversation, and review since your last one across force-pushes. Lists of the pull requests asking for your review, and issues. See [Pull requests](review.md).
- **Merge conflicts**: a magic wand settles the obvious ones by lines then by words; you step through the rest, keep a side of binary or deleted files, and continue the merge or rebase. See [Merge conflicts](conflicts.md).
- **Web app**: <https://detente.kominick.com> reviews and merges pull requests in a browser, made for a phone, with nothing to install. See [Web app](web.md).

## A typical session

1. Add the MCP server to the agent: `claude mcp add detente -- detente mcp` for Claude Code, others in [Working with an agent](agents.md).
2. Ask the agent to review a branch or a pull request. It opens the diff in its window and lists findings, or tours the change step by step.
3. Tick the findings you agree with, note the ones you don't, and answer its questions in the side panel. Select lines and send them to it with `secondary-alt-m`.
4. Have it fix the ticked findings with "Ask the agent to fix N" under them (or `/detente fix` with the skill), or add them to the pull request's pending review and submit it.

## One app, many windows

One detente process holds every window. `detente open`, `detente review`, and each agent session talk to it over a local socket, starting it when it is not running. Each agent session gets its own window, and a window can hold views from several repositories.
