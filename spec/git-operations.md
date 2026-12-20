# Git Operations

Everyday git from the window, all through `git` (ARCH-2). Every operation shows the command's
error output when it fails. Only GITOPS-6 is built; the rest is *(planned)*.

Paused: an agent working beside detente runs git with its own tools, and detente shows that
work (WORKSP-*, AGENT-*) rather than repeating it. GITOPS-1 to GITOPS-5, GITOPS-7, and
GITOPS-8 wait until a gap shows.

## GITOPS-1 Status and staging

Changed, staged, and untracked files, with stage/unstage/discard per file, hunk, and selected
lines.

## GITOPS-2 Commit

Commit the index with a message; amend; sign-off and signing follow git config.

## GITOPS-3 Remotes

Fetch, pull (merge or rebase per config), and push, including setting upstream and
force-with-lease. Progress shows while running.

## GITOPS-4 Branches

List, create, switch, rename, and delete local branches; switch to remote branches (creating a
tracking branch); check out a pull request's branch (REVIEW-8).

## GITOPS-5 Merge, rebase, cherry-pick, revert

Start each from a branch or commit. Interactive rebase edits the todo list in the window:
reorder, pick, reword, edit, squash, fixup, drop.

## GITOPS-6 Operations in progress

A merge, rebase, cherry-pick, or revert that stops for conflicts opens the conflict list
(CONFLI-1); Continue and Abort (and Skip for rebase) finish it.

`Repo::operation` (`crates/detente-core/src/operation.rs`) finds the operation: a rebase by its
`rebase-merge` or `rebase-apply` directory, the others by `MERGE_HEAD`, `CHERRY_PICK_HEAD`, or
`REVERT_HEAD`. `continue_operation`, `skip_operation`, and `abort_operation` run
`git <op> --continue`, `--skip`, or `--abort` with `GIT_EDITOR=true`, so commits take the
message git has prepared. `operation_message` reads that message without its comment lines and
`set_operation_message` replaces it: `MERGE_MSG`, or for a rebase `rebase-merge/message`
(`rebase-apply/final-commit` with the apply backend). `git am` takes each patch's own. Skip
applies to rebase, cherry-pick, and revert.

The conflict view's toolbar shows Continue, Skip, and Abort while an operation is in progress
(tests: `crates/detente-gui/tests/conflicts.rs`). Continue needs no open conflicts; it writes
and stages every resolved file first. It then shows the commit's message in a box over the
toolbar, and Continue again, or `secondary-enter` in the box, writes it back and goes on;
Escape or Not yet closes the box. An empty message is refused. `git am`, and an agent's
continue, go on at once with the message as it is. Skip and Abort ask first, with "Confirm: ..." and Not yet in
the toolbar in place of the button, and run when confirmed or pressed again, when nothing else was
done in between (anything else drops the question). Closing the
tab or its window, or quitting, while a conflict is settled in a file not yet written and staged, or the
result editor is open, asks before discarding it (as NAVIGA-9 does for edits). The command runs off the UI thread, then the view reads the unmerged files again: a
rebase or sequence that stops on a later commit shows its conflicts, otherwise the status says
the operation finished or was aborted.

## GITOPS-7 Stash

Stash (with message, optionally including untracked files), list, show, apply, pop, and drop.

## GITOPS-8 History

Log with a branch graph, per-file history, and blame, with click-through from any commit to its
diff.
