# detente

detente is a native GUI for reviewing and exploring code beside a coding agent. The agent drives the window over MCP, or with `detente agent` from the shell, to show files, diffs, and pull requests, ask questions anchored to code, and walk through its findings. The user reviews, resolves merge conflicts, and works with GitHub pull requests across repositories.

It is early development. The pages here describe what is built; `spec/` in the repository lists what is planned.

## What it does

- **Code and diff views** with syntax highlighting, go to definition and references, word-level changes, side-by-side diffs, and editing of work tree files. See [Code and diff views](views.md).
- **Pull request review**: the description, files with viewed state, review threads, a pending review, and incremental review since your last one. See [Pull requests](review.md).
- **Merge conflicts**: a magic wand that settles the obvious ones, and stepping through the rest. See [Merge conflicts](conflicts.md).
- **An agent API**: `detente mcp` lets an agent open files, highlight lines, ask questions, run tours, propose patches, and add review comments, all in a window you can see. See [Working with an agent](agents.md).
- **A vim mode** for code views. See [Vim mode](vim.md).

## One app, many windows

One detente process holds every window. `detente open`, `detente review`, and each agent session talk to it over a local socket, starting it when it is not running. Each agent session gets its own window, and a window can hold views from several repositories.
