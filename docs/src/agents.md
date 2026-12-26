# Working with an agent

An agent shows you code and diffs in a window of its own, and you answer, mark, and write to it there. It calls detente's tools over [MCP](https://modelcontextprotocol.io), or [from the shell](#without-mcp).

## Connect it

For Claude Code:

```sh
claude mcp add detente -- detente mcp
```

For Codex, in `~/.codex/config.toml`:

```toml
[mcp_servers.detente]
command = "detente"
args = ["mcp"]
```

Any other MCP client can run `detente mcp` as a stdio server.

Then ask for what you want to see, e.g. "show me the changes in detente", "walk me through this branch", or "review #12 with me".

Claude Code asks before each tool it has no rule for. To allow detente's, and the `detente wait` commands it runs in the background, in `~/.claude/settings.json`:

```json
{
  "permissions": {
    "allow": ["mcp__detente", "Bash(/home/you/.cargo/bin/detente wait *)"],
    "ask": ["mcp__detente__submit_review", "mcp__detente__resolve_thread"]
  }
}
```

The command names detente by its full path (`which detente` prints it). What the tools under `ask` do shows to others on GitHub at once.

Agent > Start Agent Here opens your terminal at the shown repository and runs `claude`, which uses the window you started it from. `[agent]` in the [settings](settings.md) names another command and terminal.

## The skill

The `detente` skill teaches an agent when to use the tools and how to wait for you, over MCP or [from the shell](#without-mcp). Install it with [mind](https://github.com/jaemk/mind):

```sh
mind meld jaemk/detente
```

or copy [`skills/detente`](https://github.com/jaemk/detente/tree/main/skills/detente) into the agent's skills directory (for Claude Code, `~/.claude/skills/detente`). The skill follows detente's releases.

Run it with an argument for a common step:

| Command | The agent |
| --- | --- |
| `/detente inbox` (or `answers`) | reads what you did in the window: messages you sent, answers to its questions, tours, and patches, and the findings you ticked or noted, then acts on them |
| `/detente fix` | fixes the findings you ticked or sent with "Ask the agent to fix", with your notes |
| `/detente review [BASE \| #PULL]` | reviews what the branch changed since it left `BASE` (default `main`), or a pull request, adds findings for you to tick, and waits for you to press "Ask the agent to fix" |
| `/detente show PATH[:LINES]` | opens the file in the window |
| `/detente end` | ends its session |

## Its window

Each session has a window, titled with the repository's directory name unless the agent sets a label. detente starts when the agent first shows something. If you close the window, the agent is told what went with it, and its next command that shows something opens another. When the session ends the window stays, marked disconnected, and the next session started in the same directory takes it back, unless several were left there.

The side panel shows what waits for you, with tabs when there is more than one thing: a question, a patch, a tour, findings, messages, the pull request, or the activity. What is added comes to the front, and a dot marks what waits behind.

| Keys | Do |
|------|----|
| `alt-1` to `alt-9` (`cmd-alt-1` and on, on macOS), then `secondary-enter` | choose an answer, and send it |
| `f9`, `shift-f9` | next, previous step of a tour (`f9` on the last one ends it) |
| `f10`, `shift-f10` | next, previous finding |
| `secondary-alt-a`, `secondary-alt-d` | tick the finding, or say that it is not an issue; in a tour, agree with or dismiss its step |
| `secondary-alt-m` | write to the agent about the selected lines |
| `alt-]`, `alt-[` (with `cmd` on macOS) | step through what the agent and you did |
| `alt-g` (`cmd-ctrl-g` on macOS) | go where the agent moved while its moves waited |
| `secondary-alt-b` | hide or show the side panel |

What the agent opens and scrolls to shows at once, but does not take the keys from what you write: while you type in a file or a comment box it waits behind a bar at the bottom of the window, which names the place and has Go there. With `follow_agent = false` in the [settings](settings.md#agent-behavior) it waits whenever you use the window, and with `raise = false` the window asks for attention instead of coming forward. Tabs an agent opened have a dot before their name.

## Questions

A question has options to choose one or several of, and may take text. An option can carry a place, a diff, or a patch, which choosing it shows. With several questions open, `<` and `>` step between them.

![A question in the side panel with two options, each with its place, and a text box](images/question.png)

## Tours

A tour is a list of steps, each a place in a file or a diff with a note. Move with Next and Back, and agree with, dismiss, or comment on each step. "Step 1 of 3" lists the steps with what you made of each. "End tour" finishes early. The agent gets your reaction to every step.

![Step 1 of a tour: a note, Agree and Dismiss, a comment box, and Back and Next beside the diff](images/tour.png)

## Findings

Findings are what an agent found in a review: each has a severity, a place, a title, and a text. Tick the ones to act on, one at a time, all of a severity with a click on its count, or with All. Select one to read it, to write a note about it, or to mark it "Not an issue". A finding of the work tree stays on its lines as the file is edited.

![The findings panel listing a high and a low finding](images/findings.png)

| Button | Does |
|--------|------|
| Ask the agent to fix N | sends it the ticked findings with your notes, and marks them "sent". Your notes on those that are not issues go along |
| Add N chosen to the review | with a pull request shown, puts those on its files into your pending review as comments, with your notes. You submit it |
| Tour the open findings | walks through those neither ticked nor sent |
| Remove, Remove all dismissed (Remove all fixed and dismissed once one is fixed) | drops one, or those that are not issues and those fixed |

A finding the agent marks as fixed stays in the list, struck through, with what it says of the fix when you select it. Tick it again to have it fixed anew.

One the agent put on lines of the work tree is left out of the review, by name, when its file is not as at the pull request's head. Closing the window or quitting asks first when you ticked or noted findings and sent them nowhere.

## Patches

A patch shows as a diff, and changes nothing until you Accept it. Edit lets you change it first, and Reject asks why, which you may leave out. A patch of several files has a checkbox for each. Undo, on the patch accepted last, takes its changes out of the work tree again and tells the agent.

![A proposed patch as a diff, with Accept, Reject, Edit, and Show in the side panel](images/patch.png)

A patch that does not apply, as when its file changed meanwhile, stays open with the error, and the agent is told. Save a file's unsaved edits first: a patch is neither applied to such a file nor taken back from it. The agent is told of them when it proposes the patch, and when they stopped you.

## Sending context to the agent

`secondary-alt-m` starts a message with the selected lines, or the cursor's. Send, or `secondary-enter`, queues it, and the agent reads it with `get_messages`. Those it has not read yet are listed in the side panel, to edit or remove. The box says whether the agent is waiting for them. When it is not, it reads them when it next looks, or when you tell it to where you talk to it.

In a diff that is not a pull request's, `c` opens a comment box on the selected rows, and Send to agent queues the comment with its lines. So you review an agent's work as you review a pull request.

![The side panel's message box holding a note, with the selection's place above it](images/message.png)

What you send from a window that is no agent's goes to the agent connected, when there is only one. With several, or none, the panel says that nobody reads it.

## Without MCP

An agent that can run shell commands but not add an MCP server calls the same tools with `detente agent`. Each call takes the tool's arguments as a JSON object and prints its result as JSON:

```sh
detente agent open '{"path": "src/lib.rs", "start_line": 40, "end_line": 52}'
detente agent highlight '{"view": 1, "start_line": 44, "style": "warning"}'
detente agent end
```

Calls with the same session name share a window, also from another repository. The name is `--session NAME`, else `DETENTE_SESSION`, else the repository's directory name, so agents working in the same repository at once should each set their own. A call that needs the window of a session without one (e.g. `highlight`) fails, and names the sessions that have one in the same repository; one that shows something (e.g. `open`) opens a window. `detente mcp` takes `DETENTE_SESSION` too, and then uses the window that session holds. `detente agent end` marks the window disconnected; the session's next call takes it back. `detente agent tools` lists the tools and `detente agent tools TOOL` prints one's arguments. A call exits 1 when the tool fails, with the error on standard error.

## Links to GitHub

`[agent] links` in the [settings](settings.md) (Settings > Agents) says where the links an agent gives you lead:

| `links` | A link to a pull request |
| --- | --- |
| `"github"` | `https://github.com/OWNER/NAME/pull/N` |
| `"web"` | its page in the [web app](web.md#links) |
| `"desktop"` | `detente://pr/OWNER/NAME/N`, which opens it in the [app](views.md#links) |

The same goes for links to issues, runs, commits, comparisons, files, and repositories. Pages the web app or the app does not show keep their GitHub links. The agent is told the setting when its session starts, or gets the links from `detente link URL...`.

## In a sandbox

An agent's sandbox may block shell commands from connecting to the app's socket. That affects `detente agent`, and the `detente wait` commands agents run in the background, also with `detente mcp` (which itself runs outside the sandbox). To allow it, fix the socket's path in the [settings file](settings.md#socket):

```toml
socket = "~/.detente/detente.sock"
```

Allow that path in the sandbox. For Claude Code, in `~/.claude/settings.json`:

```json
{
  "sandbox": {
    "network": {
      "allowUnixSockets": ["~/.detente/detente.sock"]
    }
  }
}
```

`allowUnixSockets` applies on macOS. On Linux, Claude Code's sandbox can't allow a single socket, so use `"allowAllUnixSockets": true`, which also allows other sockets, such as Docker's. Then quit and restart the app so it listens there (`detente config socket` prints the path in effect), and keep it running: a command in the sandbox may not be able to start it. A call the sandbox blocks fails with an error naming these settings.

## Asking and waiting

`ask`, `tour`, `tour_findings`, and `propose_patch` return at once, so that you can go on talking to the agent, with a pending id and a shell command that waits for you:

```sh
detente wait question ID --window W
```

The agent runs it in the background (in Claude Code, Bash with `run_in_background`) and is told when it exits with your answer. The command names detente by its full path, which a [permission rule](#connect-it) for it has to match. Stopping the command does not take the question back: the agent can run it again, and `get_messages` lists what you decided meanwhile. After `add_findings` it waits the same way, with `detente wait message`, for "Ask the agent to fix" or a message. `await_answer`, `await_tour`, and `await_patch` wait inside a call instead (50 seconds by default), which blocks the chat, so agents use them only when you ask them to wait.

## Tools

| Tool | Does |
|------|------|
| `open`, `open_diff`, `open_pr`, `list_pull_requests` | Show a file at a revision, a diff (from a revision, or with `main...` from where the branch left `main`), or a pull request, and list those that ask for your review, your own, and those opened lately, or search them all. |
| `open_link` | Show what a GitHub link is to: an issue, an [Actions run](review.md#github-actions-runs), a commit, a comparison, a file, or a pull request. No tool approves a run: that is left to you. |
| `list_issues`, `get_issue`, `get_checks`, `get_check_log`, `get_pull_request` | Read the repository's issues, a pull request's checks and whether it can be merged, a GitHub Actions check's log, or a pull request, with its conversation when asked for, from GitHub. |
| `definition`, `references`, `implementations`, `type_definition`, `callers`, `hover`, `diagnostics` | Ask the language server the app runs for a file, with the text you see, unsaved edits included. While the server indexes, the answer waits up to 20 seconds, then says that it had not finished. A long list stops at 100, or at `limit`, and says how many more there are. |
| `highlight`, `annotate`, `clear`, `list_highlights` | Mark lines or characters, with an optional Markdown note. |
| `layout`, `focus`, `scroll`, `close`, `raise` | Arrange the window and bring it forward. |
| `set_label` | Label the session's window; the label starts its title. |
| `get_layout`, `get_selection`, `get_visible` | Read what is open, what you have selected, and what is in view. |
| `ask`, `await_answer`, `cancel_question` | Ask a question with options anchored to code. |
| `tour`, `await_tour`, `cancel_tour` | Walk through ordered steps, each a place with a note. |
| `add_findings`, `update_finding`, `remove_findings`, `list_findings`, `tour_findings`, `review_findings` | A list of findings you triage. |
| `propose_patch`, `await_patch`, `cancel_patch` | Show changes to files, as edits or a unified diff, without applying them. |
| `draft_pull_request` | Fill the New Pull Request form from the branch checked out. You edit it and open the pull request. |
| `add_review_comments`, `get_review`, `remove_review_comment`, `submit_review` | Comments of a pull request's pending review, on new lines or removed ones. |
| `get_threads`, `reply_to_thread`, `resolve_thread` | Read a pull request's unresolved review threads (or all), reply in the pending review, and resolve them. |
| `get_conflicts`, `resolve_conflict`, `mark_resolved`, `step_operation` | Read a repository's merge conflicts in its conflict tab, settle them there for you to review, mark files resolved, and continue, skip, or abort the operation. |
| `mark_reviewed` | Record a review snapshot of the work tree. |
| `get_status`, `stage`, `commit` | Read what is changed and staged, stage files or the changes at given lines, and commit. The commit is listed in the window's activity, where a click shows what it changed. |
| `get_messages` | Read what you sent from the window, and what the agent asked that waits for you or that it has not read the result of. |

Paths are absolute, or relative to the server's working directory. Lines are 1-based and inclusive. An argument a tool does not take is refused, naming those it does. `detente agent tools TOOL` prints a tool's arguments.
