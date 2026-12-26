# Merge conflicts

When a merge, rebase, cherry-pick, revert, or `git am` stops at conflicts, run `detente` in the repository. They open in a tab, read from git itself, so there is nothing to set as a `git mergetool`. File > Open Folder... opens them too, as do a [pull or a rebase](git.md#fetch-pull-and-push) in detente that stops, and [Resolve conflicts](review.md#resolve-its-conflicts) of a pull request. Conflicts > Show Conflicts shows them again after the tab was closed, as Reopen Closed Tab does.

1. Press `secondary-shift-m` for the [magic wand](#the-magic-wand), which settles the obvious ones.
2. Go through the rest with `f7`, and take a side with `alt-left` or `alt-right`, or edit the result with `enter`.
3. Mark each file resolved with `secondary-s`, which writes and stages it and goes to the next.
4. Choose Continue, and commit with the message shown.

## The conflict view

Ours, the result, and theirs are side by side in one scroll, with the files listed beside them. Ours and theirs are headed by their branch or commit: in a rebase by what it goes onto and by which of your commits it is at, and for a stash by its message. What each side changed from the base is filled, ours in green and theirs in blue. A file in the list has its number of open conflicts, a check when none are open, or a double check once it is staged. Drag the list's edge to widen it.

![The conflict view with three regions, each shown as ours, the result, and theirs](images/conflicts.png)

| Action | Keys |
|--------|------|
| Magic wand | `secondary-shift-m` |
| Next or previous conflict | `f7`, `alt-down` or `shift-f7`, `alt-up` |
| Next or previous conflict, settled ones too | `shift-n` or `shift-p` |
| Take ours or theirs | `alt-left` or `alt-right` |
| Take ours then theirs, or theirs then ours | `alt-shift-left` or `alt-shift-right` |
| Take the base | `alt-b` |
| Show the base as a column | `alt-shift-b` |
| Undo the last choice (the magic wand's run is one) | `secondary-z` |
| Reopen a settled conflict | `alt-backspace` |
| Edit the result | `enter` |
| Edit the whole file's result | `shift-enter` |
| Apply the edit | `alt-enter` or `secondary-s`; `escape` leaves it, and asks once when the text was edited |
| Mark the file resolved | `secondary-s` |
| Scroll | `up` and `down`, `pageup` and `pagedown`, `home` and `end` |
| Find text in the file, across the columns | `secondary-f`, then `f3` and `shift-f3`; `alt-c`, `alt-w`, and `alt-r` (`cmd-alt-c` and so on, on macOS) as in [a diff](views.md#move-through-a-diff) |
| Definition, peek, or references of the identifier clicked | `f12`, `alt-f12`, or `shift-f12` |

An open conflict has Ours, Theirs, and Both buttons over its result, and a settled one says what settled it, `agent: ours` when an agent did. In [vim mode](vim.md#conflict-view) the view and the editor take vim's keys.

An edit of the whole file has the open conflicts between their markers. Applying it settles each one whose text you changed. One that leaves only part of a conflict's markers is not applied, and the status line names the line.

A definition is searched for in `HEAD` from ours, in the other side of the merge from theirs, and in the work tree from the result. `secondary-[` comes back to the conflict.

## Finish

Continue stages the files not yet marked resolved and shows the commit's message to edit. Continue again, or `secondary-enter`, commits and goes on. A step that stops on new conflicts shows them. When nothing is left of a commit that is cherry-picked or reverted, Skip goes on without it. Skip and Abort ask first, since what you settled is lost. They are in the Conflicts menu too.

A file you edited outside the view since git wrote it is overwritten only when you mark it resolved again. To keep your edits, `git add` it instead. A result with a conflict marker left in it is written only the second time too.

The view follows git: a file staged elsewhere leaves the list, and a merge continued or aborted in a terminal shows its new state. Files you settled keep their choices. Once it is over, the tab says how it ended, and `enter` closes it.

**A conflict that is not of text** (a file deleted on one side, a binary file, a symbolic link, or a submodule) is listed after the others with a warning icon. A click on its row shows the file. Ours or Theirs on its row keeps that side, and deletes the file when that side did. `secondary-z` takes it back.

## The magic wand

A region that only one side changed takes that side without asking, and one that both changed alike takes the change. The rest are conflicts, which the wand merges again by words. It settles a conflict when the sides changed different words, e.g. when ours changes a parameter's type and theirs the return type on the same line. A version or a date is one word: `0.1.1` and `0.2.0` do not make `0.2.1`.

![The conflict view after the magic wand settled one region](images/conflicts-wand.png)

## From the command line

```sh
detente conflicts           # print each conflict as PATH:START-END: OURS <-> THEIRS
detente resolve             # settle what the magic wand can, and stage the files it finishes
detente resolve --dry-run   # write and stage nothing
detente resolve --force     # also files edited by hand since the merge, dropping the edits
```

`detente resolve` prints `PATH: resolved`, or how many conflicts are left, whose markers it writes in the diff3 style. A file with nothing settled keeps git's markers, and one edited since the merge is an error without `--force`. See [Command line](cli.md) for `--keep` and the exit codes.

## With an agent

An agent reads the conflicts and settles them in the view, for you to review: what it settled is marked, in the list of files too, and has its reason under the result when it gave one. It is told when you change such a conflict. One you settled stays as it is unless the agent says that it replaces it, which it is told to ask you about. It can also mark files resolved, and continue, skip, or abort. See [Working with an agent](agents.md#tools).
