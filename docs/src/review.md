# Pull requests

detente opens a GitHub pull request as a [diff](views.md#diff-view) from the merge base to its head, with its conversation in the side panel. Its commits are fetched into the repository, and nothing is checked out.

```sh
detente review                 # list the pull requests asking for your review, and yours
detente review 12              # open one of the current repository
detente review OWNER/NAME#12   # or by its link
```

Pull requests need a [GitHub token](github-token.md). An agent can [review them with you](#agents-and-pull-requests).

![A pull request's description, files with viewed state, and a review thread under its line](images/pull.png)

## The GitHub panel

`secondary-alt-p` opens the lists in the side panel:

| Tab | Lists |
|-----|-------|
| Yours | the repository's pull requests that ask for your review, were pushed to since you reviewed them, are your own, or were viewed lately |
| For You | those of every repository: to review, reviewed, created, assigned, and mentioned, your kept searches, and the [inbox](#the-inbox) |
| All pull requests | a search of the repository's |
| Issues (`secondary-alt-o`) | a search of the repository's [issues](#issues) |
| Runs (`secondary-alt-u`) | the repository's [Actions runs](#github-actions-runs) |

A row says whether the pull request conflicts with its base, how many approve (a green check) or request changes (a red cross), whether its checks pass (a check), fail (a cross), or run (a clock), its size, and its age. A dot marks one that changed since you viewed it. `up`, `down`, and `enter` choose one, and `escape` goes back to the view.

`secondary-alt-n` (Review > Next Review) opens the next one that asks for your review, then those pushed to since you reviewed them. After you submit a review, the header offers the next one.

**Searching** takes GitHub's syntax, e.g. `label:bug author:ann`. The buttons over the results choose open, closed, or all, and add an author, labels, and the order to the search. The box in For You searches every repository you can see (`org:acme label:bug`), and its star keeps the search as a choice beside the others.

A pull request of a repository you have no folder of offers Clone, which puts it in `~/src/OWNER/NAME` as [`detente clone`](cli.md) does, or Open in Browser.

One you opened before shows at once as it was read last, also after a restart, and then updates, at the line you left it. `read_ahead` under `[github]` in the [settings](settings.md) reads those that ask for your review, and your own that you opened before, ahead of time.

### The inbox

Inbox, in For You, lists your unread GitHub notifications by repository. A click opens one at its latest comment and marks it read. The check mark, or `e`, takes it out, and the one beside a repository takes out all of its. GitHub does not give notifications to a sign in with the GitHub App or to a fine-grained token: use the `gh` CLI's sign in or a classic token.

## Read the changes

The keys are [those of a diff](views.md#move-through-a-diff). The ones to review with, while you are not typing in a box:

| Key | Does |
|-----|------|
| `space`, `shift-space` | next change, previous change |
| `v` | mark the file viewed and go to the next one not viewed |
| `x` | mark the change read and go to the file's next unread one, or take the mark off |
| `m` | go to the other end of moved code |
| `f6`, `shift-f6` | next, previous unresolved thread |
| `f4`, `shift-f4` | next, previous commit |
| `t` | filter the files |
| `c` | comment on the line or the selected ones |
| `r` | reply to the thread on the line |
| `e` | resolve or unresolve the thread on the line |
| `a` | open the review's box ready to approve: `secondary-enter` in it does |
| `?` | list everything that can be done here, with its keys |

The files list each one's lines added and removed, its unresolved threads, and whether it is viewed. Viewed files are synced with GitHub, and changes marked read are kept on this computer. The bar over the list shows how many lines are viewed, and buttons there list only the unviewed files or group them by directory. Review > Mark Generated Files Viewed and Mark Listed Files Viewed (those the filter leaves) mark many at once.

Definitions and references are searched for by name in the pull request's revisions, or come from [a language server on its code](#a-language-server-on-the-code).

### Only some of the changes

| To see | Do |
|--------|----|
| What changed since you last looked | click "3 files changed since you were here" in the header |
| What changed since your last review | Since my review in the header, also after a force-push |
| One commit | `f4`, a click on the number of commits in the header, or a click on a commit in the timeline |
| Several commits | click one in the timeline and shift-click another |
| All of it again | All changes |

What a merge of the base branch or a rebase onto it brought is left out of the changes since your review, except in files where it conflicts with what you reviewed (this needs git 2.38 or newer).

While the diff ends at the newest commit, its threads show and its new lines take comments. Comment on removed lines, and on earlier commits, in all changes. A selection from a removed line to a new one is commented as that range; a suggestion in it covers the new lines only.

## The conversation

The header's conversation button shows it in the side panel: the description, the checks, the reviewers, assignees, and labels, the timeline, the threads, and a box to comment. A click on a heading folds its section, in every pull request.

- **Checks**: failed ones come first, and those skipped, or many that passed, are behind a button. A GitHub Actions check opens [its run](#github-actions-runs), Show Log opens a failed one's log at the first error, and Re-run failed starts the failed jobs again.
- **Reviewers, assignees, labels**: the button in each row lists what to add, and an x takes one off. One you add stays in the list, marked with a check, and a second click on it takes it off again. A team is asked for its review as `org/team`. The button beside someone who reviewed asks for their review again. Dismiss, on a review that approves or requests changes, asks why.
- **Details**: what the last commit was deployed to, with links, the issues it closes, the milestone, what you are notified of, and whether only collaborators can comment.
- **Edit** in the header changes the title and description. If someone else changed them on GitHub meanwhile, both changes are put in the box, for you to look at and save. A task (`- [ ]`) in a description you may edit is ticked with a click.
- **Comments** can be reacted to, quoted, edited, deleted, and hidden for everyone, as far as GitHub lets you. The right-click menu copies a comment's link or opens an issue that quotes it.
- **Links** to a pull request, an issue, a run, a commit, or a file open in the app when a folder you opened has the repository. Hold `secondary` to open one in the browser.
- **Pictures** that GitHub serves are drawn. One on another host shows its text, as asking for it would tell that host who reads the comment.

The header says when something stands in the way of merging. The window looks for changes every minute, and `f5` reads the pull request again. While its checks run a window in the background does too, and [notifies](settings.md#notifications) when they finish.

## Comment

Click the `+` beside a line number, or select lines and press `c`. Comment on file, in the header, is for the whole file, also an image.

- Comment now posts it at once. Start a review keeps it until you submit the review, and Add to review adds to the one begun, also one you began on GitHub or in the web app.
- `secondary-enter` does what the leading button does, in every box.
- `@` and `#` list the people, or the pull requests and issues, that complete what you type.
- Preview draws the Markdown.
- The arrow at the right lists the [replies you saved on GitHub](https://github.com/settings/replies). A click writes one at the cursor. This needs a token with [the scope](github-token.md#permissions).
- Suggest adds the lines as a `suggestion` to edit.

A suggestion shows as the lines it replaces and its own. Commit suggestion, under one on new lines, commits it to the pull request's branch. To commit several as one, click Add to batch on each and then Commit in the header. The commit credits who suggested them.

Text you did not send, edits of a description or a comment included, is kept until the tab closes, which asks first, and is back after a crash. A new comment stays on its lines when you go to another file. A reply to a thread that was deleted on GitHub goes in the box to comment on the pull request.

## Threads

Threads show under their lines, with Reply and Resolve. The header's threads button (unresolved / all) lists them by file:

| Choice | Lists |
|--------|-------|
| Open | those not resolved |
| Waiting for you | the open ones on your own pull request, or with a comment of yours, where someone else wrote last. `f6` then goes through only these |
| All | the resolved ones too |

Resolve outdated resolves every open thread on lines that changed since.

## Finish the review

`secondary-shift-enter`, or Review in the header, opens the box to submit it:

| Button | Does |
|--------|------|
| Comment (`secondary-enter`) | submits the pending comments and the summary |
| Approve, Request changes | submits them with that verdict; not on your own pull request |
| Approve and merge, or Approve and queue with a merge queue | approves, and merges as Actions offers first: at once, through the merge queue, or with auto-merge while a check or another review is missing. It asks first |
| Discard | drops the pending comments, once confirmed |

Others see nothing until you submit. The review is of the commit you read: when another is pushed meanwhile, the header says so first.

## Merge

Actions, in the header, says how the pull request stands (approvals, checks, conflicts, and what the base branch's rules still want) and has what you may do:

| Button | Does |
|--------|------|
| Squash, merge, or rebase | merges it, as the repository allows, once confirmed, with the commit's message to edit. Delete the branch after merging deletes it on GitHub, and opens what was opened into it into the base |
| Merge when ready | turns on auto-merge, while something is missing |
| Add to merge queue | in place of merging, where the base branch has a queue |
| Update branch | merges the base's latest commits into it |
| Rebase branch | has GitHub put its commits on top of the base, as new commits |
| Resolve conflicts | see [below](#resolve-its-conflicts) |
| Push | pushes the commits the branch here has and the pull request lacks |
| Revert, Restore branch | once merged: opens a pull request that takes it back, or restores the deleted branch |
| Delete branch | once merged, when its branch is still there and you may delete it: asks first. A branch with commits pushed since the merge is kept |
| Ready for review, Convert to draft, Change base, Close, Reopen | change the pull request. A button beside the box to comment closes or reopens it with what you wrote |
| Check out | switches the work tree to its branch. Pushing and pulling go to where the branch is from, also a fork |
| In a new folder | checks it out in `NAME-BRANCH` beside the repository's folder (a `git worktree`) and opens a window there |
| Run tests, Start language server | run [the tests](#running-the-tests) or [a language server](#a-language-server-on-the-code) on its code |

Most are in the Pull Request menu and the command palette too.

### Resolve its conflicts

Resolve conflicts, in Actions, checks the branch out, merges the base's latest commits into it, and opens the [conflicts](conflicts.md). Settle them and Continue, then choose Push in Actions. Nothing is pushed until then. Commit or stash your own changes first.

## Stacks

Pull requests that build on each other are joined by a line in the lists, and Next Review goes through them from the lowest up. The header says the place of one, e.g. `2 of 3`: click it to list the others. Each one's diff is only its own changes. Pull Request > Next in the Stack and Previous in the Stack go up and down.

- The conversation's Stack card has the state of each. Link on GitHub makes them a stack there, and Unlink takes it apart.
- Merging one in a stack on GitHub merges those below it too. Actions names them, and has Rebase the stack on GitHub.
- To add to a stack, commit on a branch made from another pull request's and open [New Pull Request](#open-a-pull-request). It offers to open into that branch, and Stack it on #N links the two.
- Once a lower one is merged and its branch is still there, Actions of the next has Change base to `main`: merged into the old branch, its changes would not get there.
- After a change to a lower one, check out the top branch and rebase it (Git > Rebase onto Branch... or [Interactive Rebase...](git.md#interactive-rebase)): the branches below move along when you say so. Git > Push Stack... then pushes them together.

## Running the tests

Run tests, in Actions (or Review > Run Tests), runs the tests of the pull request's code in a hidden copy, in a tab. Your work tree and branch are not touched. Without a pull request in front it runs those of the work tree.

![A run of tests: the command, "1 failed, 2 passed", the failed test, and the output with a link to its line](images/tests.png)

| To run | Do |
|--------|----|
| all tests | Run tests, or Run all in the tab |
| the test at the cursor, else those of its module, class, or file | `secondary-shift-r` (Run Test Here), or a click on the triangle beside the test's line in a work tree file |
| those that failed | Run failed |
| the same ones again | Run again |

Stop ends the run. The failed tests are listed over the output, and a click goes to why. A place the output names (`src/a.rs:12:5`) is a link to that line. The tab's icon turns green or red, and yellow when no test ran. A window behind others [notifies](settings.md#notifications) when the tests finish. A run ends with its command: what that leaves running in the background goes on.

In a work tree file the mark beside a test's line is a tick when it passed the last time it ran, and a cross when it failed.

The command is in the box at the top of the tab, to edit and run with `enter`. It starts as the one for the repository's files (`cargo test`, `go test ./...`, `npm test`, `pytest`, and so on), or as `[tests]` in the [settings](settings.md) says. Running one test or the failed ones works with these:

| | Run Test Here | Run failed |
|---|---|---|
| `cargo test`, `cargo nextest run`, `go test`, `pytest`, `mix test` | yes | yes |
| Jest, Vitest (as the `test` script of `package.json`), RSpec | yes | no |

Tests run on your computer, as you. detente asks first when the code is not yours. The hidden copy stays until the tab is closed, so a second run builds only what changed.

## A language server on the code

In a pull request, definitions and references are searched for by name. Start language server, in Actions, has the language's own server answer instead, with implementations, types, callers, hovers, and problems on the diff's lines. It checks the head out into a hidden copy, starts the server there, and follows what is pushed.

A server can run the code it reads (rust-analyzer runs build scripts and macros), so it never starts by itself, and detente asks first unless the pull request is yours. Start it only on code you trust. Rows removed from the base, and a diff limited to some commits, are still searched by name. Stop language server, or closing the pull request, ends it and removes the copy.

## GitHub Actions runs

Review > Action Runs (`secondary-alt-u`) lists the repository's latest runs: all, those waiting for an approval, those running, and those that failed, of one workflow or of the branch checked out.

- **A run** opens in a tab with its jobs, their steps, and how long each took, failed jobs first. Under its title are its workflow file, pull request, and commit, and under its jobs the artifacts to download. A job that failed or was cancelled shows what GitHub says of it, e.g. why no machine took it.
- **A log** opens from a step, or from Show Log at the first error. `f8` and `shift-f8` go through its errors and warnings.
- **With write access** you can cancel the run, or start all of it, its failed jobs, or one job again. Run, over the list, starts a workflow by hand (one with `workflow_dispatch`): choose it, the branch or tag, and its inputs. The run it becomes opens.
- **A run that waits to deploy** names the environment and who can approve it. Approve and Reject send your decision with a comment. This needs a token with [the permission](github-token.md#permissions).
- **A run of a new contributor** waits to start: Approve and Run starts it.

## Open a pull request

The plus over the list, or Review > New Pull Request..., opens one from the branch checked out. Changes you have not committed are left out.

1. Choose the branch to open it into. The form lists the commits, the files that conflict with the base, and Changes, which shows the diff.
2. Write a title and description. They start from the commits or the repository's template, and buttons choose among several.
3. Add reviewers, assignees, and labels, and check Draft if it is one.
4. Push and open (Open when the branch is pushed already) pushes the branch and opens the pull request.

## Issues

An issue opens in the panel, or with Open in Tab at full width: its description, comments, what happened between them, and a box to comment. The pencil edits its title and description. Assignees and labels are changed as [a pull request's](#the-conversation), and Details has its type, parent and sub-issues, what blocks it, and the branches made for it. New branch there makes one on GitHub, and Check Out switches to one. Close issue asks whether it was completed, is not planned, or is a duplicate of another. A comment you have written is posted with it.

The plus on the Issues tab, or Review > New Issue..., opens a new one, from one of the repository's templates if you choose it. The button at the top right opens GitHub's page, for a repository with issue forms.

## Without a connection

Comments, replies, and viewed marks made while GitHub cannot be reached are marked `not sent yet` and sent once it is, also after a restart. Send now, in the header, tries at once. A comment goes to the lines you read, also when the pull request changed meanwhile. All of it is sent as the account that wrote it: while another is signed in, it waits. Quitting while something is being sent asks first: Quit When Done waits until GitHub has it.

One that GitHub refuses is marked `refused`: point at the mark to see why, then edit it, delete it, or send it again. When GitHub's answer to a comment was lost, detente looks for the comment before it sends it again. When it finds none, the text stays in its box and the error says that it may have been posted. A review is looked for the same way: once the pull request is read again and has a review of yours with that state and text, sent since, the summary box is emptied and the warning goes. A merge asked for with an approval goes on when that was less than two minutes ago. A thread with a reply that is not sent yet shows the `not sent yet` mark in the Threads list. A reply whose thread was deleted meanwhile is shown as a comment on the pull request, with its text: edit it, delete it, or press Post as a comment to send it as one.

Submitting a review and resolving threads need a connection.

## Agents and pull requests

An agent opens a pull request in its window, reads its threads, checks, and logs, comments in your pending review, replies, resolves, and submits when you ask for it. [Findings](agents.md#findings) you tick can go into the review as comments. See [Working with an agent](agents.md#tools) for the tools.
