# Merge conflicts

For the unmerged files of a merge, rebase, cherry-pick, revert, or `git am`. detente reads them from git itself, so there is nothing to set as a `git mergetool`: when git stops at a conflict, run `detente` in the repository.

## From the command line

```sh
detente conflicts FILE...   # print each hunk as PATH:START-END: OURS <-> THEIRS
detente resolve             # settle every obvious conflict in the unmerged files
detente resolve --dry-run   # write and stage nothing
detente resolve --force     # overwrite files edited by hand
```

`detente conflicts` exits 0 when there are no conflicts, 1 when there are, and 2 when a file can't be read or its markers are malformed. It reads git's `merge`, `diff3`, and `zdiff3` marker styles.

`detente resolve` merges each file's three index stages. A file with no conflicts left is written and staged and prints `PATH: resolved`. Any other prints how many are left (`PATH: 2 conflicts left`) and, when some of its conflicts were resolved, is rewritten with the rest as diff3-style markers; a file with nothing resolved keeps git's markers. It exits 0 when everything resolved, 1 when conflicts remain, and 2 on errors.

A file you have edited since the merge is an error and is left as it is. `--force` rebuilds it from the index stages, discarding the edits.

In the app, marking resolved a file you have edited asks first: mark it resolved again to overwrite it, or `git add` it to keep your edits.

## The magic wand

A region only one side changed takes that side, and a region both sides changed identically takes the change. A region both changed differently is a conflict. When both added a file, or text in the same place, the lines both have are taken, and each place they differ is a conflict, as in git.

The wand then re-merges each conflict by words (runs of word characters, runs of whitespace, single other characters) and settles it when the finer merge has no conflicts. For example, ours changes a parameter's type and theirs changes the return type on the same line.

## The conflict view

Run `detente` with no command in a repository with unmerged files to open it, or open the repository from a window (File > Open Folder...). A pull request that conflicts with its base opens it too, with [Resolve conflicts](review.md#reviewing) in its Actions. It is a tab of the workspace window, beside the file tree and any code, diff, or pull request tabs, and agent questions and tours show in the side panel next to it.

Ours, the result, and theirs side by side in one scroll, ours and theirs headed by their branch (or the commit; a pull's is the remote branch, a stash's `your stash: MESSAGE`, and a rebase's `onto NAME` and `your commit 2 of 4: SUBJECT`), with the file list showing each file's count of open conflicts in red, a check when none are open, or a double check once it is staged. Each side's lines are numbered as in its own file (an unresolved conflict counts as ours in the result). What each side changed from the base is filled, ours in green and theirs in blue; in text both added, what differs between them. An open conflict has Ours, Theirs, and Both buttons over its result. `alt-shift-b` (or the toolbar's Base) shows the merge base as a column left of ours. Unchanged text longer than 8 lines shows its first and last 3.

![The conflict view with three regions, each shown as ours, the result, and theirs](images/conflicts.png)

After the magic wand (`secondary-shift-m`), the region whose two sides changed different parts of a line is settled, and the status line reports what is left. Each settled region's result is labelled with what settled it: only one side changed it, both made the same change, the magic wand, or the side taken or edit made:

![The conflict view after the magic wand settled one region](images/conflicts-wand.png)

| Action | Keys |
|--------|------|
| Magic wand | `secondary-shift-m` |
| Next or previous conflict | `f7`, `alt-down` or `shift-f7`, `alt-up` |
| Next or previous conflict, settled ones too | `shift-n` or `shift-p` |
| Scroll by a line or a page, or to the file's start or end | `up` and `down`, `pageup` and `pagedown`, or `home` and `end` |
| Undo the last choice (the magic wand's run is one) | `secondary-z` |
| Accept ours or theirs | `alt-left` or `alt-right` |
| Accept ours then theirs, or theirs then ours | `alt-shift-left` or `alt-shift-right` |
| Accept base | `alt-b` |
| Reopen a settled conflict | `alt-backspace` |
| Mark resolved | `secondary-s` |
| Edit the result | `enter` |
| Edit the whole file's result | `shift-enter`, or the file button beside the pencil |
| Apply the edit | `alt-enter` or `secondary-s` (escape closes the editor without a change, and asks once when its text was edited; with vim, `:w` applies and `:q` closes, `:q!` when edited) |
| Go to the definition of the identifier clicked, peek at it, or list its references | `f12`, `alt-f12`, or `shift-f12` |
| Find text in the file, across the columns | `secondary-f`, then `enter` and `shift-enter`, or `f3` and `shift-f3` |

Click an identifier in a row to choose it for the keys above, `secondary-click` it to open its definition in a code view, or right-click it for a menu. Ours searches `HEAD`, theirs searches the other side of the merge, and the result searches the work tree. Back (`secondary-[`) from the code view's first location returns to the conflict it was opened from, and forward (`secondary-]`) goes to that code view again.

While a merge, rebase, cherry-pick, revert, or `git am` is in progress, the toolbar names it and has Continue, Skip (all but a merge), and Abort, also under the Conflicts menu. Continue stays secondary until no conflict is open, then stages the files not yet marked resolved and shows the commit's message to edit. Continue again, or `ctrl-enter` (`cmd-enter` on macOS) in the box, commits with it and goes on; Escape or Not yet closes the box. `git am` and an agent's continue do not show it. When nothing is left of a cherry-pick or revert (every conflict taken as it was), Continue says so instead and Skip is the main button. A step that stops on new conflicts shows them, and one git refuses says why. The message box opens under the toolbar. Skip and Abort ask first, with a Confirm button and Not yet in a line under the toolbar, since the resolutions are lost; the toolbar's buttons stay where they are.

Editing the whole file's result puts an editor in place of the columns, with the open conflicts between their markers. Applying it settles each conflict whose text you changed and leaves the others open; `secondary-z` takes the whole edit back. An edit that leaves only part of a conflict's markers is not applied: the status line names the line.

Mark resolved writes the file and stages it, then goes to the next file with open conflicts. A file edited outside the view since git wrote it is overwritten only when marked resolved again, and so is a result with a conflict marker (`<<<<<<<`, `|||||||`, or `>>>>>>>`) left in it: the status line names the marker's line.

Hover a file in the list for its whole path, and drag the list's right edge to widen it (the width is kept like the file tree's). In a narrow tab the code columns keep all their room: the chip saying what settled a result is left out.

The list follows the index: a file you `git add` outside the view leaves it, a file whose versions changed is read again, and a merge or rebase continued or aborted in a terminal shows its new state. Files you settled keep their choices. A merge, rebase, cherry-pick, or revert started while the tab is open is named in the status line (`merge of price-rework: 9 conflicts left`). Once the operation is over and no file conflicts, the tab says how it ended, in place of the columns, with Close tab and Commit Graph.

A conflict that is not a text merge (a file changed on one side and deleted on the other, a binary file, a symbolic link, or a submodule) is listed after the text files with a warning icon; its tooltip says why. Ours or Theirs on its row keeps that side's version, or deletes the file when that side deleted it, and stages it. Continue names any left. Undo takes the choice back like any other, putting the file and its conflict as they were; until then its row stays in its place, marked kept or deleted.

An agent reads the conflicts with `get_conflicts`, which opens the conflict tab in its own window when none is open, and settles them there with `resolve_conflict`, for you to review. One you settled yourself is left as it is unless the agent says that it replaces it, which it is told to ask you about. It can also mark files resolved (`mark_resolved`) and continue, skip, or abort the operation (`step_operation`). See [Working with an agent](agents.md).
