# Agent API

An MCP server through which a local agent (e.g. Claude Code) drives a detente window beside its
terminal: showing code, diffs, and pull requests, asking questions anchored to code, and walking
the user through findings. Every tool is a command of ARCH-6, so the window, the CLI, and agents
share one behavior.

## AGENT-1 Server and sessions

`detente mcp` (CLI-6) is a stdio MCP server. It connects to the running app over its socket,
starting the app when none runs, and each server process is one agent session with its own
window (WORKSP-1). The window is created on the session's first command and titled with the
session's label (the repository of the server's working directory, unless the agent sets one).
If the user closes it, the next command opens a new one; when the session ends the window stays
and is marked disconnected. A server that starts anew in the same directory takes that window back
when it first needs one, if it is the only one left: the bar over the window says so. With several
left there is no telling which is whose, and it makes its own. So does one that already ran when the
window was left, as another session beside it, and one whose window the user closed.

Setup for Claude Code: `claude mcp add detente -- detente mcp`.

Built (`detente_core::mcp`; tests there and in `crates/detente/tests/mcp.rs`): the stdio server
(`initialize`, `ping`, `tools/list`, `tools/call`), connecting on the first tool call and
reconnecting when the connection drops (a request the dropped connection could not send is
sent again on the new one; one it sent is an error, since the app may have run it); the session window, made by the first `open`,
`open_diff`, `open_pr`, `open_link`, `ask`, `tour`, or `add_findings` and replaced when the user closed it;
the tools `open`, `open_diff` (WORKSP-8), `open_pr` and `list_pull_requests` (REVIEW-1),
`list_issues`, `get_issue`, `get_checks`, `get_check_log`, and `get_pull_request` (GitHub reads
that open nothing), `draft_pull_request` (AGENT-8), `definition`,
`references`, `implementations`, `type_definition`, `callers`, `hover`, and `diagnostics` (commands `symbol` and `diagnostics`, answered off the
UI thread by `detente_gui::lsp::answer` from the language server the app runs for the file,
started when it is not running, with a code view's text when one shows the file; a file no view
shows is closed in its server after. While the server reports work, but for `cargo check` when the
question is of a symbol, the answer waits for it, up to 20 seconds; then `indexing` names what it
had not finished, and a definition or reference it does not know is searched for by name, marked
`by_name`; `crates/detente-gui/tests/lsp.rs`), `highlight`, `annotate`, `clear`, `list_highlights`, `layout`,
`raise` (WORKSP-7), `close`, `focus`, and `scroll` (AGENT-2), and `get_layout`, `get_selection`, and
`get_visible` (AGENT-3; what is long is cut in the server, with `left_out` saying by how much:
places and diagnostics (errors first) after `limit`, 100 by default, and in `get_pull_request` the
changed files after 100, the resolved threads, and the conversation, but for those `include` names;
before the session has a window, `get_selection` reads the window the
user focused last), and `ask`, `await_answer`, and
`cancel_question` (AGENT-4), `tour`, `await_tour`, and `cancel_tour` (AGENT-5), and
`add_findings`, `update_finding`, and `list_findings` (AGENT-6), and `propose_patch`,
`await_patch`, and `cancel_patch` (AGENT-7). Tool
results carry the command's outcome as JSON text and structured content; refusals are tool
errors. An argument the tool's schema does not have, also in an item of a list, is refused with
those it takes, and null counts as leaving one out (`await_patch` and `cancel_patch` take `patch` for
`proposal`, as `detente wait patch` names it, and `annotate` `text` for `note`). A view that is not
there is refused with those there are. Each request carries the session's name (the repository's directory name, else the
working directory's); the app gives the window a request ran in to the session's connection (not the window the user focused, when the request reached it as that, e.g. `get_selection` before the session has a window),
puts `LABEL - ` before its title, and when that connection closes, `LABEL (disconnected) - `
with a bar saying so, until the session's next command
(`crates/detente-gui/tests/workspace.rs`). The label is the session's name until `set_label` sets
another, which leaves the name as it is. The command `describe_session` gives a window its label and
the server's directory. Requests of one named session that come while its window is being opened wait
for that window (`instance::take_turn`). `left_window(DIR, RUNNING)` reads the one window that a session of the
name left in that directory before the asking server started, `RUNNING` ms ago.

## AGENT-2 Showing

- `open`: a file at a revision (default the work tree), scrolled to a line range, in a pane
  (default the focused one) as a new or existing tab. An image opens too, drawn (WORKSP-3);
  another file that is not UTF-8 text is refused.
- `open_diff`: files between two revisions, or a revision and the work tree, at lines of the new
  version of one of them when given. `open` and it put a `note` on the lines, as `annotate` does.
  A `base` ending in `...` is the last commit it and `rev` (`HEAD` when left out) have in common:
  `main...` shows what a branch changed (`instance::diff_base`,
  `crates/detente-gui/tests/diff.rs`). So it is for a place with `base`.
- `open_pr`: a pull request by number or URL, on its overview, a file, or a thread (REVIEW-*).
- `layout`: the whole split tree and which views each pane holds (WORKSP-2).
- `highlight`, `annotate`, `clear`, `list_highlights` (WORKSP-4). The first two take the view that shows
  `path` when no `view` is given (`find_view`: one in front before one behind it, the focused pane's
  first).
- `focus`, `scroll`, `close`: a view, pane, or range.
- `raise`: bring the session's window to the foreground, unless the user turned that off
  (WORKSP-7).

Paths are absolute or relative to the server's working directory, or to a `repo` directory given
per call; lines are `start_line` and `end_line` (1-based, inclusive) or a `PATH:START-END`
suffix. Tools return the ids of the views and marks they made. Those
of highlights, questions, tours, findings, and patches are counted for the whole app, so an old one names
nothing in a window made since (`crates/detente-gui/src/ids.rs`,
`crates/detente-gui/tests/findings.rs`). The
items of a list (findings, tour steps, options, review comments) are all checked before any is refused,
and the error names each that is, by its number from 1 and its title, and says that nothing was added
(`command::check_each`). Indexes in results (a tour's `step`, a question's `chosen`) are from 0.

## AGENT-3 Reading

- `get_layout`: panes, tabs, views (repository, revision, path, and what a view `shows` that is
  neither a file nor a diff: `conflicts`, `issue`, `settings`, `graph`, `tests`, or `run`), and which is focused, and the
  side panel: the section in front, whether it is folded to a strip, and the pull request list's
  row at the keys.
- `get_selection`: the focused view's selection, or a given view's, with its text.
- `get_visible`: each pane's visible line range.

These, `open`, and the files of `get_status` say `unsaved` of a view or file whose edits are not saved,
which the file on disk is then without, and `changed_on_disk` when the file on disk is not the text the
view read (`command::Unsaved`). Both are left out when false. The file is read when an agent asks.
`get_status` lists a file with unsaved edits that git finds unchanged as `unchanged`.

Built: `focus` shows a view in its pane (or a pane's shown view) and focuses it; `scroll` moves
a view's cursor to a line without a highlight, in a diff of the shown file's new version, and
with a `path` shows that changed file of a diff;
the answers of `layout`, `focus`, `scroll`, and `close` name the repository of the views once, and at a
view only where it is another;
`get_visible` gives each pane's shown view and the lines in view, in a diff of the shown file's
new version (its old version when only removed lines are)
(`crates/detente-gui/tests/workspace.rs`, `crates/detente-gui/tests/diff.rs`).

## AGENT-4 Questions

`ask` shows a question with options, single or multiple choice, plus an optional free-text
answer. Each option may carry an anchor: a location and range, a diff, or a proposed patch
(AGENT-7); highlighting an option shows its anchor. The call returns the chosen options and any
text.

A tool call that waits for the user blocks the agent's turn, so the user cannot talk to the agent
in the chat meanwhile. So `ask` returns at once: `pending` with the question's id and `wait`, the
shell command `detente wait question ID --window W` (CLI-8), which exits with the answer. The
agent runs it as a background shell command and is told when it exits, and the chat stays free;
when the user answers there instead, the agent cancels the question. `timeout_seconds` makes the
call itself wait that long first, and `await_answer(id)` waits in a call (default 50 seconds,
under common client tool timeouts). `tour`, `tour_findings` (AGENT-5, AGENT-6), and
`propose_patch` (AGENT-7) return the same way, with `detente wait tour` and `detente wait patch`.
The question stays open in the window until answered or cancelled (by the user or
`cancel_question`). With several open, the panel shows one, the oldest at first, with buttons
stepping to the previous and next ("2 of 3"), and keeps showing it while it is open
(`crates/detente-gui/tests/questions.rs`).

Every place an agent learns this says it plainly, since an agent that waits in the foreground
stalls the chat: the first pending result in a session's window (the command `advise` keeps count, until
the session ends) also carries `next`, an instruction to run `wait` in the
background (Claude Code's `run_in_background` as the example) and not to run it in the
foreground, poll, sleep, or call the matching `await_` tool, and to cancel with the matching
`cancel_` tool when the user answers in the chat. The server's instructions say the same, the
`await_` tools' descriptions open with how they block and say to use them only when the user
asks to wait, or with a timeout of 0 to read a result, and the `detente` skill (AGENT-10) has a section of these rules
(`crates/detente-core/src/mcp.rs`, `crates/detente/tests/agent.rs`).

Built: the commands `ask`, `get_answer`, and `cancel_question`, and the MCP tools `ask`,
`await_answer`, and `cancel_question`, which wait by checking `get_answer` every 200 ms. The
window shows the oldest open question in a side panel: its text (Markdown), its options, each
after a radio, or a checkbox for a multiple choice question (clicking anywhere on one chooses it and
shows its anchor, a location as for `open`), a text box for a question with `free_text`, and
Answer and Dismiss buttons (also the DismissQuestion action). Answers are `answered` (option indexes and labels in option order,
and the text), `dismissed` by the user, `cancelled` by the agent, or `pending`
(`crates/detente-gui/tests/questions.rs`, `crates/detente-core/src/mcp.rs`). An option's anchor
is a place as for a tour step (AGENT-5): with `diff`, choosing it shows the file's changes at
its line. Its lines follow the edits to a file of the work tree, as a finding's do (AGENT-6). Alt-1 to alt-9 (with cmd on macOS) choose the open question's options and secondary-enter
answers it (also from its text box). The text box of a question asked with none open takes the focus,
unless the user is typing in another box or an editor (WORKSP-7). One the agent cancels while the
user is at its text box, or wrote there, stays in the panel with "The agent withdrew this question",
its text, and a Close button in place of its options, so that the next letters do not go to a file. The text
written until then is in the answer (`text` of `cancelled`). It goes with Close, DismissQuestion,
or, with nothing written, once the focus leaves its box, and a new question takes its place unless the
user is at it (`Asked::kept`). Once a question closes, the focus
moves to the next one's text box, else the focused pane's view, else the window, but stays in a box of
something else, as a comment's (`Workspace::focus_after_question`). An option may instead carry a `patch`, a unified
diff checked against the work tree as for `propose_patch` (AGENT-7): choosing it shows the patch
as a diff in a tab named `option: LABEL` without applying it, again in the same tab when that is
still open, and those tabs close with the question.

## AGENT-5 Tours

`tour` walks the user through ordered steps, each a location or diff with highlights and a
Markdown note. The user moves with next and back and may react to each step: agree, dismiss, or
comment. Waiting works as in AGENT-4; the result lists each step's reaction. Tours present PR
reviews (another author's or the user's own) and explanations of code paths.

Built: the commands `tour`, `get_tour`, and `cancel_tour`, and the MCP tools `tour`,
`await_tour`, and `cancel_tour`, which wait as in AGENT-4. A step is a file at a revision and
line range (as for `open`), or with `diff` set, a file in a diff (as for `open_diff`, shown at
the line in the new version, with the step's lines highlighted), which one with a `base` is; steps
are checked before the tour starts, and one whose file does not have its lines is refused. The window shows the
oldest open tour below any question: the step number, its place, its note, Agree and Dismiss
toggles, a comment box, and Back and Next (Done on the last step); f9 and shift-f9 also move,
and f9 on the last step is Done. While the tour is the section in front, secondary-alt-a and
secondary-alt-d are its Agree and Dismiss, rather than those of a finding the list has selected.
A line under the heading has a part for each step, colored by what the user made of it, that shows
the step when clicked (`Workspace::step_line`). The step number opens a list of the steps, each with its finding's title, the first line of its
note, or its place, and what the user made of it, and clicking one shows it. End tour, on every step, finishes the tour with
what was judged so far.
When that tour ends, the next open one's step is shown. One the agent cancels while the user is at
its comment box stays, as a question does (AGENT-4), until they press Close or leave the empty box.
The result is the status (`pending`, `done`, `ended` when the user ended it without having seen its
last step, or `cancelled`), the current step, and each step's
verdict and comment, with `seen` when it was shown and, in a tour of findings, the id of its `finding`
(`crates/detente-gui/tests/tours.rs`, `crates/detente-core/src/mcp.rs`).
A file step may list `highlights` (lines, a style defaulting to `info`, and a Markdown note
making it an annotation, WORKSP-4) placed while the step is shown and cleared when it is left or
the tour ends. A diff step's `highlights` are lines of the file's new version: their rows are
filled in the diff and their notes drawn under them (WORKSP-8), and the notes are listed with
the step in the panel. The lines of a step and of its highlights follow the edits to a file of the
work tree, as a finding's do (AGENT-6). A step with `pull`
(the number of a pull request the window shows, as `open_pr` opened it) shows its file in that
pull request's view at the line in the new version, with highlights as for a diff step; it takes
no `rev` or `base`, and is refused when the window does not show the pull request or the pull
request does not change the file. Question anchors (AGENT-4) and findings (AGENT-6) take `pull`
the same way (`crates/detente-gui/tests/pulls.rs`).

## AGENT-6 Findings

A findings view lists items with a severity, a location, a title, and a Markdown body:
`add_findings`, `update_finding`, and `list_findings` (with the user's triage status: open,
accepted, dismissed, and comments, or that the agent fixed it). A tour can step through the findings. For a pull request,
accepted findings become comments in the pending GitHub review (REVIEW-6), which the user
submits.

Built: the commands `add_findings`, `update_finding`, and `list_findings`, and the MCP tools of
the same names (`add_findings` answers with the ids alone, and with `wait`, the `detente wait message`
command that ends once the user asks for fixes). A finding's place is as for a tour step (AGENT-5) and is checked when added.
The lines of one in the work tree follow the edits made to its file (`findings::lines`, which looks
at those files every second and when the agent asks), and `update_finding` can move them;
severities are `high`, `medium` (the default), and `low`. The window lists findings by severity
in the side column, each with a checkbox that chooses it to act on (accepts it; unticked, it
is open again), and All and None above the list, which choose every finding but the dismissed
and those in a review, or none (`Workspace::choose_all`); a click on the count of a severity does so for those of it. Selecting one shows its code, its body
(Markdown), a "Not an issue" toggle (dismissed), and a box for a note to the agent (its
comment) (`crates/detente-gui/tests/findings.rs`, `crates/detente-core/src/mcp.rs`). F10 and
shift-F10 select the next and previous finding in the list's order, and secondary-alt-a and
secondary-alt-d accept and dismiss the selected one (again, reopen it), or judge the step of a tour in
front (AGENT-5); F10 brings the list back to the front. "Ask the agent to fix N"
queues a message (AGENT-9) naming the chosen findings, most severe first, each with its id,
place, title, and note (`Workspace::ask_to_fix`), and then the dismissed ones with a note the agent was
not sent yet. Those named are marked sent, the chosen ones unticked
(`sent` in `list_findings`), which All leaves alone, until the user triages one or edits its
note. `update_finding` with `"status": "fixed"` and an optional `note` marks one as fixed
(`Workspace::mark_fixed`): its row stays, struck through, with the note under its text, the list says
how many there are ("2 fixed"), and ticking it again has it fixed anew. The other statuses are the
user's to give. A selected finding has Remove, and the list has Remove all dismissed, which takes the
fixed ones too, each confirmed first; `remove_findings` (the command and the MCP tool, which answers with the ids left) does the same, all of the ids or none,
and a tour of a removed finding goes on. `tour_findings` (the command and the MCP tool, and the panel's "Tour the
open findings" button) starts a tour with a step per open finding not sent to the agent, most severe first: agreeing
with a step accepts its finding, dismissing it dismisses the finding, and the comment written
on the step becomes the finding's comment (`crates/detente-gui/src/tours.rs`). With a pull
request shown (the focused pane's, else the first), the panel's "Add N chosen to the review"
adds the accepted findings in files it changes to its pending review, starting one
when there is none: each a comment on the finding's lines in the new version, or on the whole
file without them, of the title, the body, and the user's comment. Those GitHub takes are listed as `in_review` and are not added again;
the rest stay accepted with the refusal shown (`crates/detente-gui/tests/pulls.rs`). A finding on
lines of the work tree (with neither `pull` nor `rev`) is left out, by name, where the file is
not as at the pull request's head. They go to the pull request shown when they are sent, also when
another comes in front while those files are read. The command and MCP tool `review_findings` do the same and
return the ids of the findings being sent and, in `refused`, why others are not.

## AGENT-7 Proposed patches

`propose_patch` shows a unified diff as a diff view without applying it. In place of a diff the
agent can give `edits`, each a `path`, an `old` text, and the `new` one, made one after the other;
an old text that the file does not have exactly once is refused with how often it has it, and
line ends take the form the file's have
(`Repo::edited` in `crates/detente-core/src/replace.rs`). The user accepts,
rejects, or edits it; an accepted patch is applied with `git apply`, or only the files of it the
user chose. Waiting works as in
AGENT-4; the result is the outcome and the patch as applied.

Built: the commands `propose_patch`, `get_proposal`, and `cancel_proposal`, and the MCP tools
`propose_patch`, `await_patch`, and `cancel_patch`, which wait as in AGENT-4. The patch is
checked with `git apply --check` and diffed from the work tree before it to after it (trees
written through a temporary index, so nothing changes) in a tab named after the patch's title.
The side panel shows one pending patch, the one whose diff was in front last, with buttons
stepping to the others and their diffs when several are pending: its title, how many files it
changes, and Accept, Reject, and Show; Accept applies it, and if that fails it stays pending with
the error, which `get_proposal` tells the agent once as `failed`, ending a wait for the decision
(as does an Accept refused for unsaved edits, below);
after that the status is `pending` again, as the user can accept it once more. The panel says that the
agent was told only once it was (`Proposing::said`). While no pane shows its diff, Accept is disabled and Show is the button to press. Once
it is decided, the next one's diff takes its place, and one proposed while the user writes about
another opens behind it. A patch of several files
lists them with checkboxes, all ticked, and All and None over them; Accept applies the ticked ones
(`git apply --include`), is disabled with none, and the result names them in `files` when not
all. Reject opens a box for a note; Enter, or Reject again, rejects with what it holds, which
may be nothing, and the result carries it as `note`. A patch the agent cancels while the user is at
that box, or at the one with their edit, or wrote there, leaves the text in the panel until they press
Close, as a question does (AGENT-4; `Workspace::patch_withdrawn`). Checking,
reading, and applying run off the UI thread (ARCH-5): the buttons wait meanwhile, and a command
that would decide a patch being applied is refused. Accept is refused while a file it would change,
or rename, has unsaved edits in any window, by name, as is Undo below. The MCP tool names those files
in `unsaved` of its pending result, so that the agent can say so first. The
result is the status (`pending`, `accepted`, `rejected`, or `cancelled`) and any error; the diff
view closes once the patch is decided (`crates/detente-core/src/patch.rs`,
`crates/detente-gui/tests/workspace.rs`, `crates/detente-core/src/mcp.rs`). Edit opens the
patch in a text box in the panel; Save checks it as when proposed (keeping the box open with the
error when it fails), shows it in the diff view, and from then on the result carries it as
`edited`, which Accept applies. A question's options can show patches too (AGENT-4). A hunk whose
header says another number of lines than it has is counted anew, and a final newline left out is
added.

The patch accepted last stays in the panel, with Undo and a button dismissing it, until the next
is accepted. Undo applies it, the same files of it, in reverse (`git apply --reverse`), changing nothing when that does
not apply, and then queues a message for the agent (AGENT-9) saying it was taken back; the
proposal's status stays `accepted`. The files of a patch of several are listed under it, each
with an Undo of its own.

## AGENT-8 Repository and GitHub actions

The agent can also run the window's other commands: review snapshots (WORKSP-9), conflict
resolution (CONFLI-*), continuing or aborting operations (GITOPS-6), and pull request comments
and reviews (REVIEW-*). Each appears in the activity list (WORKSP-10).

Built: the MCP tools `list_pull_requests` and `list_issues` take `query`, `state`, `limit`, and
`after`, and then search the repository on GitHub, returning the matches, their total, and where
the next page starts. `list_pull_requests` with none of them lists the open ones as the app does
(`crates/detente-core/src/mcp.rs`).

Built: the command `draft_pull` and the MCP tool `draft_pull_request` fill the New Pull Request
form (REVIEW-9) for the work tree at `repo` with a title, description, base, and draft mark, show
it, and raise the window as `ask` does, making one when the session has none. A description left
out is what the form suggests, a base left out the form's usual one. Nothing is pushed or
opened: only the user's Open does that, and `get_pull_request` finds the pull request afterward.
It is refused while the form holds text the user typed or is being sent, when the branch checked
out cannot be read, and when the base is not a fetched branch of the remote. A later draft
replaces an earlier one the user has not typed in (`crates/detente-gui/tests/new_pull.rs`,
`crates/detente-core/src/mcp.rs`).

The command `add_review_comments` and the MCP tool of the same name add comments to the
pending review of a pull request the window shows (by number, else the one in front), each on
lines of a file it changes (of the new version, or with `side` `left` of the old one), or on the
whole file without them, starting a review when there is none. Nothing is
published until the review is submitted, by the user (REVIEW-6) or with `submit_review`. The result counts the comments being
sent and those the review already had; the view reports those GitHub refuses. It is refused
when the pull request is not shown, a path is not one of its files, or a body is empty
(`crates/detente-gui/tests/pulls.rs`, `crates/detente-core/src/mcp.rs`). It and
`review_findings` (AGENT-6) add an entry to the activity list, `review #N: K comments`, which
goes to the pull request's view. `get_review` (command and MCP tool) reads the pending review
back: whether something is still being sent, its comments, replies too, each with its id and
side, and the error when GitHub refused the last change. `remove_review_comment` (command and
MCP tool) takes one of them out by its id, and adds `remove from review #N PATH:LINE` to the
activity list. `mark_reviewed` (command and MCP tool) records a
review snapshot of a repository's work tree, and `open_diff` with base `reviewed` shows what
changed since (WORKSP-9). `submit_review` (command and MCP tool) submits the pending review as
a comment, approval, or request for changes, starting one when there is none, with `body`
as its summary in place of the window's summary box, whose text stays; it adds `submit review #N: EVENT` to the activity list, and
`get_review` reads whether GitHub took it. It is refused while the review is still being sent
(`crates/detente-gui/tests/pulls.rs`, `crates/detente-core/src/mcp.rs`). `get_threads` (command
and MCP tool, which leaves out the resolved ones unless given `all`) reads a shown pull request's
review threads with their comments, whether a change
is being sent, and the error when GitHub refused the last one. `reply_to_thread` adds a reply to
a thread, by its id, in the pending review (starting one when there is none), and
`resolve_thread` resolves or unresolves a thread on GitHub at once; a thread GitHub refuses to
change goes back. Each adds `reply #N PATH:LINE` or `resolve #N PATH:LINE` to the activity list
as the agent's once GitHub has it. They are refused when the pull request is not shown or has no
such thread, and a reply while a comment or review is being sent
(`crates/detente-gui/tests/pulls.rs`, `crates/detente-core/src/mcp.rs`).

`get_conflicts` (command and MCP tool) reads a repository's conflicts from its conflict tab
(CONFLI-1), opening one in the window the command names (WORKSP-3), else a new one, when none
is open, and is refused when it has no unmerged files. The MCP tools name the session's window,
which is made for them as for `open` (AGENT-1); a tab open in another window is used there, and
that window stays whose it is. It gives the
window when the tab is in the one named, the
operation in progress, the open count, each file's conflicts (number, the result line it starts
on, ours, base, theirs, what settled it, and its result; a file both sides added has one for each
place they differ, CONFLI-3), the files that are not text, and the
status line. `resolve_conflict` settles a conflict there as the toolbar or result editor would
(a side, both in either order, the base, the magic wand, or text), or reopens it, without
writing the file; it is refused for a file that is not unmerged, a conflict that is not there,
one the wand cannot merge, and one whose result the user is editing. For a file that is not
text it keeps `ours` or `theirs` for the file's one conflict, 0, and stages it (CONFLI-7),
refusing any other take. It answers with the conflict as settled, without its texts, but for what the
wand made (`get_conflicts` gives those of open conflicts, and of settled ones with `settled`), and how many are open in its file
and in all, as `mark_resolved` does without the conflict. The view goes to what was settled, unless the user is at work in its
window (WORKSP-7), and its tab comes to the front of its pane, but not for a command that waits
(ARCH-6). `get_conflicts` says for each settled conflict whether the agent or the user settled it
(`by`), and `resolve_conflict` refuses one the user settled unless given `replace`. Its `note`, why
the conflict is settled so, is shown under the result and read with `get_conflicts`. When the user
settles otherwise what an agent did, or undoes it, the agent's messages have a note that says what it
is now, once for each state it is read in (`conflicts::take_overruled`), also when it reads them after
the operation ended or the tab closed (`conflicts::agent::keep_untold`). The note goes to the agent
that settled it, by its session, or by its window when it has none (`By`). A place of an option, a tour
step, or a finding in a work tree file with conflicts follows the lines of the result (with our side
of the open conflicts), and opens the conflict tab at the conflict its first
line is in, in the numbering of `get_conflicts`, unless another window has that tab; so does
`scroll`. It reads the index again before each of these commands (CONFLI-1). Neither is listed in a window's activity list (`crates/detente-gui/tests/conflicts.rs`,
`crates/detente-core/src/mcp.rs`). `mark_resolved` marks a file resolved there as
MarkResolved does (CONFLI-5), refused with the status when it cannot, and `step_operation`
continues, skips, or aborts the operation as the toolbar does (GITOPS-6), skip and abort without
asking first; the step runs in the background, and the conflicts outcome's `running` is set
until it ends. The MCP tool answers once it ends (an `await` of `get_conflicts`, ARCH-6), or
after a minute with `running` set (`crates/detente-gui/tests/conflicts.rs`,
`crates/detente-core/src/mcp.rs`).

The MCP tools `get_status`, `stage`, and `commit` run git in the server itself, so they need no
window, and ask the user nothing: an agent can run git anyway. `get_status` reads the branch, its
upstream (`upstream_gone` when it was deleted) and counts, the operation in progress, and each changed file with how much of it is
staged. `stage` stages files and directories, or with one path and lines the changes touching those
lines of the work tree's version (each change whole), or unstages them, and answers as `get_status`
does. `commit` commits what is staged (GITOPS-2), or amends, and then tells the session's window
with the command `committed`, which adds `commit HASH SUBJECT` to its activity list. Choosing the
entry opens a diff of the commit. A commit the user makes in the window is listed the same way
(`crates/detente-core/src/mcp.rs`, `crates/detente-core/src/staging.rs`,
`crates/detente-gui/tests/staging.rs`).

## AGENT-9 User to agent

The user can send the selection with a note to the agent's queue from the window;
`get_messages` returns and clears the queue. The server also offers the selection as the
resource `detente://selection` and notifies subscribers when it changes, for clients that
support resource subscriptions.

Built: the command `get_messages` and the MCP tool of the same name, which also lists in `asked` the
questions, tours, and patches of the session's window that the user has not decided, and those decided
whose result the agent has not read, each with the call that reads it
(`crates/detente-gui/tests/workspace.rs`). It reads the session's
window and, while no other agent session holds one and is connected, the windows no session holds
(`message_windows`). With several connected, or none, those are nobody's to read, which their panel
says over the message (`Workspace::reader`). A window of a session that ended is only its own to
read. Send selection in the side
panel's Message the agent section (shown in a session's window, or while messages wait, and
brought to the front to write one), or
secondary-alt-m, starts a message with the focused view's selection (the cursor's line when
nothing is selected); Send queues it with the note, and the panel counts those waiting until
the agent reads them (`crates/detente-gui/tests/workspace.rs`,
`crates/detente-core/src/mcp.rs`). In a diff that is not a pull request's, the comment box
(alt-c, REVIEW-6) sends its text to the queue with its rows' lines and text as the selection
(`SentToAgent`); it shows under the rows until `get_messages` reads it or the user removes it
(`crates/detente-gui/tests/diff.rs`). Messages waiting are listed in the panel with their first
line and place: Edit puts one back in the message box, and Remove, then "Confirm: remove", drops
it (`crates/detente-gui/tests/workspace.rs`). An agent hears of messages as they are sent by running
`detente wait message` (CLI-8) in the background, as the server's instructions and the skill say:
it awaits the command `count_messages`, which reads nothing. The panel says that an agent is waiting
while such a wait is under way (and for 2 seconds after one, `instance::Listening`, but not after one
that was killed), that it was told once
one ended for a message, and else that the agent is not waiting (`Workspace::reader`,
`crates/detente-gui/tests/workspace.rs`). The server lists the resource `detente://selection` and reads
it as `get_selection`'s outcome in JSON, from the same window (`crates/detente-core/src/mcp.rs`).
`resources/subscribe` watches it: while subscribed, the server reads the selection every half
second between requests and sends `notifications/resources/updated` when it differs from the
last read (a refusal reads as no selection); `resources/unsubscribe` stops that
(`crates/detente-core/src/mcp.rs`).

## AGENT-10 Without MCP

Where an agent cannot add an MCP server but can run commands, `detente agent TOOL [ARGS]`
(CLI-12) calls the same tools from the shell: each call is one process, and the session is
named, so its window carries over from call to call. A skill in the repository
(`skills/detente`) teaches agents the tools and the workflows, and the repository is a `mind`
source, so `mind meld jaemk/detente` installs the skill.

A named session's requests carry its name and say it is named. The app
gives the window a named session's request ran in to the name rather than the connection, so the
window is not marked disconnected when the connection closes. `session_window(NAME)` reads the
window the name holds (the newest open one), whether or not it ended, and `end_session(NAME)`
marks it disconnected as AGENT-1 does when an MCP session's connection closes; its next command
takes it back. `sessions_in(DIR)` reads the names that hold a window whose agent works in DIR, above, or
below it: `detente agent` adds them to a refusal for want of a window, for an agent that forgot
its session's name. A window an MCP session holds is never a named session's, whatever its label,
unless `DETENTE_SESSION` names the session of `detente mcp` too: it then starts with the window
the name holds, and ends the session when it exits.

Built: the request field `named` and the commands `session_window`, `sessions_in`, and `end_session`
(`crates/detente-gui/tests/workspace.rs`), `detente agent` (CLI-12), and the skill `skills/detente/SKILL.md` with the `mind.toml` declaring the source, which follows the `vX.Y.Z` release tags so the skill matches the released binary; a test checks that every tool and argument the skill names exists (`crates/detente/tests/agent.rs`).

## AGENT-11 Starting an agent

Built: Agent > Start Agent Here (`StartAgent`) runs `[agent] command` (`claude`) in the system's
terminal at the shown repository, with `DETENTE_SESSION` set to a session name: the repository's
directory name, numbered when another window's session has it. The window is held for that named
session (AGENT-10) at once, so what the agent shows comes there. Used again, it starts another
agent under the same name; a window an MCP session holds says so instead, and a terminal that
does not open leaves the window as it was (`crates/detente-gui/src/start_agent.rs`,
`crates/detente-gui/tests/start_agent.rs`).

The command runs in the user's shell, interactive, so with the `PATH` and aliases of their
terminals, and the shell stays when it ends. On Linux the terminal is `[agent] terminal`, else
`$TERMINAL`, else the first known one installed (`xdg-terminal-exec` first); a setting of more
than a program's name is run as it is with the command after it. On macOS the script is a
`.command` file that removes itself, opened with the application `[agent] terminal` names, else
the one the system opens such files with (`crates/detente-core/src/terminal.rs`).

## AGENT-12 Links to GitHub

Built: `[agent] links` is where the links to GitHub that agents give the user lead: `github` (as
they are), `web` (the site `[web] url` names), or `desktop` (`detente://`). `detente link URL...`
(CLI-16) prints them so, the skill has the agent run it before giving a link, and the MCP
instructions say the same for the setting as it is when the session starts. A page the site or
the app does not show keeps its link, as do a file at a branch whose name may go on in the path
and, on the site, a list that is filtered (`links::given`, `Web::link`, `Link::own`). The site shows
repositories, their files, and their lists too, not only what is reviewed.

The tool `open_link` (command `follow`) shows what a link is to in the session's window: an issue, a
run (REVIEW-14), a commit, a comparison, or a file, and a pull request as `open_pr` does.
