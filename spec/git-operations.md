# Git Operations *(planned)*

Everyday git from the window, all through `git` (ARCH-2). Every operation shows the command's
error output when it fails.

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

## GITOPS-7 Stash

Stash (with message, optionally including untracked files), list, show, apply, pop, and drop.

## GITOPS-8 History

Log with a branch graph, per-file history, and blame, with click-through from any commit to its
diff.
