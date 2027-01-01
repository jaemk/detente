# Workspace

The window as a box of panes and tabs of views, shared between the user and an agent
(AGENT-*). Any window can hold views from several repositories.

## WORKSP-1 App and windows

One detente process per user holds every window (ARCH-6). Each agent session gets its own
window (AGENT-1), titled with the session's label; the user opens others from the CLI (CLI-5)
or the window menu. A window is not tied to a repository: each view carries its own.

Built: workspace windows (`detente_gui::workspace`) with an id unique within the app and a row
of tabs of code views, each with an id unique within its window, from any repositories
(`crates/detente-gui/tests/workspace.rs`), titled with their agent session's label (AGENT-1).
The app's menus (`detente_gui::menus`) are detente, File, Edit, View, Go, Review, Pull Request,
Agent, Git, Conflicts, Window, and Help: detente holds Settings and Quit; File holds New Window
(secondary-shift-n anywhere), which opens an empty workspace window, Save, Save All, and Close Tab; Edit the
editor's undo, clipboard, and find; View the panels, how what is shown is drawn, and Appearance (the
theme and fonts); Go navigation; Review the lists of pull requests, issues, and runs, the work
tree's changes, and what is marked viewed; Pull Request what is done to the one shown; Agent the
tour, finding, and activity actions; Git the branches and the index; Conflicts the conflict view's;
Window the tabs and panes; and Help opens the documentation or the issue tracker in the browser.
Each action is in one menu (`crates/detente-gui/tests/menu.rs`).
macOS shows them in its menu bar; elsewhere each window draws them along its top
(`crates/detente-gui/src/menu_bar.rs`), leaving out Conflicts unless a conflict view is shown,
and Review and Pull Request while one is. With one open, the mouse over another's name, or left and
right, shows that one, and a menu longer than the window scrolls. An item runs where the keyboard
focus was when its menu opened, else in the shown view (from the file tree, say), else in the
window. It shows its whole key sequence, and is disabled when nothing takes it. What can be on or off (the panels,
Side by Side, Wrap Lines, Blame, ...) has a check mark while it is on, on macOS too
(`Workspace::show_menus`).

A new window opens with the size and place of the window that was last moved or resized, down
and right by 28 pixels for each window open, and centered when that place is off every display;
a workspace window's side panel and file tree, and a conflict view's file list, open at the widths they were last dragged to,
and hidden when they were last hidden (a side panel with something waiting for the user still
shows, WORKSP-10). A window that was maximized opens maximized, and goes back to the size and place it had
before. They are kept in `layout.json` beside `recent.json` (REVIEW-1), written half a second after the
last change (`detente_gui::layout`, `detente_core::recent::Layout`), with the sections of a pull
request's conversation that were folded (REVIEW-5). Without the file, windows
open at 1400x860, centered (`crates/detente-gui/tests/workspace.rs`).

A window the user opens on a repository (WORKSP-14, not on a file, and not an agent's) keeps its
panes and tabs for it: splits and how they share their room, each pane's tabs and shown one, the
focused pane, each code view's line, and the directories open in the file tree. They are written half a second after a change and when the window closes, to a file
per repository in `tabs/` beside `layout.json`, named by a hash of the root; at most 50 are
kept. Conflict views, diffs of patches, and unsaved text are not kept (`detente_gui::restore`,
`detente_core::recent::SavedTabs`). Opening the repository again in a window without tabs shows
them: files and issues are read at once, and a diff or pull request when its tab is first shown,
the tab showing its title until then. Of several windows on one repository the first keeps its
tabs, and the others open on its changes (`Workspace::keeps_tabs`). A file that is gone, at the work tree or its revision, and
a diff that no longer has changes, leave no tab, but for a file whose edits a crash left (ARCH-5). `restore_tabs = false` (WORKSP-12) turns both
off.

A window asks before it closes, or the app quits, over work that would be lost: unsaved files
(NAVIGA-9), which it names, text written for GitHub and not sent, conflict choices not written, and what was
written for the agent: a message being written, one not read while a session holds the window,
an edit of a proposed patch, a typed answer, and findings accepted or noted that neither the agent
nor a review was sent (`Workspace::loss`). Cancel in a proposal's edit box asks before it drops an
edit. The next command of the window's session is told that the window's findings, questions, and
patches went with it.

## WORKSP-2 Panes and tabs

A window is a tree of splits, horizontal or vertical, with resizable dividers. Each leaf is a
pane with tabs. Tabs move between panes by drag or command; closing a pane's last tab closes
the pane. The layout is readable and settable as a whole (AGENT-3, AGENT-2 `layout`).

Built: the split tree with resizable dividers, a marker on the focused pane (the one clicked
last or opened in last), and the commands `get_layout` and `set_layout`. A layout is a pane
(`{"views": [ids], "active"?, "pane"?}`) or a split (`{"split": "row" | "column",
"children": [...]}`); setting one places every view exactly once, keeps the pane ids it
names, and leaves the focus on the pane showing the view that had it. `open` takes a pane;
without one it reuses a tab showing the file, that of the focused pane before another's, else
opens in the focused pane (`crates/detente-gui/tests/workspace.rs`).

Tabs close by their `x`, a key, or the command `close`; a view with unsaved edits is not closed.
Closing the shown tab shows the pane's tab used last, else its neighbor. Closing a pane's last
tab closes the pane, unless it is the only one, and a split left with one child gives way to
it; the pane focused last before it is focused. Splitting moves the focused pane's shown tab into a new pane beside it,
or into the parent split when that runs the same way. The file of a pane's only tab shows in both, the
new view at the cursor, or at the first line in view when the cursor is not; one with unsaved edits is to
be saved first, and another view alone does not split, and says so (`Workspace::split`). `SplitFileRight` and
`SplitFileDown` show the file in both whatever tabs the pane has (`Workspace::split_same`). Neither is a file
with unsaved edits opened in a second tab: what goes to it shows the tab that has them, and `open` with a
`pane` is refused (`Workspace::tab_of`, `CodeView::kept_beside`).

What the window has to say, its notice and where the agent went, and what the diff in front has (why the last
thing asked for failed, what was done, a discard asked about or done) is over the foot of the panes, with a
button that takes it away (`Workspace::said_bars`, `chrome::over_foot`); escape does too, when nothing else takes
it (`DismissNotice`, in a file with vim's keys from normal mode). Why an action did nothing leaves by
itself after 12 seconds, as what was done does; what failed stays (`DiffView::report`, `DiffView::fail`). The panes keep their size and place
as it comes and goes, so a click lands on what was under the pointer. Keys,
in the `Workspace` key context:

| Action | Keys |
|--------|------|
| CloseTab | secondary-w |
| ReopenTab | secondary-shift-t |
| GoToRecent | secondary-e |
| NextTab / PreviousTab | ctrl-tab, cmd-} or ctrl-pagedown / ctrl-shift-tab, cmd-{ or ctrl-pageup |
| ShowTab1 ... ShowTab8 / ShowLastTab | secondary-1 ... secondary-8 / secondary-9 |
| SplitRight | secondary-\ |
| SplitDown | secondary-alt-\ |
| NextPane / PreviousPane | secondary-k secondary-right / secondary-k secondary-left |
| MoveTabToNextPane / MoveTabToPreviousPane | secondary-k shift-right / secondary-k shift-left |

Without keys but in vim mode: `FocusPaneLeft`, `FocusPaneRight`, `FocusPaneAbove`, and `FocusPaneBelow` go by where
the panes are (`crates/detente-gui/src/panes.rs`): of those that touch on that side, to the one focused last, and
nowhere from the edge. From the leftmost pane left goes to the file tree when that shows, and right from the tree
goes back. `ShowPrevious` shows what was shown before what is shown (`used::Used`), and then that again. Tests in
`crates/detente-gui/tests/vim.rs`.

A tab's label is as wide as its text, up to 72 characters. When the tabs do not fit their pane, those with
more than 30 are cut down to 250 px, and then the strip scrolls.

The last 20 closed tabs can be opened again, the latest first, each in its pane and place when
the pane is still there: a file at its revision and line, a diff, or a pull request. So can the conflicts of a
repository, in the focused pane, while it has some. Diffs of patches are not kept.

`GoToRecent` (Go > Go to Recent...) lists in the palette's place the last 50 files, diffs, pull
requests, issues, and runs the window showed (`used::Used`), the latest first, without the one
shown, then the tabs not looked at yet, each with its path or full title where its name is not that, and the
repository's name when it is not the shown one's. Typing narrows them by either. The key again chooses the next, and enter
goes to its tab, or opens it in the focused pane, a file at the line it was left at
(`Workspace::list_used`, `Workspace::show_used`). What only a tab holds, as a conflict view, is
listed while its tab is open.

The strip of tabs scrolls to the shown tab when another
is shown. A pull request's tab menu copies its link, number, and branch, and for one on github.com its
link in the web app (the setting `web.url`, `https://detente.sh` unless
changed; empty for none).

A tab dropped on the right or bottom quarter of a pane's view splits that pane, the tab going to
the right of it or below; the half it would take is tinted while it is dragged. A pane's only tab
does not split its own pane.

The panels leave the panes 420 pixels when the window can (`Workspace::fitted_widths`): first the side
panel is drawn narrower than it was dragged to, to 200 pixels at the least, then the file tree, to
140. Both are as wide as before once there is room. A view that needs to know its own width is told
it as it is drawn (`chrome::measured`), as it may be one pane of several. When narrow:

- a diff's header (WORKSP-8) shows its buttons without their words, then without counts and the
  revisions, and the status bar leaves out the language and line endings;
- the commit graph (GITOPS-8) leaves out authors' names and hashes, and shows one label a commit;
- the settings tab (WORKSP-12) leaves out its list of sections, and scrolls sideways below 520
  pixels;
- the conflicts (CONFLI-2) have a narrower list of files.

The keys go to the shown view when the element that had them is gone, or to what is around it
(`take_lost_focus`), so that key bindings apply after a box typed in goes away. A box of a view
that had them when another view came in front gets them again with its view (`Workspace::note_keys`),
but for a file's, whose text does.

Tab keys act on the focused pane: the next and previous tab wrap, and a number past the pane's
tabs shows its last. With vim mode on, `gt` and `gT` show the next and previous tab.

A tab dragged onto another tab goes before it, in that pane or another; dragged onto a pane,
it goes last. A pane left without tabs closes.

## WORKSP-3 Views

Every tab is a view with an id unique within its window, a repository root, and a revision
(any tree-ish, or the work tree):

- Issue: an issue of the repository (REVIEW-1), as the list panel shows it, at a readable width
  (`IssueTab`). Its layout path is `issue #N`, and it has no revision.
- File: one file at a revision, the code view of NAVIGA-*, scrolled to a line range.
  With the `relative_line_numbers` setting its lines are numbered by their distance from the
  cursor's line, which shows its own number (`code::relative_number`), painted over the
  editor's own numbers, which are made clear. A file that is not UTF-8 text, or cannot be
  read, has a tab naming it with why, its size, and buttons to open it on GitHub or show it in
  the tree, in place of the editor. It is never written, and it is shown once it reads as text.
  An image (png, jpg, gif, webp, bmp, tiff, ico) of at most 20 MB (`picture::LIMIT`) is drawn
  there instead, fitted to the view and never enlarged, with its size in pixels and bytes; one
  that does not decode says so. One that is see-through somewhere is over gray squares, where black
  and white both show (`picture::paint_squares`). It is read off the UI thread (`Repo::read_bytes`). An SVG file
  is text, shown in the editor, with a Show Image button that draws it.
  A work tree file's lines changed from `HEAD` are marked beside the line numbers: added,
  changed, and a wedge where lines were removed (`detente_core::diff::marks`), and in the same
  colors beside the scrollbar (`CodeView::mark_scrollbar`). `HEAD`'s text is
  read off the UI thread when the file is shown and when `HEAD` moves, and compared with the
  editor's text 300 ms after the last edit, also off the UI thread. A file not in `HEAD`, or
  over `LARGE_BYTES`, has none. Clicking a mark shows the removed lines below it, with Show
  Diff (`ShowFileChanges`). `NextChange` and `PreviousChange` (f7, shift-f7) step through the
  marks without adding to the history (`crates/detente-gui/tests/code.rs`).
  The view's path bar names the declarations around the cursor (NAVIGA-6).
- A Markdown file is text too; `TogglePreview` (`secondary-shift-v`, View > Preview Markdown, and
  a Preview button) draws it in the editor's place from the line of the cursor, following
  changes on disk. A link relative to the file opens the file in the view, `#anchor` scrolls to
  the heading GitHub gives that name or the HTML element with that `id` or `name`, `#L12` goes to a line of code, and other links open as in
  comments; images relative to the file are read from the work tree (files of at most 20 MB in it, not
  what a symbolic link leads to outside), those on GitHub as in comments
  (REVIEW-1), and a `<picture>` shows its version for the theme (`detente_core::markdown`,
  `github::with_dark_pictures`, `crates/detente-gui/src/code/preview.rs`). Going to a line shows the text again,
  except to a section of the outline, which the preview scrolls to.
  Showing it with the action goes to the line at the preview's top, unless the cursor's line is in view
  in the preview. The README a repository opens on is drawn (`crates/detente-gui/tests/code.rs`).
- Diff: a file or set of files between two revisions, or a revision and the work tree, split or
  unified (WORKSP-8).
- Conflicts: the conflict view of CONFLI-*, one per repository: opening a repository with
  conflicts (`detente PATH`, Open File..., Open Folder..., or an agent's `get_conflicts`) shows
  its tab, made in the window it was opened from when there is none, beside any other views.
  Its tab is labelled with the conflicts left and the repository (`3 conflicts in NAME`); the
  file tree lists its repository. Closing it with a conflict settled and not marked resolved
  asks first (`crates/detente-gui/tests/conflicts.rs`).
- Pull request: the views of REVIEW-*.
- Findings, tour, and question views (AGENT-4 to AGENT-6).

A file view soft wraps its lines, except a file over 5,000 lines or 1 MiB, which shows at once
unwrapped: wrapping measures every line before the first frame, about 75 microseconds a
distinct line (7 seconds for 100,000 lines). `ToggleWrap` (`alt-z`, cmd-alt-z on macOS, View > Wrap Lines) wraps
the shown file or stops, until another file is shown (`code::wraps`). With the setting
`wrap_lines` off none is wrapped until it is asked to be (tests in
`crates/detente-gui/tests/code.rs`). A file with a line over 256 KiB (`code::LONG_LINE`) is named in place of the editor,
with a Show Anyway button: laying such a line out takes seconds at each key, in every window. When the lines wrap anew, as the view's width, the font, or
wrapping changed, the cursor's line, or the first line in view when the cursor is not, stays where
it is in the view (`crates/detente-gui/src/code/place.rs`). What goes on below in a wrapped line is
set in as far as the line is, in diffs too (`crates/detente-gui/src/diff/drawn.rs`, up to 48 spaces, or
24 side by side; test `a_wrapped_line_goes_on_set_in_from_its_indent`).

The line under a file or a diff ends with the language server, the problems, the cursor's position,
the language, and the line ending. In a narrow view the line ending goes first, then the language,
and the language server's name is cut short (`chrome::status_end`).

The editor indents as the shown file is indented (`vim::indent_unit`: a tab, or 2 to 8 spaces, by
most of its lines; its language's usual one when nothing is indented). Tab stops are `tab_width`
columns apart (4) in files, diffs, conflicts, and search results; what is drawn as text shows a tab
as the spaces to the next stop (`detente_gui::tab_stops`).

A character that is not drawn (a zero width space, a joiner between ASCII letters) or that has the
text around it drawn in another order (a bidirectional control) makes code read as other code than it
is. What is drawn as text has a filled box in its place, as many bytes as it has
(`detente_core::invisible`, `tab_stops::expand`). The editor draws a file's text as it is, so a bar over the
file says how many lines have such characters, as last read or saved, with Go to for the next one and
Dismiss, which lasts until the file is shown anew (`code/invisible.rs`, `crates/detente-gui/tests/code.rs`). Joiners between
letters of other scripts and in emoji, and a byte order mark at the start of a file, are not among them.

Typing an opening bracket or a quote adds the closing one, unless `close_brackets` is off. A closing bracket typed
first on its line, on or off, takes the indentation of the line that opens it, and the closing one that was added for
that further down goes (`detente_core::brackets::typed`, `crates/detente-gui/tests/vim.rs`).

## WORKSP-4 Highlights and annotations

A view shows highlights (line or character ranges with a style: focus, info, warning, error,
added, removed) and annotations (Markdown notes anchored to a line, shown inline below it).
Each has an id and an owner, the agent or the user, and can be listed and cleared by owner,
view, or id.

Built: line highlights in code views (commands `highlight` and `clear`), drawn as a fill over
the lines, a bar in the gutter, and a mark on the scrollbar, in the theme's primary, info,
warning, danger, success, or red. Ids are unique within the app. A highlight belongs to
the file it was made on and is drawn while the view shows that file. `open` at lines places a
focus highlight, replacing the one the last `open` placed in that view; going to a line from a diff
places none. Each highlight is an
entry of the activity panel (WORKSP-10); showing one goes to its view and first line (back
returns to where the view was). Going to a line in a code view
keeps the lines after it in view (`crates/detente-gui/tests/workspace.rs`). The command
`annotate` adds a highlight (`info` unless styled) with a Markdown note; `clear` removes them
as highlights. In a diff view both take a changed file's `path`, the one shown without it, and
answer with the file marked; lines past its end are refused with how many it has. A highlight in a
code view follows edits to the text, also those another program makes to the file, and one in a diff
view its file read again: drawing it again and
`list_highlights` use its lines (and columns) as edited. A code view draws each note below the
last of its lines, with a bar in its style: the editor makes blank rows there (gpui-kit's spacer rows, `code::notes`) and the lines
after it move down. Notes ending on one line share its rows; the rows follow the line through
edits, and fit the notes at the editor's width: those out of view are measured too, a few each
frame, so scrolling to one does not move the lines below it
(`crates/detente-gui/tests/code.rs`). In a diff view a note is drawn below the row of its last
line (WORKSP-8). The command `list_highlights` reads the window's highlights, by view then id:
each with its id, view, file, lines, style, owner, and note. A highlight's owner is `agent`,
or `user` for one the user made: `ToggleHighlight` (alt-h, cmd-ctrl-h on macOS, in the `Workspace` context)
highlights the selected lines of the focused pane's shown view (WORKSP-5; in a diff, lines of the new version) in the `info` style,
or removes the user's highlight of just those lines. `clear` with an `owner` removes only that
owner's (`crates/detente-gui/tests/workspace.rs`). The user's highlights of the work tree, or of
a commit named by its whole id, are kept between runs, a file for each repository beside its
tabs (`detente_core::bookmarks`), and shown in every code and diff view of their file there.
`NoteLines` (alt-shift-h, cmd-ctrl-shift-h on macOS) asks for a note on the selected lines, highlighting them; an empty one
takes the note away. `GoToHighlight` lists the shown repository's in the palette, found by file, note,
or the code of their first line. Edits take a kept highlight's lines along, kept once the file is saved;
after a change by another program they are found again by their first line, the nearest that is
the same, else stay. `clear` removes kept highlights only by id or with owner `user`
(`crates/detente-gui/tests/bookmarks.rs`). `highlight` with `columns` (as WORKSP-5's:
characters counted from 1, `start` in the first line and `end`, the column after the last, in
the last line, each clamped to its line's end) fills only those characters, in a code view or
of the new version's lines in a diff view, and `list_highlights` reports them
(`crates/detente-gui/tests/diff.rs`). The gutter bar is labeled on a highlight's first line:
with its id for the agent's, so the agent can name it, and with a dot for the user's; in a
diff view the bar is a strip beside the new line number, labeled on the last highlight of a line
(`crates/detente-gui/tests/workspace.rs`, `crates/detente-gui/tests/diff.rs`). In a code view a
highlight's note is drawn in rows below its last line, between it and the next
(`crates/detente-gui/tests/code.rs`).

## WORKSP-5 Selection

Each view's selection (a line or character range) is readable (AGENT-3 `get_selection`), so the
user can point at code in the window and ask about it in the agent's terminal without copying.

Built: the command `get_selection`, for a view or the focused pane's shown view: what the view
shows, the lines the selection spans (the cursor's line when nothing is selected), and the
selected text (`crates/detente-gui/tests/workspace.rs`). In a diff view, the selected rows (the
cursor's when none are): `lines` in `rev` and `base_lines` in `base`, or both in `base` for removed
rows only (`crates/detente-gui/tests/diff.rs`). `columns` are the characters, counted from 1,
the selection starts at in its first line and ends before in its last: in a code view always
(the cursor's column when nothing is selected), in a diff view when text within lines is
selected rather than rows (WORKSP-8). Not yet: selections in the conflict view.

## WORKSP-6 History

Back and forward move through the locations visited in a window, across views, including those
the agent moved to (NAVIGA-3).

## WORKSP-7 Shared control

The agent's actions are marked: a badge on views and highlights it made, and an activity list of
its commands. While the user is interacting (input within the last few seconds) and "follow
agent" is off, an agent command that would move the focus or scroll the focused view opens or
updates its views without moving focus and shows a pending indicator; selecting the indicator
goes there. With "follow agent" on, the agent's moves take effect at once.

The agent can bring its window to the foreground (AGENT-2 `raise`) to show something while the
window is behind others. A setting turns this off: `raise` then marks the window as wanting
attention (the platform's urgency hint or dock bounce) without taking focus, and says so in its
result.

Built: the `raise` command (`raised: false` when the setting is off), and the same choice for
the window commands that open something (`open`, `open_diff`, `open_pr`, `ask`, `tour`).

The `follow_agent` setting (on by default; WORKSP-12). With it off, and a key or button pressed
in the window within the last 5 seconds, the moves of `open`, `open_diff`, `open_pr`, `focus`,
`scroll`, `ask`, `tour`, `tour_findings`, and `propose_patch` are held: views open, reload, and get their highlights, but the focus, each pane's
shown tab, and where views are stay. A bar at the bottom says where the agent moved (the last such
move), with Go there (`GoToAgent`, alt-g or cmd-ctrl-g on macOS, and in the Agent menu) and Dismiss; the agent's next move
that is not held drops it. The outcome of a held command has `held: true`
(`crates/detente-gui/tests/workspace.rs`). A held question or tour still shows its panel: the
question's text box does not take the focus, and the tour's first step waits behind the bar
(`crates/detente-gui/tests/tours.rs`). Nor does it with the setting on, while the user is typing: a text
box or an editor has the focus, and a key wrote a character within those 5 seconds. What was typed in
a box that is gone, as the answer before, does not count
(`crates/detente-gui/tests/questions.rs`).

What the user writes is not interrupted, whatever the setting. Moves of an agent's session are held as
well while the user writes in a view: an editor or a box in one has the focus, and a key wrote a character there within
those 5 seconds (vim's commands do not count). While they write in a box of the side panel (an answer, a comment, a message),
views move and the box keeps the focus (`Workspace::keep_box`), as it does when a key of the user's
shows the place of an option or of a tour's step. A key that sends what is in another box answers no
question (`crates/detente-gui/tests/workspace.rs`, `crates/detente-gui/tests/questions.rs`,
`crates/detente-gui/tests/tours.rs`).

The palette, and a question over the window, keep the keys while tabs open or come forward under
them, and give them to what is shown once closed (`Workspace::show_tab`). Closing a tab that does
not have the keys leaves them where they are.

In a conflict tab the user's next key settles the current conflict, so while the user is at work in
its window an agent's `resolve_conflict`, `mark_resolved`, and `step_operation` leave the conflict
shown and current as it is, whatever the setting
(`crates/detente-gui/tests/conflicts.rs`, `agents_leave_the_conflict_a_busy_user_is_at`). Conflicts
of the next commit a step stops on replace those shown.

A window that is not active sends a desktop notification for an agent's `ask`, `tour`, or
`propose_patch` in it (`notify.agent`), titled "detente: the agent asks" with the first line of
the question, the tour's first note, or the patch's title, and when the checks of the pull request
in front finish (`notify.checks`, REVIEW-1). One for `add_findings` is titled "detente: findings
from the agent", with the first one's title and how many more there are; the window is not raised
for them (`crates/detente-gui/tests/findings.rs`). Its tag is `window-ID/question-ID`, `tour-ID`,
`patch-ID`, `findings-0` (a later one takes its place), or `pull-ID` with the id of the pull request's tab;
clicking it activates the window and shows that side panel section,
at the question or patch it was about, or the pull request. On macOS they are sent only from an app bundle
(`crates/detente-gui/tests/questions.rs`).

With `notify.reviews` the app asks GitHub every 3 minutes (15 after it could not) what others did
(`Client::news`, `crates/detente-gui/src/news.rs`): open pull requests that ask for the user's
review, replies in threads the user wrote in, comments that name the user as `@login`, and in the
user's pull requests reviews, replies in any thread, and comments of people (not of bots), in the 10
updated last. The body has the first line of what was written. It asks the host of the repository in
front, else github.com. Each is told of once, a review request again when it is made again; what is
there at the first read, and what is in the pull request in front of the active window, is not. The
tag is `news:HOST/OWNER/NAME#NUMBER`, with `@THREAD` for a reply and `@issuecomment-ID` or
`@pullrequestreview-ID` for a comment or a review; clicking it opens the pull request as a link does
(WORKSP-17), and goes to that once it is read (`crates/detente-gui/tests/news.rs`).

A view opened by a command of an agent session (AGENT-1) has a dot before its tab's label, and
`agent: true` in `get_layout`'s views; one opened by `detente open` or in the window does not
(`crates/detente-gui/tests/workspace.rs`). Highlights have an owner, and the agent's are labeled
with their ids in the gutter (WORKSP-4).

On GNOME, a Wayland window that asks to come forward only gets marked as wanting attention
unless a key or button was just pressed in the app, so the agent cannot raise one. An X11 window
can. So while `raise` is on, the app connects to the X server (Xwayland) on GNOME instead of the
Wayland compositor (`Settings::uses_x11`); the `display` setting (`auto`, `wayland`, `x11`;
WORKSP-12) overrides this, and is read when the app starts.

## WORKSP-10 Activity

A collapsible side panel lists what the agent did in the window, newest last: each open,
highlight, and annotation, with its file, lines, style, and the time, and what became of what it asked,
proposed, or found, so that both can look up what was decided. Selecting an entry goes to
its view and lines. Next and previous buttons (and key bindings, default `]a` and `[a` in vim
mode, alt-`]` and alt-`[` otherwise; WORKSP-12) step through the entries in order, so the user
can walk through several highlights the agent made. Selecting or stepping to an entry whose
view was closed opens it again (a file, a diff, or a pull request), and its entries are then of
the new view. Entries whose highlight was cleared or went with its view, and those of a closed
view that cannot be opened again (conflicts, a proposed patch), stay dimmed until the panel is
cleared, and stepping skips them.

Built: the panel lists each `open`, `open_diff`, `open_pr`, `highlight`, and `annotate` (with
the note's first line) with an icon for what it was, in the highlight's style, its file by name with
the lines, then the folder or note, and its age, the whole path on hover (`Activity::shown`); previous, next, and clear icon buttons, alt-`]` and
alt-`[` (and `]a` and `[a` in a code view in vim mode), and a collapsible header. Stepping skips entries whose view was closed or whose
highlight was cleared; those stay listed, dimmed (`crates/detente-gui/tests/workspace.rs`). The
list is virtualized, follows what is added unless scrolled up, scrolls to the entry shown, keeps the
latest 1,000 entries (`ACTIVITY_LIMIT`), and is drawn again every
30 seconds while it has entries, so the ages move. It also lists the user's own actions, marked
"you": a highlight made with ToggleHighlight, marking the work tree reviewed, and, in a pull request once GitHub has taken them, a comment
(on lines, in the pending review, or in the conversation), a reply, resolving or unresolving a
thread, marking a file viewed or unviewed, and submitting or discarding the pending review
(`crates/detente-gui/tests/workspace.rs`, `crates/detente-gui/tests/pulls.rs`). A question (AGENT-4), a
tour (AGENT-5), or a patch (AGENT-7) is listed once it is settled (`Did::Settled`): the answer or
"dismissed"; "done" or the step it was ended at; "accepted" with how many of its files when not all, or
"rejected" with the note, and "undone" when it is taken back; or "withdrawn", as the agent's. Until the agent has
read the result the row says "not read yet". An entry leads to the place of the option chosen (else
of the first option with one), the step the tour ended at, or the patch's first file. Findings (AGENT-6)
are listed as they are added, sent to the agent, fixed, or removed (`Did::Findings`), and lead to the
first of them still in the list
(`crates/detente-gui/tests/questions.rs`, `crates/detente-gui/tests/findings.rs`). An entry on a
review thread goes to the thread, or to its file once the thread is gone, and one on a viewed
mark goes to the file (`DiffView::go_to_place`). Over the entries,
the shown repository's kept highlights (WORKSP-4) are listed by file name and lines, each with its
note's first line or else the code of its own, and its whole path and note on hover:
a click goes to one, opening its file when no view shows it, and buttons write its note and
remove it (`crates/detente-gui/tests/bookmarks.rs`).

The side panel (this and the panels of questions, proposals, tours, findings, messages, the
active pull request's conversation or threads (REVIEW-5), and the pull request list) is as wide
as its edge is dragged to, from 200 pixels to 70% of the window, 360 until then. It shows one
section at a time, with tabs over it when it has more than one (`SideTab`): a section that
comes takes the front, as does a question, patch, tour, or finding the agent adds, but new
activity does not, nor does any while a text box of the panel has the keys of the window in use
(`Workspace::writes_beside`); a tab whose section waits on the user and is not shown has a dot
(`Workspace::side_front`, `crates/detente-gui/tests/questions.rs`). A section's heading and what
can be done in it stay in view, and what is between them scrolls (`chrome::section_body`,
`chrome::section_foot`). Hide (or secondary-alt-b), before the tabs, or with one section in a strip
at its left, folds it to a strip with a button to show it; it starts so while it holds only the activity.
Kept hidden from another window, it shows regardless while something in it waits for the user (what the
agent asks or adds, or a message being written), so a question is not missed; Hide then folds it until the
agent adds something or the user starts a message, with a dot on the strip while something waits
(`Workspace::side_waits`, `crates/detente-gui/tests/questions.rs`). It shows regardless
while a conversation is open, which leaves no Hide button and no strip for it. Asking for
one of its sections (a tab, the pull request list, a new pull request or issue) shows it in
that window; the choice kept for the next windows stays (`Workspace::show_side_tab`,
`crates/detente-gui/tests/pull_list.rs`). (`Workspace::set_side_width`, `Workspace::toggle_side_panel`,
`crates/detente-gui/tests/workspace.rs`).

## WORKSP-13 File tree

A tree of the files of the shown view's repository on the window's left, collapsible to a strip.
It lists the work tree's tracked and untracked (not ignored) files, minus tracked files removed
from the work tree, or the files of the revision when the shown view is a code view of one; a
diff or pull request view lists the work tree. A repository inside the work tree, a submodule or not, is one row
with an icon of its own, which opens it in its own window (`Repo::files_and_repositories`). While a diff that lists its files (more than one,
or a pull request's) shows, the column lists its changed files instead, with Changes and Files
over it to switch to the repository's tree and back (`FileTree::all_files`), so a diff has one
file list. Directories sort before files, each by name, and
are closed until opened, except those holding the shown file, which open once when the shown
file changes (a directory the user closed stays closed while that file stays shown). Those open are
as they were when a repository is listed again (`FileTree::expanded_in`), in another window or run too
where its tabs are kept (WORKSP-1). Clicking a
directory opens or closes it; clicking a file shows it in a code view of the focused pane, in the
tree's revision. The header's icon buttons (each with a tooltip) show the shown file (RevealInTree, also View > Reveal in File Tree: the directories above it open, the cursor goes to it, and the tree takes the keys; `Workspace::reveal_in_tree`), open or close every directory, list the files again
(they are listed when the repository or revision shown changes), a click on a part of the path above a code or diff view (`chrome::breadcrumb`) reveals that directory, opened, or the file the same way (RevealPath), and a right-click there offers Copy Path, Copy Relative Path, and Reveal in File Tree, as does a tab's (`Workspace::reveal_path`: a tab of the file's repository comes to the front when the tree lists another's); and the tree's width is as its
right edge is dragged to, from 140 pixels to half the window, 240 until then. Its hide button or
secondary-b (ToggleFileTree) folds the tree to a strip with a button to show it. A directory
shows a folder icon, open or closed, and a file an icon of its kind (`tree::file_icon`: code,
shell script, text, JSON, configuration, lock file, image, else a plain file); a guide line runs
down each level of nesting, rows fill on hover, and the header's buttons show while the mouse is
over the tree, over the end of its heading, which otherwise has the whole width. The tree or its
strip is always there: with no view shown in the focused pane it lists the repository of another
pane's view, else the one it listed last, and before any view is shown it says to open one.

Built: `Repo::files` and `detente_core::filetree` (rows from paths and the open directories),
`Workspace::sync_file_tree`, `Workspace::toggle_file_tree`, and the panel in
`crates/detente-gui/src/tree.rs`, a virtualized list (`crates/detente-gui/tests/workspace.rs`).
Listing the work tree also reads its status (`Repo::status`): a changed file is marked at the
row's end and colored by its change (`M` modified, `A` added, `?` untracked, `R` renamed, `D`
deleted, `U` unmerged; staged and unstaged alike), and a directory holding one is colored as
changed. Before the mark is how many errors the work tree's language servers published for the file,
or with none how many warnings, both on hover; a closed directory counts those of its files
(`lsp::FileProblems`, NAVIGA-10). The same `git status` reads the branch checked out (`Repo::status_and_head`), which
the header shows after the repository's name with the commits ahead of and behind its upstream
and the operation in progress (`tree::Checkout`), or the commit when detached. The files and
marks are listed off the UI thread, the tree keeping its rows until they
arrive, when another repository or revision is shown and on Refresh; the marks are also read
again, off the UI thread, when the window draws and they are older than 3 seconds
(`MARKS_EVERY`) and the work tree is another (ARCH-5), or once they are when it drew before that, so saves and staging show, and at once
after a commit, a pull or another branch checked out, and a step of an operation continued, skipped, or
aborted; a revision has none. Marks that name a file not
listed, or no longer name one that was untracked or deleted, list the files again, the open
directories kept. Deleted files are listed with
their `D` mark, and clicking one shows its diff from `HEAD`. Secondary-shift-e (`FocusFileTree`)
gives the tree the keys with its cursor on the shown file, over a diff in place of its changed
files: up and down move, right opens a
directory and then goes into it, left goes out to the directory holding the row and then closes
it, enter opens a directory or shows a file, and escape gives the keys back to the focused pane;
clicking a row moves the cursor there (`crates/detente-gui/tests/workspace.rs`). With vim mode on
the tree's context also has `VimTree`, where `j k l h o` are down, up, right, left, and enter, and
`gg G` go to the first and last row. In every picker `ctrl-n` and `ctrl-p` choose the next and
previous entry, over the box's own keys.

## WORKSP-14 Open a repository

`detente [PATH]` on a repository without conflicts opens a workspace window on its current
state: the tabs kept for it (WORKSP-1) when there are any, else the diff of the work tree from
`HEAD` when anything changed, else the top-level README (or the first file listed) in a code
view; PATH a file shows that file. What it opens on is read off the UI thread
(`start::First`). A repository with a
GitHub remote also lists its pull requests (REVIEW-1), on the list's last tab. A
repository with nothing to show (no files) keeps its window open, saying why in the notice bar.
Not a repository, or a merge whose state can't be read: a window on the welcome page with the
reason in the notice bar. Without PATH, outside a repository: the welcome page.

File > Open File... (secondary-o) and Open Folder... (secondary-k secondary-o) ask for a path in
the system's dialog and open it the same way, in the window they were chosen in (a repository
with conflicts in a conflict tab). What stops it shows in a bar over the panes until the next
open or a click on its close button. An empty pane shows the welcome page
(`crates/detente-gui/src/welcome.rs`): buttons for Open Folder... and Open File..., in a window with a
repository what to do in it (Find Files and Text, Uncommitted Changes, Pull Requests, Commit Graph),
the other repositories shown lately (before any was, two next steps:
signing in to GitHub, or whose account is, and `claude mcp add detente -- detente mcp` with
Copy, `first_run.rs`), the pull requests of any repository on github.com that wait for the user's
review, and Open Pull Request, Issue, or Link... (`OpenLink`, WORKSP-17), Settings, and Documentation, each
action with the key the keymap binds to it in the `Workspace` context (remapped keys included;
`key_text`). The requests are the last 5 updated, as the For You tab's rows (REVIEW-1), with how many
there are when there are more. They are read when the page is drawn and what was read is over 3
minutes old, and again when another account is used; without any, or a token, the page does not
mention them. A click opens one as its link does (WORKSP-17), offering to clone a repository in no
folder known (`crates/detente-gui/src/requests.rs`, `crates/detente-gui/tests/requests.rs`).

Questions (`Window::prompt`: unsaved edits, deleting a branch, and the like) are the system's dialogs on
macOS. Linux has none, so they are drawn over the window as the app's panels are
(`crates/detente-gui/src/prompts.rs`): the first answer is chosen, tab and the arrows choose another
(context `Question`), enter gives it, escape gives Cancel, and nothing under it takes clicks. Where the question is whether
to lose what was written and there is no Save, Cancel is first.

Built: `Workspace::open_repository` and `start::open_window` in
`crates/detente-gui/src/start.rs` (`crates/detente-gui/tests/workspace.rs`). `Workspace::open_path` and `Workspace::choose_and_open` take a path from the dialog.

## WORKSP-8 Diff view

A side-by-side or unified diff with syntax highlighting, expandable context, word-level changes,
and the highlights and annotations of WORKSP-4 on either side. Diffs are computed per file off
the UI thread (ARCH-5). A diff can also show a proposed patch that is not applied (AGENT-7).

Built: the command `open_diff`: the files changed from `base` to `rev`, or to the work tree
(untracked files included, ignored ones not), within a file or directory or the whole
repository; `base` defaults to the parent of `rev`, or `HEAD`, and nothing changed is refused. A root
commit, and the work tree before the first commit, are compared with the empty tree
(`Repo::empty_tree`), shown as `nothing`.
The tab lists the changed files (added, modified, deleted, renamed; a file git finds
renamed is one entry diffed against its old path, headed `old -> new`) in a virtualized list in the window's left column (WORKSP-13; `DiffView::file_list`) while the tab shows, beside the selected file's diff, with every line of both
versions (`detente_core::diff`, patience line diff) as virtualized rows: each row's line numbers
in the old and new version, removed lines filled red and added lines green with a bar at their
edge, syntax highlighting, the counts of removed and added lines, and the cursor's row outlined
(moved by keys or a click) with its line numbers in each version below. Selected rows (the cursor's when none are) copy to the clipboard as text. A strip beside
the rows marks each run of removed or added rows, the rows with an error or a warning
(`DiffView::problem_marks`), and the cursor, in proportion to the file, or level
with the rows of one shorter than the view;
clicking a mark goes to its rows. Dragging over rows' text selects the text from where the button went down to the mouse, within a line or across rows, filled in the selection color; it copies, and reads in `get_selection`, in place of the rows, and moving the cursor or selecting rows ends it. A file missing on one side diffs as
empty there; one that is not text shows why. A submodule diffs as the commit it was at and the
one it is at (`Repo::submodule_change`), an empty file says so, and one that became another kind
of file (executable or not, a symbolic link, a submodule) has that beside its path
(`Changed::mode`), and in the list when no line changed. Opening the same diff again reloads its tab. A
work tree diff follows the work tree: every 2 seconds it looks whether that is another (ARCH-5),
and then lists the changed files again off the UI thread, and when the list or the shown file's size or time changed it shows the new list and
diffs the shown file again (`DiffView::check_work_tree`), with the reader where they were
(`DiffView::stay`): the same line at the top of the view, the cursor on its line, the folds opened,
what is selected while its lines are as they were, and an open comment box on its lines with the keys
in it. A line is found again by its place in the old version or by how far it is after the unchanged
line before it (`diff/again.rs`). When the lines of the comment changed the header says so, and while it
is open a file that is no longer changed goes on showing. A box scrolled out of view, in a diff of one
file or of all, keeps the keys (`DiffView::tell_boxes`). When nothing is changed any more the header
says so once and keeps the diff. `get_layout` reports a diff view's `base` and shown file
(`crates/detente-gui/tests/diff.rs`).
Its files are marked viewed as a pull request's are (REVIEW-3): a check per file, the count over
the list, only the files not viewed, and marking the shown one and going on. A mark keeps a hash
of the file's text then (`diff/local_viewed.rs`): each check of the work tree compares the marked
files whose size or time changed, off the UI thread, and one with another text shows as changed
since viewed. The marks are kept by the work tree's root and base, of the 100 diffs marked last,
in `.trees/` with the copies of pull requests (`saved::TreeMarks`), so the diff has them after a
restart.
A diff between two revisions that is not one commit's (`diff/between.rs`) follows them: every 2 seconds it
looks which commits they are (`Repo::ids`, none asked for two whole hashes), and with another one lists
the changed files again as above, not while it is limited to a commit or a comment is being written.
Asked for from `main...`, it is from the merge base of `main` and the revision, found again each
time, and a work tree diff from there likewise; its tab and header say `main...HEAD`
(`DiffView::asked`). Its files and changes are marked as a work tree diff's, under what was asked
for, a file by its blob's id. Its commits, oldest first and the newest 1000 at most
(`Repo::commits_between`), are gone through as a pull request's (REVIEW-7), with a bar that says which one
shows and has All changes. Read again with f5 (`DiffView::check_now`), it shows all the changes; a
commit's diff says that its changes stay as they are (`crates/detente-gui/tests/between.rs`).
One from `HEAD` also stages, discards, and commits its changes (GITOPS-1, GITOPS-2).
Keys, in the `Diff` key context (the single letters, those with alt, space, and `?` in `DiffRows`, while no box
in the diff has the focus):

| Action | Keys |
|--------|------|
| LineDown / LineUp | down / up |
| PageDown / PageUp (20 rows) | pagedown / pageup |
| NextChange (the next file's first after the last) | f7, alt-down, space |
| PreviousChange (the previous file's last before the first) | shift-f7, alt-up, shift-space |
| ChangedDeclarations (REVIEW-3) | secondary-shift-o |
| NextDeclaration / PreviousDeclaration (across files, REVIEW-3) | alt-shift-down / alt-shift-up |
| NextComment / PreviousComment (a pull request's unresolved threads, across files and around, REVIEW-5) | f6 / shift-f6 |
| NextCommit / PreviousCommit (a pull request's or a branch's diff limited to one commit, REVIEW-7; the commit beside the one shown, NAVIGA-12) | f4 / shift-f4 |
| NextFile / PreviousFile | f8 / shift-f8 |
| ToggleViewed (the shown file of a pull request, branch, or work tree diff, REVIEW-3) | alt-v |
| MarkViewedAndNext (then the next file not viewed, REVIEW-3) | alt-shift-v, v |
| RefreshPull (read the shown pull request again, REVIEW-1, or what another diff is of) | f5, secondary-r |
| ToggleSidePanel (hide the side panel to a strip, or show it, WORKSP-10) | secondary-alt-b |
| OpenInCode (the definitions of the caret's identifier, or the cursor's line in a code view, REVIEW-8) | f12 |
| OpenInGitHub (in any view, `Workspace` context: the selected lines at the commit, `Workspace::github_link`; `CopyGitHubLink` copies it, no key) | cmd-ctrl-b (macOS), ctrl-shift-b |
| FindReferences (the references to the caret's identifier) | shift-f12 |
| CaretLeft / CaretRight | left / right |
| ToggleSplit (a diff side by side or unified, WORKSP-8) | alt-s |
| ToggleAllFiles (a diff's files in one scroll or one at a time, WORKSP-8) | alt-a |
| ToggleWhitespace (leave out lines that differ only in whitespace, as `git diff -w`) | alt-w |
| ExtendDown / ExtendUp (select rows; shift-click too) | shift-down / shift-up |
| ClearSelection (and the caret) | escape |
| CopyRows | secondary-c |
| NewComment (on a pull request's selected rows, REVIEW-6) | alt-c |
| FindInDiff (the find bar) | secondary-f |
| FindNext / FindPrevious (wrapping; enter and shift-enter in the bar) | f3 / shift-f3 |

A step or a jump in a diff (to a change, a thread, a declaration, a problem, a match, or a line someone else asked
for) leaves the view where it is when all of what it goes to is in view: the change's rows, with the threads,
notes, and boxes under the last one. Otherwise the first row is drawn 5 rows from the top, or right under what is
over it when that is a thread (`DiffView::jump_to`, test `a_step_shows_the_whole_change_and_the_whole_thread`). The
keys that move by rows scroll only as far as it takes.

The diff's heading has arrows to the previous and next change around which one the cursor is in
(`change 2 of 5`, or how many there are when it is in none, `DiffView::change_place`).

ToggleWhitespace, or the whitespace button in the diff's heading, diffs the view's files again
with lines that differ only in whitespace taken as the same (`Diff::lines_ignoring_whitespace`),
shown as the new version has them, keeping the cursor's line; a file whose only change is
whitespace says so in place of rows (`crates/detente-gui/tests/diff.rs`).

FindInDiff (also the Edit menu's Find in File) shows a bar over the rows whose text is found in the shown file's lines as it is
typed, ignoring case unless it has an uppercase letter, or as MatchCase, MatchWholeWord, and MatchExpression (NAVIGA-5)
have it, whose buttons and keys the bars of a file, a diff, and the conflict view share (`find_bar.rs`): each match is filled, the one gone to
more, and the cursor goes to the first at or after it, with the bar saying which of how many.
FindNext and FindPrevious step from the cursor. Escape (in the bar, or in the rows with nothing
selected) closes the bar and its fills; FindNext and FindPrevious still step through what it had.
In vim mode `/` opens it and `n` and `N` step (`crates/detente-gui/tests/diff.rs`).
In a diff of several files the bar has All files, kept while the diff is open: every file's
rows are searched off the UI thread (binary, and generated and large ones not shown on request,
left out), the bar says which match of how many in how many files, and stepping past a file's
last or first match goes into the next or previous file with one. Other text stops the search
running.

A tour step's highlights mark the new version's lines in a diff as `highlight` does (AGENT-5).
`highlight` and `annotate` on a diff view mark lines of the new version of the file it shows:
their rows are filled in the style's color over their removed or added color, with a bar by the
new line number labeled on the first (`crates/detente-gui/tests/tours.rs`); they are refused for lines not in it, are listed with the window's
highlights, and `clear` removes them (`crates/detente-gui/tests/diff.rs`).
Each of the shown file's annotations is drawn below the row of its last line, with a bar in its
style and its lines; its row is not folded.
`scroll` with a `path` shows that changed file, at `lines` when given.
Where a run of removed lines is followed by as many added lines, the words that differ between
each pair are filled more (`Diff::words`); pairs with no word in common are not. Of a word of 64 bytes
or more that is mostly the same in both, only what differs is.
Unchanged rows more than 3 rows from a change, a review thread, or the comment box are folded
into one row (`Item::Fold`, runs of 4 or more) that says how many and names the declaration
the change after it is in (`declarations::in_diff`, NAVIGA-6: the innermost of the new version that
begins above it, or the last one of the file after its last change); clicking it, or going to one of its lines (by key or command), unfolds them until
another file is shown. A fold of more than 20 rows has arrows that show 20 of them at a time: up
the rows above the change below it, down those below the change above it
(`crates/detente-gui/tests/diff.rs`).
The status bar is drawn as a code view's (`chrome::status_bar`): its message and the Comment
button at the left, and at the right, with more than one file, the file's place between buttons
for PreviousFile and NextFile, then the cursor's place as a code view says it (`Ln 12, Col 5`,
the column the caret's), in red when removed and green when added, followed by `removed`,
`added`, or `was 10` when an unchanged line moved, then the file's language and line ending (`LF`
or `CRLF`) as a code view shows them (`crates/detente-gui/tests/diff.rs`).
A file chosen in the window (a click in the list, NextFile, PreviousFile, or a change key past
the file's ends) is diffed off the UI thread: the shown file stays until it is ready, the file
being loaded is marked in the list, and a later choice replaces it. A file chosen by a command
is diffed before the command answers.

ToggleSplit, or the Side by side checkbox in the diff's heading, shows the old version beside
the new: each run of removed rows beside the run of added rows after it, row for row, with the
shorter side blank; unchanged rows show on both sides. The cursor, selection, folds, notes, and
threads work by row as in the unified diff (`crates/detente-gui/tests/diff.rs`). The cursor's row, if
in view, stays where it is on the screen (test `side_by_side_keeps_the_cursors_line_where_it_is`). The choice is
the view's; views opened after it start the same way, until the app quits or the setting
`diff.side_by_side` (how views start, unified by default) changes (`crates/detente-gui/tests/diff.rs`).

ToggleAllFiles, or the button in the diff's heading, shows every listed file in one scroll
(`crates/detente-gui/src/diff/all.rs`), as every diff opens with the setting `diff.all_files`: each under a header with its path, changed line counts,
viewed mark, and, in a pull request, Comment on file. The header of the file at the top of the view
stays there, and a click on a header goes to its file. The shown file, which the cursor, keys,
commands, and the file list are about, is the one at the top after the wheel moves the view
(unless text is selected or a comment box is open in it), and else the one last clicked in or gone
to. Up and down go on past a file's ends into the next or previous one. A selection stays in one
file, and going to another file closes the new comment box, keeping its text. A file's diff is
computed off the UI thread when it comes into view, with a placeholder of about its height until
then; at most 100 beside the shown one are kept. Generated, large, and binary files are one line
in place of rows; an image is drawn, at a fixed height, read as it comes into view with those of
at most 12 files kept. Find searches all the files. The ruler is not shown. The choice
is the view's, and not kept (`crates/detente-gui/tests/diff.rs`,
`crates/detente-gui/tests/pulls.rs`).

With one file shown, the diff of the listed file after it is computed off the UI thread, so that
going on to it waits for nothing (`crates/detente-gui/src/diff/ahead.rs`). It is dropped when the
files are listed again, or the work tree's file changed since.

## WORKSP-9 Review snapshots

Marking the work tree reviewed records a snapshot: a commit of the work tree, built in a copy of
the index (which changes nothing), kept as a ref of the work tree's own. A diff from the
last snapshot to the work tree shows what changed since the user last looked, so review of an
agent's work is incremental.

Built: `Repo::mark_reviewed` and `Repo::last_reviewed` (`crates/detente-core/src/git.rs`). The
snapshot is `HEAD` when the work tree matches it, holds untracked files that are not ignored,
and is kept as
`refs/worktree/detente/reviewed` with a reflog of the earlier ones. The command `mark_reviewed`
(and the MCP tool, AGENT-8) records one, and a diff with base `reviewed` (unless a revision has
that name) is from the last snapshot (`crates/detente-gui/tests/diff.rs`). The window's
`MarkReviewed` action (secondary-alt-r, and Mark Work Tree Reviewed in the Review menu) records one for the
shown view's repository, says so in the notice bar, and lists it in the activity list.
A diff from the last snapshot is named as that (`last review..work tree`, `Since review (NAME)`,
`DiffView::since_reviewed`) and stays from the last one: when the work tree is marked again, here, by
an agent, or from the shell, it starts over from there. `ChangesSinceReviewed` (Changes Since
Reviewed) diffs that repository's work tree from the last snapshot and `ShowChanges` (Show
Changes) from `HEAD`, read off the UI thread and listed in the activity list; nothing changed
shows in the notice bar (`Workspace::show_changes`). A diff, or a folder, asked for opens behind the
tab the user went on to while it was read, which the notice bar says (`Workspace::keep_front`); of
two diffs asked for, only the later opens. `detente diff` (CLI-13) does the same from
the shell. `CompareWith` (Compare With..., or a click on the revisions in the header of a work tree
diff) lists the last commit, the last review and when it was, the repository's branches, the default one (`Repo::default_branches`)
first and then those most recently committed to, and `HEAD`'s last 50 commits, each with its date and author, in the palette's
picker (`Repo::branches`, `Repo::history`), which opens at once and says `reading...` until they are
read off the UI thread (`Workspace::palette_read`, as the lists of History, branches, and stashes);
what is typed meanwhile narrows them. Choosing one diffs the work tree from its merge base with
`HEAD` (`Repo::merge_base`).

## WORKSP-11 Appearance

- Syntax highlighting by file type (tree-sitter grammars, by the file's name such as
  `Makefile`, else its extension, else the program its `#!` line runs: `language_for` in
  `crates/detente-gui/src/lib.rs`), in every view that shows code. The languages: Bash, C, C++,
  C#, CMake, CSS, diffs, Elixir, Go, GraphQL, HTML, Java, JavaScript, JSON, Kotlin, Lua, Make,
  Markdown, PHP, Protocol Buffers, Python, Ruby, Rust, Scala, SQL, Swift, TOML, TypeScript, TSX,
  YAML, and Zig.
- Light and dark themes that follow the system setting and switch when it changes; a setting
  pins one.
- Color overrides in the settings file (WORKSP-12): theme colors (background, foreground,
  highlight styles of WORKSP-4) and syntax colors by token kind, over a built-in syntax color
  scheme the settings name per theme.
- One monospace font for the whole window at 13px, the code's, unless the settings name the
  window's and the code's fonts and sizes; and icon buttons (each with a
  tooltip) in place of words for the panels' own actions: showing and hiding the file tree and
  side panel, opening and closing every directory, refreshing, stepping through and clearing the
  activity, closing a tab or the list, and opening on GitHub.

Built: syntax highlighting, and the light and dark themes (gpui-component's defaults) chosen by
the `theme` setting, following each window's appearance when it is `system`
(`crates/detente-gui/src/settings.rs`), and color overrides per theme (`[colors.light]`,
`[colors.dark]`; WORKSP-12) laid over gpui-component's theme files. In the dark theme menus, hovers, and
pickers are a little lighter than the background, which a shadow does not set them off from. In the light theme
comments are gray (`LIGHT_COMMENT`), unless the settings color them, and the colors for what is added, a warning,
an error, and other information are dark enough to read text in (`LIGHT_STATUS`); fills of them are
lighter (`chrome::tint`). The highlight styles share
their colors with the rest of the window: `focus` is the primary color, `error` the danger
color, `added` the success color, and `removed` the red.
`syntax_scheme` names one of `detente_core::settings::schemes::SCHEMES` (`default`: the theme's
own), which colors every token kind by a fixed role table; `.syntax` colors lie over it.
The fonts are the `[font]` settings (`settings::apply_fonts`): `code_family` (the theme's
monospace family when empty) at `code_size` for code, and `family` (`code_family` when empty)
at `size` for the rest, both 13px by default. What holds the window's text (the file
tree's rows, the palette, the settings' names) is sized in rems, so it grows with `size`. Code in
Markdown is as large as its text, whatever `code_size` is.
View > Appearance > Theme... and Syntax Colors... (`ChooseTheme`, `ChooseSyntaxColors`;
`crates/detente-gui/src/appearance.rs`) list the themes, and the syntax color schemes for the
theme shown (`ChooseSyntaxColorsOf`, in the settings tab, for either), those made for its
background first, in the palette, on the one in use. The
highlighted theme or scheme shows at once, without the file being written
(`settings::preview`); closing the list without choosing shows the settings' again, as the
file then has them.
View > Appearance > Code Font..., Code Font Size..., Window Font..., and Window Font Size...
(`ChooseCodeFont`, `ChooseCodeFontSize`, `ChooseWindowFont`, `ChooseWindowFontSize`) list the
installed families, the default first, or the sizes
8 to 32 the same way, the highlighted family in its own font. A choice is
written to the settings file (`detente_core::settings::write_choice`), which keeps its comments and
the rest as they are, and takes effect at once; a size ends the zoom. A file whose settings
cannot be read is left alone, and the window says why.
`ZoomIn`, `ZoomOut`, and `ResetZoom` (`settings::zoom`) add a number of points to both sizes for
the rest of the run, kept between 6 and 72, and 0 again. The icons
are Lucide's from gpui-kit, with those outside its default set embedded by
`crates/detente-gui/src/assets.rs`, whose test loads every icon drawn.
Tabs show an icon of what they hold (`workspace::tab_icon`), mark the shown tab with a line
along its top (as the focused one of several panes is, whose text stays level with the others'),
and show their close button only on the shown tab or under the mouse; code and
diff views head with their path as a breadcrumb (without room for all its directories, the end of them
after an ellipsis) and their revision as a chip
(`crates/detente-gui/src/chrome.rs`).

## WORKSP-12 Settings and key bindings

Settings live in `$XDG_CONFIG_HOME/detente/config.toml` (`~/.config/detente/config.toml`
without it) and apply when the file changes, without a restart. They hold the theme and color
overrides (WORKSP-11), whether the agent may raise windows and move them while they are in use
(WORKSP-7), and key bindings.

The app menu's Settings (`ShowSettings`) shows them in a tab, one per window, in sections that a list
beside them scrolls to and marks the one at the top of (`ShowGitHubSettings`, as the login over the
pull requests, goes to GitHub's) (`crates/detente-gui/src/settings_view.rs`). A row
(`settings_view/rows.rs`) is a setting's name, with its key in the file on hover, its control, and
what it does. One the file changes has a bar beside it and a Default button, unless its control
gives the default as easily. `FindSetting` (secondary-f) goes to a box that keeps the rows with each
word typed in their name, key, description, or section, and Changed keeps those the file changes.
The rows are: the theme; syntax colors and fonts, each on a button that opens its list; font sizes,
with buttons for a pixel more or less; switches for vim mode, relative line numbers, wrapping,
restoring tabs, raising, following, the notifications, side by side diffs, all files in one scroll,
reading ahead, pictures, ssh for clones, language servers, and the check for updates; where the GitHub token comes from, and the display server;
boxes for the texts (`Text`), each written with enter, once another place has the focus, or as the tab,
its window, or the app closes (`settings_view/fields.rs`, `Workspace::write_settings`); and the GitHub Enterprise hosts and the repositories with a test
command of their own, which are added, changed, and removed. Each language's server
(`settings_view/servers.rs`) has a box for its command, typed as in a shell, and Settings..., which
opens a box of its `[lsp.settings.NAME]` table as TOML (`server_settings`), comments included; it is
not saved over settings the file was given since. Closing saves it too, and asks about one that can not be
written, as about a text that was refused. The programs of `lsp.dont_ask` are listed, each
with Offer Again, and the searches of `github.searches`, each with Remove. The theme's colors, and with Colors by token kind the syntax ones, have a picker
and a box of the color's hex for each theme (`settings_view/colors.rs`); an empty box shows the
theme's own, and a picker's color is written once it is left alone for 200 ms. The file's key
bindings are listed (`settings_view/keys.rs`), and those of the defaults and the actions without
keys that a box finds by action, keys, or context. Change and Add Keys take the keys pressed
(Record) or typed, and the context, and say what the keys did before; Unbind has a default do
nothing (`""`), as changing one does with its old keys, and Remove takes out what the file says. A
text that cannot be one is not written, and why is said under its box. Open File opens the file. The file stays the source: a change is
written to it, on the line where the sample has the setting commented out, keeping the rest and
its comments (`Choice`, `write_choice`), replacing it in one step and following a link to it, and the tab shows the file's edits, but not over what is
being typed. While the file does not parse, the tab shows why and offers no changes
(`crates/detente-gui/tests/settings.rs`). The docs' settings page names every setting, which a
test checks.

The command palette (`CommandPalette`, secondary-shift-p; `crates/detente-gui/src/palette.rs`,
`detente_core::palette`) lists the actions taken where the keys were, by the shown view, or by the
window (`detente::` actions, the editor's that are in a menu, and `vim::` ones with vim mode on),
titled as in the menus, else from their names (`MoveTabToNextPane` is "Move Tab to Next Pane"), a line
each (only those in view are laid out), with their menu and the binding that wins there. The first sentence of the chosen one's
documentation is below the list.
Typing ranks them: the title that is the text or acts on it ("Toggle Blame" for `blame`), then
titles starting with it, having each of its words, having words that start with them, holding them
within others, and last with each
word's characters in order, near each other or at the starts of words, closest first; the ones used
lately lead among equals. An action's own
name and its menu's are searched too, after titles that match as well (`rank_also`), and after all
of these come the commands whose documentation has the words (`rank_docs`). When no command is named with
the words, a last entry finds them in the settings (`FindSettings`). Enter or a
click gives the keys back and runs the action there; escape or a click outside gives them back.

While the keys typed start a sequence, a box at the window's bottom right lists the keys that can
follow in the focused context and their actions' titles (`Workspace::key_hint`, from the window's
pending input). The docs' key page (`docs/src/keys.md`) is written from the default keymap
(`keys::markdown`, `key_bindings_for` on each platform) and a test fails when it is not current;
`detente config keys` prints the defaults on this platform (`keys::text`) and the settings file's
`[keys]`; both list the actions without a default key last (`keys::without_keys`); Help > Key Bindings (`OpenKeyBindings`) opens the page.

Key bindings map keystrokes, including multi-key sequences (`g g`, `] a`), to actions, per
context (code view, conflicts, picker). The defaults are the bindings of CONFLI-4 and NAVIGA-*;
the settings file adds, replaces, or removes any of them. Letters in a diff, alone or with alt, are
bound in `DiffRows`, which it has only while no box in it has the focus. On macOS, where Option types
characters, alt with a letter, digit, or mark is bound only where nothing is typed
(`crates/detente-gui/tests/keys.rs`). Enter presses the button that has the
focus (tab reaches them), in every view, and acts on the selected row only from the rows or a box.

A vim mode, off by default and turned on by a setting, makes code views modal:

- Normal mode: movement (`h j k l`, `w b e`, `0 ^ $`, `gg G`, counts, `ctrl-d ctrl-u`,
  `{ }`, `%`), search (`/ ? n N * #`), marks, and jumps, with `ctrl-o ctrl-i` as back and
  forward (WORKSP-6), and `gd` as go to definition (NAVIGA-1). The cursor is a block over
  the character it is on (as wide as a space at a line's end), in the foreground color with
  the character in the background color, while the view has the focus; insert mode has the
  editor's bar.
- Visual and visual line mode select ranges (the selection of WORKSP-5).
- Insert mode edits work tree files (NAVIGA-9); other revisions stay read-only.

Every vim motion and command is an action, so the settings file rebinds them like any other.

Built (`detente_core::settings`, `crates/detente-gui/src/settings.rs`; tests there and in
`crates/detente-gui/tests/settings.rs`): the file (or the one `DETENTE_CONFIG` names), read at
start and again within a second of changing; a missing file is the defaults, and a file that
does not parse, or has a key it does not know, keeps the settings in effect.
`detente config edit`, and in the app `OpenSettings` (detente > Open Settings File), which
opens the file in the system's editor, start a missing file as `detente_core::settings::SAMPLE`
(`settings::start_file`), which has every key commented out. Keys:

```toml
theme = "system"  # or "light", "dark"
raise = true      # false: the agent's windows ask for attention instead of coming forward
follow_agent = true  # false: the agent's moves wait while you are using the window
notify = { agent = true, checks = true, reviews = true }  # desktop notifications; WORKSP-7
vim = false       # true: code views are modal, with vim's keys
relative_line_numbers = false  # true: lines are numbered from the cursor's (WORKSP-3)
wrap_lines = true # false: code views scroll long lines sideways (WORKSP-3)
close_brackets = true # false: typing an opening bracket or a quote adds no closing one (WORKSP-3)
tab_width = 4     # columns between the tab stops of code, 1 to 16 (WORKSP-3)
restore_tabs = true  # false: opening a repository does not bring back its tabs (WORKSP-1)
display = "auto"  # Linux, read at start: "wayland", "x11", or X11 on GNOME while raise is on
socket = ""       # the app's socket, read at start; "": the default place (ARCH-6)

[github]
token = "auto"    # or "gh", "env", "keychain" (`detente auth set-token`); ARCH-3
token_env = "GITHUB_TOKEN"
read_ahead = true # false: pull requests asking for review are read only when opened; REVIEW-1
avatars = true    # false: a letter in place of the pictures of accounts on github.com; REVIEW-1
searches = []     # searches of pull requests kept beside For You's choices; REVIEW-1

[lsp]             # language servers (NAVIGA-8)
enabled = true    # false: none; definitions and references are searched for by name
dont_ask = []     # programs not installed that are not offered to install (ARCH-4)

[lsp.settings.rust]  # the language server's configuration, a table passed as JSON
rust-analyzer.check.command = "clippy"

[lsp.servers]     # by language (`detente_core::lsp::LANGUAGES`) in place of its default
rust = ["rust-analyzer"]
python = []       # an empty command: no server

[colors.dark]     # or colors.light; each color is #rgb, #rrggbb, or #rrggbbaa
background = "#1e1e2e"
foreground = "#cdd6f4"
focus = "#89b4fa"   # and info, warning, error, added, removed

[colors.dark.syntax]  # by token kind (`detente_core::settings::SYNTAX_KINDS`)
keyword = "#cba6f7"
string = "#a6e3a1"

[keys.Diff]       # by key context: Workspace, Code, Conflicts, ResultEditor, Diff, Picker,
                  # VimNormal, VimVisual, VimInsert, VimSearch, VimDiff, or global
j = "LineDown"    # an action of `actions!` in `crates/detente-gui/src/lib.rs`, or `namespace::Name`
k = "LineUp"
down = ""         # removes the bindings of these keys in this context
```

A color that is not a color, a token kind that is not one, or a language without a server in
`LANGUAGES`, is an error like an unknown key. Server settings apply to servers started after
they change.
A key binding that cannot be made (an unknown action, keystroke, or context) is skipped; the
others apply. Key bindings from the file take precedence over the defaults in the
same context, and when the file changes they replace the ones it made before. `<leader>` in a
binding's keys stands for the setting `leader` (`\` by default; `settings::with_leader`). What in
the file could not be put in effect (a file that does not parse, bindings not made, fonts not
installed; `settings::error`) shows in a bar over the window with a button to open the file,
until dismissed or the error changes (`crates/detente-gui/tests/settings.rs`).

Vim mode (`detente_core::vim` for where motions go, `crates/detente-gui/src/vim.rs`; tests there
and in `crates/detente-gui/tests/code.rs`): with `vim = true` a code view is in normal mode,
where keys type nothing, and its status line names the mode. Normal mode has `h j k l`,
`w b e ge`, `W B E gE` (runs of non-blank characters), `f F t T` with `; ,` to repeat them,
`H M L` (lines in view), `0 ^ $`, `+ - _` (the first character that is not blank of the next line,
the previous one, or the cursor's), `|` (the count's character), `gg`, `G`, `{ }`, `( )` (sentences, as
vim has them), `%`, `ctrl-d ctrl-u` (scroll half the lines in
view, or the count, and move the cursor by as many), `ctrl-e ctrl-y` (scroll a line, or the count, moving the cursor only to keep it in
view), `zt zz zb` (scroll the cursor's line to the view's top, middle, or bottom), `gv` (the last
visual selection), and counts (`3w`, `12G`). Searches, marks, and `H M L` are motions an operator
covers to (`d/x`, `` y`a ``, `d'a` and `dL` by whole lines; `vim::span_range`), and `gn` and `gN` take the
match at or beside the cursor (`vim::match_near`), or select it with no operator; `i` and `a` enter insert mode in a work tree file, and escape returns.
In a list of places over the text (results, definitions, a peek) `j` and `k` go down and up; what is typed in
the finder's box, the find bar, and the other boxes is text (`vim::PICKER_CONTEXT`).
`zc zo za` close, open, and toggle the innermost fold around the cursor, leaving the cursor on
the line left showing, and `zM zR` close and open every fold; a motion, search, or jump landing
in a closed fold opens it. The result editor has no folds.
`gd` and `ctrl-]` go to the definition and `K` shows the hover (NAVIGA-7); `gg`, `G`, `{ }`, `( )`, and `%` are jumps, which `ctrl-o` goes back to and
`ctrl-i` forward again, in the view's back and forward lists (NAVIGA-3). `gf` opens the file named at the cursor, from the
repository's root or the shown file's directory, at the line after its name (`vim::file_at`). The actions are in the `vim` namespace (`vim::NextWord`), bound
in the `VimNormal` context.

Text objects include `ip ap` (whole lines) and `it at` (`vim::Object::{Paragraph, Tag}`). `:`
opens a box for an ex command (`vim::parse_ex`): a line number, `w` (save), `q` (close the tab,
refused with unsaved edits, and with those of a file navigated away from showing that one in its
place), `q!` (drop them and close), `w!` and `wq!` (over a change on disk), `wq` and `x`, `wa`, `qa`,
`qa!`, `wqa`, and `xa` (every file of the window, which `q` closes as its close button does:
`Workspace::all_files`), `noh`, `e` (read the
file from disk again; with unsaved edits only `e!`, which drops them), `e PATH` (open a file, as
the file tree does), `sp` and `vs` (the file, or `PATH`, in a new pane below or to the right;
`PATH` is from the repository's root, else from the shown file's directory, and the result editor
refuses all three), and
`[range]s/pattern/replacement/[gic]` (`vim::substitutions`; ranges `%`, `.`, `$`, numbers, marks
(`'a`), and `'<,'>`, which `:` in a visual mode starts with, each with offsets (`.+3`, `'a-1`) that must
stay in the file; one alone goes to its line; `s` alone, `&&`, `&`, and `g&` do the last one again; with `c` it asks at each match, selected and in
view, and stops once something else changed the text: `CodeView::vim_answer`). On such ranges too are `d` and `y` (with a register), `>` and `<`, `j`, `m` and `t` (`vim::put_lines`),
`sort[!] [niu]` (`vim::sort_lines`), and `g/pattern/d` and `v/pattern/d` (`vim::delete_matching`). `u` and `red`, `bn` and `bp`, and `bd` and `clo` do what
`u`, `ctrl-r`, `gt`, `gT`, and `:q` do. A command's name may be cut short as vim takes it (`vim::names`).
In the box of a command or a search up and down go through what was entered before, tab completes a command's
file, and `ctrl-r` puts in a register or, with `ctrl-w` after it, the word at the cursor
(`crates/detente-gui/src/vim/typed.rs`). `ctrl-o` in insert mode runs one normal mode
command and returns to insert mode. `gc` (`gcc`) comments lines out or back in by the file's
extension (`vim::comment_style`, `vim::toggle_comment`), and `=` (`==`) indents lines from the
line above and their brackets (`vim::reindent`). `q` and a register records the keys typed in
files and their search boxes until `q`; `@` plays them, `@@` the last played: each key once what the
one before did is done, in the file shown by then, until a command fails or another view has the
focus (`vim::Shared`). What was entered, the registers, macros, the last change
and search, and marks of uppercase letters are kept for all files and windows (`vim::Shared`). `ctrl-v` enters
block visual mode: the editor shows the cursor alone and the block's columns on each line are
filled (`vim::block_ranges`); operators work per line, `I` and `A` repeat what is typed in the
first line on the others.

Vim's keys come before the window's and the editor's: `ctrl-f` and `ctrl-b` scroll a page (the
lines in view less two, or the count's pages, leaving the cursor on the first line in view, or on the
last on the way up, and at the file's end on its last line; in a diff view, a page of rows), and `ctrl-w`
waits for a window command (`h j k l` and the arrows the pane on that side, WORKSP-2, `W` and `w ctrl-w` the previous
and next pane, `v` and `s` SplitFileRight and SplitFileDown, `c` and `q` close the tab) and alone does nothing. These,
`ctrl-^` (ShowPrevious), `ctrl-o` and `ctrl-i`, and `gt gT` work in normal mode and wherever no text is typed
(`Vim && !Input`). `ZZ` and `ZQ` are `:x` and `:q!`. `ctrl-[` does what escape does, in every mode of a code view and in its boxes
(`VimSearch`). In insert mode `ctrl-w` deletes the word before the cursor, `ctrl-u` the line before
it, and `ctrl-h` a character, `ctrl-t` and `ctrl-d` indent the line a level more and less
(`vim::shift_line`), and `ctrl-r` and a register types its text, in replace mode over the
characters there (`CodeView::vim_insert_register`).

Normal mode edits a work tree file with `x` and `X` (as `dl` and `dh`), `s` and `S` (as `cl` and
`cc`), `r` and a character (replacing the count's characters), `o` and `O` (a line below or above,
indented as the cursor's), `A` and `I` (insert at the line's end or first non-blank), and `J`
(join lines with one space; `vim::join`). `u` undoes a change and `ctrl-r` redoes it, as many as
the count. What is typed after `i a I A gi o O` with a count goes in that many times on escape, unless
the cursor was moved (`CodeView::vim_insert_times_done`). A change is what the text became from one key typed in plain normal mode to the next,
so `cw` and the text typed after it undo together (`vim::change`). Vim keeps this history itself,
since the editor's replays only while it is editable. `.` types the last change's keys again,
a count taking the place of theirs (`vim::with_count`); keys that changed nothing, and `u`, do not replace it. On a revision's file
these keys change nothing and say it is read-only.

`/` and `?` open a box to type a search in (enter searches, escape leaves), `n` and `N` repeat
it, and `*` and `#` search for the word at the cursor as a whole word, as written. What is typed
is a regular expression (the `regex` crate's syntax, `^` and `$` at each line's start and end;
`vim::search_pattern`), and one that is not says why in the status line. Case counts; searches
go around the file's ends and are jumps. After a search its matches are filled in the file,
around the rows in view in a large one; they follow edits and the next search, and `:noh` hides
them until then or `n` (`crates/detente-gui/tests/code.rs`). `:s`'s pattern is the last search, and an
empty one takes the last search's, after `*` and `#` the word as a whole one.
While a search is typed (`CodeView::vim_search_typed`) its matches are filled, the one it would go
to more, and the view scrolls to that one; the cursor stays, and leaving the box, or a search with
no match, scrolls back. Beside the box is which match it is of how many (`vim::match_place`),
`not found`, or what is wrong with the expression. The status line says the place after a search
too, and when it went around the file's end or start.

`v` and `V` enter the visual and visual line modes, where the motions and searches move one end
of the editor's selection (the selection of WORKSP-5), from the cursor's character or line when
the mode began. The view scrolls with the end that moves. The same key or escape leaves the mode;
so does a click or a move elsewhere. These modes have the `VimVisual` key context beside `VimNormal`.

`m` and a letter set a mark at the cursor; `` ` `` and the letter go to it, and `'` to its line's
first character that is not blank. A lowercase letter's is in its file and view, an uppercase one's in the repository, from
any of its views (one in another file shows that file), and going to one is a jump. They follow the edits made around them. `'` and `` ` `` in place of the letter go to
where the last jump in the file was made from. `]a` and `[a` step through the
agent's activity (WORKSP-10), and `]d` and `[d` through the problems (NAVIGA-10).

In the visual modes `o` moves the cursor to the selection's other end, and `y` copies the
selection to the clipboard and returns to normal mode; in normal mode `yy` and `Y` copy the
cursor's line (and with a count, that many lines).

On a work tree file, `d` deletes and `c` changes (deletes, then enters insert mode) what the
motion typed after it covers: `j k gg G + - _` cover whole lines, `e $ %` the character they end on,
and the others stop before it; `w` stops at its line's end, and `cw` on a word is `ce`. `dd`
and `cc` cover the cursor's line (`cc` keeps its line break), `D` and `C` the rest of the
line, and in the visual modes `d` and `c` cover the selection, `D C X Y S R` its lines (of a block,
`X` and `Y` the block, `D` and `C` to its lines' ends; `CodeView::vim_operate_lines`), `r` and `J` its
characters and lines. A count before the operator and
one after multiply. What they remove is copied to the clipboard and kept in the unnamed
register. On a revision's file they do nothing and say it is read-only.

The other operators cover a motion the same way: `y` copies (`yy` the line, and on a revision's
file too), `>` and `<` indent and outdent the lines covered by one level (the file's: a tab, or
its least indentation from 2 to 8 spaces, else 4; empty lines stay empty; `>>` and `<<` the
line), and `gu`, `gU`, and `g~` lowercase, uppercase, and swap the case (`guu`, `gUU`, `g~~` the
line). In the visual modes `>`, `<`, `u`, `U`, and `~` work on the selection; in normal mode `~`
swaps the case of the cursor's character (and the count's) and moves past. While an operator
waits the view has the `VimOperator` key context, and while `gc` does `VimComment` too. A key that is
no motion, text object, operator, or count then ends the operator and does nothing itself, unless it
is the window's or the editor's own (`ctrl-g`); so does each key of a sequence that is no command
(`gx`; `CodeView::vim_refuses`), which gpui would otherwise type one by one. The first keys of a sequence
wait for the rest without a time limit (`CodeView::vim_wait`), unless they are a command too. Text objects, after an operator or in a
visual mode (which selects them): `iw` and `aw` (a word, run of punctuation, or blanks; `aw` with
the blanks after, else before, or on a blank with the word after; as many as the count, over line ends
too), `iW` and `aW` (the same with punctuation in the word), `i" a" i' a' i` a`` (the string around the cursor in its line,
else the next; inside, or with its quotes and the blanks after it, else before; `2i"` with its quotes), and `i( a( ib ab`, `i{ a{ iB aB`, `i[ a[`, and
`i< a<` (the brackets around the cursor, nested, the count's pair out, else the next after it; inside, or
with them; `vim::object_range`). A count that cannot be met fails (`vim::motion_fails`), and a deletion over
more than a line that leaves only blanks takes whole lines (`vim::motion_range`, `vim::operator_object`). In a visual mode with more than a character selected `iw aw` take the next words
too, with more than a line `ip ap` the next paragraphs, and `a(` and `at` selected the ones around them
(`vim::select_object`).

`p` and `P` put a register's text after and at the cursor, or below and above its line for whole
lines, as many times as the count; in a visual mode `p` replaces the selection, as does `P`, which
keeps the register (`vim::paste`,
`CodeView::vim_put`). The register is the unnamed one, or the clipboard's text when something
else put it there since; `"` and a letter pick another for the next command: `a` to `z`
(a capital appends), `0` for the last yank, `+` and `*` for the clipboard, `_` for none.

Diff views take vim's keys too, while the view itself has the focus (not its filter or a
comment box): `j k` move a row, `h l` the caret, `J K` extend the selection, `ctrl-d ctrl-u` a
page, `gg G` to the first and last row, or `G` with a count to that line of the new version, `]c [c` to the next and
previous change, `]f [f` to the next and previous file, `]d [d` through the problems, `]a [a` through the activity, `gd` to the
definition, and `y` copies the selected rows, or the cursor's. `w b 0 ^ $` move the caret, over the rows' ends too for the first two,
`{ }` go to the empty rows, `* #` find the caret's word as a whole one, until something else is typed in the bar, `V` selects rows as the cursor moves until it, escape, or `y`, and
`ctrl-e ctrl-y`, `zz zt zb`, and `H M L` are as in a file. Counts go with those that move, select, and scroll by rows
(`crates/detente-gui/src/diff/motions.rs`). `v` still marks a file viewed. Enter in the find bar gives the rows the keys, for
`n` and `N`. Their key context is `VimDiff` beside `Diff`.

The commit graph and a rebase's page (GITOPS-8) have the `VimList` context while the list has the keys: `j k`, `gg G`, and
`ctrl-d ctrl-u` move, `/` searches the commits, and `J K` move a commit of the rebase. In the file tree (WORKSP-13)
`ctrl-d` and `ctrl-u` move half a page and `/` opens the search everywhere. Tests in `crates/detente-gui/tests/vim.rs`.

Searches and marks are motions for an operator too: `d/text` deletes up to what the search
finds, and `d'a` the lines to mark `a` (`crates/detente-gui/tests/code.rs`). The conflict view
takes vim keys of its own (CONFLI-4, `VimConflicts`).

## WORKSP-15 Activity indicator

A call to GitHub, or a git command that uses the network, says it is under way: a spinner
with a short label ("Reading o/r#7 from GitHub...", "Fetching the commits of #7...",
"Posting comment...", "Sending review...", "Reading the log...") shows at the foot of the
window, at its left, once the call has lasted 150 ms, and stays at least 300 ms so it can be
read. With several under way the newest is said, but for one that has a Cancel, which stays until it ends or is
cancelled. Reads the app makes of itself (the lists
read again in the background) say nothing.

A fetch or push adds how far it is, from git's progress (`45%, 12 MiB`), also in the place of
the diff of a pull request that opens. After 5 s a wait adds for how long it has lasted, and has
a Cancel when it can be ended: a read, which then fails with "cancelled" (a pull request offers
Try again), or the git command of a push or of merging the base, which says "stopping" until it has. Cancel ends
the wait it is beside, and no other (`busy::Id`). Nothing that was sent to GitHub
is given up on, as it may have been done. After 30 s without a sign of progress it says that the
connection may be down.

A list, issue, conversation, or list of threads read for the first time shows grey rows where
its content will be.

A commit says so in the box its message is in (GITOPS-2), with its Cancel, and not at the foot of the window
while that is in view.

Built (`crates/detente-gui/src/busy.rs`; tests there and in `crates/detente-gui/tests/busy.rs`):
`busy::spawn(label, cx, work)` runs `work` as `background_spawn` does and shows `label` while
it lasts, `busy::read` does so for a read that can be cancelled, and `busy::transfer` for work
whose git command can be; `busy::start` gives a guard for work made of several steps, and `busy::steps` is
`transfer` for work that quitting waits for (GITOPS-5). Every call
to GitHub and git command to a remote goes through them, except those the app makes of itself.
`detente_core::wait::Wait` is what they share with the thread that works: `Repo::git_transfer`
says git's progress there, and ends git when it is cancelled. `busy::placeholder` draws the
grey rows.

The button pressed to send something shows a spinner until it is done, and those beside it
take no clicks (`DiffView::pressed` and `pending`); a command from an agent shows on none.

None of these may run on the thread that draws: a request to GitHub, `gh auth token`, a
keychain read, or a git command to a remote panics there in a debug build
(`detente_core::ui_thread`), which the acceptance suite runs. `ssh -G`, which reads ssh's
configuration here and is asked once for each host alias, may.

## WORKSP-16 Updates

Help > "Check for Updates..." (`CheckForUpdates`) opens a panel over the window that asks GitHub
for the releases (without a token) and shows the version running, the latest one, and the notes
of each release between them, or says there is no newer one. The app looks on its own 10 s after
it starts and then once a day (`update.json` beside `recent.json` keeps when), and opens the panel
in the window in front only for a newer release, without taking the keys from what is being typed.
A check that fails is made again after an hour and says nothing. `[update] check = false`
(WORKSP-12) turns it off, and a build between releases (`-dev`) does not look on its own.

Ignore closes the panel, which does not open on its own again for that version or an older one.
Later or Escape closes it until the next day, Escape also when it has not the keys. Update
installs the latest release the way detente was installed (`detente_core::update::Install`, told by where the executable is):

- Homebrew's formula or cask: `brew update`, then `brew upgrade`. When the version is not there
  yet, it says so.
- `cargo install`: nothing is run. The panel shows the command, with a button to copy it.
- `Detente.app`, or an executable on its own: the release's file for the machine is downloaded
  beside it, checked against the SHA-256 GitHub lists, unpacked, and run with `--version`; only
  one that runs and is that version is renamed into place. A failure leaves the old one.

`detente update` (CLI-18) does the same from a terminal, and runs cargo too.

`scripts/install.sh`, which the docs give as the one-line install, puts the latest release's binary
in `~/.local/bin` with the same checks (`xtask/tests/install_sh.rs`).

Then Restart quits, asking about unsaved work as Quit does, and starts the new version on the
repositories the windows are on, with their tabs (WORKSP-1): once the old one has ended, the app is started
without a window, then told to open each. Later leaves it for the next start.

Built (`crates/detente-core/src/update.rs`, `crates/detente-gui/src/update.rs`; tests in the
former and in `crates/detente-gui/tests/update.rs`). Not verified on a Mac: the
cask's upgrade.

## WORKSP-17 Links

A pull request, issue, GitHub Actions run, commit, comparison, file, or repository opens from a link.

Built: `detente_core::links` parses `detente://pr/[HOST/]OWNER/NAME/N`,
`detente://issue/`, `detente://run/`, and `detente://commit/` with the same and a number, an id, or
a SHA, `detente://open?repo=[HOST/]OWNER/NAME&path=PATH&line=N[-M]&rev=REV`, the same with
`compare=A...B` (or `A..B`) in place of a path, GitHub's URLs of those, of a file (`/blob/`), and of a repository, and what `detente review` takes. A name that is not
one GitHub gives, a path out of the repository or into `.git`, and a revision that git would read
as an option or a range are refused, as any page can have such a link. In GitHub's links a
branch's name can have `/` in it, so each split of it and the path is tried against the revisions
here (`Repo::place_of`); the branch checked out is the work tree, and a revision not here shows
the work tree's file and says so. A commit that is not here is fetched by its SHA. A comparison
shows the diff from where the two parted (`A..B`: from A as it is); a tag or a branch of one that is
not here is fetched, under the name a fetch of all gives it (`Repo::compared`).

A link to a pull request or an issue may name a comment as GitHub's do (`#issuecomment-N`,
`#pullrequestreview-N`, `#discussion_rN`, or `/files#rN`; `Link::comment`). Once it is read, which it
is again when it is not among those shown, one on lines shows its thread in the diff, and another is
marked in the conversation or the issue's tab and held at the top until the user scrolls
(`comments::LedTo`). One that is not there is said to be gone.

`Workspace::follow_link` opens it in the window from the first folder with a remote of the
repository: the one shown, for `detente LINK` the one it is run in (`Command::Start`'s `from`), those
opened lately, then the clone (REVIEW-11). With none, an issue and a run open of a stand-in for it: an
empty repository with only its remote, in the cache directory (`detente_core::stand_in`). Their tabs
work as others do, are not of the repository the window shows, and an issue's names its repository, as
those of pull requests do when a pane has some of more than one (`workspace::pull_hints`). It opens
behind a tab the user went on to while it was looked for, or behind the one shown when another link
was asked for since (`Workspace::keep_front`).
For anything else the notice bar offers to clone it or to open its page; nothing is cloned without
that click. For one clicked in a text (`links::OpenPage`) the page opens in the browser instead. OpenLink
(secondary-k secondary-l) and the command palette list a typed link as `Open o/n#12`. The macOS
bundle registers the scheme (`CFBundleURLTypes`), `detente install-desktop` does on Linux (CLI-15), and `detente LINK` hands one to the running
app; both use the window in front (`crates/detente-gui/src/links.rs`,
`crates/detente-gui/tests/links.rs`).

## WORKSP-18 File operations

The file tree makes, renames, copies, moves, and trashes the files of the work tree it lists.

Built: NewFile, NewFolder, RenameFile, DuplicateFile, and TrashFile, in a row's right-click menu
(which gives the tree the keys), the File menu, and the command palette. They are of the row at the
tree's cursor when the tree has the keys, else of the shown file. The first four ask for a path from the
repository's root in the palette, with the start of one typed (the directory for a new file, the
file's own path to rename it, a free `NAME copy.EXT` for a copy). A character of it that draws nothing, reorders
the text, or breaks the line is its number, there and wherever a name shows (`[U+000A]`: `invisible::name`), and
one left in what is typed over it is that character (`files::typed_over`). A path that ends in `/` makes no entry, but
for a new folder's, and
one that something is at, in a file, out of the repository, or into `.git` one that says so and cannot be
chosen. Enter leaves the palette open while there is nothing to choose, here as in its other lists. TrashFile asks to confirm, as does a row dragged onto a directory, or onto a
file for the directory it is in, or beside the rows for the root (`Workspace::drop_file`),
which gives the tree the keys.

What is asked for is done in the work tree listed when it was asked (`ChangeFiles::root`), and the
question names that repository when the window shows others too. `Workspace::change_files` makes the
change off the UI thread (`detente_core::files`), making the
directories a path needs and refusing one something is at, a change of case aside. The tree then
lists the files again with its cursor on what was made and the directories open that were; a new
directory is listed while it is empty, though git knows no file in it, until the tree shows
another repository. A new file or copy opens, code views of a file moved show it at its new path
with their cursor kept, and those of one trashed close. What every view of the work tree keeps of the file
goes along: the places to go back to, vim's marks and changes, and the results last listed
(`code::follow_paths`). A file with unsaved edits in a code view
is neither moved nor trashed. Nothing is staged, so a tracked file moved is listed as deleted
where it was. The trash is `NSFileManager`'s on macOS, else that of the freedesktop.org Trash
specification: the user's, or on another file system the one at its top directory
(`crates/detente-gui/src/files.rs`, `crates/detente-gui/tests/files.rs`).

| Action | Keys, in the tree | With vim mode |
|--------|-------------------|---------------|
| NewFile / NewFolder | | a / shift-a |
| RenameFile | f2 | r |
| TrashFile | delete, secondary-backspace | d |

## WORKSP-19 The user's editor and terminal

The shown file can be opened in the user's own editor at the cursor's line, and a terminal at the
shown repository or a folder of it.

Built: Open in Your Editor (OpenInEditor; File menu, and the right-click menus of a file, a diff, and
the file tree) runs the setting `editor`, else `$VISUAL`, else `$EDITOR`, with the file and the line as
the editors known take it (`editor::opening`: `+LINE FILE`, `FILE:LINE`, `-g FILE:LINE`, or a flag),
or where `{file}` and `{line}` say. Another one gets the file alone. It runs by the shell in the
repository's directory. One known to have no window of its own (vim, nano, helix, `emacs -nw`) runs in
the terminal of `[agent] terminal`, which closes with it. What the other editor shows otherwise than
the view does is said: edits not saved here, or a revision, for which the work tree's file opens. With no
editor named, or one that ends with an error within 2 seconds, that is said (`editor::run`).

Open Terminal Here (OpenTerminal; File menu, and a folder's right-click menu in the file tree) opens
that terminal with the user's shell (`terminal::shell`) (`crates/detente-gui/src/your_editor.rs`,
`crates/detente-gui/tests/start_agent.rs`).
