# Pull requests

```sh
detente review 12
detente review OWNER/NAME#12
detente review https://github.com/OWNER/NAME/pull/12
detente review                 # list the pull requests asking for your review, and yours
```

The pull request is read with your [GitHub token](github-token.md), and its commits are fetched into the current repository when missing, so nothing is checked out. It opens as a diff from the merge base to the head, under a header with its state, who approved it or requested changes, its number, title, author, and branches. Its description opens beside it, at the top of the conversation. The diff shows as soon as its commits are here, and its comments and timeline when GitHub has answered with them.

`secondary-alt-p` lists pull requests in the side panel: review requested from you, yours, and recently viewed (Yours). Each row says whether it conflicts with its base, its comments, how many reviewers approve (a green check) or request changes (a red cross), whether its checks pass (a check), fail (a cross), or run (a clock), the lines it adds and deletes, and how long ago it was updated. Yours is read again every 3 minutes while detente is in front. The list opens on the tab shown last; `secondary-alt-o` opens it on Issues. Either key gives the list the keys: `up` and `down` (`j` and `k` in vim mode) move through the rows, `enter` opens one, and `escape` goes back to the view. The All pull requests and Issues tabs search every pull request or issue of the repository on GitHub as you type, filtered to Open, Closed, or All; the box takes GitHub's search syntax, e.g. `label:bug author:ann`. Results come 50 at a time: Load more (or `down` from the last row) reads the next 50. A pull request opens at once with what the list says of it: its description and conversation show when GitHub answers, and its diff once its commits are fetched. You can pick others meanwhile; each is read in its own tab, and its row has a spinner until it is done. One you opened before shows as it was read last, also after a restart, then updates; the last 100 are kept on disk, readable only by you (see `DETENTE_RECENT` in [the CLI](cli.md)). The first 10 that ask for your review are read, and their commits fetched, when the list is, so they open at once too; `read_ahead = false` under `[github]` in the [settings](settings.md) turns that off.

An issue opens in the panel with its description and comments, what happened between them (labels, what closed it, the pull requests and issues that mention it, which a click opens), and a box to comment (`secondary-enter` posts). Its comments can be reacted to, edited, and deleted as a pull request's can (below), and the description reacted to; Quote adds either to your comment. Open in Tab moves the issue to a tab, to read it at full width, with its assignees, labels, and details beside it when there is room. On an issue you can edit, the pencil changes its title and description (`secondary-enter` saves). Close issue asks whether it was completed, is not planned, or is a duplicate of another, which you name by its number or link, and Reopen issue opens it again. When you have written a comment, either posts it first. With triage access to the repository, the buttons beside the labels and the assignees list those to add, and an x takes one off; Assign yourself is there while nobody is assigned.

The plus on the Issues tab, or Review > New Issue..., opens a new issue: a title and a description, with a button for each of the repository's issue templates. A template fills the title and description, and asks before replacing what you wrote. With triage access to the repository you choose assignees and labels too, starting from the template's; without it GitHub adds the template's. The button at the top right opens GitHub's page for a new issue, for a repository with issue forms. Open creates the issue and shows it.

A dot marks a pull request that changed since you last viewed it. Above a search's results, Author, Label, Assigned, and Draft add `author:`, `label:`, `assignee:@me`, and `draft:true` to the box (all but Author take them out again). Label shows the labels in their colors, with a box that narrows them; `enter` picks the first. The button beside the number of results sorts them: recently updated, newest, oldest, most commented, or most reactions, which add `sort:` to the box.

For You lists the pull requests of every repository that ask for your review, leaving out archived repositories. Created, Assigned, and Mentioned there list your own, those assigned to you, and those that mention you or have a comment that does. One opens from the listed repository or a folder you opened lately whose remote is its repository. With neither, Clone puts the repository in `~/src/OWNER/NAME` ([`detente clone`](cli.md) does the same) and opens the pull request, or Open in Browser shows it on GitHub.

Inbox there lists your unread GitHub notifications by repository, and its button says how many there are. A click opens one, at its latest comment, and marks it read. The check mark, or `e` at the one chosen with the arrows, takes it out of the inbox, and the check marks beside a repository's name take out all of its. GitHub does not give notifications to a sign in with the GitHub App or to a fine-grained token: use the `gh` CLI's sign in or a classic token.

`secondary-alt-n`, or Review > Next Review, opens the next pull request that asks for your review, of those For You lists while it shows, else of the listed repository. A stack is gone through from its lowest up. Once you submit a review, the header offers the next one and says how many are left.

The lists join the pull requests of a stack with a line, the highest first. One in a stack (GitHub's, or opened into another open one's branch) says its place after its base in the header, e.g. `2 of 3`. Click it to list them and go to one. Pull Request > Next in the Stack and Previous in the Stack go one up and one down. Each one's diff is only its own changes.

The conversation has a Stack card with each of them: its state, reviews, checks, and size. Link on GitHub makes them a stack on GitHub, and Unlink takes it apart. Merging one in a stack on GitHub merges those below it too, and Actions says which, and what is in the way.

To add to a stack, commit on a branch made from another pull request's and open New Pull Request. It offers to open into that branch, and Stack it on #N links the two.

A pull request opened again shows the file and line you left it at. When commits were pushed since, the header has "3 files changed since you were here", which limits the diff to them.

`detente PATH` opens a repository on its uncommitted changes (or its README) and lists its pull requests when it has a GitHub remote.

![A pull request's description, files with viewed state, and a review thread under its line](images/pull.png)

## Reading

- **Files**: each file's added and removed lines and a viewed circle (a check once viewed), synced with GitHub; a dot marks files changed since viewed. A comment icon counts the file's unresolved threads (resolved ones, muted, when none are). Viewed over the diff, or `alt-shift-v`, marks the shown file and goes to the next one not viewed; `alt-v` marks it and stays. `x` (or `alt-x`) marks only the change at the cursor, or those selected, read: it is dimmed, its lines count in the bar, and the file's row says how much of it is read. Once all of a file's changes are read the file is marked viewed. The marks are kept on this computer, not on GitHub, and a change whose lines are edited is unread again. Review > Mark Generated Files Viewed and Mark Listed Files Viewed (those the filter leaves in the list) mark many at once. Over the list, the files viewed and a bar of the lines viewed, and buttons to list only unviewed files or group them by directory.
- **Conversation**: the header's conversation button (with its event count) shows the description, the head commit's checks with their states (failed ones first), the reviewers, the labels, and the timeline (commits, force-pushes, reviews, comments, review requests, labels, assignments, base changes, stacks, auto-merge, the merge queue, and mentions) at the top of the side panel, with a box to post a top-level comment. Click a mention to open the issue or pull request it is in. A click on a heading folds its section to that line, in every pull request. The side panel stays shown while it is open; the button closes it.
- **Links**: `#123`, `owner/name#123`, `@name`, and commit hashes in descriptions, comments, and issue bodies are links. One to a pull request, an issue, a comment on one, an Actions run, a commit, or a file opens in the app when a folder you opened has its repository; hold `secondary` or use the middle button to open it in the browser.
- **Folded parts**: a `<details>` shows its summary, and a click on it shows the rest.
- **Code blocks**: the button in a block's corner copies it, in comments, issues, and Markdown files.
- **Tasks** (`- [ ]`) in a description you may edit are ticked with a click.
- **Pictures** in descriptions and comments show when GitHub serves them (attachments, files in a repository, workflow and Dependabot badges); a click opens the original. One on another host shows its text, as asking for it would tell that host who reads the comment. An animated one shows its first frame.
- **Review threads** show under their lines, with Resolve, Reply, and outdated threads marked. The conversation panel also lists every thread with its state (open, outdated, resolved, pending); click one to read it and reply or resolve there, or Go to code. Unresolved only filters the list, and more than 5 resolved ones are behind a button at its end. The header's threads button (unresolved / all) opens the list on its own, grouped by file, in the conversation's place.
- **Comments** show their reactions; click one to add yours or take it away, or the smiley to pick another. Comments GitHub lets you change (your own, and others' where you have write access) have Edit (Save or `secondary-enter` to send) and Delete, which asks again before deleting. Hide, where you may, folds a comment for everyone, with the reason you pick, and Unhide takes that back. A hidden comment shows its reason until you press Show.
- **Refresh**: the header's Refresh (`f5` or `secondary-r`) reads the pull request from GitHub again. The window checks every minute while you are using it and does the same when the pull request changed, unless the diff is limited to some commits or a reply or new comment box is open: then the header says it changed. In the background it checks every 5 minutes while the checks run, and [notifies](settings.md#notifications) when they finish. GitHub opens the pull request's page in the browser.
- **Code navigation** works inside the pull request's revisions: `secondary-click` an identifier for its definition, `alt-f12` to peek at it, `shift-f12` for references.

## A language server on the code

In a pull request, definitions and references are searched for by name. Start language server, in Actions (or Pull Request > Start or Stop Its Language Server), has the language's own server answer instead: it checks the head out into a hidden copy, a `git worktree` in the cache directory (`~/.cache/detente/trees`, or `~/Library/Caches/detente/trees` on macOS), and starts the server there. Your work tree and branch are not touched. Go to definition, references, implementations, types, callers, and hovers then answer from the diff and from the files opened from it, and errors and warnings are underlined on the diff's lines.

A server can run the code it reads (rust-analyzer runs build scripts and macros), so it never starts by itself, and detente asks first unless the pull request is yours. Start it only on code you trust. While it runs, it follows what is pushed. A diff limited to some commits, and rows removed from the base, are still searched by name. Stop language server, or closing the pull request, ends it and removes the copy, with anything built there.

## Running the tests

Run tests, in Actions (or Review > Run Tests), runs the tests of the pull request's code in a hidden copy like the one above, in a tab. The output shows as it is written, and each place it names in the repository (`src/a.rs:12:5`, `File "a.py", line 3`) is a link to that line at the pull request's head. When the tests fail, the first place about a failure is selected; up and down go to the others, and enter opens one. Stop ends the run and what it started. Code that is not yours is asked about first: it runs on your computer, as you.

How many tests failed and passed is said over the output as it is written, and those that failed are listed: a click goes to why. Run failed (or Review > Run Failed Tests Again) runs only those again, for `cargo test`, `cargo nextest run`, `go test`, `pytest`, and `mix test`. Tests of Jest, Vitest, Mocha, Node, and RSpec are counted and listed too. The tab's icon turns green or red, and a window behind others [notifies](settings.md#notifications) when they finish.

![A run of tests: the command, "1 failed, 2 passed", the failed test, and the output with a link to its line](images/tests.png)

The command is in a box at the top of the tab, to edit and run again with enter; it is kept until detente quits. It starts as `[tests]` in the [settings](settings.md) says, or as the usual one for the repository's files: `cargo test`, `go test ./...`, `npm test`, `pytest`, and so on. The copy stays until the tab is closed, so a second run builds only what changed.

With no pull request in front, Run Tests runs the tests of the work tree.

`secondary-shift-r` (Run Test Here in the right-click menu) runs only the test at the cursor, or outside of one the tests of its module, class, or file: in a work tree file, saving it first, or in a pull request's diff, in its hidden copy. In a work tree file a click on the triangle beside a test's line does the same. **Run again**, or the same key in the tab, runs it again, and **Run all** goes back to all of them. The command is made from the one in the box, narrowed: for `cargo test`, `cargo nextest run`, `go test`, `pytest`, `mix test`, and `rspec`, and for a `test` script of `package.json` that runs Jest or Vitest. In a Rust workspace only the file's package and target are built.

## Reviewing

While you are not typing in a box, each step has one key:

| Key | Does |
|-----|------|
| `space`, `shift-space` | next change, previous change |
| `v` | mark the file viewed and go to the next one not viewed |
| `x` | mark the change read and go to the file's next unread one, or take the mark off |
| `m` | go from moved code to where it was, or from there to where it is |
| `c` | comment on the line or the selected ones |
| `r` | reply to the thread on the line |
| `e` | resolve or unresolve the thread on the line |
| `a` | open the review's box ready to approve: `secondary-enter` in it does |
| `?` | list everything that can be done here, with its keys |

Point at a row and click the `+` beside its line number to comment on it. To comment on several, drag over their line numbers (or select their text), then click the `+` or press `alt-c`. With no review pending, Comment now posts it at once and Start a review begins one; with one pending, Add to review adds it. `secondary-enter` in the box does what its leading button does, as it does in a reply and in the conversation's comment box. Every box for Markdown has Preview, which draws it as GitHub comments are drawn here; Write goes back to typing. In these boxes, typing `@` and part of a name, or `#` and part of a number or title, lists what completes it: the people of the pull request or issue and then those GitHub can assign, or the pull requests and issues listed or opened. Up and down move in the list, `enter` or `tab` takes the row, a click does too, and `escape` closes it. Comment on file, in the header, comments on the whole file (also an image or a folded file); such comments show above the file's lines. Suggest adds the lines in a `suggestion` block, in that box, in a reply, or when editing a thread's comment. A suggestion is drawn as the lines it replaces in red and its own in green, and one in a thread on new lines only has Commit suggestion, under the lines and in the conversation, which commits it to the head branch while the pull request is open and then reads the pull request again, so the next one can be committed.

`f6` and `shift-f6` (or the arrows by the header's thread count) go to the next and previous unresolved comment, across files. Resolve outdated, over the list of threads, resolves every open thread on lines changed since.

The header's Review (or `secondary-shift-enter`) opens the summary box with Comment, Approve, Request changes, and Discard; `secondary-enter` in the box submits it as Comment. Approve and merge, for an open pull request that has no conflicts, asks to confirm and then approves it and merges it the way Actions offers first: at once when GitHub says it can be merged, or with auto-merge when it waits for a check or another review. When something else is in the way, it stays approved and the header says why. Comment needs a summary or pending comments, and Approve and Request changes are not offered on your own pull request. Nothing is published until you submit, and Discard asks first. A summary is kept when you close its box, and a reply when you reply to another thread; a reply box's Cancel drops it.

The header says when something stands in the way of merging: conflicts with the base, behind (the branch needs the base's latest commits first), or blocked (a required review or check is missing). Click it, or Actions, for why: which required checks failed or have not finished, how many approvals are needed, and what else the base branch's rules want.

The header's Actions opens a panel, with what you may do in the repository. Its first line says how an open pull request stands: its approvals or who requested changes, its checks, and whether it conflicts with its base. Under it are a row to merge it, one to change it, and one to work on it here: squash its commits and merge, merge them, or rebase them and merge, those the repository allows (each says how many commits and asks to confirm, and fails if the branch moved since it was read; a merge or squash shows its commit's title and message to edit, filled as GitHub would, and Delete the branch after merging removes the branch from GitHub, not your local one; while merging is blocked, Merge when ready turns on auto-merge, where the repository allows it), Turn off auto-merge, Convert to draft, Ready for review for a draft, Update branch when the base has commits the branch lacks (GitHub merges them into it), Close (which asks to confirm) or Reopen, Check out, which switches the work tree to the pull request's branch at its head, and Start language server ([below](#a-language-server-on-the-code)). In the conversation, a GitHub Actions check opens [its run](#github-actions-runs) and another one its page in the browser, a failed GitHub Actions check's Show Log opens its log in a tab at the first error, Re-run failed starts the failed jobs of each Actions run again, and a reviewer who reviewed has a button to request their review again (changes they requested stand until then, with a clock). A check the base branch requires says so. If you can write to the repository, a review that approves or requests changes has Dismiss, which asks why. When you can edit it, the reviewers, assignees, and labels there each have a button that lists what to add, and assignees and labels can be removed. For a merged pull request Actions has Revert, which asks to confirm and opens a pull request that takes its changes back, and Restore branch when its branch was deleted. When the base branch has a merge queue, Actions has Add to merge queue, or Take out of the queue. Edit, in the header of a pull request you can change, opens boxes for its title and description (ctrl-enter saves), and Change base in Actions opens it into another branch.

The Details card in the conversation, and on an issue, has the issues the pull request closes (or the pull requests that close the issue), an issue's type, its parent and sub-issues, what it is a duplicate of, what blocks it and what it blocks, the milestone, whether you are notified of everything, of what you take part in, or of nothing, and whether only collaborators can comment. A click on an issue or pull request opens it. Change picks the milestone, and Lock asks to confirm.

The Pull Request menu and the [command palette](views.md#command-palette) also have these: suggest a change, reply to or resolve a thread, resolve the outdated ones, finish the review, approve, approve and merge, show the conversation or threads, check out, start or stop its language server, and merge or close (which opens the Actions row, and merges nothing by itself).

When the pull request conflicts with its base, Actions has Resolve conflicts: it checks the branch out, merges the base's latest commits into it, and opens the [conflict view](conflicts.md#the-conflict-view). Settle the conflicts and Continue, then go back to the pull request and choose Push in Actions. Commit or stash your own changes first. Nothing is pushed until you choose Push, which shows whenever the branch here has commits the pull request lacks.

### Without a connection

Comments, replies, and viewed marks made while GitHub cannot be reached are kept and marked `not sent yet`. They are sent once it is reached again, also after a restart. Send now, in the header, tries at once. Until then a comment can be edited or deleted as usual. When GitHub refuses one, it is marked `refused`: point at the mark to see why, then edit it, delete it, or send it again. Submitting a review and resolving threads need a connection.

## Opening a pull request

The plus over the pull request list, or Review > New Pull Request..., opens one from the branch checked out. Choose the branch to open it into, and write a title and description: they start from the branch's commits, or the repository's pull request template. With templates, buttons over the title choose among them and the commits. Over the commits is what they change together: Changes shows it as a diff, to look it over before anyone else does, and a click on a commit shows that one's. The form says which files conflict with the base. Add reviewers, assignees, and labels with the button beside each; they are set once it is opened, and shown to those with triage access to the repository. Push and open (Open when GitHub has the branch already) pushes the branch, opens the pull request, as a draft if you check Draft, and shows it. Changes you have not committed are left out.

## GitHub Actions runs

Review > Action Runs (`ctrl-alt-u`, `cmd-alt-u` on macOS) lists the repository's latest runs: all, those waiting for an approval, those going on, and those that failed. **Workflow** lists only one workflow's, and **This branch** only those of the checked out branch. Choose one to open it in a tab, which shows its jobs, their steps and logs, and how long each took. A click on a step shows the job's log from where the step begins, and Show Log from its first error. Under the run's title are links to its workflow file, its pull request, and its commit, and under its jobs what it left to download (artifacts), which the browser fetches. With write access to the repository there are buttons to cancel the run or start all of it, its failed jobs, or one job again. A run that goes on is read again while its tab is shown.

A run that waits to deploy, e.g. a release, names the environment and who can approve it. When you can, Approve and Reject send your decision, with a comment if you write one. A run of a contributor new to the repository waits to start: Approve and Run starts it. A pull request's Checks list the runs that wait, with Review.

A link to a run opens it too ([links](views.md#links)). Approving needs the token to have [the permission](github-token.md#permissions).

## Incremental review

The header says how many commits a pull request has: click it (or Pull Request > Commits...) to list them, and choose one to show only what it changes, with its message over the diff. A click on a commit in the timeline does the same, and a shift-click on another takes the range. `f4` and `shift-f4`, or the arrows beside the commit shown, go to the next and the previous one; a click on the revisions over the diff starts at the first. Since my review limits the diff to what changed after the commit you last reviewed, across force-pushes. All changes goes back.

While the diff ends at the newest commit, its threads show and you can comment on its new lines and its files. Comments on removed lines, and on earlier commits, are made in all changes.

## Agents and pull requests

An agent can open a pull request (`open_pr`), add comments to the pending review (`add_review_comments`), read it back (`get_review`), and submit it (`submit_review`). It can read the review threads (`get_threads`), reply to one in the pending review (`reply_to_thread`), and resolve one (`resolve_thread`). Accepted [findings](agents.md#findings) become comments in the pending review. See [Working with an agent](agents.md).
