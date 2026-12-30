# Code Navigation

Reading and exploring code anywhere a file is shown: the conflict panes, PR diffs, and the
plain file view. Uses the code intelligence of ARCH-4.

The code view (`detente_gui::code::CodeView`, tests: `crates/detente-gui/tests/code.rs`) shows
one file of a revision in an editor, titled with the path and revision. Full commit ids are shown as their first 7 digits
throughout the app (titles, tab labels, diff headers). A diff from a commit's first parent
(`REV^`, `REV~1`) to it is named by the commit's short hash and subject instead of `base..rev`
(`Repo::commit`, `git::is_parent_of`), with its message in a tooltip. A click on it keeps the message
above the diff, with buttons that copy the message and the full hash (`DiffView::toggle_message`). What the
message names is a link, as on GitHub: addresses, `#12` and `owner/name#12`, and commits by their whole hash
(`github::plain_links`, `links::linked`). NAVIGA-12 has the bar over a commit's diff.

## NAVIGA-1 Go to definition

Secondary-click (Cmd on macOS, Ctrl elsewhere) on an identifier, or F12, opens its definition.
With several candidates, a picker drawn over the top of the code (so the code does not move,
at most 60% of its height, the list scrolling inside it) lists them grouped by file, each file under
its path with a count and each candidate as its line number and line, those in the file shown
first, with the lines around the highlighted one beside the list, in the syntax colors
(`crates/detente-gui/src/code/choices.rs`, `crates/detente-gui/src/excerpt.rs`):
up/down move, keeping the highlighted one in view, enter goes and closes, escape or Close closes,
and clicking a row goes and leaves the picker open, with the keys, to go on to the others
(`CodeView::open_choice`; history takes the first visit to each place only). Only the rows in view
are drawn, a long line is cut around what was searched for, and the files are read off the UI
thread, in one git process per revision. From the
conflict view, the code view opens at the first candidate with the picker shown. While a
search runs the status bar says `searching for NAME...` (the diff's too, REVIEW-8), and one
that finds nothing says `no definition of NAME`. Escape while one runs cancels it
(`CodeView::cancel_search`), and a search that is not the latest started shows nothing when it
finishes (`crates/detente-gui/tests/code.rs`).

In the work tree, the language server answers first (NAVIGA-8). Otherwise, or when it gives
none, definitions come from `Repo::definitions(rev, name)` (`crates/detente-core/src/navigate.rs`):
the declarations of that name in the files of the revision `git grep` finds holding it (the
first 400 in a language ARCH-4 parses, but for bundles), so not one in a comment or a string. Locals (`let`,
`var`, `val`, `const`, `static`), and files in other languages, are found by their lines: the
name after a declaration keyword (`fn`, `struct`, `class`, `def`, `func`, ...), optionally past a
generic list or a Go receiver.

A definition the server names only outside the work tree (a library's) is not searched for:
it opens read-only, named by its full path with a `read-only` chip (`CodeView::outside`).
Highlights, find in the file, the outline, vim motions, and back and forward work there; it has
no saving, blame, history, rename, code actions, GitHub link, or diagnostics, and definitions
asked from it go to the same server. Definitions in the work tree win when there are both. One
that is no file says `NAME is defined outside the work tree`. Agents' `open` still refuses paths
outside the repository (`crates/detente-gui/tests/lsp.rs`).

A web address, or a ticket of REVIEW-17 (`links::page_at`), is followed the same way, in files, job logs, and diffs: it opens in the
app when that shows what is there (WORKSP-17), else in the browser. The right-click menu then has Open Link in
place of Go to Definition. What ends the sentence an address is in, or shuts the brackets, is not of it.

With `secondary` held, the name under the mouse is looked up after 150 ms, one lookup at a time. It says
nothing in the status bar and leaves a running search alone. A click before the answer follows it when
it comes (`crates/detente-gui/tests/code.rs`, `a_name_under_the_mouse_is_looked_up_quietly`).

## NAVIGA-2 References

Shift-F12 lists the references to the symbol under the cursor, grouped by file, with a preview.

In the code view the list is the definition picker: the language server's references in the
work tree (NAVIGA-8), declaration included, else every whole-word occurrence of the name
in the view's revision (`Repo::references`, `git grep -w -F`), sorted by path and position,
each with its line: each file's under its path with their count, beside a pane previewing the
lines around the chosen one (`crates/detente-gui/tests/code.rs`).

Go to Implementation (`ctrl-f12`), Go to Type Definition, and Show Callers list, in the same
picker, what only a language server knows: implementations, the definition of the symbol's type,
and each caller's first call. No search stands in: without a server they say `needs a language
server`, and a server that does not offer one says `the language server does not support this`
(`crates/detente-core/src/lsp/tests.rs`, `crates/detente-gui/tests/lsp.rs`). In a diff they
answer for the work tree's rows.

The places last listed, in any window, are kept once the list closes (`crates/detente-gui/src/code/results.rs`):
definitions, references, implementations, types, and callers when they are listed, and the lines of Find
Everywhere when one is gone to. F4 and shift-F4 (`NextResult`, `PreviousResult`, also in the Go menu; `] q` and
`[ q` in vim mode) go through them, around at the ends, from the one the cursor was on or was gone to, and the
status says `3 of 17 references to helper`, also of one whose file is gone, which the next step goes past. A code
view of the same revision goes there itself, closing its list; from any other view the workspace shows the place in
a code view (`crates/detente-gui/tests/code.rs`, `crates/detente-gui/tests/diff.rs`). In a diff f4 is the next
commit's.

## NAVIGA-3 History

Back and forward (secondary-[ and secondary-], or secondary-alt-left/right; mouse buttons 4/5)
move through visited locations in the code view, then across the views a workspace window
showed: past the first location a code view visited, back shows the tab shown before it, in
any pane, skipping closed ones (`crates/detente-gui/tests/workspace.rs`). A click into another pane
counts as showing its view, and one on a tab there as showing that tab alone. Showing a tab drops
the views gone back from. Back and forward go past places whose file can not be read any more, which
leave the history, and the status names the file (`CodeView::step_history`). A place in the history
keeps how far the text was scrolled, by the cursor's row, or the first one in view when the cursor is
not, so going back shows it as it was. A file chosen by its name, in the file tree or the finder, is shown
where it was last (`CodeView::open_file`). The places kept in a file follow its lines when it is edited or
read again (`CodeView::follow_lines`, `detente_core::line_shift`): those of the history, the results last
listed (NAVIGA-2), and in vim mode the marks, the changes, where insert mode was left, and the last
selection. Of a line deleted, the one in its place is gone to; a mark goes with it. Any other jump scrolls only when its line, or the last of the lines an
agent shows, is not in view: the line then lands a third down the view, or down the part the picker does not
cover (`crates/detente-gui/src/code/place.rs`, `crates/detente-gui/tests/code.rs`). A code view opened from
the conflict view (CONFLI-6) goes back, past its first location, to that window at the conflict it was
opened from, and forward there (secondary-] or secondary-alt-right, mouse button 5) shows the code view
again until another definition is opened (`crates/detente-gui/tests/conflicts.rs`).

Go to line (`GoToLine`: ctrl-g, Go > Go to Line..., or vim's `:`) asks for `LINE` or `LINE:COLUMN`
in a box below the code view, from 1; past the last line it goes to the last. Going there is a
jump that back returns from (`code::line_target`, `crates/detente-gui/tests/code.rs`).

## NAVIGA-4 Peek

Alt-F12 shows a definition inline below the current line without leaving the view.

Built: alt-F12 (`PeekDefinition`, and Go > Peek Definition) looks up the identifier at the
cursor as go to definition does (NAVIGA-1), off the UI thread, and shows the first definition
(the shown file's first) in a panel anchored below the cursor's line, or above it when the line
is in the lower half of the editor: its file and line, which of how many, and 16 lines
from 2 before it in their syntax colors, the definition's highlighted (`excerpt::draw`, as the
picker's preview). The panel takes the keys: up and down show the
other definitions, enter goes to the one shown (a step in the history) and escape, a click
outside, or Close closes it where the view was. The status names what was found, or that there
is no definition or no identifier (`crates/detente-gui/tests/code.rs`). The panel is drawn
over the lines below the cursor's: the editor cannot make room between lines.
A diff has the same panel by its caret's row, for the definitions in the row's revision
(`DiffView::peek_definition`, `crates/detente-gui/src/diff/glance.rs`,
`crates/detente-gui/tests/diff.rs`); enter goes to the one shown in a code view.

## NAVIGA-5 Find

Search everywhere (secondary-shift-f or secondary-p, over the editor's replace on macOS, which moves to cmd-alt-f; `FindEverywhere`) opens the definition picker with a box
to type in, starting with the selected text (within a line), else the last search in any view,
else the word at the cursor, and lists as it is typed: the files whose path holds every word
typed (those whose name does first, then shorter paths), then those holding each word's
characters in order but apart, near each other or at the starts of the path's parts (in the name
first, then by how far they spread; `lxr` finds `lexer.rs`, and `cdgm`
`crates/detente-gui/src/menu_bar.rs`), under a Files heading, then the lines holding what was typed,
grouped by file with the preview of NAVIGA-2: those of the file it is searched from first, then of the
others in its folder, then of the folder that is in, and so on, each by path with what a dot hides last
(`Within::near`). With lines below, the first 8 files are listed until Show all is clicked.
Matching ignores case unless the query has an uppercase letter; one character matches paths
only. It searches the view's revision, or the work tree's tracked and untracked (not ignored) files
(`Repo::grep_in`), with 500 results of each kind at most (`Repo::find`, `git grep -F`). Searching starts 150 ms after typing pauses, off the UI thread;
a search another replaced is dropped. Up and down choose, enter goes there and closes the
picker, clicking a row goes there and keeps it open, escape or Close closes it. In a diff view
the key first shows the cursor's line (of a removed one, the next line of the new version) in a code view of the
focused pane, and escape goes back to the diff, closing the tab if it was opened for the search
(`CodeView::search_from`, `Workspace::leave_search`). Elsewhere (the file
tree, the conflict view, an empty pane) it opens a code view on the shown repository's
`README.md`, else the tree's cursor file, else its first text file, and searches from there;
with no repository shown it says so. `GoToSymbol` (NAVIGA-6) is reached the same way.

Buttons after the box, and MatchCase, MatchWholeWord, and MatchExpression (alt-c, alt-w, and alt-r in
the picker, with cmd too on macOS), choose what matches (`detente_core::matching::Matching`): the
same case whatever is typed, whole words, or a regular expression, all of which paths match too. An
expression has the `regex` crate's syntax: `git grep -P` finds the lines it may match, and each is
matched again; when git has no such expressions or reads this one otherwise (`\<`, operations on
sets), the files are read instead (`Repo::lines_matching`). What is no expression is said in the
picker. The last search starts the next one as it matched; selected text matches as it is.

A box beside the first (`CodeView::within_box`) names the files to look in, all when it is empty:
folders, files, and patterns with commas between them, read as a `.gitignore` has them
(`detente_core::within::Within`): one with a `/` in it is from the root, another names a file or
folder anywhere, `*` and `?` match within a name and `**` across folders, case is ignored, and one
starting with `!` is left out. Git is given them as pathspecs, and paths are matched the same way
(`names_and_patterns_choose_the_files_git_does`). It is empty again for the next search. Find in
Folder... in a folder's menu in the file tree (`FindInFolder`) opens the search with that folder
in it.

Built: `crates/detente-gui/tests/code.rs`, `crates/detente-gui/tests/diff.rs`. Symbol search
(secondary-t) is in NAVIGA-6.

## NAVIGA-6 File tree and outline

A collapsible file tree of the current tree and an outline of the current file's symbols.

The path bar shows, after the file's path, the declarations around the cursor, outermost
first: those of the same outline from whose name's line to whose last line the cursor's is. Clicking one is a jump to it. The outline is read off the UI thread when the text is
shown and 300 ms after the last edit. A Markdown file's are its sections, by their headings
(`detente_core::markdown`, up to 1 MiB); plain text has none. In a narrow bar the
file's name and the innermost declaration stay: the directories go first, from the root on, then the
other declarations, from the outermost on, with `...` in their place (`CodeView::path_line`,
`crates/detente-gui/tests/code.rs`).

Built: the file tree is WORKSP-13. Secondary-shift-o (`Outline`, and View > Outline) opens the
picker on the shown file's declarations (`detente_core::declarations::outline`: from
the syntax tree in the languages of ARCH-4, locals left out; in others, lines starting, after
modifiers such as `pub` or `export`, with a declaration keyword of NAVIGA-1 other than `let`,
`var`, and `val`, nested by indentation), each as its keyword and name indented by its
depth, at the last one starting at or before the cursor. Typing filters them by the name's
characters in order, ignoring case; enter goes to one and closes the picker, and escape closes
it (`crates/detente-gui/tests/code.rs`).

Secondary-t (`GoToSymbol`, and Go > Go to Symbol...) opens the picker on the repository's
declarations, starting with the selected text or the word at the cursor. In the work tree it
asks the running language servers at the same time (`workspace/symbol`, `lsp::workspace_symbols`),
keeping those in the work tree. rust-analyzer is told to answer with every kind of symbol (its own default
leaves functions out when a type matches), under the user's own settings (`lsp::with_defaults`). In the
languages of a server that is starting, still indexing, or finds none, did not answer, or stopped, it takes
`Repo::symbols` beside what the others found, and says so in the title; with none running or none found,
and in other revisions, in every file. Those are the files
`git grep` finds holding the text, and the declarations of NAVIGA-6's outline whose name holds it.
Prose (Markdown, `.txt`, `.rst`, `.adoc`) declares nothing here. Exact names come first, then those starting with it, then the rest, shorter names first; at most 500.
Each is a row in that order: its kind and name, with its file and line at the right
(`crates/detente-gui/tests/code.rs`, `crates/detente-gui/tests/lsp.rs`).

Once the cursor rests on a name for 200 ms, its places in the shown file are filled, when there are
others: whole words, found off the UI thread, in files up to 2 MiB, and not for words that are
keywords in common languages (`code/occurrences.rs`, `crates/detente-gui/tests/code.rs`). A diff
fills those of the name at the caret in the shown file, both versions, at once
(`crates/detente-gui/tests/diff.rs`).

## NAVIGA-7 Hover

Hovering an identifier shows its type and docs from the language server.

Built for the files a server reads (NAVIGA-8): the editor's hover popover, filled from the server's
`textDocument/hover`, for the identifier under the mouse, or at the cursor with
secondary-k secondary-i (`ShowHover`, Go > Show Hover; `K` in vim's normal mode) (`detente_gui::lsp::Hovers`, `crates/detente-gui/tests/lsp.rs`). Other
revisions show none. The editor draws the box behind code in text as high as the font's capitals: with a
font that does not say how high those are (DejaVu Sans Mono) that is a bar through the code, so
there its backticks are left as they are (`lsp::boxes_code`).

A diff shows the same in a panel of its own, with the problems there over it
(`DiffView::hover_panel`): once the mouse rests 300 ms on an identifier or a problem, or at the
caret with secondary-k secondary-i. It stays while the mouse is on it, for its text to be
selected, and closes when the mouse leaves both, when the diff scrolls, and on escape
(`crates/detente-gui/tests/lsp.rs`).

## NAVIGA-8 Revisions

Navigation works within any revision (the work tree, HEAD, the merge base, ours, theirs, a PR's
base or head) by reading files from git objects. The current revision is shown in the view.
Language servers run against the work tree, and a pull request's head when asked; other revisions
use the symbol index.

`Repo::read(rev, path)` and `Repo::definitions(rev, name)` take any tree-ish, or `None` for the
work tree, whose files not in git yet are searched too, but for ignored ones. The code view keeps its
revision while navigating.

Showing a work tree file of a language with a server starts it for the work tree, off the UI
thread, unless it runs, is starting, or failed to start (`detente_core::lsp::Servers::start`):
one server per work tree and command, ended when the app quits. What it is sent is queued for a thread of its
own to write, and it is ended on another, killed when it does not shut down within half a second, so nothing
waits for one that hangs (`Client::stop`). One that stops is started again while a view shows a file of its
language, at most 3 times in 5 minutes (`lsp::revive`, `Servers::starts_again`). The status says so with the
last line of its standard error, and the status bar names it as stopped once it is not started again. Restart
Language Server starts it in any case. A server that tells how it is as a whole
(`experimental/serverStatus`, rust-analyzer's) is named as loading until it is done, and with the first line
of what is wrong when something is, the rest in the tooltip, and for an error the last one of its log
(`State::Troubled`). A request it answers with "content modified" is made up to twice more.
Definitions (NAVIGA-1, NAVIGA-4)
and references (NAVIGA-2) ask the running server first (in a diff of the work tree too, REVIEW-8), sending the shown text (unsaved edits
included) when it changed; an empty answer, an error, or none within 5 seconds falls back to the
search, as does a server still starting. References outside the work tree (a dependency's, the
standard library's) are left out; definitions there open as NAVIGA-1 says. What a search found says
so in the status and in the title of the list, in files and in diffs, with why no server answered (`lsp::ByName`):
`3 references to helper by name (the language server is starting)`. In another revision, which no server
reads, it says `by name` alone. Positions are converted between the editor's characters and
the server's UTF-8 or UTF-16 units (`detente_core::lsp::Client`, tests in
`crates/detente-core/src/lsp/tests.rs` and `crates/detente-gui/tests/lsp.rs`). The servers
and their commands are WORKSP-12's `[lsp]` settings.

A pull request's head can have a server too: `TogglePullServer` (Actions > Start language server)
checks it out in a hidden linked work tree under the cache directory, one no hook runs in and Git
LFS's files stay pointers in (`detente_core::hidden_trees::HiddenTree`), and the servers of its
languages are rooted there. It is never automatic, since a server may run the code it reads: a
prompt says so and asks, but for the viewer's own pull request. `detente_gui::hidden::root` says
where a server reads a revision, which definitions, references, what only a server knows, hovers,
diagnostics, problems, and workspace symbols go by, in the diff and in code views of that commit;
other revisions, a diff limited to earlier commits, and removed rows are searched. A new head is
checked out in the same tree, whose server is told what changed (`DiffView::follow_head`). Views of
the same commit share a tree. The last to close, or `TogglePullServer` again, ends its servers and
removes it. A lock file beside each tree is held while it is used: the next start of the app
removes those a run left (`crates/detente-core/src/hidden_trees.rs`,
`crates/detente-gui/tests/lsp.rs`).

## NAVIGA-10 Diagnostics

A work tree file shows the errors and warnings its language server reports.

Built: every 250 ms a code view of a work tree file whose server runs (NAVIGA-8) gives it the
shown text when it changed (opened, edited, or read again from disk), unsaved edits included,
and shows what the server last published for the file (`textDocument/publishDiagnostics`,
`detente_core::lsp::Client::diagnostics`) as the editor's squiggles, colored by severity. An
edit clears them until the server publishes again. Those of the same range are one: as severe as
the most severe, with the messages of the others below its own (`lsp::joined`; rust-analyzer
publishes a compiler's help as hints where its error is). One of an empty range underlines the
character after it, or at the end of a line the one before. The mouse on one shows its message in a box
of the editor's, which gives way to the list of code actions. The line above the status bar names the
most severe at the cursor (its severity, message, and source), scrolls when that is long, and keeps the
cursor's line in view, and the status bar counts the file's errors and warnings, which a click lists. Each error and
warning is marked beside the scrollbar, in a lane of its own
(`crates/detente-gui/src/code/problems.rs`, `crates/detente-gui/tests/lsp.rs`). Saving a work tree file tells its server
(`textDocument/didSave`), which some check the work tree on (rust-analyzer runs `cargo check`).

Secondary-shift-m (`Problems`, View > Problems) lists every diagnostic the work tree's running
servers published, in the definition picker by file and place, each as its severity and the
first line of its message, the severity in its color, titled with how many there are of each
(`3 problems: 1 error, 1 warning, 1 hint`) and what is wrong with a server; enter goes to one. From a diff view it opens a code view at the first with the list. Without a
running server, or with nothing published, the status bar says so: `no problems`, with `so far` and what a
server that is not done is busy with, or in their place what is wrong with one (`lsp::no_problems`,
`detente_core::lsp::Client::problems`, `crates/detente-gui/tests/lsp.rs`).

F8 and shift-F8 (`NextProblem`, `PreviousProblem`, also in the Go menu; `] d` and `[ d` in vim mode)
go to the next and the previous error or warning the servers published, by file and place, going
around at the ends (`CodeView::step_problem`); with neither, through the info and hints. In a diff,
where F8 goes to the next file, alt-F8 and alt-shift-F8 go through the shown file's rows
(`DiffView::step_problem`).

In a work tree diff the shown file's diagnostics are underlined on the rows of its lines (the
new version's side), and the status bar shows the cursor's row's (the most severe under the caret,
else of the row) with its severity, message, and source. The diff gives the server the file from disk
when no code view has it open, and reads what it published every 250ms
(`detente_gui::diff::DiffView::check_diagnostics`, `crates/detente-gui/tests/lsp.rs`). The changed
files, and the file tree, count each file's errors, or with none its warnings.

## NAVIGA-9 Basic editing

Typing, selection, cut/copy/paste, undo/redo, find/replace in the file, and save. No
completion; the language server's rename, code actions, and formatting are NAVIGA-11.

The code view edits work tree files (`rev` is `None`); other revisions are read-only. The
editor provides selection, clipboard, and undo/redo (secondary-z, redo cmd-shift-z or ctrl-y);
find (secondary-f) and replace (ctrl-h, cmd-alt-f on macOS) are the app's. Secondary-s writes the shown file,
and the header marks a file with unsaved edits as modified. Navigating to another file keeps
the unsaved text and restores it on return; it is only written by saving, and its tab is not
closed. That tab's label keeps its `*` and its tooltip names the file, and opening the file from
elsewhere goes to it there (`Workspace::show_text`). Saving a file that changed on disk since it was read keeps the disk contents and says
so; saving again overwrites them. SaveAll (secondary-k s, File > Save All) writes every file with
unsaved edits in the window (`Workspace::all_files`). The editor's own undo history goes with the text it shows, so the
restored text is one edit to undo; vim's is kept for each file (`vim::History`). Closing a tab or window,
or quitting, while files have unsaved
edits asks first: Save, Discard, or Cancel (`crates/detente-gui/src/guard.rs`). Save writes the
shown files and those navigated away from (`CodeView::save_all`); one changed on disk since it
was read is not written over, and the window or tab stays. A work tree file changed on
disk meanwhile (an agent's edit, a checkout) is checked for every second: without unsaved edits
it is reloaded with the cursor kept, as an edit that undo takes back (`CodeView::put_text`); with them
the edits stay, and the status says so once
(`CodeView::check_disk`). While they do, and after a refused save, a bar under the header says that
the file changed on disk (`crates/detente-gui/src/code/on_disk.rs`), with Merge (what changed on disk is
put into the edited text by a three-way merge whose base is the text the edits were made to, as one edit
still to save; when both changed the same lines nothing is done, and the bar says so in place of the
button), Compare (a diff of the text on disk and the edited one, of two trees written for it), Reload
(drops the edits, after asking), and Keep Mine (saves over the file). Undoing the edits shows the text on
disk. A file deleted on disk keeps its text: the status says so once, the
header shows "deleted", the tab's label is struck through, and saving writes it again, with its
directory (`CodeView::gone`). Its text is nowhere else, so it is kept as unsaved edits are when another
file is shown, until it is on disk again, and closing asks. Unsaved edits survive a crash (ARCH-5). `:wa` and a run of tests leave it deleted. A file that is not shown as text (WORKSP-3) cannot be edited or
saved. In a file whose lines all end in CRLF, saving ends the lines typed with Enter or pasted
with CRLF too, in the file and in the editor.

Find in File opens a bar over the text (`crates/detente-gui/src/code/find.rs`, key context `CodeFind`), in place of
the editor's own: that one leaves the cursor where it was, goes to matches in closed folds without opening them, and
has no whole words or expressions. The bar starts with the selected text, else with what it had. As one types, the first
match at the cursor or after it is selected, else the file's first, and without one the cursor goes back; FindNext and
FindPrevious (f3, shift-f3, and enter and shift-enter in the box) step from the cursor, wrapping, with the bar closed
too. A match in a closed fold opens it. In vim's normal mode the cursor goes to the match's start, with nothing
selected. Every match is filled while the bar shows, and escape closes it with the cursor on the match. MatchCase,
MatchWholeWord, and MatchExpression are those of NAVIGA-5, matched in the text at once (`Matcher::places`). Replace adds
a box: enter in it replaces the match at the cursor and goes to the next, and secondary-enter, or Replace All, replaces
them all as one edit to undo, with an expression's groups (`Matcher::replacement`). A read-only file is only found in
(tests `finding_in_a_file_*`, `enter_in_the_replace_box_replaces_and_goes_on`). Vim's `/` has its own box.

ToggleComment (secondary-/), MoveLinesUp and MoveLinesDown (alt-up, alt-down), DuplicateLinesUp and
DuplicateLinesDown (ctrl-alt-shift-up and ctrl-alt-shift-down, alt-shift-up and alt-shift-down on macOS), and
DeleteLines (secondary-shift-k) work on the lines that each cursor or selection is in
(`detente_core::lines::edit`, `CodeView::edit_lines`). Each is one edit to undo and keeps what is selected; one that
ends at the start of a line leaves that line out. ToggleComment takes the comments out when every line that is not
blank has one, by the file's kind as vim's `gc` does (`lines::comment_style`). In vim's modes the cursor or the visual
selection stays with the lines. They do nothing in a read-only file, saying so. With nothing selected, cut and copy
take the cursors' whole lines, and pasting those puts them above the cursors' lines while the clipboard has them
(tests `lines_are_commented_moved_duplicated_and_deleted`, `a_line_is_cut_copied_and_pasted_whole`). The editor's own
keys add cursors: shift-alt-up and shift-alt-down, or ctrl-alt-up and ctrl-alt-down (cmd-alt on macOS), and alt-click.

## NAVIGA-11 Rename, code actions, and formatting

A work tree file's language server renames symbols, offers edits such as quick fixes, and
formats the file.

Built: F2 (`Rename`, Edit > Rename Symbol..., and the editor's context menu) opens a box by the
identifier at the cursor, holding it; enter asks the file's running server to rename
it (`textDocument/rename`, `detente_core::lsp::Client::rename`), escape or a click elsewhere closes it. Secondary-.
(`CodeActions`, Edit > Code Actions..., and the context menu) asks it for the code actions at
the cursor or for the selection, with the diagnostics it published there
(`textDocument/codeAction`, `Client::code_actions`), and lists them by the cursor's line, the server's
preferred fixes first; enter or a click makes one. Only actions that are edits are listed: one
that runs a server command, or that the server marks disabled, is left out.

Secondary-shift-i (`FormatDocument`, Edit > Format Document, and the context menu) asks the
server to lay the shown file out (`textDocument/formatting`, `Client::format`), telling it the
file's own indentation (`vim::indent_unit`). The file is not saved, and saving does not format.
A server without `documentFormattingProvider` is not asked ("PROGRAM does not format"), and one
with nothing to change says "already formatted". With the cursor in text an edit replaces, it
keeps its line.

The edits are made in the shown text as one edit (undone at once, the cursor kept among them),
in the unsaved text of a file the view navigated away from, else in the work tree's file,
written; the status says how many files were. Undoing one in the shown file takes it back in the others too,
and redoing it makes it there again, but for a file changed since, which is named
(`CodeView::follow_together`). The server keeps a file left with unsaved edits open with them until they are saved, as
its positions are of the text it has (`CodeView::leave_in_server`). Nothing is changed when one
cannot be made: edits that overlap, a file outside the work tree, one to create, rename, or
delete, one with unsaved edits in another view, one the server has another text of, or one that
cannot be written. An answer to text that changed since it was asked is dropped, as is a code
action once the shown file, or another it edits, changed after it was listed, and the status bar
says so. Other revisions, and files without a running
server, say so in the status bar (`detente_gui::code::refactor`,
`crates/detente-gui/tests/lsp.rs`).

## NAVIGA-12 Blame and file history

A file shows the commit each of its lines last changed in, and the commits that changed it. The
checked out branch lists its commits.

Built: View > Blame (`ToggleBlame`, and the editor's context menu) shows a column left of the
text with the date and author of the commit each line last changed in, at the first line of
each run of lines from one commit and at the first line in view, or "not committed" for lines
only in the work tree, and the commit's subject beside the line after it. A bar beside each line is the
stronger the more recent its commit is among those of the file, and in another color when it is not
committed
(`detente_core::history::Repo::blame`: `git blame --line-porcelain`, given the shown text with
`--contents -` in the work tree, so unsaved edits count). It is read off the UI thread, again
when another file is shown or the text changed (checked every second). Hovering a line of the
column fills the lines of its commit and gives its subject, short hash, author, and date. In a shallow clone a line blamed on the commit
the history starts at says "or earlier" (`Blamed::or_earlier`), and leads to no commit before it
and no pull request. Clicking a line's entry shows what that commit
changed in the file (`ShowCommit`).

Go > Blame Before Line's Commit (`BlameBefore`) opens the file as it was before the commit that
last changed the cursor's line, with blame on and at the line's number in that commit
(`Blamed::line`), following a rename made by it. An uncommitted line, and a line from the commit that added the file, say so
instead.

Go > Pull Request of Line (`PullOfLine`, and the context menus of a code view and a diff) opens the
pull request that the commit which last changed the cursor's line came from. In a diff a removed
line is blamed at the base, by the file's old path, so it leads to the pull request that wrote it.
The commit graph's menu (Open Pull Request) and the header of a commit's diff do the same of the
commit (`PullOfCommit`). GitHub is asked for the commit's `associatedPullRequests`
(`Client::pull_of_commit`): the one merged as the commit is taken first, then one merged with it,
then an open one. One already shown, an uncommitted line, a commit GitHub does not have, and one of
no pull request say so, the last two with a button to the commit's page
(`crates/detente-gui/tests/links.rs`).

View > File History... (`FileHistory`, and the context menu) lists in the palette the commits
of the shown revision that changed the shown file (a code view's, or the one a diff shows;
elsewhere it says that no file is shown), newest first and following renames
(`Repo::file_log`: `git log --follow`, 200 at a time, "More..." listing the next:
`MoreFileHistory`), each as its short hash and subject with its date, author, the lines it added to
the file and removed, and the file's path then when it differed. Choosing one shows a diff tab of
what it changed in the file: from its first parent, or from the empty tree for a first commit
(`Repo::parent_or_empty`), scoped to the file (`crates/detente-gui/tests/workspace.rs`). The file
tree's menu lists a file's the same way, and a folder's in the commit graph, searched for
`path:FOLDER/` (`PathHistory`), and opens the page of either on GitHub at the commit listed
(`PathInGitHub`).

Go > History... (`ShowHistory`) lists in the palette the commits of the shown repository's checked
out branch, newest first (`Repo::history`: `git log`, 200 at a time), each as its short hash and
subject with its date and author. With more than 200, a last entry, "More...", lists the next
200 (`MoreHistory`). Choosing a commit shows a diff tab of everything it changed
(`ShowCommitDiff`): from its first parent, so a merge shows what it brought in, or from the empty
tree for a first commit. A repository without commits says "no commits yet".

A commit's diff outside a pull request has a bar over it: its short hash (a click copies the full one),
subject (a click shows the whole message), author, and age, the way to its pull request
(`PullOfCommit`), and, when the diff is of one file, "Whole commit" (`ShowCommitDiff`). Its arrows, and
PreviousCommit and NextCommit (shift-f4, f4), put the commit before or after it in its place, read off
the UI thread (`DiffView::step_own_commit`, `Repo::commit_beside`): of a file's diff those that changed
the file, through its renames both ways, else its first parent, and the one made on it that the checked
out branch has (on its first parents first). The file shown stays when the other commit changed it too.
Where there is none the diff says so, and stays.

## NAVIGA-13 Replace everywhere

Built: secondary-shift-h (`ReplaceEverywhere`, Edit > Replace Everywhere...) opens the picker of
NAVIGA-5 with a box more, "Replace with", from the same places, in the files its other box names. It lists the lines of the work
tree's tracked and untracked (not ignored) files holding the text, 500 at most, matched and in order as there, but the same case at first.
Tab goes between the boxes; with text selected the keys start in the second. Other revisions say
that replacing is for the work tree.

Enter in the second box, or Preview, reads the change to every occurrence off the UI thread as a
patch (`Repo::replacement`, `crates/detente-core/src/replace.rs`) and shows it as AGENT-7 shows a
proposed one: a diff, and in the side panel how many places in how many files, a checkbox per
file, Replace, and Cancel, which asks for no reason. Nothing is written before Replace. Undo in
the panel takes all of it back, or one file's changes; no agent is told.

A file with unsaved edits is not replaced in: the preview, and Replace, say which to save. A file
that is not UTF-8, or that git stores converted (`eol=crlf`, Git LFS), is left out, and the
window says so. More than 1000 files are refused. The text is part of one line; it is
taken as it is, or for an expression with what its groups matched for `$1` and `${name}`
(`Matcher::replaced`, `crates/detente-gui/tests/replace.rs`).
