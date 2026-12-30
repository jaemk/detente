# Conflict Resolution

Resolving the unmerged files of a merge, rebase, cherry-pick, or revert. Tests:
`crates/detente-core/src/merge.rs`, `crates/detente-core/src/conflict.rs`,
`crates/detente/tests/resolve.rs`.

## CONFLI-1 Conflict list

The conflict view, a workspace tab (WORKSP-3), lists the unmerged files with each one's state (conflicts left, resolved, or a
non-text conflict, CONFLI-7) and names the operation in progress with Continue and Abort
actions (GITOPS-6). A file's row has its whole path in its tooltip. The list's right edge is
dragged to resize it, between 120 pixels and what leaves the columns 320 (`conflicts_width` in
the layout, WORKSP-1). In a narrow view the chip naming what settled a conflict is under its result, and
a region that was none has no chip. The list is read again after Continue, Skip, and Abort, and when the index
changes on disk (checked each second, and before an agent command for the view): a file no
longer unmerged that the view did not stage was added with git and leaves the list; a file whose
versions changed is read again and loses its choices; other files keep theirs, also when a branch
at a side's commit is renamed or moved, which only names the side anew; new ones are added
at the end. One the view staged stays, also when a conflict of it was opened again, until something
else is staged for it. When the operation, or a side's commit, changed, the files are replaced and
the status says the operation ended or moved on outside the view, or, when there was none
before, names what was started (`merge of price-rework: 9 conflicts left`). An operation that
ended (continued, skipped, aborted, or outside the view) with no file left to resolve replaces
the columns, list, and toolbar with a page saying how, with Close tab, which enter does too, and Commit Graph
(`ConflictView::ended`). ShowConflicts (Conflicts menu) shows the tab, or opens it, for the repository shown, in the window that
has it when another does (`Workspace::conflicts_elsewhere`), and
says so when nothing is in conflict; ReopenTab (WORKSP-2) opens it again too. A file whose result is being
edited is left until the edit ends (`crates/detente-gui/tests/conflicts.rs`).

## CONFLI-2 Three-way view

A file opens as three panes: ours, the result, and theirs, with changes against the base
highlighted in each. The base can be shown as a fourth pane. The result pane is editable
(NAVIGA-9). Conflicting regions are linked across panes and scroll together.

Built as three aligned columns of one scrolling list, a row per region (CONFLI-4), or per 40 lines
of a changed one, so that only what is near the view is laid out (ARCH-5,
`crates/detente-gui/src/conflicts/rows.rs`), with each
conflict's result editable (EditResult). The ours and theirs headings name their side
(`Repo::side_names`): the branch checked out, or the commit when detached; and the branch (local,
else remote, as a pull's `origin/main`) at the commit being merged, picked, or reverted, or else
that commit's short id and subject; `your stash: MESSAGE` for a stash applied. In a rebase ours is
`onto NAME` and theirs `your commit 2 of 4: SUBJECT`. Named again after each step; a name too long
for its heading is cut, and its tooltip has it whole. Each column is highlighted by the file's language as
one text, an open conflict's result taking our side, so each cell is parsed in the context of
the whole file (`ConflictView::highlight`, again only when the column's text or the theme
changes; `conflicts::display_styles` keeps the styles of the lines collapsed unchanged text
shows). In each region that is not unchanged text, what ours and theirs changed from the base
is filled, ours in green and theirs in blue, over the syntax colors: the words that differ in
each line that replaced a line of the base, and lines added whole (`Diff::changed_from`, read
once per region, `ConflictView::side_changes`); where the base has nothing, what differs between
the two. ToggleBase (alt-shift-b, the toolbar's Base,
or Conflicts > Show Base) shows the merge base as a column left of ours, highlighted and
numbered as the others, its conflict rows a lighter fill; a definition opened from it is
looked up in the base's revision (a merge's merge base, the commit a revert undoes, else the
parent of the commit replayed).

## CONFLI-3 Magic wand

`Merge::lines(base, ours, theirs)` merges the three index stages by lines. A region only one
side changed takes that side; a region both sides changed identically takes the change; a
region both changed differently is a conflict. Changes from different sides that touch (no
unchanged line between them) are one region, as in git. A run of deleted or added lines that could
as well be some lines higher or lower is where git has it, and runs that meet that way are one (test
`random_texts_merge_as_git_merges_them` compares with `git merge-file`).

Text both sides added in one place, such as a whole file, has nothing in the base to compare with.
It is split as `git merge-file` splits it: lines both have are taken, and each place they differ is
a conflict with an empty base. Lines both have between two such conflicts stay in one with them
when they are 3 or fewer, or have no letter or digit (test
`text_both_sides_added_conflicts_where_it_differs`). A conflict with text in its base is not split,
as which of the base's lines go with each part is not known.

`Merge::magic_wand` then re-merges each conflict, except text only one side has where the base has
none, by words (runs of word characters, runs of
whitespace, and single other characters) and settles it when the finer merge has no conflicts,
e.g. ours changes a parameter's type and theirs changes the return type on the same line. A number
with `.`, `-`, or `:` between its parts is one word, with what follows a version (`1.2.3-rc.1`), so
that `0.1.1` and `0.2.0` over `0.1.0` stay a conflict (test `magic_wand_leaves_real_conflicts`).

In the GUI one action (MagicWand) applies the wand to every unmerged file and reports how many
conflicts it settled and how many remain. Each settled region stays marked as automatically
resolved and can be reverted to a conflict (Reopen). Beside a settled region's result is
what settled it, in a word, and in full on hover (`conflicts::settled_by`): the merge's rule (`How`: only ours changed, only
theirs changed, same on both sides), the magic wand, or the choice taken or edit made. What an agent
settled is named so (`agent: ours`, `ConflictView::settled_label`) until the user settles it, also with
the same, with the agent's note under the result, and the file's row says that it has some
(`crates/detente-gui/tests/conflicts.rs`).

## CONFLI-4 Stepping through conflicts

Next/previous conflict moves through the open conflicts across all files, wrapping around. For
the current conflict: accept ours, accept theirs, accept both (ours first or theirs first),
accept base, or edit the result directly. A file shown is at its first open conflict, else at
its first settled one, so that the keys have one to act on; with nothing left to step to, the
status says so (test `a_file_with_nothing_open_is_at_its_first_conflict`). A settled conflict
(including one the magic wand settled) can be reopened. NextAnyConflict and PreviousAnyConflict step through every conflict,
settled ones too. UndoChoice gives the conflicts of the last choice the states they had before
it, the magic wand's run counting as one choice, and goes to the first of them; it keeps the
choices made since the files were last read, and there is no redo.

The model is `resolution::Session` (files, regions, `State`, `Choice`, `next_open`/
`previous_open`), tested in `crates/detente-core/src/resolution.rs`. The view is
`detente_gui::conflicts::ConflictView` (tests: `crates/detente-gui/tests/conflicts.rs`): a
toolbar, the file list, and the shown file's regions as rows of three aligned cells (ours,
result, theirs) in one scroll. The toolbar groups the magic wand, previous and next, a Take
control (ours, theirs, both orders, base) marking the current conflict's choice, Reopen, Edit,
and Mark resolved (the primary action once the shown file has nothing open), with the operation
and its steps on the right; each tooltip shows its key. The file list shows each file's icon,
name, and directory, with its open count, a check once resolved, or two once staged, under a
count of the conflicts open in all. Unchanged text longer than 8 lines shows its first and last
3. Clicking a conflict row makes it current, marked by a bar on its left. An open conflict's
result cell has Ours, Theirs, and Both (ours, then theirs) buttons at its top right, which make
that conflict current and take the side, as the toolbar does.

| Action | Keys |
|--------|------|
| MagicWand | secondary-shift-m |
| NextConflict | f7, alt-down |
| PreviousConflict | shift-f7, alt-up |
| NextAnyConflict / PreviousAnyConflict | shift-n / shift-p |
| UndoChoice | secondary-z |
| AcceptOurs / AcceptTheirs | alt-left / alt-right |
| AcceptOursThenTheirs / AcceptTheirsThenOurs | alt-shift-left / alt-shift-right |
| AcceptBase | alt-b |
| ToggleBase | alt-shift-b |
| Reopen | alt-backspace |
| MarkResolved | secondary-s |
| EditResult | enter |
| EditWholeResult | shift-enter |
| ApplyEdit | alt-enter (in the editor) |
| GoToDefinition / PeekDefinition / FindReferences | f12 / alt-f12 / shift-f12 |
| FindInConflicts | secondary-f |
| FindNext / FindPrevious | f3 / shift-f3 |
| LineDown / LineUp | down / up |
| PageDown / PageUp | pagedown / pageup |
| vim::FileStart / vim::FileEnd | home / end |

The last three rows scroll the shown file's regions; the current conflict stays (test
`keys_scroll_the_conflicts`).

These bindings apply in the `Conflicts` key context only, so keys typed in the result editor
never resolve a conflict. With vim mode on that context also has `VimConflicts`, which adds
`] x [ x` and `] c [ c` (NextConflict, PreviousConflict), `co ct cb cB ca` (AcceptOurs,
AcceptTheirs, AcceptOursThenTheirs, AcceptTheirsThenOurs, AcceptBase), `u` (UndoChoice), `i`
(EditResult), `shift-i` (EditWholeResult), `g d` (GoToDefinition), `/` and `n` (FindInConflicts, FindNext),
`j k`, `ctrl-d ctrl-u`, and `gg G` (a line, a page, and the ends, as the keys above)
(`crates/detente-gui/tests/conflicts.rs`, `crates/detente-gui/tests/vim.rs`). Enter in the find bar gives the view the keys.

EditResult opens a code editor (gpui-component `EditorState`, highlighted by the file's
extension) below the rows on the current conflict's result, or ours when it is open. ApplyEdit
resolves the conflict with the edited text (`Choice::Custom`, ending in a line break) and moves
on; escape closes the editor without a change. Text put in a result, here, for the whole file, or by
an agent, takes the file's line breaks, CRLF or LF, as do the markers of open conflicts; in a file
that has both it stays as it is (`FileResolution::set`, test
`text_put_in_a_result_takes_the_files_line_breaks`).

EditWholeResult (also the toolbar's file button) opens the same editor in the rows' place on the
file's whole result, at the current conflict. Open conflicts are in it with their markers,
numbered (`FileResolution::editable`). ApplyEdit gives each region the text it has now
(`FileResolution::edited`): a conflict whose text changed is settled with it, one whose markers
are untouched stays open, and other changed text is a `Region::Edited`, labelled "edited", its
sides as they were. With only part of a conflict's markers left, nothing is applied and the
editor stays, at that line. The edit is undone in one step, which waits for a result of the file
being edited (test `undoing_the_whole_result_s_edit_waits_for_the_one_open`). While it is open, the file's
conflicts are not settled another way and the file is not marked resolved, by the user or an
agent (test `the_whole_result_is_edited`).

## CONFLI-5 Marking resolved

A file whose result has no conflicts left is saved and staged (`git add`; MarkResolved, test
`mark_resolved_writes_and_stages`). The user's mark then goes to the next open conflict, when
there is one; an agent's mark shows the file, unless the user is at work in the window (WORKSP-7). Git runs off the UI thread, here and before
Continue (`crates/detente-gui/src/conflicts/stage.rs`): the status says what is being staged, no
step starts until it is done, and a file whose conflicts change meanwhile is still to be marked
(test `files_are_staged_off_the_ui_thread`). Saving a result that still contains a conflict marker
(CONFLI-8) asks first: the status names its line, and marking resolved again saves it, unless
a conflict changed in between (`FileResolution::stray_marker`, test
`a_result_with_markers_left_is_saved_when_marked_again`).

A work tree file edited by hand (as in CLI-3) is overwritten only when marked resolved a second
time. One that was also added with git is left as it is.

While marking would overwrite edits, or save a marker, a line under the toolbar asks, with "Confirm:
..." and Not yet, and Mark resolved stays where it is, selected; the key pressed again confirms too.
The status line keeps the count of conflicts left meanwhile.

## CONFLI-6 Exploring while resolving

Every pane supports click-through navigation (NAVIGA-1 to NAVIGA-6). Ours and theirs navigate
within their own revision's tree (NAVIGA-8), so a definition can be compared on both sides.
Navigating away and back keeps the resolution state of every file.

Secondary-clicking an identifier in a row opens its definition in a code view tab
of the same window (`ConflictView::open_definition`), with the picker when there are several: ours searches `HEAD`, theirs `Repo::their_head` (e.g.
`MERGE_HEAD`), and the result the work tree. The conflict view stays as it was: back from the
code view returns to it, and forward goes to the code view again (NAVIGA-3).

A click on an identifier chooses it, and GoToDefinition (f12), PeekDefinition (alt-f12), and
FindReferences (shift-f12) act on it in its column's revision, off the UI thread; only the
latest search is answered. References are listed in the code view's picker, the shown file's
first. A peek (`crates/detente-gui/src/peek.rs`, the code view's NAVIGA-4) opens by the
identifier's line over the rows. A right-click on a cell's text opens a menu with these for an
identifier, the conflict's choices, and find (test `the_identifier_clicked_is_navigated_from`).

FindInConflicts (secondary-f, or Find in File) opens a bar that finds text in the shown file
across the columns, the base's too when it shows (`crates/detente-gui/src/conflicts/find.rs`), with the
choices of what counts as a match that a diff's has (WORKSP-8).
Matches are gone through by region, and in each a column at a time; unchanged text, which every
column has, counts once. A match in a line that collapsed text leaves out shows it with the
lines around it, and one in a conflict makes that the current one (test
`text_is_found_across_the_columns`).

## CONFLI-7 Non-text conflicts

Delete/modify, rename/rename, binary, symbolic link, and submodule conflicts offer a choice of
side instead of a three-way view. They are listed after the text files (CONFLI-1) with a warning
icon, the reason in its tooltip (deleted on our side and changed on theirs, changed on our side
and deleted on theirs, only on one side, deleted on both, a binary file, a symbolic link, a
submodule), and Ours and Theirs buttons. A click on the row shows the file in a code view tab, as the
work tree has it, or says the reason when it is not there (`ConflictView::open_other`). A button keeps that side's version as it is (its
index entry, written to the work tree) or, when that side has none, deletes the file, and stages
the result at once (`Repo::keep`); a rename/rename conflict is settled one path at a time.
The choice is undone with the key and button of the others, in their order: the index stages
and the work tree's file, or its absence, are put back as they were (`Repo::read_unmerged`,
`Repo::restore_unmerged`). The row stays in its place, marked kept or deleted with no buttons,
until it is undone or the list is read again after the view was closed, so nothing moves under
the pointer.
Continue waits until each has a side kept, and each counts as a conflict left in the view's tab,
list, status, and `get_conflicts` (`Session::left`). An agent keeps a side with `resolve_conflict`
(AGENT-8), taking `ours` or `theirs` for the file's one conflict, 0
(`crates/detente-core/src/git.rs`, `crates/detente-gui/tests/conflicts.rs`).

## CONFLI-8 Conflict markers

`conflict::parse` reads git's markers in the `merge`, `diff3`, and `zdiff3` styles: each hunk's
line range, labels, ours, optional base, and theirs. A marker is exactly seven marker
characters, or as many as `conflict-marker-size` in `.gitattributes` says (`Repo::marker_size`,
`parse_sized`), then end of line or a space and label; a lone `=======` outside a hunk is text.
Markers out of order or an unclosed hunk are errors with the line number.

A `<<<<<<<`, `|||||||`, or `>>>>>>>` line in a settled result that is not a line of either
version of the file is a marker left in it (CONFLI-5); a `=======` line alone is not, as it is
often text.
