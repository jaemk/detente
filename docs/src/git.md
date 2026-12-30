# Git

detente runs the `git` you have, with its settings, hooks, signing, and credentials (`gh auth setup-git` sets up GitHub's). What another program does to the repository shows within a few seconds. Every command is in the Git menu and the [command palette](views.md#command-palette).

## Stage and commit

The [diff](views.md#diff-view) of the uncommitted changes (Review > Show Changes, `ctrl-shift-g`, or `detente diff`) stages, discards, and commits what it shows.

| Keys | Do |
|------|----|
| `alt-i` | stage the selected lines, or the change at the cursor; unstage them when they are |
| `alt-shift-i`, or the box beside a file | stage or unstage the file; the box over the list does all of them |
| `alt-backspace` | discard the selected lines, or the change at the cursor, once confirmed |
| `alt-shift-backspace` | put back what was discarded last, then what was before it |
| `alt-m` | write the commit message, from any view of the repository; `escape` goes back to the diff |
| `secondary-enter` | commit, in the message box |

A staged line has a tick beside its number, and a file staged in part a dashed box. Git > Discard File... discards the whole file. What you discard is also kept as a patch in `.git/detente/discarded/` for 30 days.

A file whose filter in `.gitattributes` leaves lines out, as `nbstripout` does, is staged and discarded as a whole. One whose name is not UTF-8 is left to git in a shell.

Amend replaces the last commit, starting from its message. It is for the commit that was the last when you ticked it: once another one is, it is off again. Git > Undo Last Commit takes the commit back: its changes stay staged, and its message is in the box again. When a hook refuses, what it says shows over the message, with a box to skip the hooks. During a merge, cherry-pick, or revert the message starts as the one git prepared, and the files that conflict lead to the [conflicts](conflicts.md).

A submodule at another commit than the one recorded for it, or whose folder is gone, has Update in the place of Discard, which checks that commit out. Changes inside a submodule are staged and discarded in it: a click on it in the file tree opens its own window.

## Fetch, pull, and push

The file tree's header counts the commits the branch is ahead of its upstream and behind it. Click the up arrow to push and the down arrow to pull.

- **Git > Fetch** also takes away the remote's branches that were deleted there, unless `fetch.prune` is `false`.
- **An up arrow without a count** is a branch without an upstream. Pushing makes one of its name.
- **One arrow in place of both** follows amending or rebasing commits that are pushed. It pushes with force, once asked. Git > Push with Force... does the same: it names the commits of others it would replace, and is refused when the remote has some you have not fetched.
- **Git > Push Stack...** pushes the checked out branch and the local ones at the commits below it together, e.g. after a rebase. It lists what each adds and replaces first. The remote takes all of them or none.
- **A pull** merges or rebases as git is configured (`pull.rebase`). When it is not, and the branch has commits of its own, detente asks which. It opens the [conflicts](conflicts.md) when it stops for some.
- **A push the remote refuses** offers what it needs: the pull, the push with force, or the fetch.
- **Uncommitted changes in the way** of a pull, merge, rebase, cherry-pick, or revert: detente offers to stash them and to put them back after it. What can not be put back stays in the stash, and the notice names it. Quitting meanwhile offers to wait for that.
- **Cancel**, at the foot of the window once a fetch, pull, or push takes 5 s, ends git and its hooks as ctrl-c does.

git and ssh can not ask for a password or a passphrase in detente, only in a window of their own (`SSH_ASKPASS`, a credential helper). Without one, load the key with `ssh-add`.

## Branches and stashes

`secondary-alt-s`, or a click on the branch in the file tree's header, lists the branches to switch to, by last commit. A name no branch has makes one, with dashes for its spaces. Uncommitted changes come along, and when some would be overwritten detente asks to stash them first. Commits made with no branch checked out are asked about before you leave them, with a branch offered to keep them.

The Git menu also makes, renames, deletes, and merges branches, and rebases onto one. Deleting a branch with commits no other branch has asks first, with how many are lost.

Rebasing a branch that others are below, as in a stack, asks whether those move along with their commits. `git config rebase.updateRefs true` always moves them, and `false` never does.

A branch that is checked out in another folder (a `git worktree`) is listed with that folder. Switching to it opens a window there, and deleting it removes the folder too, once asked.

Git > Stash Changes... sets the uncommitted changes aside, with untracked files. Git > Stashes... shows what a stash changes, applies it, or drops it. When one conflicts, Take the stash back out, over the conflicts, undoes that and keeps the stash.

## Commit graph

`secondary-alt-g` (Git > Commit Graph) opens a tab with the commits, newest first, joined to their parents by lines, and the branches and tags at each. A cloud beside a branch says that its remote is at the same commit, and `+N` stands for N more labels. Uncommitted changes are listed over the commits. Without All branches, it has only the commits of what is checked out. In a shallow clone, `shallow` marks the commit the history starts at, whose files all show as added.

`enter` or a click shows what a commit changed. `secondary-f` searches the whole history: words of the message, `author:NAME`, `path:src/` for commits that changed a file there, or the start of a hash. `escape` goes back to the graph. `shift-f10` opens the menu of the commit chosen.

Right-click a commit to:

- copy its hash, or compare it with the work tree
- switch to a branch there, check the commit out, or make a branch or a tag at it
- merge it, rebase onto it, cherry-pick it, or revert it
- open its pull request
- start an [interactive rebase](#interactive-rebase) from it
- move the checked out branch to it (Reset BRANCH to Here...). It says how many commits the branch leaves behind, and how many are on no other branch. Keep Changes leaves what they changed staged, and Drop Changes does not. A reset that would lose uncommitted changes is refused.

## Who changed a line

| To see | Do |
|--------|----|
| The commit each line last changed in | View > Blame, or the right-click menu. Click one for what it changed in the file |
| The file before that commit, blamed | Go > Blame Before Line's Commit |
| The pull request a line came from | Go > Pull Request of Line, in files and diffs |
| The commits that changed a file | View > File History..., which follows renames, or the file tree's right-click menu |
| The commits that changed a folder | Folder History in the file tree's right-click menu |
| The commits of the checked out branch | Go > History... |

In the blame column a bar is brighter the more recent the commit is, and lines you changed say `not committed`. The lists have 200 commits at a time, and are filtered by subject, author, date, or hash.

A commit's diff has its hash (click to copy), subject, author, and age over it. Click the subject for the whole message. `f4` and `shift-f4`, or the arrows, go to the next and the previous commit, of the branch or of the file. Whole commit shows everything the commit changed. The speech bubble shows what is said of the commit on GitHub, with a box to comment, and the last button opens its pull request.

## Interactive rebase

Git > Interactive Rebase... lists the commits the branch has over its upstream, oldest first. Interactive Rebase from Here... in the commit graph starts from the chosen commit.

| Keys | Do |
|------|----|
| `alt-up`, `alt-down`, or dragging | move the commit |
| `p` | pick it as it is |
| `r` | reword its message (`secondary-enter` takes the new one) |
| `s` | squash it into the one before, with both messages |
| `f` | fix up the one before with it, without its message |
| `d` | drop it |
| `b`, or the box over the list | move the other branches at the commits along |
| `secondary-enter` | start the rebase |

A click on the word before a commit does the same as its letter. A cloud marks the commits that are pushed: when those change, the branch has to be pushed with force. When the rebase stops for [conflicts](conflicts.md), they open as for a merge. When it cannot be done, the branch is left as it was. The notice at the end names the commit the branch was at, to go back to with `git reset --hard`.
