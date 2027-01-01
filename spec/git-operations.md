# Git Operations

Everyday git from the window, all through `git` (ARCH-2). Every operation shows the command's
error output when it fails, and what a hook printed: in the notice bar, over the commit message, over the
commits of a rebase, or in the conflict view's status, each at most 160 px high, scrolled to its end, and
with a button that copies it when it has more than 3 lines (`chrome::Said`). All are built.

## GITOPS-1 Status and staging

Changed, staged, and untracked files, with stage/unstage/discard per file, change, and selected
lines.

Built (`detente_core::staging`, `crates/detente-gui/src/diff/staging.rs`): a diff of the work
tree from `HEAD` (WORKSP-8) is where changes are staged. It keeps one list of changed files,
from `HEAD` to the work tree, and says of each what is staged, in place of a staged list and an
unstaged one: a box per file, and one over the list for all, is empty, dashed when some of the
file is staged, or ticked, and clicking it stages the file or takes it out of the index. It shows so
at once, and one clicked while the index is being changed is done after that. In the
shown file, a staged line has a tick beside its number. ToggleStaged stages the selected changed
lines, or the change the cursor is in, and unstages them when all are staged; ToggleFileStaged
does the shown file. Lines are staged by writing the index's text of the file with those lines
changed, so nothing depends on a patch applying.

DiscardLines and DiscardFile put lines or a file back as `HEAD` has them, in the index too, once
confirmed over the diff (enter is yes, escape no). An untracked file is deleted, and asked about as
a new file. What was discarded is first written as a patch under `.git/detente/discarded/`, kept 30
days. PutBackDiscarded applies the last one, then the one before it, until a commit is made; the
patch changes only the files discarded, also when one was in the place of another. Neither a file nor
lines of it are put back over another file that is not discarded too: one in a directory that took its
place, or one, or a link, that took the place of its directory.

The lines shown are those of the file on disk. When its filter (`.gitattributes`) makes another number of lines of
it, as `nbstripout` does, no lines of it are staged or discarded, only all of it, and what it was is kept
whole beside the patch (`NAME.whole/`) and put back when the file is as the discard left it. A file behind a
symbolic link, where a folder was, is deleted to git (`Repo::is_behind_link`). One whose name is not UTF-8 is
listed by a name that is not its own (`git::has_lost_name`): it is left out of what is staged and discarded, and named.

git takes files outside the folders of a sparse checkout as any other (`core.sparseCheckout=false` for `git add`): those
made there, or that a merge conflicts in, are in the diff, staged, and marked resolved. Those not in the work tree stay so.

git is run where the repository was found, and does not look for one above it (`GIT_CEILING_DIRECTORIES`): once it is gone,
as after `git worktree remove`, everything fails and says so, and nothing is done to a repository around it.

A submodule at another commit than `HEAD` has for it, as a pull or a switch leaves it, has Update in
the place of Discard: once confirmed, `git submodule update --init` checks out the commit `HEAD`
has, fetching it when it is not here, and the commit it was at is said. One at an earlier commit
than the index has, or that does not have that yet, is staged by its own box only, not by the one
over the list nor by its directory (`Repo::stage_paths`): it would be committed back. One whose
folder was deleted is checked out again the same way. Changes in a submodule are staged and
discarded in its own repository, which its row in the file tree opens in a window: when they are all
there is (`Moved::Within`), its box and Discard say so, and the box over the list leaves it out.

Files with something staged that the list does not have (outside the part of the repository the
diff is of, or as `HEAD` has them again) are named over Commit, and counted by it, as a commit
takes them. Lines are staged or discarded only while the file is as it was when its diff was
read.

A box clicked while the index is being changed is done after that, and so is a commit, once what is
staged was read again; not when staging failed.

What is staged is read again with the work tree, every 2 seconds, so an agent's or a terminal's `git
add` shows. Once `HEAD` is gone (`git switch --orphan`) the work tree is compared with nothing, and
with `HEAD` again once there is a commit. Once nothing is changed, the tab stays and says so, and
lists what changes next. Tests: `staging.rs` in the core, `crates/detente-gui/tests/staging.rs`, and
the acceptance suite's `staging`.

| Action | Keys |
|--------|------|
| ToggleStaged | alt-i |
| ToggleFileStaged | alt-shift-i |
| DiscardLines | alt-backspace |
| DiscardFile | (Git menu) |
| PutBackDiscarded | alt-shift-backspace |

## GITOPS-2 Commit

Commit the index with a message; amend; sign-off and signing follow git config.

Built: a box under the list of a work tree diff's changed files says the branch the commit goes to, or that
it goes to none (`StagingState::branch`), and holds the message (WriteCommit,
alt-m, goes to it, from any view of the repository; secondary-enter in it commits, escape goes back to the diff), with Amend and Sign off, and a button that says how many files it commits
and, when it cannot, why. Amend gives the last commit's message to edit when none is written, and says when
a remote's branch has that commit. It is for the commit it was ticked for (`staging::Amended`): when another one is the last,
as after one made in a terminal, it is off again, says so, and its message goes unless it was edited, and one asked for
before that was seen is refused. secondary-enter commits from the two boxes too. The
commit runs `git commit --file=-` off the UI thread, so hooks and signing run as configured; what
git or a hook says when it fails shows over the message, which is kept. While it runs the box says so in the
place of its button, with Cancel, which ends its hooks too. After a hook refused one (`Repo::refused_by_hook`) a box, Skip hooks, is
beside Sign off, for `--no-verify`, until a commit is made. A first line over 72
characters is counted. A message not committed counts as unsent when the tab is closed, but not the
one of the commit to amend as it was given.

UndoCommit (Undo Last Commit, `Repo::undo_commit`) moves the branch to the commit before (`git reset
--soft`), says the one it was, and shows the changes, staged, with its message in the box when nothing is
written there. The messages of commits undone one after the other are all kept, the oldest first. It asks
first when a remote's branch has the commit. A merge and the first commit are refused.
An amend says the commit it replaced, as a merge and a rebase (GITOPS-5) and a reset (GITOPS-4) say where the
branch was.

When a file of the commit has unsaved edits, in any window, Commit first asks: Save and Commit (and stage
them, where the file was staged whole), Commit Without Them, or Back. A stash (GITOPS-7) asks the same
about any file of the work tree.

During a merge, cherry-pick, or revert the box holds the message git prepared
(`Repo::prepared_message`), unless something is written there. It is put there once, is not unsent
until it is changed, and is taken away when the operation ends elsewhere. A merge that changes no
file from `HEAD` can be committed too (`crates/detente-gui/tests/staging.rs`).
With nothing in progress the box starts with what `commit.template` has, without its comments
(`Repo::message_template`), and a message that is only that is refused.

## GITOPS-3 Remotes

Fetch, pull (merge or rebase per config), and push, including setting upstream and
force-with-lease. Progress shows while running.

Built (`detente_core::remotes`, `crates/detente-gui/src/remotes.rs`): Fetch, Pull, Push, and Push
with Force in the Git menu act on the branch of the repository the file tree lists, that of the view in
front (also of conflicts and of an issue) or the last one's when it is of none. They run one at a time, off the UI thread,
with git's progress and a Cancel in the activity indicator (WORKSP-15), which ends what git started too (a
pull's `git fetch`, `ssh`, a hook), as ctrl-c does: an interrupt, for a hook to clean up after, then after 5 s
a request to end, and 2 s later a kill (`git.rs`, `end`). What git or a hook said by then is said after
"cancelled", and of a push once its commits were sent, that the remote may have them. A pull that merges or rebases what it fetched is left to finish then
(`Repo::git_pull`), and one that fails is taken back only when it had begun to. None is begun while a merge,
rebase, or other operation is in progress: its conflicts are shown, or it is named. Git is waited for, not
what a hook leaves running in the background (`git.rs`, `Printed`). What each did shows in
the notice bar, a failure until it is dismissed or other git work begins. In the file tree's header, also when it
lists what changed, the count of commits the branch is ahead of its upstream is a button that pushes, and the
count behind one that pulls. An up arrow without a count
is for a branch with no upstream, or whose upstream is gone, which the push makes again. Fetch shows that:
it prunes the remote's branches that are gone there (`--prune`, not tags), unless `fetch.prune` or a remote's
`prune` is set, or a remote is fetched into something other than `refs/remotes/`, as a mirror is.

- When every commit the branch is behind by was once its own, by its reflog, and it is ahead too
  (`Head::replaced`), it was amended, rebased, or reset since: one button is in the place of both, which is
  Push with Force. A branch that was only moved back can be pulled.
- A pull is `git pull`, so it merges or rebases as configured. For a branch with commits its upstream
  does not have, with neither configured (`pull.ff=only` counts as neither), it asks which: Merge or
  Rebase, saying how many commits each has and what to configure (`Started::Apart`, `Join`). One that
  conflicts opens the conflict view (GITOPS-6), also when only the changes git stashed for it do
  (GITOPS-5). With uncommitted changes in its way it offers to stash them (GITOPS-5). One that stops for
  another reason is taken back.
- A push of a branch without an upstream, or made from another branch's (`fix` from
  `origin/main`), goes to a branch of its own name, which becomes its upstream. The remote is git's
  configured one, `origin`, or the only one. With `push.default` set, git decides. Where it goes is read once
  (`Repo::pushes_to`), with `branch.NAME.pushRemote` and `remote.pushDefault`, and is what the questions name.
- A pull request's branch (REVIEW-8) is fetched and pulled from, and pushed to, the branch it is from,
  whatever its name is here. A push of one whose fork may not be pushed to says so. Of one that was set up
  elsewhere (`gh pr checkout`), how far it is from the fork's is not known until it is fetched or pushed:
  the up arrow has no count. A branch made at a pull request's head with nothing set, as detente did
  before, is asked about before it becomes a new branch of the remote (`Pushed::OfPull`).
- A push that is refused for what the remote has (`Pushed::Refused`) asks to do what it needs: Pull, for
  commits the branch does not have; Push with Force, for those it had before it was amended, rebased, or
  reset; Fetch, for a push with force over commits that were not seen here. When the branch it goes to is not
  the upstream, Pull makes it that where there is none, and else Fetch reads it, to be merged by its name. So
  it is for a branch that git is not configured to fetch, as in a clone of a single branch
  (`Repo::fetch_from`), which can not be followed. Where it was pushed is kept then too, for a push with force.
- An answer does nothing but say so when another branch is checked out by then, or it is pushed elsewhere.
- Push with Force asks first, naming the branch and the repository, and replaces only what was last seen
  here (`--force-with-lease=NAME:COMMIT`): it is refused when the remote has more. When it has commits the
  branch never had, by its reflog, or commits by others (not the name or address git gives yours) that are gone
  from the branch, on no other branch of a remote, and not there as another commit with the same changes
  (`Pushed::Replaces`), it says how many, names the first 5 with their authors, and offers
  Replace. The notice says the commit the remote's branch was at.
- git never prompts: the app has no terminal, also when it was started from one (`detente serve --detached`),
  and ssh asks in the window of `SSH_ASKPASS` when there is one. Missing credentials, or a key with a passphrase
  that nothing can ask for, fail with what to run.

Tests: `remotes.rs` in the core and `crates/detente-gui/tests/remotes.rs`.

- Push Stack pushes the branch checked out and the local ones at the commits below it, down to those
  a remote's default branch has (`detente_core::stack`), as those of a stack are after a rebase. It
  asks first, with how many commits each has that the remote does not, and how many it replaces, and
  whether to push those the remote does not have yet too, which follow it from then on. A branch
  another work tree has checked out, the default branch, and one that is gone from the remote are
  left out, the last by name. They are pushed as they were when it was asked, with a lease each, all
  or none (`--atomic`). It is refused when one would replace commits of others, which is for Push
  with Force.

## GITOPS-4 Branches

List, create, switch, rename, and delete local branches; switch to remote branches (creating a
tracking branch); check out a pull request's branch (REVIEW-8).

Built (`detente_core::branches`, `crates/detente-gui/src/branches.rs`), in the Git menu, each a
list in the palette (WORKSP-12):

- SwitchBranch (secondary-alt-s, or the branch in the file tree's header) lists the branches, the
  one checked out first and then by last commit, a remote's when no local branch has its name. A
  name typed that no branch has makes a branch at `HEAD`. Changes in the work tree carry over. When
  that would lose some, it asks to stash them first. Before that it asks whether to leave commits
  made with no branch checked out that no branch, tag, nor what is checked out next has
  (`Repo::leaves`), and offers to name a branch for them; NewBranch at a commit and Check Out Commit
  in the graph ask the same, and so do Check out and Resolve conflicts of a pull request (REVIEW-1,
  REVIEW-10), which name the commit to make a branch at.
- NewBranch asks for a name, and RenameBranch for a branch and its new name. Spaces typed in a new name
  become dashes. A name git does not take (`branches::refuse_name`), or cannot keep with the branches there
  (`refuse_taken`: `a/b` beside `a`), makes an entry that says so and cannot be chosen. The same is true of a
  name typed in SwitchBranch and of a tag's.
- DeleteBranch lists the local branches that are not checked out. One whose commits are all on
  another branch, a remote's, a tag, or `HEAD` is deleted at once, saying the commit it was at. For
  one with commits of its own it asks, saying how many, and again when it has more by the answer.
- A branch checked out in another folder (`git worktree`, as REVIEW-8 makes) is listed with it. Switching
  to it, here or in the commit graph, shows that folder in a window. Deleting it asks once, naming the folder and
  how many commits are lost with it, then removes the folder first (`Repo::remove_folder`), which is kept, as
  is the branch, when it has changes that are not committed.

In the commit graph (GITOPS-8), a commit's menu makes a tag there (`Repo::create_tag`, with no
message) and deletes one there, saying what it was at (`Repo::delete_tag`), neither on a remote. Reset
BRANCH to Here... moves the branch checked out (`Repo::reset_to`), after a question that says how many
commits it leaves behind and how many of those no other ref has (`Repo::left_by`). Keep Changes is
`git reset --soft`: what they changed is staged. Drop Changes, and a move forward, is
`git reset --keep`, which is refused when it would lose changes that are not committed, and before that
when some are only staged, as git would drop those. Neither is done
while an operation is in progress, nor once another branch is checked out or this one is at another commit than
when it was asked about.

Tests: `branches.rs` in the core, and `branches.rs` and `graph.rs` in `crates/detente-gui/tests/`.

## GITOPS-5 Merge, rebase, cherry-pick, revert

Start each from a branch or commit. Interactive rebase edits the todo list in the window:
reorder, pick, reword, squash, fixup, drop.

Built (`Repo::start_operation` in `crates/detente-core/src/operation.rs`): MergeBranch and
RebaseBranch (Git menu) list the branches that are not checked out, a remote's that is at another
commit than the local one of its name after that, and a commit's menu in the graph (GITOPS-8) starts
any of the four with it, if the branch the graph showed as checked out still is. Each runs off the
UI thread. One that stops for conflicts opens the conflict view (GITOPS-6). A branch that has its
name in common with a tag is given to git as `heads/NAME` (`Branch::short`). One that fails for
another reason, e.g. a cherry-pick that changes nothing, is aborted, so nothing is left in progress,
and none starts while another is. Of a merge commit, cherry-pick and revert take what it changed in
the branch it was merged into.

With `rerere.autoupdate` git resolves conflicts it saw before and stages them, and still stops. That is
left in progress too, to be looked at and continued: the conflict view opens with no files and says so.
Without it git leaves such a file unmerged with the resolution in it: the conflict view shows its
conflicts settled as that has them (`Repo::not_resolved_before`, from `git rerere remaining`).

A cherry-pick or revert of several commits is in progress while `sequencer/todo` has any left, also when
the one it stopped on was committed by hand. A message typed where a rebase stopped to `edit` a commit
amends that before it goes on.

With `rebase.autoStash` or `merge.autoStash` git stashes the changes that are not committed and puts
them back at the end. When they conflict then, git says so only on its standard error and exits 0:
the unmerged files tell (`Started::StashConflicts`). The conflict view opens on them, and the notice, or
the view's status when the operation ended there, says that the stash is kept.

An operation or a pull that git does not begin, for changes that are not committed (`Started::WouldLose`),
offers Stash and Merge, Stash and Rebase, Stash and Pull, and so on (`Repo::with_changes_aside`): they are
stashed, untracked files too, and put back once it is done, those staged staged where that does not
conflict. Nothing is stashed when another branch is checked out by the time that is answered (`Repo::still_on`), or
when another operation is in progress, which a stash would end. When it stops for conflicts, or they conflict with it, they stay in the stash, and the notice
says so. An untracked file whose place is taken by then, by a file or for a folder it was in, is named, and the
rest put back: the stash is kept for it (`Started::StashKept`). So it is when `rerere` resolved the conflicts. Changes that can not all be taken away, for a folder
that can not be written, are put back at once and nothing begins. Quitting, or closing the last window, while
they are set aside asks first (`busy::steps`, `guard.rs`): Quit When Done, Quit Now, or Cancel. Quit When Done
asks about unsaved edits and text only then, and does not quit when the changes are not all back, for that to be
seen. Once its window is closed, with others open, the one in front says what is left to do. Only the fetch of a
pull can be cancelled.

A rebase of a branch with others at the commits to rebase, as those of a stack are, asks whether
they move along (`Repo::could_move_along`): Move Along (`rebase.updateRefs` for this one, which a git
before 2.38 does not have and leaves them), Leave, or Cancel. The
notice says which moved, and where they were. It is not asked where `rebase.updateRefs` is set,
which git follows, nor of branches that another work tree has checked out, which git does not move.

Interactive rebase (`detente_core::rebase`, `crates/detente-gui/src/graph/rebase.rs`): InteractiveRebase
(Git menu) lists the commits the branch's upstream does not have (without one, the remote's default
branch), and a commit's menu in the graph those from it on. They are listed in the graph's tab in
place of the graph, oldest first. Commits with a merge among them are refused.

- A click on what is done with a commit, or a right click, offers the rest: pick, reword, squash,
  fixup, drop. Reword opens a box with the message; secondary-enter in it takes it.
- Dragging a commit moves it. One that a remote's branch has is marked, and so are other branches
  at a commit. A box over the list, ticked when `rebase.updateRefs` is on, has those move along.
- Rebase starts it, off the UI thread. git is given the list as its todo (`GIT_SEQUENCE_EDITOR`
  copies it), with each new message in a file of `.git/detente/rebase/`, read by an `exec` after
  the commit's `pick`, which does nothing when that commit was skipped at a conflict. When the pick
  conflicts, Continue (GITOPS-6) shows the message in that file and writes the edited one to it.
- It is refused when the branch moved since the commits were listed, or another is checked out, and when one that is
  to move along moved, or was checked out elsewhere: git sets it to what the list says. When it stops for conflicts
  the conflict view opens. When it fails otherwise, e.g. a hook refuses a message, the branch is as
  it was, and the edited list stays with the error over it. The notice of one that is done says the
  commit the branch was at.
- Cancel shows the graph again. Escape does when nothing was edited.

| Action | Keys |
|--------|------|
| PickCommit, RewordCommit, SquashCommit, FixupCommit, DropCommit | p, r, s, f, d |
| MoveCommitUp, MoveCommitDown | alt-up, alt-down |
| MoveBranches | b |
| StartRebase | secondary-enter |

Tests: `rebase.rs` and `operation.rs` in the core, and `crates/detente-gui/tests/graph.rs`.

## GITOPS-6 Operations in progress

A merge, rebase, cherry-pick, or revert that stops for conflicts opens the conflict list
(CONFLI-1); Continue and Abort (and Skip for rebase) finish it.

`Repo::operation` (`crates/detente-core/src/operation.rs`) finds the operation: a rebase by its
`rebase-merge` or `rebase-apply` directory, the others by `MERGE_HEAD`, `CHERRY_PICK_HEAD`, or
`REVERT_HEAD`. `continue_operation`, `skip_operation`, and `abort_operation` run
`git <op> --continue`, `--skip`, or `--abort` with `GIT_EDITOR=true`, so commits take the
message git has prepared: `MERGE_MSG`, or for a rebase `rebase-merge/message`
(`rebase-apply/final-commit` with the apply backend). `operation_message` reads it without the notes
git added (the files that conflict, a tag's signature, what each message of joined commits is), and
keeps a commit's own lines that start with `#`. `continue_with` replaces it. git takes lines that
start with `core.commentChar` for comments: when the message has any, git is run with another one.
`git am` takes each patch's own. Skip applies to rebase, cherry-pick, and revert.

The conflict view's toolbar shows Continue, Skip, and Abort while an operation is in progress
(tests: `crates/detente-gui/tests/conflicts.rs`). Continue needs no open conflicts; it writes
and stages every resolved file first. It then shows the commit's message in a box under the
toolbar, and Continue again, or `secondary-enter` in the box, writes it back and goes on;
Escape or Not yet closes the box. An empty message is refused. Before it, a cherry-pick or revert
whose staged files equal `HEAD` (`Repo::picks_nothing`) shows no box: the status says nothing is
left of the commit, and Skip is the primary button until a choice is made. `git am`, and an agent's
continue, go on at once with the message as it is. Skip and Abort ask first, with "Confirm: ..." and Not yet in
a line under the toolbar, the button asked about shown selected and not moved, and run when confirmed or pressed again, when nothing else was
done in between (anything else drops the question). Closing the
tab or its window, or quitting, while a conflict is settled in a file not yet written and staged, or the
result editor is open, asks before discarding it (as NAVIGA-9 does for edits). The question counts the
settled conflicts by file (`Loss::conflicts`, "3 settled conflicts in price.rs are not written."); they
are kept nowhere else, so the next time the files are opened all their conflicts are open. The command runs off the UI thread, then the view reads the unmerged files again: a
rebase or sequence that stops on a later commit shows its conflicts, otherwise the status says
the operation finished, with the commit the branch was at before a merge or a rebase (`Repo::began_at`), or was
aborted, and shows any conflicts of the changes git had stashed for it.

A work tree diff marks its files that conflict in place of their stage box, and says over the commit
message how many there are, with Resolve. Either, or the operation's name beside the branch in the file
tree, opens the conflict view (tests: `crates/detente-gui/tests/staging.rs`).

## GITOPS-7 Stash

Stash (with message, optionally including untracked files), list, show, apply, pop, and drop.

Built (`detente_core::branches`): StashChanges (Git menu) asks for a message, which can be none,
and stashes staged and unstaged changes and untracked files. ListStashes lists the stashes, newest
first. For the one chosen, a second list offers to show what it changes in a diff tab (without its
untracked files), apply it and drop it, apply it and keep it, or drop it. One that conflicts is
kept, and the conflict view opens. There TakeStashOut (over the conflicts and in the Conflicts menu), once
asked twice in a row, puts the files the stash changed back as they were before it, in the index and the
work tree, and deletes the untracked ones it brought unless they were changed since
(`detente_core::stash_out`). What that needs is kept in the git directory when the stash is applied, and is
used only until something is committed or the stash is dropped. None is applied while files are unmerged, nor one with an untracked
file that is there again, which git would leave out: it is refused by name. One whose conflicts `rerere`
resolved says so and is kept. One that git refuses for changes
in its way names their files, and the untracked files git had put back by then are taken away again. A stash is known by its
commit, so one made or dropped meanwhile does not change which is meant.

## GITOPS-8 History

Log with a branch graph, per-file history, and blame, with click-through from any commit to its
diff.

Per-file history and blame are NAVIGA-12's. The graph is built (`detente_core::graph`,
`crates/detente-gui/src/graph.rs`): ShowGraph (secondary-alt-g, Git menu) opens a tab, one per
repository, with a row per commit, each before its parents: its part of the graph, what points at
it (`HEAD`, branches, remotes' branches, tags; the branch checked out in bold), subject, author,
date, and hash. A branch and those of its name on remotes at one commit share a label with a cloud, and
labels past three are a count (`graph/labels.rs`); each says on hover what it stands for. All branches, ticked at first, lists every branch's and tag's commits, else only
those of `HEAD`. 500 are read, and 500 more as the end is reached. At most 16 lanes are drawn. The
graph is read again when a ref or `HEAD` moved, looked for every 2 seconds while the tab is in
front. Merges are dimmed, and code in a subject shows as in a pull request's title. The commits a
shallow clone's history starts at (`Commit::cut`) are labelled `shallow`, here and over their diffs, and the
count of commits says that older ones are not fetched.

SearchCommits (secondary-f there, or Edit > Find in File) goes to a search box, which lists the
commits found (`Repo::search_commits`) in place of the graph, with no lanes: words in the message,
each in it whatever the case, `author:NAME`, and `path:PART` of a file it changed, with double quotes
around what has spaces. A hash's start alone finds its commit, also one of no branch listed. The
whole history is searched, 500 listed at first. The commits listed stay until those found are read,
with `searching...` over them, and typing on ends the git command of the search before
(`Repo::git_long`). Escape empties the box, and the graph is back at the
commit selected among those found, read 10000 deep for it at most.

A row over the commits says how many files are changed in the work tree, as the file tree last read
it (`Workspace::tell_graphs`), and a click shows them (ShowChanges). It is not there while the commits
are searched.

Up and down select a commit; enter, or a click, shows what it changed. Its right-click menu copies
the hash, compares the commit with the work tree, switches to a branch there, checks the commit out, makes a branch or tag at it or resets the
branch checked out to it (GITOPS-4), and starts the operations of GITOPS-5. OpenCommitMenu (shift-f10, or the menu key) opens it
for the commit selected. InteractiveRebase starts from the commit selected in the graph in front.

Tests: `graph.rs` in the core and `crates/detente-gui/tests/graph.rs`, and the acceptance suite's
`graph`.
