# Working with an agent

`detente mcp` is a stdio [MCP](https://modelcontextprotocol.io) server. Each server process is one agent session with its own window, titled with the session's label (the repository's directory name, unless the agent sets one). It starts the app when none is running, though not to watch the selection: an app you quit stays closed until the next tool call. If you close the window, the agent is told what went with it, and its next command that shows something opens a new one. When the session ends the window stays and is marked disconnected. The next one started in the same directory takes it back, unless several were left there.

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

Any MCP client can run `detente mcp` as a stdio server.

## Starting one from detente

Agent > Start Agent Here opens your terminal at the shown repository and runs `claude`. The agent uses the window you started it from. `[agent] command` in the [settings](settings.md) runs another agent, and `[agent] terminal` names the terminal when the one that opens is not the one you want.

The agent still has to know detente, through `detente mcp` as above or the skill below.

## Without MCP

An agent that can run shell commands but not add an MCP server calls the same tools with `detente agent`. Each call takes the tool's arguments as a JSON object and prints its result as JSON:

```sh
detente agent open '{"path": "src/lib.rs", "start_line": 40, "end_line": 52}'
detente agent highlight '{"view": 1, "start_line": 44, "style": "warning"}'
detente agent end
```

Calls with the same session name share a window. The name is `--session NAME`, else `DETENTE_SESSION`, else the repository's directory name, so agents working in the same repository at once should each set their own. `detente mcp` takes `DETENTE_SESSION` too, and then uses the window that session holds. `detente agent end` marks the window disconnected; the session's next call takes it back. `detente agent tools` lists the tools and `detente agent tools TOOL` prints one's arguments. A call exits 1 when the tool fails, with the error on standard error.

The `detente` skill teaches an agent these calls and when to use them. Install it with [mind](https://github.com/jaemk/mind):

```sh
mind meld jaemk/detente
```

or copy [`skills/detente`](https://github.com/jaemk/detente/tree/main/skills/detente) into the agent's skills directory (for Claude Code, `~/.claude/skills/detente`). The skill follows detente's releases.

Run the skill with an argument for a common step:

| Command | The agent |
| --- | --- |
| `/detente inbox` (or `answers`) | reads what you did in the window: messages you sent, answers to its questions, tours, and patches, and the findings you ticked or noted, then acts on them |
| `/detente fix` | fixes the findings you ticked or sent with "Ask the agent to fix", with your notes |
| `/detente review [BASE \| #PULL]` | reviews the changes against `BASE` (default `main`) or a pull request, and adds findings for you to tick |
| `/detente show PATH[:LINES]` | opens the file in the window |
| `/detente end` | ends its session |

## Links to GitHub

`[agent] links` in the [settings](settings.md) (Settings > Agents) says where the links an agent gives you lead:

| `links` | A link to a pull request |
| --- | --- |
| `"github"` | `https://github.com/OWNER/NAME/pull/N` |
| `"web"` | its page in the [web app](web.md), as for an issue, an Actions run, a commit, a comparison, and a repository's pull requests |
| `"desktop"` | `detente://pr/OWNER/NAME/N`, which opens it in the app, as for an issue, an Actions run, a commit, a comparison, a file, and a repository; the agent shows the one it is talking about |

Pages the site or the app does not show keep their GitHub links. The `detente` skill has the agent run `detente link URL...`, which prints the links to give; `detente mcp` tells it the setting when the session starts.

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

## Tools

| Tool | Does |
|------|------|
| `open`, `open_diff`, `open_pr`, `list_pull_requests` | Show a file at a revision, a diff, or a pull request. |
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
| `get_conflicts`, `resolve_conflict`, `mark_resolved`, `step_operation` | Read a repository's merge conflicts in its conflict tab, settle them there for the user to review, mark files resolved, and continue, skip, or abort the operation. |
| `mark_reviewed` | Record a review snapshot of the work tree. |
| `get_status`, `stage`, `commit` | Read what is changed and staged, stage files or the changes at given lines, and commit. The commit is listed in the window's activity, where a click shows what it changed. |
| `get_messages` | Read what you sent from the window, and what the agent asked that waits for you or that it has not read the result of. |

`list_pull_requests` lists the open pull requests that ask for your review and your own, and those
opened in detente lately. With `query` or `state` it searches them all instead, with
`limit` and `after` to page through the matches.

Paths are absolute, or relative to the server's working directory. Lines are 1-based and inclusive. An argument a tool does not take is refused, with those it does; `null` leaves one out.

## Asking and waiting

A tool call that waits for you blocks the agent's turn, so you could not talk to it meanwhile. So `ask`, `tour`, `tour_findings`, and `propose_patch` return at once with a pending id and a shell command, for example:

```sh
detente wait question ID --window W
```

It names detente by its full path, as it may not be on the agent's `PATH`: a permission rule for it has to match that.

The agent runs it in the background (in Claude Code, Bash with `run_in_background`) and is told when it exits with your answer, so the chat stays free. The pending result says so in its `next` field, as do the server's instructions, the tools' descriptions, and the `detente` skill. `await_answer`, `await_tour`, and `await_patch` wait inside a call instead (50 seconds by default) and block the agent meanwhile, so agents use them only when you ask them to wait.

## Questions

`ask` shows a question in the side panel with options, single or multiple choice, and optional free text. An option can carry an anchor (a place, a diff, or a patch), and choosing it shows the anchor. `alt-1` to `alt-9` (`cmd-alt-1` and on, on macOS), shown beside the options, choose them and `secondary-enter` answers. With several questions open, `<` and `>` in the panel step between them.

![A question in the side panel with two options, each with its place, and a text box](images/question.png)

## Tours

A tour is ordered steps, each a file and lines (or a file in a diff) with highlights and a note. You move with Next and Back (`f9` and `shift-f9`) and can agree, dismiss, or comment on each step. The result lists each step's reaction. "Step 1 of 3" opens a list of the steps, by the first line of each note, with what you made of each, and clicking one goes there, as clicking its part of the line under it does: green once agreed with, yellow dismissed, blue commented on. "End tour" finishes early.

![Step 1 of a tour: a note, Agree and Dismiss, a comment box, and Back and Next beside the diff](images/tour.png)

## Findings

A finding has a severity (`high`, `medium`, `low`), a place, a title, and a Markdown body. The side panel counts each severity and lists them by it. Tick the ones you want acted on (`secondary-alt-a` ticks the selected one), or All and None above the list; a click on a severity's count ticks those of it. Select a finding to read it, write a note for the agent about it, or mark it "Not an issue" (`secondary-alt-d`), which tells the agent to leave it. A finding of the work tree stays on its lines as its file is edited. The agent reads all of this with `list_findings` (ticked is `accepted`, not an issue is `dismissed`, the note is `comment`). "Tour the open findings" walks through the unticked ones not sent to the agent.

"Ask the agent to fix N" sends the agent a message naming the ticked findings with your notes. Those are marked "sent" and unticked until you change your mind about one or edit its note. Remove drops a finding and "Remove all dismissed" the ones that are not issues. The agent has `remove_findings`. Findings go with their window: closing it, or quitting, asks first when you ticked or noted some and sent them nowhere.

![The findings panel listing a high and a low finding](images/findings.png)

With a pull request shown, "Add N chosen to the review" adds the ticked ones on its files to its pending review as comments, with your notes. You submit it. One the agent put on lines of the work tree (without `pull`) is left out, and named, when that file is not as at the pull request's head.

## Patches

`propose_patch` shows changes in a tab without applying them. The agent gives a unified diff, or edits: a text a file has once, and what it becomes. Accept applies it with `git apply`, Reject drops it, and Edit lets you change it first. A patch of several files has a checkbox for each, with All and None: Accept applies the ticked ones. Reject asks why first; type a reason for the agent or not, then press Enter or Reject again. The patch you accepted last has Undo in the side panel, which takes its changes out of the work tree again and tells the agent; each file of several has one too. When an accepted patch can not be applied, as when the file changed meanwhile, it stays open with the error, and the agent is told. Save a file's unsaved edits first: a patch is neither applied to it nor taken back from it while it has some. With several patches pending, the panel is about the one whose diff is in front, and `<` and `>` in it step to the others and their diffs.

![A proposed patch as a diff, with Accept, Reject, Edit, and Show in the side panel](images/patch.png)

## Following the agent

The agent's moves take effect at once by default, but do not interrupt what you write: while you type in a file or in a comment box of a diff they wait behind a bar at the top, and while you type in the side panel the view changes and your box keeps the keys. With `follow_agent = false` in [Settings](settings.md), while you are using the window its opens and scrolls wait behind a bar; `alt-g` (`cmd-ctrl-g` on macOS) goes there. The conflict you are at stays the current one while you use the window, whatever the setting. `raise = false` stops the agent bringing the window forward and marks it as wanting attention instead.

Tabs an agent opened have a dot before their label. The activity panel lists what it did, and `alt-]` and `alt-[` (with `cmd` on macOS) step through the entries. The side panel shows one section at a time (a question, a patch, a tour, findings, messages, the conversation, pull requests, or the activity), with tabs over it when there are several; a new question, patch, tour, or finding comes to the front, and a dot marks a waiting one behind another. Drag its left edge to resize it; Hide (or `secondary-alt-b`) folds it to a strip, with a dot while something waits for you. It starts folded while it holds only the activity, and opens by itself when the agent asks or adds something.

## Sending context to the agent

`secondary-alt-m` starts a message with the focused view's selection (the cursor's line when nothing is selected). Send, or `secondary-enter` in the note box, queues it with your note, and the agent reads the queue with `get_messages`. An agent with nothing else to do can run `detente wait message` in the background, which ends when a message waits. Messages the agent has not read yet are listed in the side panel, where Edit puts one back in the box and Remove drops it. What you send from a window that is no agent's goes to the agent connected when there is one; with several, or none, the panel says that nobody reads it. The server also offers the selection as the resource `detente://selection`.

In a diff that is not a pull request's (the work tree's changes, a commit, a comparison), `alt-c` or Comment opens a comment box on the selected rows, as on a pull request. Send to agent queues the comment with its lines, and it shows under them until the agent reads it. Reviewing an agent's work this way is the same as reviewing a pull request.

![The side panel's message box holding a note, with the selection's place above it](images/message.png)
