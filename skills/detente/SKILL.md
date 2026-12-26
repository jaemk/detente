---
name: detente
description: Drive the detente code review window from the shell with `detente agent`. Show files, diffs, and pull requests beside the terminal, highlight and annotate lines, ask the user questions anchored to code, walk them through tours, list review findings for them to triage, and propose patches for them to accept. Use when the `detente` command is installed and you want to show the user code rather than paste it, or review changes with them. Also use it before giving the user a link to a pull request, issue, commit, or Actions run on GitHub, as they may want it to lead to detente instead. When the detente MCP server's tools are available, call those instead.
---

# detente

detente is a desktop app for reviewing code changes and pull requests, which agents can control.
`detente agent TOOL [ARGS]` calls one of its tools: ARGS is a JSON object, and the result prints as
one line of JSON. Exit status 1 means the tool failed (the error is on standard error); 2 means a
bad call (an unknown tool, or arguments that are not a JSON object).

## Shortcuts

When the skill is run with an argument (`/detente inbox`), do what it names, with the session
of the task in progress (else start one), then report briefly:

- `inbox` (also `answers`, `answer`, `replies`): pick up what the user did in the window. Read
  `get_messages`: its `asked` lists the questions, tours, and patches they have not decided
  (`pending`), and those they decided and you have not read, with the call that reads each
  (`read`). Make the calls for those not pending, and `list_findings`. Act on what they answered,
  sent, ticked, or noted.
- `fix`: in `list_findings`, fix those the user ticked (`accepted` and not yet in the review) and the
  `open` ones with `sent`, taking their `comment` notes into account, and leave the rest alone: a
  `dismissed` one with `sent` is not to be fixed, only the user's note on it is for you. Mark each
  with `update_finding` once it is fixed.
- `review [BASE | #PULL]`: review what changed since the branch left BASE (default `main`), shown
  with `open_diff` and `"base": "BASE..."`, or the pull request with `open_pr`. Add what you find with
  `add_findings`, each with the same `base` (or `pull`). In a later round leave out what
  `list_findings` has already, dismissed ones too. Then run the `wait` command of the answer in the
  background, tell the user to tick the ones to act on and press "Ask the agent to fix", and leave the
  session open.
- `show PATH[:LINES]`: open it in the window.
- `end`: end the session.

```sh
detente agent --session S get_messages '{}'
detente agent --session S await_answer '{"question": 1, "timeout_seconds": 0}'
```

## Setup

- Check it is installed with `detente --version`. If it is not, tell the user and stop; it
  installs with `curl -fsSL https://raw.githubusercontent.com/jaemk/detente/main/scripts/install.sh |
  sh`, `cargo install --locked detente`, or `brew`: see
  https://jaemk.github.io/detente/guide/install.html. Do not install it without asking.
- Pass `--session NAME` on every call, with one name for the whole task (e.g.
  `--session detente-review-auth`). Calls with the same name share one window, also from another
  repository: put the repository's name in it. Without it the name is `DETENTE_SESSION`, else the
  repository's directory name, which other agents in the same repository share. When you no longer
  know the name, a call that needs the window fails and names the sessions that have one here.
- The first call starts the app when it is not running.
- If a call fails with "not allowed to connect to the app's socket", your sandbox blocks it.
  Do not retry it or work around the sandbox. Tell the user, quoting the error: they allow the
  socket in the sandbox settings, as https://jaemk.github.io/detente/guide/agents.html#in-a-sandbox
  describes.
- If GitHub refuses a call for want of a token or a permission, `detente auth status` says whose
  token is used, where the GitHub App is not installed, and which permissions it was not given.
  Tell the user, with the link it or the error gives. Do not sign in, change the token, or do the
  same with `gh` instead unless they ask.
- `detente agent tools` lists the tools, and `detente agent tools TOOL` prints a tool's
  description and the JSON schema of its arguments. Read it before using a tool not shown here.

Paths are absolute or relative to the working directory, and `PATH:LINE` and `PATH:START-END`
also give lines. Lines are 1-based and inclusive: `start_line` and `end_line`. A result with `repo`
has paths relative to that directory: pass both back.

A list (findings, steps, options, comments) is taken whole or not at all: an error names each item
that is wrong by its number, counted from 1, and its title. In results, `step` of a tour and `chosen`
of a question are counted from 0.

For arguments with long or multi-line strings (a patch, a Markdown note), build the JSON with
`jq` and pass `-` to read it from standard input:

```sh
jq -n --rawfile patch fix.patch '{patch: $patch, title: "Handle the empty list"}' \
  | detente agent --session S propose_patch -
```

## Links to GitHub

The user chooses where the links you give them lead, in detente's settings. Before you give the
user links to pages on GitHub, pass them to `detente link` and give what it prints instead:

```sh
detente link https://github.com/OWNER/NAME/pull/12 https://github.com/OWNER/NAME/issues/3
```

Each is printed as it was, as its page in detente's web app, or as a `detente://` link, which opens
the page in the app. When it prints `detente://` for the one pull request or file you are talking
about, show it with `open_pr` or `open` too, and an issue, commit, or Actions run with `open_link`.
Text you write on GitHub itself (pull requests, comments, commit messages) and files keep GitHub's
links. A link to a file converts when it is at `main`, `master`, `HEAD`, or a full commit hash.

## Show code

```sh
detente agent --session S open '{"path": "src/auth.rs", "start_line": 40, "end_line": 52}'
# {"outcome":"opened","window":1,"view":1,"highlight":1}
```

Keep the `view` id: later calls name it.

- `open_diff`: `{"base": "main..."}` shows what changed since the branch left `main`, `{"base":
  "main"}` the work tree against `main` as it is now, `{"rev": "HEAD"}` the last commit, `{"base":
  "reviewed"}` what changed since `mark_reviewed`. Add `path` to limit it, and `start_line` to show
  lines of that file's new version.
- `note` with the lines of `open` or `open_diff` shows Markdown below them, as `annotate` does.
- `open_pr`: `{"pull": 123}` shows a GitHub pull request and the files it changes.
- `open_link`: `{"url": "https://github.com/OWNER/NAME/actions/runs/ID"}` shows a GitHub Actions run,
  an issue, a commit, a comparison, or a file. When a release or a deployment waits for approval,
  open its run: the user approves it there. Do not approve it yourself.
- `highlight`: `{"view": 1, "start_line": 44, "end_line": 46, "style": "warning"}`. Styles:
  focus, info, warning, error, added, removed. In a diff add the changed file as `path`, here and
  for `annotate`: without it the lines are of the file in front, which the user may have changed.
- `annotate`: `{"view": 1, "start_line": 44, "note": "This retries forever."}` (Markdown). With a
  `path` and no `view`, it and `highlight` take the view that shows the file.
- `clear`: `{"owner": "agent"}` removes your highlights and leaves the user's.
- `layout`, `focus`, `scroll`, `close`, `raise` arrange the window.
- `get_status` reads the branch and what is changed and staged.
- `"unsaved": true` on a view or a file means the user has edits in it that the file on disk does
  not have. Do not write to that file: ask them to save it first. `"changed_on_disk": true` means the
  file was changed since they made those edits: a bar over it lets them merge the two.
- `stage`: `{"paths": ["src/auth.rs"], "start_line": 40, "end_line": 52}` stages only the changes
  at those lines. Without lines it stages whole files and directories.
- `commit`: `{"message": "handle the empty list"}` commits what is staged and lists the commit in
  the window. Commit when you would with git: when the user asked for it.

A result with `"held": true` means the user was writing in the window or using it, so it did not
move; it shows a bar the user can follow. Do not repeat the call.

## Read what the user sees

- `get_selection`: the file, lines, and text the user selected.
- `get_visible`, `get_layout`: what each pane shows.
- `list_highlights`: the lines marked in the window. Those with owner `user` the user marked to
  point at them.
- `get_messages`: notes the user sent from the window, with their selections. Read them when the
  user says they sent you something, or when `detente wait message` ends. To hear of them as they
  are sent, run it in the background whenever you end your turn, with the window id that `open`
  returned. It ends with the first message: read them, act on them, and run it again.

  ```sh
  detente wait message --window 1   # in the background
  # 1 message waiting; read them with get_messages
  detente agent --session S get_messages '{}'
  ```
- `definition`, `references`, `hover`, `implementations`, `type_definition`, `callers`
  (`path`, `line`, `column`) and `diagnostics` (`path` optional): the app's language server,
  with the user's unsaved edits. With `indexing` in a result the server was still reading the
  repository after 20 seconds: an empty list then does not mean there is none. Ask again later.
  Long lists stop at 100: `"left_out"` says how many more there are, and `limit` gives more.
- `list_issues`, `get_issue`, `get_checks` (`pull`): issues and a pull request's checks on
  GitHub.
- `list_pull_requests`: those that ask for the user's review, their own, and those opened lately.
  With `query` or `state` it searches all of the repository's.
- `get_check_log` (`pull`, `check`, `lines`): a GitHub Actions check's log around its first error
  and its end. Read it before guessing why a check failed.
- `get_pull_request` (`number` or `url`): a pull request's description, files, checks, and
  unresolved review threads, without opening it. `"include": ["conversation"]` adds the comments,
  reviews, and commits.
- `draft_pull_request` (`title`, `body`, `base`, `draft`): fill the New Pull Request form from
  the branch checked out. The user edits it and presses Open, or Push and open; nothing is pushed or opened before
  that, and `get_pull_request` reads it after. It fails when the user has typed in the form.

## Ask, tour, and propose

### Never wait for the user in the foreground

`ask`, `tour`, `tour_findings`, and `propose_patch` return at once, before the user has decided,
with `"status":"pending"` and `wait`, a shell command that exits when the user is done:

```sh
detente agent --session S ask '{"question": "Which fix?", "options": [
  {"label": "Retry with backoff", "path": "src/auth.rs", "start_line": 44},
  {"label": "Fail fast"}]}'
# {"outcome":"answer","question":1,"status":"pending","wait":"detente wait question 1 --window 1","next":"..."}
```

The user may take minutes to decide, and while you wait in the foreground you are stalled and
they cannot talk to you. So:

1. Run the `wait` command as a background command (in Claude Code, Bash with
   `run_in_background: true`), then end your turn or go on with other work.
2. Do not run `wait` in the foreground, and do not poll it, `sleep`, or loop on it.
3. Do not pass `timeout_seconds`, and do not call `await_answer`, `await_tour`, or
   `await_patch`: each blocks you the same way. Use them only when the user asks you to wait, or
   with `"timeout_seconds": 0`, which reads the result there is and returns at once.
4. When you are told the background command exited, read the JSON it printed (the same
   result, no longer pending) and act on it. `cancelled` with a `reason` means the user closed the
   window or quit the app: ask again only if you still need the answer. `dismissed` means they do not
   want to answer: do not ask again. A command that ended without JSON, as when it was stopped, did
   not end the question: run it again. What was decided meanwhile is under `asked` in `get_messages`.
5. If the user answers in the chat instead, cancel what you asked with `cancel_question`,
   `cancel_tour`, or `cancel_patch` and the id, so it leaves the window. What they had begun to
   write in a question's box comes back as `text` with the `cancelled` answer.

The first pending result repeats this in its `next` field.

### The tools

- `ask`: `options` each take a `label`, and optionally a place (`path`, lines, `diff`, `base`,
  `pull`) or a `patch` that choosing the option shows. Such a patch is not applied when the user
  answers with that option: make the change yourself then, or give it to `propose_patch`.
  `multiple` allows several choices, `free_text` a written answer.
- `tour`: `{"steps": [{"note": "Where the token is read.", "path": "src/auth.rs", "start_line":
  10}]}` walks the user through places. With `"diff": true` a step shows the file's changes not
  committed yet, and with `"base"` (a commit or branch) those since that. The result has the user's
  reaction to each step, with `seen` on those they were shown. The user can end a tour early: its
  status is `ended` then, not `done`, and `step` is the one shown when it ended. When they ask about
  a step in the chat, answer and leave the tour open.
- `propose_patch`: `{"title": "Handle the empty list", "edits": [{"path": "src/list.rs", "old":
  "items[0]", "new": "items.first()"}]}` shows changes to files, those of one file made in turn.
  The file must have `old` exactly once: give more of what is around it otherwise. To make,
  delete, or rename a file, pass a unified diff against the work tree in `patch` instead, as
  `git diff` prints it. The user accepts (detente applies it), edits, or rejects it. Do not apply
  it yourself as well. `files` in the result means they applied only those, and `note` says why
  they rejected it. `unsaved` in the pending result names files of the patch with edits the user has
  not saved: tell them to save those first. `"status": "failed"` means they accepted it and it could
  not be applied, as `error` says. When it says that a file has unsaved edits, the patch still fits:
  they save the file and accept again, so wait again. Otherwise withdraw it with `cancel_patch` and
  propose one that fits the files as they are now. They can take an accepted one back; a
  `get_messages` note then says its changes are gone.

## Findings and pull request reviews

- `add_findings`: `{"findings": [{"severity": "high", "title": "...", "body": "...", "path":
  "src/auth.rs", "start_line": 44, "base": "main..."}]}`. Severities: high, medium (when left out),
  low. With `base` as given to `open_diff` a finding shows in that diff, without it in the file. Its
  lines follow the edits to the file. It answers with their ids, and with `wait`, a command to run in
  the background that ends when the user presses "Ask the agent to fix" or writes to you.
- `list_findings` reads the user's triage: `accepted` is a finding the user ticked to act on,
  `dismissed` one they marked not an issue, and `comment` their note to you about it. `sent` marks
  those that went to you with "Ask the agent to fix": to fix, or for a `dismissed` one, to know their
  note. `fixed` is what you marked so. `tour_findings` walks the user through the other open ones.
- `update_finding`: `{"finding": 1, "severity": "low"}` changes a finding; the user's triage stays.
  `{"finding": 1, "status": "fixed", "note": "Checked before the call."}` marks one you fixed: the
  user sees it struck through, with the note. Do this rather than remove it.
- `remove_findings`: `{"ids": [1, 2]}` takes findings you withdraw off the list.
- The panel's "Ask the agent to fix N" sends a `get_messages` note starting "Fix these
  findings", naming the ticked ones and the user's notes. Fix those, not the others. Under "These
  are not issues" it has the user's notes on ones they dismissed.
- Reviewing a pull request, open it (`open_pr`) and give every finding, tour step, and option
  with a place its number, e.g. `"pull": 12`. Without it, lines are the work tree's, which may
  have another branch checked out.
- With a pull request open, `review_findings` adds the accepted findings to its
  pending GitHub review, but for those without `pull` on a file that is not as at its head,
  which `refused` names, and `add_review_comments` adds comments of your own; one without
  `start_line` is on the whole file, and one with `"side": "left"` on lines of the old version, such
  as removed ones. `get_review` reads the pending review back. `remove_review_comment`:
  `{"comment": "PRRC_..."}` takes one out by its id. The user's own comments are there too: leave
  those.
- `get_threads` reads the pull request's unresolved review threads with their comments
  (`"all": true` for the resolved ones too).
- `reply_to_thread`: `{"thread": "PRRT_...", "body": "..."}` adds a reply to the pending review.
- `resolve_thread` resolves a thread on GitHub at once (`"resolved": false` unresolves it). Do it
  only when the user asks, or agreed the change fixed it.
- `submit_review` publishes the review. Call it only when the user asks you to.

## Merge conflicts

When a merge, rebase, cherry-pick, or revert stops on conflicts, show them to the user in
detente's conflict tab rather than editing the markers yourself. To ask about a conflict, give an
`ask` option the file's `path` and the conflict's `line` as `start_line`: it opens the conflict.

- `get_conflicts` opens the repository's conflict tab in your window, unless the user has it open,
  and reads each file's conflicts: ours, base, theirs, what settled each, and who (`by`). Texts are of
  the open ones: `"settled": true` gives those of the others too. A file
  both sides added has one for each place they differ.
- `resolve_conflict`: `{"path": "src/lib.rs", "conflict": 0, "take": "theirs"}` settles one in
  the window for the user to review; `"text"` gives the result instead. Say why with `"note"`, which
  is shown under the result; `annotate` is for files. When the user settles it otherwise later, a
  `get_messages` note says what it is now: read them after `step_operation` too. A file under `other`
  (not a text merge: deleted on one side, binary, a link) has one conflict, 0: `ours` or
  `theirs` keeps that side's version, or its deletion, and stages it at once. One the user settled
  is refused: ask them, then pass `"replace": true`.
- `mark_resolved` writes and stages a file once the user has reviewed it, or asked you to.
- `step_operation`: `{"step": "continue"}` writes, stages, and commits every settled file, those
  not marked resolved too: call it once the user has looked at them, e.g. after an `ask`. It
  answers once the step ends (after a minute with `running` true: call `get_conflicts` until it is
  false). `skip` and `abort` lose the resolutions: only when the user asks.

## Finish

When the task is done, end the session; the window stays, marked disconnected. Do not end it while
the user has findings to go through or a question to answer: what they send then may reach nobody.

```sh
detente agent --session S end
```
