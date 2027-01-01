# Changelog

All notable changes to `detente` are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project aims to
follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.21.5] - 2027-01-01

### Added

- A diff between two revisions, as `detente diff main...`, follows its branches: it is read again once one of them is at
  another commit, and where the branch left `main` is found again. `f5` reads any diff again at once.
- Files and changes of such a diff are marked viewed and read as those of the work tree and a pull request are.
- The commits of such a diff are gone through one by one: `f4` and `shift-f4`, a click on the revisions in its header, and
  the list of commits. All changes goes back to the whole.
- The box for the commit message says which branch the commit goes to.

### Changed

- The tab and the header of a diff from where a branch left another say `main...HEAD`, not a hash, and the tab says that
  before the repository.
- Compare With... lists the default branch before the others.
- Why an action did nothing in a diff leaves by itself after a while. What failed stays until dismissed.
- A text cursor stops blinking after 10 seconds without input, so an idle window does not draw.

### Fixed

- A backtick without its other in a Markdown file had the rest of the file colored as code, and a long file had no
  colors in its text.
- After an edit in a file the window kept drawing with a diff shown.

## [0.21.4] - 2026-12-31

### Changed

- Buttons in the headers have a border, and those that belong together share one, so they are told apart from what the
  headers only say: a pull request's, a diff's, a commit's, a file's, an issue's, a run's, the commit graph's, and a
  conflict view's, and the filters of the lists.

### Security

- Update `zbus` to 5.19.3 and 6.12.0, which fix a deadlock in D-Bus calls (RUSTSEC-2026-0752). On Linux, detente
  talks to the keychain, file dialogs, and notifications over D-Bus.

## [0.21.3] - 2026-12-30

### Fixed

- The outline of a Markdown file shows a link in a heading by its text when the link is defined elsewhere in the file, as
  in `## [1.0.0]`, and leaves out such pictures. `#anchor` leads to those headings.
- A heading in a list has its own level in the outline.
- detente said at its start that it had crashed when it had only shown a comment its Markdown parser fails on.
- A change to a field of C's `typedef struct { ... } Name;` is listed under `Name`, and the path bar names it there.
  `typedef struct Name { ... } Name;` is in the outline once.
- Vim keys, where they did something else than vim:
  - `J` with a count puts a space between two lines with an empty one between them.
  - `{`, `}`, `ip`, and `ap` do nothing with a count that cannot be met (`d3}` with two paragraphs left), nor does `$`
    with a count on the last line. `2ap` takes two paragraphs.
  - `dge` at the start of the file deletes nothing.
  - A deletion over more than a line that leaves only blanks takes those lines.
  - `da"` takes the blanks after the string, else before it, and `di"` with a count its quotes.

## [0.21.2] - 2026-12-30

### Added

- The headings of a Markdown file are its outline: `secondary-shift-o` lists them, the path bar names the sections the
  cursor is in, and the list of what a diff changes names the sections changed. Choosing one in the preview scrolls the
  preview to it.

### Fixed

- A file edited in the second it was committed or checked out, to a text of the same length, was missing from a diff of
  the work tree while there were untracked files.
- Go to Symbol listed words of prose, such as `type of` in a README, as declarations.
- `detente conflicts` lists the conflicts of a file for which `conflict-marker-size` is set in `.gitattributes`: it
  found none, and exited 0. `detente resolve` writes those it leaves with markers of that size.
- In the preview of a Markdown file, `#anchor` leads to headings underlined with `===` or `---`, to those in HTML, and to
  an element with that `id` or `name`. Lines with `#` in indented code and in longer fences no longer count as headings.

## [0.21.1] - 2026-12-30

### Changed

- The comments on a commit are read again each time they are shown, and leave room for the diff in a low window.

### Fixed

- The form that starts a workflow gave an input the default of another workflow's input of that name.
- In that form, None can be chosen for an environment that has a default, and is not offered for a choice that has one.
- With the branch cleared, that form reads the default branch's workflows, rather than have GitHub refuse to start one.
- Whether a workflow was started is told when the form is closed meanwhile.

## [0.21.0] - 2026-12-30

### Added

- The bar over a commit's diff has a button that shows what is said of the commit on GitHub, with a box to comment.
  A comment on a line leads to it.
- The Details of an issue list the branches made for it on GitHub, make one named after the issue, and check one out.

### Fixed

- `#12`, `@name`, and commits in the notes of a release, in the update window, are links.
- `zbus` and `zvariant` are at versions without RUSTSEC-2026-0724, RUSTSEC-2026-0740, and RUSTSEC-2026-0741, by which a
  message on D-Bus could cut the app off from it.

## [0.20.0] - 2026-12-29

### Added

- Run, in the list of Actions runs, starts a workflow by hand: which, the branch or tag, and its inputs. The run it
  becomes opens.
- A job that failed or was cancelled shows what GitHub says of it, e.g. why no machine took it.
- Details of a pull request lists what its last commit was deployed to, each with a link to it.
- The replies saved on GitHub are listed by a button over each comment box. The token needs the `read:user` scope.

### Changed

- The install directions put Homebrew first and cargo last.

### Fixed

- A job that never started has no Show Log, which failed.

## [0.19.0] - 2026-12-29

### Added

- A reaction pointed at says who left it: the logins GitHub names (11 at most for each reaction) and how many more.
- `detente update` (or `self-update`) updates detente to its latest release, or the one `--to` names, the way it was
  installed; for cargo it runs `cargo install`. `--check` only says whether there is one.

## [0.18.0] - 2026-12-28

### Added

- The commit message starts with what `commit.template` has, without its comments.
- "attempt 2" on an Actions run opens the attempt before it in the browser.

### Changed

- The web app is at `https://detente.sh`, which links to it lead to now (`[web] url`).
  `detente.kominick.com` still leads there.

### Fixed

- Pull requests open with a classic token that has the `repo` scope only. GitHub refused them for the names of teams,
  which take `read:org`.
- Squash in an interactive rebase keeps the lines of the messages that start with `#`. git took them for comments.
- Ours and Theirs of a file that both sides renamed take that side's version. git's conflict markers were committed when
  it had merged the two.
- A message being written in an interactive rebase stays when `escape` is pressed on the list, and is taken when the
  message of another commit is opened. Closing the graph asks before it drops an edited list of commits.
- Reset with Drop Changes is refused when it would lose what is staged of a file that was changed since. The question
  says that the other changes are no longer staged.
- An interactive rebase does not begin at the commit a shallow clone ends at, which cut the branch off from its history,
  and says when the commit shared with the upstream is not here.
- Merge and Rebase in the graph's menu take the branch, not a tag of its name on a commit further back. The menu no
  longer offers to switch to a remote's branch when there is one of its name here that is not listed.
- A merge that `branch.NAME.mergeOptions` leaves uncommitted is no longer said to be in the branch already.
- In an interactive rebase, commits of a pull request's branch from a fork without a remote here are marked as pushed.
- The graph no longer reads again without a pause while git fails.
- Pull requests and issues of a repository that was renamed are listed, and one the token may not read says so. Both
  showed an empty list.
- `type:` in a search of issues finds an organization's own types (`type:bug`).
- An edit of an issue's title or text is saved with `secondary-enter` also once the issue went from the panel to a tab.
- The Inbox reads the next notifications when all those listed are done, in place of saying that none are left.
- Refresh in the pull request list reads the repository listed, not the one in front.
- The base, the draft mark, and the people chosen for a new pull request are not taken over to another branch.
- An answer for one of the lists of pull requests, issues, and notifications does not move the cursor in another.
- Load More after a search that failed no longer adds the results of the search before it.
- Marking a file viewed is refused when it changed on GitHub since it was shown, and `v` in the diff of one commit or of
  a range goes to the next file without marking. In a work tree diff, a file that changed since it was shown gets the dot
  of one changed since it was viewed.
- Agents are given what a file on disk has, not the text a tab had of it, unless that has unsaved edits. Language servers
  are told of changes on disk to files in tabs behind.
- Rename and code actions are refused when a file they edit changed on disk while the language server was asked, and take
  all of a server's edits when it names a file more than once.
- The answer to Code Actions no longer takes the keys from where one went meanwhile.
- Blame is read again after a commit.
- Highlights and bookmarks go along with a file that is renamed in the file tree.
- Pictures follow the disk, also those in a Markdown preview, and one that could not be read shows once it can.
- Find Everywhere, and definitions and references found by name, go to the right lines of files with unsaved edits.
- A comment on a block of a part of a pull request's changes is sent for its new lines only. GitHub refused it, or took a
  line of another commit for its start.
- Discarding all changed lines of a file that was renamed too, or whose mode changed, leaves the name and the mode.
- Which lines are staged is read again after Undo Last Commit.
- Staging lines while the last change to the index is being made is done after it. It was refused.
- Comments waiting for the agent follow their lines as the file changes, and show only on the commit they were written on.
- Find in all files of a diff waits while more is typed, and reads each file of a commit once.
- A cherry-pick or revert of several commits shows as in progress after one that conflicted was committed by hand.
- Conflicts that git resolved as they were resolved before (`rerere.enabled`) show as settled that way, in place of open.
- A file resolved but not staged, as when the index is locked, is no longer said to be edited by hand on the next try.
- The choices made in a conflict stay when Skip or Abort fails.
- A message typed where a rebase stops to edit a commit is given to that commit.
- An agent's Continue takes the commit message typed in the box.
- `git merge --quit` outside the window is noticed.

## [0.17.0] - 2026-12-27

### Added

- An issue or an Actions run opens from its link or the Inbox without a clone of its repository.
- A link to a comparison (`/compare/v1...v2`, as release notes have) opens as a diff, with the tags or
  branches that are not here fetched, and is shown as `v1...v2` in comments.
- The welcome page opens a pull request, an issue, or anything else by its link or `OWNER/NAME#N`.
- Web addresses in files, job logs, and diffs open with a `secondary-click`, `f12`, or Open Link in the
  right-click menu. In a commit's message they are links, as are `#12`, `owner/name#12`, and whole hashes.
- In a diff, `alt-f12` (or Peek Definition in the right-click menu) shows a definition by its row. The mouse
  resting on a name, or `ctrl-k ctrl-i` (`cmd` on macOS), shows its type, its docs, and the problems there.
- A run of tests says how many failed and passed, lists those that failed, a click going to why, and runs
  only those again (Run failed). Errors, warnings, and passed tests are colored in its output, its tab's
  icon turns green or red, and a window behind others notifies when it ends.
- Run Test Here (`ctrl-shift-r`, `cmd-shift-r` on macOS) runs the test at the cursor, or those of its file,
  in a file or in a diff, as does a click on the mark beside a test's line. For `cargo test`,
  `cargo nextest`, Go, pytest, Jest, Vitest, `mix test`, and RSpec.
- The mark beside a test's line is a tick once the test passed and a cross once it failed.
- A run of tests in which none ran, as when the name asked for is no test's any more, says so.
- The settings tab finds settings by name, description, or key (`ctrl-f`, `cmd-f` on macOS), marks the
  ones the settings file changes, shows only those with Changed, and puts one back with Default.
- Settings `wrap_lines` (whether files open with long lines wrapped) and `diff.all_files` (whether diffs
  open with every file in one scroll).
- The other places of the name at the cursor are filled, in files and in diffs.
- Setting `tab_width` (4): the columns between the tab stops of code, in files, diffs, and conflicts.
- `f4` and `shift-f4` (Go > In a Diff > Next Commit, Previous Commit), a click on the revisions over a pull request's
  diff, or the arrows beside the commit shown go through a pull request one commit at a time.
- The file tree's right-click menu lists the commits that changed a file or, in the commit graph, a
  folder.
- A commit's diff has its hash, subject, author, and age over it. A click on the subject shows the whole
  message. Arrows, `f4`, and `shift-f4` go to the commits beside it, those that changed the file when
  the diff is of one.
- File History says how many lines each commit added and removed, and lists more than 200.
- Searched pull requests and issues can be sorted: recently updated, newest, oldest, most commented, or
  most reactions.
- A box narrows the labels to filter a search by.
- The commit graph lists uncommitted changes over the commits. The menu of a commit compares it with the
  work tree, resets the branch to it (keeping what the commits left behind changed, or not), and makes and
  deletes tags.
- During a merge or rebase the changed files that conflict are marked, and lead to the conflicts, as does
  Resolve over the commit message and `merge` beside the branch in the file tree.
- `detente config check` exits 1 with what is wrong in the settings file.
- A click on a severity's count over the findings chooses every finding of it, or none.
- The result of a tour says which steps you saw (`seen`), names the `finding` of each in a tour of findings, and
  has status `ended`, rather than `done`, when you ended it before the last step.
- Activity lists what became of an agent's questions, tours, and patches, with your answers and whether the
  agent has read them, and the findings added, sent, fixed, and removed. A click leads to the code or the
  finding.
- An agent marks a finding as fixed (`update_finding` with `"status": "fixed"` and a `note`). It stays in the
  list, struck through, and you can tick it again.
- A patch of several files has All and None over its files.
- Menus Pull Request and Agent, with what was at the end of a Review menu longer than the window, and
  View > Appearance, with the theme and the fonts.
- Menus check what is on: the panels, Side by Side, Wrap Lines, Blame, and the like.
- With a menu open, the mouse over another's name, or left and right, shows that one (Linux).
- With every tab closed, the welcome page lists what to do in the repository: find files and text, its
  uncommitted changes, its pull requests, and its commit graph, with their keys.
- A box beside the one of Find Everywhere and Replace Everywhere names the folders, files, or patterns to
  look in (`src, *.rs, !*.snap`). Find in Folder... in the file tree's right-click menu fills it.
- Find Everywhere and Replace Everywhere match the same case, whole words, or a regular expression, by
  buttons after the box or `alt-c`, `alt-w`, and `alt-r` (with `cmd` on macOS). What replaces an expression
  can have its groups, as `$1` or `${name}`.
- A click on the revisions in the header of a work tree diff lists what else to compare it with, the last
  commit and the last review first.
- Vim mode has `:wa`, `:qa`, `:qa!`, `:wqa`, and `:xa`, for every file of the window, and `:w!`, which saves
  over a change made on disk.
- Code blocks in comments, issues, and Markdown files have a button that copies them.
- Assigned over the pull requests and issues searched lists those assigned to you.
- Copy GitHub Link copies the link to the selected lines, and the file tree's right-click menu opens a file
  or folder on GitHub.
- The changes since your last review, and the newest commit's, show the review threads on their new lines,
  and take comments. Only all changes did.
- During a merge, cherry-pick, or revert the commit message starts as the one git prepared, and a merge
  that keeps your side of everything can be committed.
- The tab of an Actions run links to its workflow file, its pull request, and its commit, says how long the
  run and each step took, and lists its artifacts. It says how many jobs failed and passed, and only counts the steps that passed
  in a job that failed or runs. A click on a step shows the log from where it begins, or at its error when it
  failed.
- An issue shows what happened between its comments: labels, assignments, what closed it, and what
  mentions it, which a click opens. The `get_issue` tool gives agents the same, a line each.
- An issue can be closed as a duplicate of another, and closed or reopened with the comment written.
- The Details card of an issue has its type, what it is a duplicate of, what blocks it, and what it blocks.
- A new issue takes assignees, and the labels and assignees of the template it is written from. A button
  opens GitHub's page for one, which has the repository's issue forms.
- Assign yourself, on an issue or a pull request nobody is assigned to, and on a new one.
- The form for a new pull request says how many files and lines it changes and which files conflict with
  the base, shows its changes or one commit's in a diff, and reads the branch again when it moves. A button
  opens GitHub's page for it.
- The description of a new pull request can start from any of the repository's templates, or from the
  commits.
- The header of a pull request says how many commits it has. A click there, or Pull Request > Commits...,
  lists them to show only what one changes, now with its whole message over the diff.
- The buttons that merge a pull request say how many commits they take, and into which branch.
- A pull request can be closed or reopened with the comment written, by a button beside Comment.
- Waiting for you, over a pull request's threads, lists the unresolved ones you are part of (or all of your
  own pull request) where someone else wrote last. `f6` and `shift-f6` then go through only those.
- The right-click menu of a comment, on a pull request or an issue, copies its link or opens a new issue
  that quotes it.
- Go > Go to Highlight... lists the lines you highlighted in the repository, with their notes or code.
- The lists of commits (History, Compare With, a pull request's) find one by its author, date, or hash too.
- `f8` and `shift-f8` in a file (Go > Next Problem, Previous Problem) go through the errors and warnings of
  the language servers, across files. `alt-f8` and `alt-shift-f8` go through those of a diff's file.
- Errors and warnings are marked beside a file's scrollbar, and beside a diff's rows. A click on their counts
  in the status bar lists them all.
- The file tree and a diff's changed files count the errors of each file, or its warnings when it has no
  errors.
- The lines changed since the last commit are marked beside a file's scrollbar too.
- Vim's `/` and `?` show what they find as it is typed, and which match it is of how many.
- The lists of pull requests keep those of a stack together, joined by a line, and say the branch of your
  own. Next Review goes through a stack from its lowest up.
- Rebase branch, beside Update branch in Actions, has GitHub rebase a pull request's branch onto its base.
- A box in For You searches the pull requests of every repository you can see, in GitHub's search syntax
  (`org:acme label:bug`). The star in it keeps a search beside To review, Reviewed, and the others, in the
  `searches` setting under `[github]`.
- Reviewed, in For You, lists the open pull requests you reviewed, those pushed to since first, marked
  "pushed since your review". Yours lists those of the repository, and Next Review goes on into them.
- The inbox lists notifications by repository and takes out all of one at once, or with `e` the one at the
  arrow keys. Its button says how many there are.
- Split Right and Split Down show the file of a pane's only tab in both panes. They said to open another tab.
- Desktop notifications tell of comments that mention you, and of comments and reviews with only comments on
  your pull requests. They have the first line of what was written, and a click goes to it.
- Agents can comment on lines a pull request removed (`side` of `add_review_comments`) and take a comment out
  of the pending review (`remove_review_comment`).
- The arrow keys, page up and down, home, and end scroll the conflict view, as do `j`, `k`, `ctrl-d`,
  `ctrl-u`, `gg`, and `G` with vim mode.
- In vim mode `''` and ` `` ` go back to where the last jump was made from, searches take a count
  (`3/foo`, `d2/foo`), and escape leaves a line with nothing but the indentation it began with empty.
- Vim's `( )`, `+`, `-`, `_`, `|`, `gn` and `gN`, `iW` and `aW`, and `ctrl-t` and `ctrl-d` in insert mode.
- Vim's `i(` and the other brackets take the next ones after the cursor when there are none around it.
- Vim's ex commands `:d`, `:m`, `:t`, `:sort`, and `:g/pattern/d` with `:v/pattern/d`, on a range of lines.
- Vim's `:s` with the flag `c` asks at each match: `y`, `n`, `a`, `l`, or `q`.
- The lines of vim's ex commands can be marks and count from others (`:.,+3d`, `:'a,'b-1s/x/y/`), and such a
  line alone goes there (`:$`, `:+3`). `ctrl-r` and a register in insert mode types what the register holds.
- Go > Go to Recent... (`ctrl-e`, `cmd-e` on macOS) lists the files, diffs, pull requests, issues, and runs a
  window showed, the latest first, to go to one. The key again chooses the next.
- File > Save All (`ctrl-k s`, `cmd-k s` on macOS) saves every file with unsaved edits.
- Suggestions in review comments can be committed together: Add to batch on each, then Commit in the header.
  The commit credits who suggested them, as does that of a single one.
- Open in Your Editor (`ctrl-k e`, `cmd-k e` on macOS) opens the shown file at the cursor's line in the
  editor of the setting `editor`, else of `$VISUAL` or `$EDITOR`. Open Terminal Here (`ctrl-k t`, `cmd-k t`)
  opens a terminal at the repository. Both are in the file tree's right-click menu too.
- Tickets of another tracker (`PROJ-12`) are links in comments, commit messages, files, and diffs, and a pull
  request lists those its title and branch name, once the setting `[tickets]` has their page.
- A pull request can be checked out in a folder of its own beside the repository (Actions > In a new
  folder, a `git worktree`), which opens in a window. Switch Branch goes to the folder of a branch that has
  one, and deleting such a branch removes the folder, once asked.
- An agent can propose a patch as edits, a text of a file and what it becomes, in place of a diff.
- An agent can show what a branch changed since it left another (`main...` as the `base` of a diff, a finding,
  a tour step, or an option), as `/detente review` does.
- An agent that adds findings gets the command to wait for "Ask the agent to fix" with.
- Findings an agent adds to a window that is not in front are notified about, as its questions are.
- `detente config keys` and the key bindings page list the actions without a default key, and
  `detente auth logout` is in the help.
- `@name` in the box over a diff's files lists those of a code owner, as `CODEOWNERS` at the base of the
  diff or the pull request says, and `!@` those without one. A file's tooltip names its owners.
- `f4` and `shift-f4` (Go > Next Result, Previous Result; `] q` and `[ q` in vim mode) go through the
  references, definitions, callers, or lines last listed without the list, saying which of how many it is.
- Git > Undo Last Commit: the changes of the commit stay, staged, and its message goes back into the box.
  Undoing several one after the other keeps all their messages. It asks first when the commit is pushed. Amend, merge, and rebase say the commit the branch was at,
  also when they stopped for conflicts.
- Characters that are not drawn or that reorder the code around them ("Trojan Source") show as a filled box in
  diffs and conflicts, and a file that has some says so in a bar that leads to them.
- An agent can open a diff at lines of a file, and `open` and `open_diff` put a `note` on the lines.
- `highlight` and `annotate` take a `path` without a `view`: the view that shows the file.
- An agent can highlight and annotate lines of any changed file of a diff (`path`), not only of the one it
  shows, and is told which file it marked. It can move a finding to other lines with `update_finding`.
- The box for messages to the agent says whether the agent is waiting for them, was told of one, or reads them
  only when it next looks.
- `get_messages` lists the questions, tours, and patches of an agent that wait for you, and those you decided
  whose result it has not read, so that an agent that lost its place finds them again.
- A click on a conflicted file that is not text to merge, as one that one side deleted, shows it.
- A file with unsaved edits that changed on disk has a bar that stays, with buttons that merge the two, show
  how they differ, reload the file, or save over it.
- Agents are told which views have unsaved edits and which files changed on disk since (`open`, `get_layout`,
  `get_visible`, `get_selection`, `get_status`).
- What the agent settled in the conflict view says so (`agent: ours`), as does a file of the list with
  such conflicts. The agent can say why (`note` of `resolve_conflict`), which is under the result.
- An agent that waits for messages is told when you settle a conflict otherwise than it did, also once the
  merge is over.
- Lines an agent names in a file with conflicts, in an option, a tour step, or a finding, open the
  conflict there.
- `get_conflicts` says whether you or the agent settled a conflict, and `get_layout` whether a tab
  shows conflicts, an issue, the settings, the commit graph, tests, or a run.
- `ctrl-shift-g` shows the changes since `HEAD` (Show Changes), and `alt-m` goes to the commit message from any
  view of the repository.
- The Go menu has Go to Definition, and what goes through a diff under In a Diff.
- With vim mode, `j` and `k` go down and up in the list of results, definitions, or a peek over a file.
- Commands on the lines the cursor or the selection is in: toggle their comments (`secondary-/`), move them
  (`alt-up`, `alt-down`), duplicate them (`ctrl-alt-shift-up` and `ctrl-alt-shift-down`, `alt-shift-up` and
  `alt-shift-down` on macOS), and delete them (`secondary-shift-k`). With nothing selected, cut and copy take
  the cursor's whole line, which pastes above the line the cursor is in.
- Find in File and its replace match whole words or a regular expression, whose groups can go in what replaces
  it. `f3` and `shift-f3` go to the next and previous match in a file, with the bar closed too.
- Find in a diff and in the conflict view match the same case, whole words, or a regular expression as well, by the
  buttons of the bar or `alt-c`, `alt-w`, and `alt-r` in it (with `cmd` on macOS). A find bar's buttons stay in
  place as the count changes.
- Edits of files that were not saved survive a crash. They are back, not saved, when the file is opened again
  or its tab is restored, and the status bar says so, also when the file changed on disk since. They are kept
  outside the repository, readable by you only, for files up to 1 MiB. The notice at the start opens them all, or
  discards them. They are kept when you log out too.
- Actions, without keys but in vim mode, that focus the pane to the left, right, above, or below, show the file in a
  new pane as well as in its own (Split File Right and Down), and show what was shown before (Show Previous).
- Conflicts > Show Conflicts shows the conflicts of the repository, also once their tab was closed. Reopen Closed Tab
  opens it again too.
- Setting `close_brackets` (`true`): whether typing an opening bracket or a quote adds the closing one.
- `escape` dismisses what the bar at the window's foot says when nothing else takes it.
- `shift-f10` opens the menu of the commit chosen in the commit graph.
- In vim mode diffs take counts (`12j`, `3]c`), `V` to select rows, `w b 0 ^ $`, `{ }`, `* #`, `ctrl-e ctrl-y`,
  `zz zt zb`, and `H M L`, and `G` with a count goes to that line of the new version. The commit graph and the page of
  a rebase take `j k`, `gg G`, `ctrl-d ctrl-u`, and `/`, and the latter `J K` to move a commit.
- Vim's `gf`, `ZZ`, `ZQ`, and `ctrl-^`, and `ctrl-w` with `h j k l` or an arrow, which goes to the pane on that side and
  from the leftmost to the file tree.
- Vim's ex commands `:y`, `:>`, `:<`, `:j`, `:u`, `:red`, `:bn`, `:bp`, `:bd`, and `:s` alone, `:d` and `:y` with a
  register, and commands cut short (`:wri`, `:vsp`). `\U`, `\L`, `\u`, and `\l` in what replaces a match set its case.
- The boxes of vim's searches and commands go through what was entered before (`up`, `down`), complete a file (`tab`),
  and take a register or the word at the cursor (`ctrl-r`, `ctrl-r ctrl-w`).
- Rebasing a branch that others are at the commits of, as in a stack, asks whether they move along. In an
  interactive rebase a box over the commits does it (`b`).
- Git > Push Stack... pushes the branch checked out with those at the commits below it, all or none.

### Changed

- The Inbox takes the keys when it is opened, at its first notification, and a click on one puts them there. Done on one
  that GitHub keeps puts them back at it: pressed again, `e` took the one above.
- A notification about a pull request or an issue of a repository in no folder here offers to clone it, in place of
  opening the browser.
- An issue closed as not planned or as a duplicate has its own icon in the lists and the Inbox.
- Merging one of several in a stack on GitHub names them and the branch they go into before it does, e.g. "Confirm:
  squash #11 and #12 into main". It named the commits of the one alone, and the branch below it.
- Tabs of pull requests name their repository when those of a pane are of more than one.
- When GitHub does not take the token any more, detente says that, with a button to sign in.
- Close as duplicate asks again, with the number, when GitHub does not take it.
- Reviews by one person that only hold replies are one line in a pull request's timeline, with how many there were.
- The boxes for comments, replies, summaries, descriptions, and merge messages grow with their text.
- A moved file's header names only what changed of its old path, and the new path keeps its room.
- `detente review` with a link to a comment goes to the comment.
- Threads on several lines are listed with all of them (`a.rs:21-23`).
- Escape closes the choices of a reaction and of why to hide a comment, and takes back Delete.
- The link that Open Link takes from the clipboard is selected, so that typing another replaces it.
- The code of a file fills its pane, without a border of its own.
- A reply that waits to be sent, whose thread is gone, is shown as a comment on the pull request with its text, and
  can be edited, deleted, or posted as a comment with Post as a comment.
- A comment on a selection from a removed line to an added one is sent as that range. With a suggestion in it, the
  removed lines are left out, as GitHub takes suggestions for new lines only.
- A comment on removed lines is named `a.rs, old lines 2-4` where its place is said.
- A review whose answer was lost is looked for when the pull request is read next. When it is there, the summary box is
  emptied, and a merge asked for with it goes on, unless that was more than two minutes ago.
- A connection closed before GitHub's answer, and an answer that is not data, are said in words. They showed the
  parser's error and a link to its docs.
- A thread with a reply that is not sent yet is marked so in the Threads list.
- When GitHub's answer to a merge, close, reopen, ready for review, convert to draft, revert, or delete of a branch is
  lost, detente looks at the pull request. It goes on when the change is there, else it says to look before trying again.
  Other changes, e.g. of a title or a base, a dismissal, or committed suggestions, say that they may have been made.
- The lists of labels, assignees, and reviewers keep what was chosen in its place with a check, and a second click takes
  it off.
- A new pull request whose answer from GitHub was lost is looked for: when GitHub has it, it is opened and gets the
  chosen reviewers, assignees, and labels. Else the form says that it may have been opened, to look before trying again.
- A merged pull request whose branch is still there has Delete branch beside Revert, which asks first. A branch with
  commits pushed since the merge is kept.
- Checking out a pull request asks to stash the changes in the way first, as Switch Branch does.
- Fetch takes away the remote's branches that were deleted there (`git fetch --prune`), so a branch whose
  upstream is gone says so. Tags stay, and so does everything when `fetch.prune` is set to `false`.
- A submodule that a pull or a switch left at an earlier commit is not staged with the rest, which committed
  it back. Update, in the place of Discard, checks out the commit recorded for it.
- A stash that conflicts where it is applied can be taken out again: Take the stash back out, over the
  conflicts, puts the files back as they were before it and keeps the stash.
- Commit and Stash Changes ask whether to save first when a file they take has unsaved edits.
- After amending or rebasing commits that are pushed, the arrows beside the branch are one that pushes with
  force, once asked. They offered to pull the old commits back in. Amend says when the commit is pushed.
- What a hook or git says at length (a commit, push, or rebase refused) scrolls in the room of a few lines
  and opens at its end, with a button that copies it. It took over the window, or showed only its start.
- Push with Force names the commits of others that were fetched and would be replaced, and does it once
  asked. It was refused whatever was looked at. It says the commit the remote's branch was at.
- Merge Branch... and Rebase onto Branch... list `origin/main` after a local `main` when it is at another
  commit.
- A pull, merge, rebase, cherry-pick, or revert with uncommitted changes in its way offers to stash them,
  and puts them back after it, what was staged staged again. Quitting meanwhile asks first.
- While a pull request is merged, closed, or checked out, or anything else of it is changed, its header
  says so with a spinner in place of the panel with the buttons, and it shows as merged as soon as GitHub
  has merged it.
- Approve and merge names the pull requests of the stack that merge with it, and adds the pull request
  to its base's merge queue where there is one.
- A pull request's reviewers, assignees, and labels, and an issue's, are a row each of one card, not a card
  each. A reviewer has an icon for what their review says.
- A check that was cancelled is told from one that failed, and is listed after those. The checks of a pull
  request are cancelled, not failed, when none of them failed.
- A pull request's checks are counted beside their heading, e.g. `12 passed, 11 skipped`. Those skipped come
  last, and more than 2 of them are left out until Show N skipped is clicked.
- Checks of the same name show their workflow and what started it, `CI / build (push)`, also to agents, and a
  check's or a job's name that is cut off shows whole on hover.
- The texts of a status bar are as large as its buttons.
- Force-pushes one after the other are one entry of a pull request's timeline, which opens what they changed
  together, and what happened names people by their login alone.
- A pull request is read again once a review is submitted, so that its header says who approved it and
  whether it can be merged.
- Whether a pull request can be merged shows within seconds of a push. It said that it was being worked out
  for up to a minute.
- Commits pushed while a merge waits to be confirmed or a review is written take the question back, and the
  header says so. The next click merged them unseen.
- Labels and people picked for an issue or pull request show at once and are sent one after another, and
  the list stays open. Those picked while another was sent were dropped.
- The Runs tab says that it lists the latest 50, with a link to the rest on GitHub.
- A job's log opens at the first error of the step that failed, not where Actions says that it did, and reads
  as on GitHub: titles, errors, and warnings are filled in place of their `##[error]` marks. `f8` and
  `shift-f8` go through the errors and warnings. An agent's `get_check_log` has the same text.
- A run lists its failed jobs first.
- Long issues and pull request conversations scroll smoothly: only the comments in view are laid out and
  drawn.
- A wrapped line in a diff goes on set in from the line's indent, as in files.
- The list of a stack's pull requests, by its place in the header, says which are drafts, approved, or
  held up, and shows code in titles as code.
- Code between backticks in a commit's subject is drawn as code in the timeline, over its diff, in a rebase's
  steps, and in the blame column's tooltip, as in the commit graph, and so it is in a run's title.
- A changed file's folder is left out of the list where only an ellipsis of it would fit.
- An issue in a wide tab has its assignees, labels, and details beside the conversation, in view as it
  scrolls.
- "Copy Phone Link" is Copy Web App Link, and the "Phone site" setting is Web app.
- The command palette names commands as the menus do, one a line with its menu, and says below the list
  what the chosen one does. It finds them by their menu (`git`), by a word of what they do (`dark`), and by
  the names the `[keys]` settings use, offers to find what no command is named in the settings, and lists those the shown view takes while the file tree has the keys.
- In the dark theme menus, hovers, the command palette, and pickers are lighter than what they are over.
- The box to rename a symbol opens by the symbol, and code actions are listed by the cursor's line.
- Rows of the pull request and issue lists show the labels that fit and how many more there are, named
  on hover. They were clipped within a word.
- Long titles in the commit graph, a stack, and a pull request's header show whole on hover, and titles
  that fit have no tooltip.
- A pull request's timeline lists its commits a line each, with the author's picture and the hash.
- More than 5 resolved threads in a pull request's conversation are listed on Show N resolved.
- Actions of a pull request offers merging, closing, and drafts only to those who may, and says who can
  merge it to the others. Approve and merge is offered only to those who can merge.
- The header of a pull request keeps its files and lines changed in view when it is narrow. They were cut
  off after a long author or branch.
- Labels to pick from, for a filter, an issue, or a pull request, show in their colors.
- A run's row in the Runs tab always shows its number.
- `ctrl-,` (`cmd-,` on macOS) and Settings on the welcome page show the Settings tab. They opened the settings file in the system's
  editor, which detente > Open Settings File still does.
- The activity panel follows what is added to it, and shows the entry stepped to. Your highlights over it
  are listed by file name with their note or code, whole on hover.
- Pictures that are see-through in places are drawn over gray squares. Black ones did not show on a dark
  theme, nor white ones on a light one.
- The side panel's button that hides it is in the line of its tabs when it has some, and what they show
  has the panel's whole width.
- The changes since the work tree was marked reviewed are named as that, in place of a hash, and start over
  when it is marked again. Each mark opened one more tab.
- What was done (a push, a branch switched to, an issue opened) is said in green with a check. It looked like
  a warning.
- The files marked viewed and the changes marked read in a work tree's diff are kept when detente quits.
- The buttons that copy the sign in's code and the line that connects an agent say that they did.
- The marks beside a diff shorter than the window are level with the lines they mark.
- The list of problems colors their severities, and counts info and hints in its title.
- The names and folders of a work tree diff's changed files have the room its discard buttons took.
- In a narrow window the side panel and then the file tree give way to the views. A diff's header, the
  settings tab, the commit graph, and the conflicts fit: what is said elsewhere is left out, and buttons
  show their icons alone. Names and buttons were cut off.
- A branch and its remotes' at the same commit are one label in the commit graph, and labels past three are
  a count, named on hover. They left no room for the subject.
- The settings tab lists its sections beside them, says what each setting does, and has the theme and font
  sizes as buttons in place of lists.
- The side panel's tab with the pull requests, issues, and runs is named GitHub.
- Tabs in diffs go to the next tab stop, as in files. Each was shown as 4 spaces.
- Of a long word that changed a little (encoded data, a minified line), a diff fills only what differs.
- The changed files list says `empty` or `renamed` beside a file with no changed lines.
- A long name in the file tree keeps its extension in view, and shows whole on hover.
- What can be done with a question, a tour's step, a patch, and the findings stays in view under what
  scrolls. A patch's files take the panel's height.
- The lines beside a list of results are in the syntax colors, and there are more of them. So are
  those of a peeked definition.
- The tab of the work tree's changes is named `Changes (NAME)`. It was `NAME (HEAD..work tree)`.
- Go to Symbol lists the best matches first whatever their file, a line each with its file and line.
- Find Everywhere and Replace Everywhere list the lines of the shown file first, then those of the files
  nearest to it, and up to 500. They listed the first 100 by path.
- A line of a search's or of references' results that a row would cut before the match starts near it.
- Find Everywhere lists the first 8 files over the lines found, and the rest on Show all. Letters apart
  match a path, or an entry of the command palette's lists, only near each other or at the starts of its
  parts: a common word matched most long ones.
- Questions asked before something is lost look like the app's other panels on Linux, and take keys:
  `tab` and the arrows choose, `enter` answers, and `escape` cancels. Their text was cut, only the mouse
  answered them, and clicks went through to what was under them.
- Compare With gives each commit's date and author.
- `detente help` lists the commands in the order they are used, a line each, and ends with examples.
- `detente --help` says that a repository opens on the tabs it had, and `detente help review` that it
  lists the pull requests opened lately too. The help ends with a link to the docs.
- `detente review` and `detente issues` print the author's login alone, and commas between what they say
  of each.
- `detente review` and `detente issues` say that they wait for GitHub when it takes more than 2 s.
- Compare With, History, and the lists of branches and stashes open at once, saying they are read, and
  take what is typed meanwhile. Nothing showed until they were read, and keys went to the view.
- Rows of the activity list have an icon for what was done and name the file before its folder. The folder
  came first and cut the name off.
- The list of a tour's steps gives the first line of each note in place of its file and lines.
- The titles of findings, patches, and a question's options show code between backticks as code, and a
  place of one line is `a.rs:20`.
- `f10` and `shift-f10` scroll the finding they select into view.
- Blame shows each commit's subject beside its lines and marks how recent it is, and the mouse over one
  fills all of its lines.
- Cancel Run and the buttons that start a run or a job again are left out where you may not use them. They
  led to a refusal from GitHub.
- The list of runs says how long each ran, and its rows are as close as those of the other lists.
- An issue closed as not planned or as a duplicate says so in place of `closed`.
- A box narrows the labels to add to an issue, and the list stays open to add more than one.
- Labels, assignees, reviewers, and closing are offered only to those GitHub lets change them, also on a
  new issue or pull request. The author of one without access to the repository was offered all of them.
- Labels in a timeline show in their colors also when they were taken off since.
- Comments in the light theme are gray, as in the dark one. They were a brighter blue than the code.
- The tabs of all issues and all pull requests say "No open issues", or that none matches, in place of
  "0 results".
- On macOS, where Option types characters, the keys that took them in files and boxes have others:
  `cmd-alt-1` to `cmd-alt-9` choose an answer, `cmd-alt-]` and `cmd-alt-[` step through the activity,
  `cmd-alt-z` wraps lines, `cmd-ctrl-h` and `cmd-ctrl-shift-h` highlight and note lines, and `cmd-ctrl-g`
  goes to the agent.
- The panel of a newer release has Later, and `escape` closes it wherever the keys are.
- A repository opened again has its panes as wide as they were and the directories open that were in its file
  tree, which going to another repository and back keeps too.
- The tab of a pull request, a commit, an issue, or a run shows more of its title while there is room for it.
- Since my review, the changes since you were here, and those of a force-push leave out what only the base
  branch changed, as a merge of it or a rebase onto it brings. Since my review says how many files that is,
  or that there are none.
- In the box that narrows labels, assignees, or reviewers to add, enter adds the first match and escape
  closes the list. A review request can be taken back, with the x beside who was asked.
- What a review says as a whole can be edited, reacted to, and hidden, as a comment can.
- A team is asked for its review by typing it as `org/team` where reviewers are added. Those GitHub
  suggests are listed first there, Copilot among them, which can be asked to review again too. A click on
  one of a list leaves the keys in the box that narrows it.
- A pull request's checks list those that passed only when asked to, when there are more than 8.
- `Detente.app` has an ad-hoc signature over the whole bundle, so macOS offers Open Anyway for its first
  start.
- The box to comment on an issue stays in view under its description and comments, as a pull request's does.
  Quote put text into a box that was out of view.
- An open issue is read again when its tab is chosen, or its window is come back to, a minute or more after it
  was read. What is written and where it is scrolled to stay.
- Apps such as `github-actions` are shown with their picture, not a letter.
- `copilot-pull-request-reviewer` and `copilot-swe-agent` are shown as Copilot, as on GitHub.
- `escape` in a diff closes the pull request's actions, or the box that submits the review, whose text it keeps.
- The Comment button under a pull request's conversation is at the right, as an issue's is, and waits for text.
- An agent can not settle a conflict that you settled unless it says that it replaces it, which it is told to
  ask you about.
- An agent's step, option, or finding with a `base` is of a diff without `diff` set, and one with lines its file does
  not have is refused with how many it has, as is a file opened at a line past its end.
- An agent's question takes plain strings as options.
- The ids of an agent's findings, questions, tours, patches, and highlights are counted for the whole app.
  They began at 1 again in each window, so an id from a window that was closed named something else in the
  next one.
- When some of an agent's findings, tour steps, options, or review comments are refused, the error names
  all of them, each by its number from 1 and its title, and says that nothing was added. It named the first
  alone, counted from 0.
- An agent's patch that does not apply to its files any more says that, and that the agent was told, in place
  of git's words.
- A pull into a branch that has commits of its own asks whether to merge or rebase, when git is not configured
  for either. It said what to configure.
- A push that is refused for commits the branch does not have offers the pull, the push with force, or the
  fetch that it needs.
- A push with force that would take commits of others from the remote's branch names their authors, also those
  you had and dropped in a rebase.
- A push that goes elsewhere than the branch's upstream (`pushRemote`, `remote.pushDefault`) names that branch in
  what it asks, and offers to fetch from it.
- What the window and a diff have to say is over the foot of the panes, which no longer move as it comes and
  goes.
- A commit being made says so in its box, with Cancel there.
- The box for the commit message is up to 10 lines high.
- Deleting a branch that is checked out in another folder asks once, saying how many commits are lost.
- The counts that push and pull are beside Changes and Files too, when the file tree lists what changed.
- Right-click menus show all the keys of an action that has two after each other.
- The question before unsaved edits are lost names the files.
- A window left open runs a tenth of the git commands it did: a work tree diff and the file tree's marks are
  read again in full only when `git status` or a changed file is another than before. In a repository where
  that is slow they are looked at less often.
- The light theme's colors for what is added, a warning, an error, and other information are darker, so that text
  in them (line counts, marks in the file tree, severities, checks) reads well. Fills are as they were.
- An agent that waits for its patch is told when you could not accept it for unsaved edits. The patch stays.
  It is told of those edits when it proposes the patch too.
- `detente agent` names the sessions that have a window in the repository when the one it was given has none.
- What an agent is refused says what to do: the views there are when it names one that is not, and how a
  session without a window gets one to be written to. `detente wait` no longer says that you closed a window
  that may never have been.
- `await_patch` and `cancel_patch` take the id as `patch` too, and `annotate` the note as `text`.
- What the tools say of themselves, which an agent reads at its start, is shorter.
- A failure stays in the notice only until other git work begins.
- Closing a pane gives the keys to the one that had them before, not to the one beside it.
- A closing bracket typed on a line of its own goes where the line that opens it starts.
- Searching everywhere from a diff opens the file on its new side, and `escape` goes back to the diff.
- Vim's registers, macros, last change, last search, and uppercase marks are the same in every file and window.
- Vim's `:sp` and `:vs` without a file, and `ctrl-w` with `s` or `v`, show the file in both panes. They moved its tab.
- `u` in the conflict view with vim mode takes back the last choice, as `secondary-z` does. It reopened the conflict.
- `enter` in the find bar of a diff or the conflict view with vim mode gives the keys back, for `n` and `N`.
- `detente agent --help` names the skill and `detente wait`.
- Once the last patch is decided, the side panel goes to the section that has something new, as open findings.
- The bar for a move of an agent's that waits for you names the file and the lines, not the tab's title.
- A file with a line of more than 256 KB is shown once Show Anyway is chosen: each key took seconds there.
- Checking something else out asks first when commits made with no branch checked out would be on none after it, and
  offers a branch for them. A pull request's Check out and Resolve conflicts ask too.
- A commit asked for while a box is still being staged waits for that, in place of being refused.

### Fixed

- Desktop notifications on Linux use zbus 6.9.0, which a malformed D-Bus message does not stop (RUSTSEC-2026-0724).
- The definition of a name under the mouse is looked up without a word in the status bar and without ending a search
  that is running, and a `secondary-click` before the answer is there follows it once it is.
- Conflicts are the ones git has where a side deleted or added lines next to others like them, such as paragraphs
  between blank lines. Part of the other side's deletion was applied outside the conflict without a question, so
  taking Ours could lose lines of ours.
- A conflicted file is no longer called edited by hand when git paired its lines another way, or was told not to
  merge it (`-merge` or `binary` in `.gitattributes`).
- A question, a patch, or a finding of the agent no longer takes the place of a comment or message being written in
  the side panel: the section's tab is marked. What was typed on went to the code, as keys.
- What a link leads to, the pull request a line came from, and conflicts open behind a tab you went on to while they
  were looked for, and the window says so. They came to the front, with the keys.
- Closing a tab behind another leaves the keys in the box they are in, and one that opens under the palette or a
  question leaves them there.
- Move to Trash, renaming, moving, and new files are done in the repository they were asked for in. With a tab of
  another in front by the time of the answer, they were done to its file of that name. The question names the
  repository when the window shows more than one.
- A commit chosen in a list of commits or in Compare With is of the repository the list was made for.
- Reveal in File Tree in the menu of a tab of another repository shows the file, in the tree of its own.
- The conflicts of a repository open in one window: asked for in another, that one comes forward. Choices made in
  one were not known to the other.
- Enter in the question about text not sent, or conflicts settled and not written, keeps them. It discarded them.
- Two windows on one repository no longer write over each other's kept tabs: the first keeps its own.
- The notification that a pull request's checks finished leads to that one, also when another repository's with the
  same number is open.
- After an update with several repositories open, Restart opened only the first, and quitting then started
  detente again on the next. Started by an agent, it did not start again at all.
- A run of tests did not end while something it left running, as a server, had its output open.
- The tests of an app made with create-react-app never ended, waiting for keys.
- Tests could not be run with `tcsh` or `csh` as the shell.
- Blame said the commit before for no line of a file with a quote or a letter that is not ASCII in its name,
  and Blame Before Line's Commit did not open it.
- Blame Before Line's Commit opened the file at the line's number now, not at the one it had in that commit.
- Going through a box of the settings tab wrote its old text back over a change made in the settings file
  meanwhile.
- `detente config edit` did not take an editor's path in quotes.
- What was said of saving an issue's title and description stayed after Cancel.
- What is typed in a comment's box while GitHub takes the comment is left in it alone. It was joined to the text just
  posted, which was posted again with it.
- A test run of over an hour is timed in hours.
- `r` and `shift-r` act on the thread gone to or clicked, also with others on its line: they took the first one there,
  a resolved one included. Only that one is outlined, one without a line too.
- A suggestion that was edited or deleted on GitHub since it was read is not committed: detente says so and reads the
  pull request again.
- The second click of a double click no longer answers the question the first one asked, e.g. Delete on a comment or
  Squash and merge, where the button that does it was under the mouse.
- Deleting the branch of a merged pull request no longer closes those opened into it: they are opened into its base
  first, as on GitHub's page.
- A pull request opened into a branch that was merged itself says that merging it puts it into that branch alone, and
  has a button to change its base.
- The buttons of a pull request's Actions stay in place as GitHub answers. A press on Squash could hit Update branch or
  Convert to draft instead. The notes are now under the buttons.
- A commit message edited for a merge is still there after Not yet, Update branch, or closing Actions.
- Merge, Rebase, Cherry-Pick, and Revert in the commit graph's menu, and an interactive rebase, are refused
  once another branch is checked out than when you chose them. They were done to that one.
- Deleting a branch asks again when it got more commits than the question told of.
- The file tree went on showing a rebase and its changed files after Continue, Skip, or Abort ended it in the
  conflict view, and changed files after a commit, until something else drew the window.
- The magic wand made a version neither side wrote: `0.2.1` of `0.1.1` and `0.2.0`. A version, or a date, is
  now one word to it, and stays a conflict when both sides changed it.
- What the conflict view asks before it skips, aborts, or overwrites is beside the buttons that answer, not at
  the window's foot.
- In the conflict view, the file list can be dragged wider, keeps that width, and has each path in its
  tooltip. Opening the commit message box, or the question of Skip or Abort, no longer moves the toolbar's
  buttons: both open under it. In a narrow tab the chip saying what settled a result, which took the
  code's room, is under it.
- A side kept of a file that is not a text merge (deleted on one side, binary, a link) can be undone with
  Undo like other choices. Its row stays in place, marked, until then.
- In vim mode an operator followed by keys that are no command (`dgx`, `d[{`, `dx`) does nothing. It ran
  with the last of them, or on the line. `gx` and the like do nothing either.
- Vim's `d*` and `d#` delete to the word they find.
- `alt-s` in a diff keeps the cursor's line where it is on the screen. It could leave it out of view.
- Stepping to a change, a thread, a match, or a problem of a diff shows all of it, with the comments under it and
  a few lines above. It could stop with only the first line in view, at the bottom. The same goes for conflicts.
- Clicking a thread of a diff no longer scrolls to its line.
- Find in File leaves the cursor on the match when `escape` closes it, starts with the next match after the
  cursor, and opens the fold a match is in. `enter` in the box of what replaces it replaces the match and goes
  to the next. It went on without replacing.
- A commit that a hook or a passphrase window holds up can be cancelled. Once a hook refused a commit, Skip
  hooks is beside Sign off.
- Cancel on a pull or fetch ends all that git started for it. The fetch of a pull went on. Once a pull
  merges or rebases what it fetched, it finishes.
- Cancel ends git as ctrl-c does, so that a hook can clean up after itself, and shows what the hook said. It
  killed them. Of a push whose commits were sent already it says that the remote may have them.
- Cancel ends the wait it is beside. It ended every slow one, and a newer wait took its place over it.
- A commit, push, merge, or rebase ends once git does. One whose hook leaves something running in the background (e.g. an
  index of tags being made) lasted until that ended too.
- In a clone of a single branch, a branch that was pushed can be pushed again with force. It was refused, asking
  to fetch each time.
- A `git` or `ssh` that wants a passphrase asks in its window, or fails saying to run `ssh-add`, also when
  detente was started from a terminal. It asked in the terminal, unseen, and the push or fetch went on waiting.
- Toggle Comment keeps the blanks at the end of a line it uncomments.
- The arrows beside a branch checked out from a fork's pull request push to the fork and pull from it, as
  after `gh pr checkout`. The up arrow made a branch `OWNER/BRANCH` in the base repository and said that it
  was pushed. It asks first for a branch an earlier version checked out, and says so where you may not push.
- Check Out brings a pull request's branch that is here already up to its newest commit, and says the commit
  it was at. It refused once the author had pushed. A branch that has commits of its own and lacks some of the
  pull request's is left alone, saying how many.
- `detente link` gives the web app's pages for a repository, its files, commits, branches, issues,
  runs, and releases, where it kept GitHub's links. GitHub's own pages, as
  `github.com/settings/tokens`, are not taken for a repository.
- Started from the Dock, a desktop menu, or an app that runs an agent, detente has the environment of
  your shell, so it finds `gh`, language servers, and your editor there too.
- Without a display (`WAYLAND_DISPLAY` or `DISPLAY`) `detente` and `detente open` say so and exit 2, and
  an agent's tools answer with it. They answered as if a window had opened.
- A repository whose remote is on a host that may be GitHub Enterprise says how to list it in the
  settings. What `detente resolve` says to keep a side with names the file, without which it is
  refused.
- Links the system hands over, and Open Settings File, say in the window in front why they failed, and
  the app writes its warnings to its standard error (`serve.log` when a command started it).
- Showing one commit of a pull request, or the changes since a review, does not hold up the window, a
  commit that changed nothing shows as that, and a comment being written is kept.
- A pull request opens in a shallow clone (`git clone --depth 1`), which is given the history it needs.
- A pull request opens with a token that may not read its checks, as a fine-grained personal access token,
  and says so in their place. It failed with `Resource not accessible by personal access token`.
- Comments GitHub does not take into a review are named with their lines and why, e.g. that lines far from
  the changes take none. Only the first refusal was shown, as `no thread sent`.
- The Inbox, and approving a deployment, say which permission is missing when the GitHub App is refused.
- With a GitHub Enterprise Server, searching pull requests and issues found none, stacks were not found for
  a branch of the same repository, and pushing a pull request's branch went to github.com.
- Pictures and references inside HTML in a comment or description (a centered logo, a `<details>`'s
  summary) showed as `[...](https://...)`.
- A review or comment is sent for the commit that was read, also when another was pushed since.
- A comment, or a review submitted, when a review of the pull request was started elsewhere (on GitHub's page or
  in the web app) failed with GitHub's refusal. The comment is added to that review, and its other comments
  show before it is submitted.
- Posting a comment took the keys from what the user went on to type in, and left the comment in the box
  when that had moved to other lines, to be posted twice.
- What was written and not sent when detente quit is said to be back again: the note was wiped at once.
- Why a merge, a review, or another change of a pull request failed stays in its header until it is dismissed
  or the next one. It went when the pull request was read again by itself, which could be at once.
- A pull request is read again after a push from here also when it was being read as the push ended.
- A comment, a reply, or a new issue whose answer from GitHub was lost is looked for, and counts as sent when
  it is there. Else detente says that it may have been posted, and shows what GitHub has now. It said that it
  could not be posted, and sending it again could post it twice.
- Saving an issue's title no longer undoes an edit made to its description on GitHub meanwhile, nor closes
  the boxes over what was typed while it was sent.
- Re-run failed starts the other runs when GitHub refuses one, as too old.
- Issues, runs, and their details open while signing in are read again once signed in.
- Copilot's reviews show how severe each of their findings is, and a comment's `<picture>` its
  version for dark themes in one.
- The head of a table in a comment can be read in the dark theme.
- Going back from the preview of a Markdown file to its text shows the part you scrolled the preview to.
- The preview of a Markdown file shows a `<picture>` in its version for the theme, and pictures that are on
  GitHub, as a workflow's badge.
- `detente LINK` run in a clone opens the link there, also when no window had that folder open before. It
  offered to clone the repository.
- A pull request whose workflow was run again for the same commit said that its checks failed, for the
  cancelled ones of the run before, while they ran or passed.
- The description of a new pull request started from a template of the repository that is not its usual
  one, when that came first.
- The bar over the changed files was full with nothing viewed when only pictures or renames changed.
- The GitHub panel said twice why GitHub could not be read, and "0 results" under it.
- The highlighted row of a list of results stays in view with the arrow keys, and the outline opens with
  the declaration of the cursor in view.
- Listing the references of a name with thousands of them (`err` in a Go repository) froze the window.
- An outline opened while a search ran was replaced by what the search found.
- Tab, enter after an opening brace, and Indent in a file indented with tabs or by 4 spaces type that.
  They typed 2 spaces in every file.
- A file's indentation is what most of its lines have, for these, vim's `>` and `=`, and formatting. A
  comment or one line aligned otherwise no longer decides it.
- Long lines in the results of a search or of references no longer push the preview beside them out.
- The keys go to the right-click menus of the commit graph and of an interactive rebase. They went to the
  list behind, so `escape` did not close them.
- What settled a region of a conflicted file no longer covers the end of its result.
- Conflicts show tabs with their width.
- Hide folds the side panel whatever is in it, until the agent asks or adds something, with a dot on
  the strip while something waits. It did nothing in an agent's window, or with a finding, a question, a
  patch, or a tour open.
- `ctrl-alt-m` (`alt-cmd-m` on macOS) shows the box it puts the cursor in. With findings or another
  section in front, the box was behind them.
- A reviewer who asked for changes and is asked to review again still counts as asking for changes, as on
  GitHub, in the header, the reviewers, what merging waits on, and `get_pull_request` (`blocks`).
- A change made in the settings tab replaces the settings file in one step, so a full disk or a crash
  cannot leave half of it. A settings file that is a link stays one.
- A window opened on kept tabs that are all diffs said "no repository is shown", and did not list the
  repository's pull requests.
- `detente statsu`, a mistyped command, opened a window with an error in it. It says in the terminal that
  nothing is there, and which command is like it.
- Errors of the commands name a file once and say plainly what is missing (`a.rs: no such file in HEAD`,
  `not in a git repository`, `there is no pull request #9 in the repository`), and the help, the man
  pages, and the list of key bindings no longer cite detente's own spec.
- Menus showed only the first key of a sequence (`ctrl-k` for `ctrl-k ctrl-i`), and dimmed what the shown
  view does while the file tree had the keys.
- An error with a hint at the same place (as rust-analyzer shows a compiler's help) was underlined as the
  hint, and showed one of them. It is underlined as the error, with both messages.
- The text of a long problem at the cursor covered the lines above it, the cursor's too, and that of the one
  under the mouse moved them. It takes a few lines, scrolls, and leaves the cursor's line in view, and the
  mouse on a problem shows a box alone, which the list of code actions closes.
- A problem between two characters, as a missing `;`, had no underline. The character beside it has one.
- Code in what the mouse on a name shows looked struck through with some fonts (DejaVu Sans Mono), and
  a problem's message lost its line breaks and characters such as `*` in the box.
- Highlights kept the colors of the theme they were made in when it changed. The one around lines opened did
  not show after going from dark to light.
- In vim's visual modes the view scrolls with the end of the selection that moves.
- `ctrl-alt-p` (`alt-cmd-p` on macOS) closed a list of pull requests that was behind another section or in
  a hidden side panel. It brings it to the front.
- The tabs of a narrow GitHub panel were cut to a few letters each, and the Changes button of a new pull
  request ran out of it.
- What is read in a file stays in view when its view gets narrower or wider (it is split, a panel opens), the
  font size changes, or wrapping is turned on or off. The lines wrapped anew and moved it out of view.
- The status line of a narrow file or diff was cut off at the cursor's position. It leaves out the line ending,
  then the language.
- The names of the declarations around the cursor, over a file, were cut within a letter when it is narrow,
  while its folders had room. The file's name and the innermost one stay, and the others go first.
- A pull, merge, or rebase with git's `autoStash` on, after which the changes you had not committed
  conflict, was reported as done. The conflicts open, saying that the changes are kept in the stash too.
- With conflicts, an issue, or the settings in front, the Git menu and the arrows beside the branch acted on
  the repository of another tab. They act on the one the file tree shows. Push with Force names the branch.
- A merge, rebase, cherry-pick, or pull whose conflicts git resolved as they were before (`rerere.autoupdate`)
  was aborted, each time. It is left to look at and continue.
- Lines that start with `#` in the message the conflict view's Continue shows were dropped, so a merge with the
  subject `#12 fix the parser` lost it or was refused. All of what is typed is committed, and such lines of a
  picked commit's own message are shown and kept.
- Staging or discarding some lines of a file committed with CRLF made LF of it, with `* text=auto` in
  `.gitattributes` or git's `core.autocrlf` set to `input`.
- A branch whose upstream was deleted looked up to date and had no button to push it. The arrow beside the
  branch pushes it, and its tooltip says that the upstream is gone, as does `get_status` to agents.
- Amend started from a message with what git says of the last commit's signature in it, with git's
  `log.showSignature` on.
- `get_review` left out the pending review's comments on removed lines, and all but the first reply in a thread.
- A push that a `pre-push` hook refuses shows what the hook printed, also on its standard output. It gave no
  reason.
- Switch to a branch in the commit graph opens the folder it is checked out in, as Switch Branch does. It
  failed with git's refusal.
- Applying a stash with an untracked file that is there again is refused, naming the file. Git applied the
  rest of it, and detente said that it could not be applied. Stashing before the first commit says why it
  can not be done.
- Applying a stash while files have conflicts, when git applies nothing, showed those conflicts as if they were
  the stash's. It is refused, saying so.
- Continue and Mark resolved in the conflict view held up the window while git staged the files, longer the more
  files there were.
- When a commit reworded in an interactive rebase conflicted, Continue showed its old message, and what was typed
  there was replaced by the message chosen before the rebase. That one is shown, and what is typed is committed.
- A file marked resolved in the conflict view and then changed there, by undoing or taking another side, left the
  list as if it was added with git, and Continue committed the first resolution.
- Every choice in the conflict view was dropped when a branch at one of the sides' commits was renamed, moved, or
  deleted.
- Undo in the conflict view after a whole file's result was edited no longer drops the text being typed
  in a conflict of that file.
- The conflict view's keys work in a file with no open conflict, on its first settled one, and say when
  there is no conflict to act on or to go to. They did nothing.
- An agent that settles conflicts, or marks files resolved, no longer moves the conflict view to them
  while you work in its window: your next key acted on another conflict than the one you were at.
- A result edited in the conflict view, or set by an agent, keeps the CRLF line breaks of the file, as do
  the markers `detente resolve` leaves in one. The lines typed ended in LF.
- A file both sides added, or text both put in one place, has a conflict for each place they differ, as
  git shows it. All of it was one conflict, and all of it was filled as changed.
- A conflict or a change of thousands of lines no longer slows the conflict view: only its lines near the
  view are laid out.
- An agent's question with a text box no longer takes the focus while you type in a file or another box: the
  rest of what you typed went into the answer.
- A failed check of a pull request was left out when a later run of another workflow with the same name had a
  check of that name.
- When a comment has several suggestions, the button says that it commits the first.
- "Ask the agent to fix" also sends your notes on findings that you marked "Not an issue".
- The steps of a tour, their notes, and the places of a question's options stay on their lines while their files
  are edited, as findings do.
- In a tour, `secondary-alt-a` and `secondary-alt-d` agree with and dismiss the step shown. They accepted or
  dismissed the finding last selected in the list, which the tour hides. `f9` on the last step ends the tour,
  as Done does.
- An agent's question asked right after you answered one gets the keys: what you typed went into the file
  under the panel.
- A question or a tour that the agent cancels while you write in its box stays until you close it, with what
  you wrote, as does the note or the edit that you were writing for a patch. The rest of it went into the
  file under the panel. The agent gets the text written so far with the `cancelled` answer of a question.
- The panel said that an agent was waiting for messages, or was told of one, for up to 30 seconds after its
  `detente wait` was killed. An answer given then counted as read, and `get_messages` no longer listed it.
- A patch that no longer applied said that the agent was told when none was waiting for it.
- Marking the work tree reviewed is listed as yours in the activity panel, not as the agent's.
- Rename Symbol and code actions put their edits in the wrong places of a file left with unsaved edits, and
  wrote over one with unsaved edits in another tab. The first gets them where they belong, and the second
  is named, with nothing changed. A code action is not made once the files changed after it was listed.
- Rename Symbol and code actions right after files changed on disk, as an agent or a checkout does, put
  their edits at the places from before. The language server hears of the changes first.
- Characters typed with Option on macOS (`[`, `]`, `|`, `{`, and `}` on German, French, Spanish, and Nordic
  layouts, Polish letters) were taken as keys in files and in a diff's comment boxes, where a letter could
  also stage lines or mark a change read. A diff's `alt` keys work while no box in it has the focus.
- A file left with unsaved edits for another in its tab opens there again, with them. It opened in a new tab
  with the text on disk. The tab is marked, and names the file on hover. Vim's `:q` and `:wq` show it in place
  of saying that `:w` saves it, and `:q!` no longer drops its edits unsaid.
- Undo was gone after going to another file in the tab and back, and after a file changed on disk. Vim's `u`
  keeps each file's changes, `secondary-z` takes back the unsaved edits of a file come back to, and both take
  back what was read from disk.
- Vim's `.` after a command that starts with `g` (`gcc`, `gcip`, `guw`) ran something else: it left out
  the `g`.
- Whole lines put with vim's `p` and `P` keep the empty lines they end with.
- Each key of a vim macro is typed once the one before is done. Those after a search or an ex command went
  into its box, and `.` ran after all of them. A macro, or a change `.` repeats, ends at a command that
  fails (a motion that goes nowhere, a search with no match), so `100@q` stops where it should.
- Vim's visual modes take `J`, `gJ`, `r`, `X`, `S`, and `R`, which did nothing there. `D`, `C`, and `Y` work
  on the lines selected (of a block, `D` and `C` on what is right of its first column), not from the cursor
  or on the characters, and `P` over a selection keeps the register.
- In vim mode text objects and inserts take counts (`d2aw`, `c2iw`, `3ix`, `2o`), a text object typed again
  selects more (`viwiw`, `vapap`), `aw` on a blank takes the word after it too, and `ciw` works on an empty
  line. `.` with a count, which later ones keep, no longer drops digits that were typed (`i100`, `r3`).
- Files with unsaved edits are saved before the tests of the work tree run, all of them. Run Tests
  ran without the edits and did not say so. With a file changed on disk
  since, nothing runs. A test asked for while others run is not started, and the window says what still runs.
- The text of a file deleted on disk is kept as unsaved edits are: going to another file in its tab, or
  closing the tab or the window, dropped it without asking.
- A diff, a commit, or a folder came to the front once read, over the file opened meanwhile, and took the keys.
  It opens in a tab behind, and the window says so.
- Going back after a click on a tab of another pane went to the tab that was in front there, not to where you
  were.
- A file open in two panes is shown in the one with the keys. It was shown in the first.
- Opening a repository with many changes held up the window, as did opening a folder of the file tree in one of
  many files, and moving through a list of thousands of branches.
- A search of the commit graph ends when more is typed, and says `searching...` over the commits listed until
  then. In a long history each one typed was read to its end.
- A symbolic link of a repository to a device or a pipe is said to be no file. Showing one that leads to
  `/dev/zero` took all of the memory.
- The preview of a Markdown file shows pictures of the repository only, also behind a symbolic link, and of
  20 MB at most.
- A work tree diff read again, as an agent changes files or files are staged, went back to the cursor's line
  and dropped what was selected and any comment box open on it. What is read stays where it is, and so do the
  selection, the cursor, and the box, on their lines. When the lines commented on changed, the header says so.
- A comment, reply, or edit box of a diff that was scrolled out of view lost the keys, whose letters then ran
  as commands: `e` resolved a thread. So did one whose tab was left and come back to.
- A comment box opened while a pull request was read again closed when that was done.
- A pull request's diff limited to some commits, or to the changes since your review, went back to all the
  changes when a label or a person was added or removed, a review dismissed, the branch pushed, or anything
  in Actions done or refused. It stays, and what changed is read once all the changes show, or on Refresh.
- Edit on a second comment dropped the unsaved edit of the first. It is refused until that is saved or canceled.
- A thread resolved while only the unresolved ones are listed stays there until its reply or edit box closes.
  The box went with it, and the pull request was not read again after.
- Closing a tab with the last commit's message changed to amend it asks first.
- A pull request is read again when merging it, or another of its actions, failed: the answer may have been lost.
- Once a pull request was pushed to, the tab with its tests says so and runs them at the new head. Run again
  tested the old one.
- A run of tests that ends leaves the line gone to selected. It went to the first failure.
- An Actions run that could not be read is tried again, and has Refresh. A job's log that is read once another
  tab is in front opens behind that.
- What `detente` prints of a title, a path, or a branch's name has its control characters escaped, so that
  none of it drives the terminal. Ending what reads it (`detente config keys | head`) is no panic.
- What was written without a connection is sent as of the commit that was read. A comment went to the same
  line of whatever was pushed since, and a file that had changed was marked viewed.
- Viewed marks and comments that wait for a connection keep waiting when a network's sign-in page or a
  failing GitHub answers, or once a sign in expired. They were called refused, and the marks were dropped.
- What waits for a connection is sent only as the account that wrote it. After a sign in with another, it went out as
  that one's.
- Approve and merge goes on when its tab is closed, and the window says what came of it. The pull request was left
  approved, without a word.
- Quitting while a comment, a review, a merge, or another change is sent to GitHub asks first, and can wait for it.
  A pull request approved to be merged could stay unmerged, and a comment that went out come back as not sent.
- Merging part of a stack goes on when GitHub once does not say how far it is. It was said to have failed.
- A comment that waited for a connection, and whose answer from GitHub was lost, is looked for before it is
  sent again, so it is not there twice. Send now sends what GitHub refused of the shown pull request only.
- Editing a comment while it was sent lost what was typed, and discarding a review left its comments that
  were not sent yet, which then started another.
- After an edit of a comment while it was sent, the next one written without a connection could wait until the
  tab was closed.
- A reply box went to another thread, with what was typed in it, when a comment that had waited for a
  connection was sent.
- Runs > Failed lists those that failed to start or ran out of time, and Running those that are pending. A
  run that waits to deploy can be approved while its other jobs run.
- Staging lines of a renamed file says that it is staged as a whole, or does so with all of them selected. It
  said that the file was edited after it was staged.
- An agent's patch, or your edit of one, whose hunks say the wrong number of lines or that ends without a
  newline is taken. Git refused it, or left lines of it out.
- An agent's findings on lines of the work tree went into a pull request's review as comments on those line
  numbers, also with another branch checked out. They are left out, by name, where the file is not as at the
  pull request's head.
- With several patches of an agent waiting, Accept applied the oldest one also while the diff of another was in
  front. The side panel is about the one in front, its arrows go to the others' diffs, and only a patch whose
  diff is in view can be accepted. A click on a notification goes to the patch or question it was about.
- The status bar of a narrow diff cut its words in the middle.
- The window that an agent's question, tour, or findings made lists the files of its repository.
- An agent's patch is not applied to a file with unsaved edits in any window, nor taken back from one: either
  the edits or what the patch changed was lost. The same goes for a file it renames.
- An agent that starts again in the same directory takes back the window it left, with its findings and
  questions. It opened another, though the bar over the window said otherwise.
- Closing a window, quitting, and updating ask first when you ticked or noted an agent's findings and sent
  them neither to the agent nor to a review. An agent whose window you closed is told that its findings,
  questions, and patches went with it.
- An agent that asks for a definition, references, or diagnostics while the language server is still indexing
  gets its answer once that finishes, or after 20 seconds with a note that it had not, where it got none.
- An agent's question for a language server, or a link it opens, no longer holds up the other agents and
  the `detente` commands until it is answered.
- An agent's conflicts open in its own window, one made for it when it has none, not in the one you used
  last. A conflict tab that is open already is used where it is.
- A tool call of an agent with an argument the tool does not take, or a list given as something else, is
  refused, and says which there are. It was ignored: a misnamed line opened a file at its top. An argument
  that is null counts as left out in every tool.
- A message sent from a window that is no agent's goes to the agent connected, when there is only one, and
  the panel says so. It waited there unread. With several, or none, the panel says that nobody reads it.
- `detente wait` for a question, tour, or patch says that it was cancelled and why when you close its window
  or quit the app, and goes on when only its connection dropped. It failed with `no window 1`.
- An agent's tools answer with less: settling a conflict gives its number, what settled it, and how many are
  left, adding or removing findings their ids, and reading a pull request leaves out its conversation, its
  resolved threads, and files after 100 unless asked for them. Places and diagnostics stop at 100, or at
  `limit`, errors first. `get_conflicts` leaves out the texts of settled conflicts without `"settled": true`.
  `layout`, `focus`, `scroll`, and `close` name the repository once, not for each tab. How to wait for you
  (`next`) is said once in a session's window.
- An agent connected before an upgrade can still start the app and wait for you afterwards: it looked for
  `detente (deleted)`. When the app and a command or an agent's server do not understand each other, the
  error says which of them is older and what to restart.
- A tour of the open findings leaves out those you asked the agent to fix, and `/detente fix` fixes them.
  It found none, as sending them unticks them.
- An agent waiting for you to decide on a patch is told when it could not be applied, and why. It went on
  waiting while only the window showed the error.
- In a file tab restored from the last run, Preview of Replace Everywhere did nothing.
- Enter in the box for a new file's path, before its name or with one that is taken, closed the box, and what
  was typed next went into the file in front. The box stays and says why, as do those for a folder, a copy, and
  another name, and every list stays open while nothing in it can be chosen.
- A new branch's or tag's name that git does not take, or that is taken, is told of in the box it is typed in.
  It closed the box and failed. Spaces typed become dashes. The path of a new folder may end in a slash.
- The code of a Markdown file's or a comment's code blocks kept its font and size whatever `code_family` and
  `size` were. It has that font, and is as large as code in the text.
- With a larger `size` under `[font]`, the names of the settings and of their sections, the rows of the file
  tree, and what a command of the palette does were cut or broken in the middle of a word. They grow with it.
- Find Everywhere cut a line before its match in a narrow pane or with a large font.
- The text of the focused pane was a little lower than that of the others, and moved as another was focused.
- `f12` in a diff left the line it went to marked as those an agent shows are, with a black number.
- Back and Forward go past places in files that are gone since, naming the file. They stopped at the first.
- Find Everywhere, Replace Everywhere, Go to Symbol, and definitions and references found by name look in
  files not in git yet, but for ignored ones. New files were left out until they were added.
- Back and Forward show the text scrolled as it was. A definition, a reference, or a line found that is not
  in view lands a third down it, not near its bottom edge, and one in view is gone to without scrolling.
- Back and Forward go to the lines you were on, wherever edits have moved them since, and so do vim's
  `ctrl-o`, `g;`, and `gi`. `gv` and `'<,'>` take the lines last selected after an edit, too. They
  kept to the old places in the text.
- A file renamed or moved in the file tree is found by Back and Forward in every tab that showed it before,
  and vim's marks and `u` go along. Only a tab that was showing it followed, and `u` had nothing to undo.
- After vim's `*` or `#`, `:%s//new/g` takes the word whole. It changed words that only have it in them
  too, as did `&` and `g&`.
- Vim's `ctrl-d`, `ctrl-u`, `ctrl-f`, and `ctrl-b` scroll the text, with the cursor where vim leaves it. They
  moved the cursor, so the text stood still until it reached an edge of the view.
- In vim mode the first keys of a command (`di`, `g`, `z`) wait for the rest however long it takes. They were
  dropped after a second.
- Vim's `:$s/x/y/` replaces in the last line. In a file that ends with a line break it found nothing.
- In vim mode `ctrl-[` is escape in every mode and box, and `ctrl-]` goes to the definition. On Linux they
  went back and forward but for insert mode.
- A language server that hangs, or is slow to read, does not hold up the window while a file is typed in,
  shown, or closed. One that does not shut down when asked is killed.
- Definitions, references, and symbols found by searching for the name say so, and why: no language server, one
  that is starting, or one that did not answer or found none. They looked like the language server's.
- Go to Symbol lists functions, constants, and the like with rust-analyzer. It listed types only when one
  matched. Exact names come first, also with a language server, and several servers are asked at once.
- Go to Symbol searches by name in the languages whose server is starting, still indexing, or finds none, also
  when that of another language finds some. It left them out.
- A language server that stopped said nothing, and was started again without end, or not at all. The status
  bar says that it stopped and why, by the last line it logged, and it is started again at most 3 times in 5
  minutes.
- With a project that rust-analyzer could not load the status bar named it as running, and the list of
  problems said that there are none. Both say what is wrong with it, and there are no problems "so far" while a
  server still loads or checks.
- Code actions, a rename, or a hover asked for while a file changed failed with "content modified". They are
  asked for again.
- Why an issue could not be read or changed is said over the box to comment, with buttons to sign in or install
  the app where that helps, as in the forms for a new issue and a new pull request.
- `secondary-enter` in the title or the description of an issue could save that of another one open in a tab.
- What is typed after Quote goes after the quoted lines, not before them.
- A setting typed was lost when its tab, its window, or detente closed before the box was left. Closing asks
  about one that is refused, and about a language server's settings that are not TOML.
- Signing in reads again what failed in every window, not only in the one it was done in.
- A run says that its jobs were started again only until they have ended.
- The next letters were taken as commands when a question of an agent's was dismissed, or closed, while a
  comment was written.
- An agent that opened a file or moved the view while you wrote took the keys: the next letters went into
  the file it showed. While you type in a file or in a diff's comment box its moves wait behind the bar at the
  bottom, and a box of the side panel keeps the keys. So it does when you choose an option by its key or step a tour.
- `secondary-enter` that sent a comment or a message also answered an agent's open question, with whatever was
  chosen. In the question's own box it answered and then said that there is no open question.
- An agent's findings, and highlights and notes in a file or a diff, stay on their lines when the agent or
  another program edits the file, and are back on them after a stash and its pop or another branch and back.
  They stayed on the line numbers.
- All the lines of a tour's step, an option, or a finding are highlighted in a diff, not the first alone.
- An agent's calls made at once under a session name opened a window each.
- A conflict that an agent settles comes to the front of its window when a file it opened covers it.
- A question, a tour, or a patch that waits for you comes before findings in the side panel when the
  section you chose is gone.
- A file with unsaved edits in one tab could be opened in another without them, where saving lost them. What
  goes to it shows the tab that has them.
- Undoing a rename, or another edit made in several files, takes it back in all of them. It did in the shown
  file alone. Undoing one no longer selects what it changed.
- A file shown again with unsaved edits had no colors and no folds.
- With vim mode, letters typed in the finder's box or the find bar over a file were taken as commands.
- Choosing an open file in the file tree or the finder keeps the place it was left at. It went to the first line.
- A file being saved could be read empty or cut short by another program, as a language server.
- A stash that git refuses to apply for changes in its way says which files they are in, and leaves none of its
  untracked files behind.
- The file tree lists the files again after another commit is checked out.
- The changes since `HEAD` say that there are none once the last of them is committed or discarded. They kept
  the last file.
- The conflict view names the sides of a stash (`your stash: MESSAGE`), a rebase (`onto main`, `your
  commit 2 of 4: subject`), and a pull (`origin/main`). Ours was a commit of your own at a later stop of a
  rebase, and theirs the commit pulled. A name cut short has a tooltip.
- With vim mode, `N` in the conflict view goes back through a search, as `n` goes on. Without a search it
  goes to the next conflict, settled ones too, as before.
- Closing a window or a tab over settled conflicts that are not written says how many there are in each
  file (`3 settled conflicts in price.rs are not written.`). It asked to discard "text not sent".
- A conflict tab whose operation was continued, skipped, aborted, or ended outside the view says how in the
  middle of the page, with Close tab and Commit Graph, in place of an empty list and a live toolbar. An
  operation started while the tab is open is named (`merge of price-rework: 9 conflicts left`), not
  reported as one that moved on outside the view.
- Continue on a cherry-pick or revert with nothing left to commit says so and makes Skip the main button.
  It asked for a message, then showed git's refusal.
- Coming back to the conflict tab while its result is edited gives the editor the keys. Typing did nothing
  until a click.
- Amend replaced another commit than the one it was ticked for when one was made meanwhile, as in a terminal, with
  the message of the first. It is off again then.
- With vim mode, the keys typed right after `:e FILE` went into the file shown before.
- With vim mode, `:e`, `:sp`, and `:vs` could open the file of that name in the repository of the tab shown before.
- A vim macro goes on in the file it opens, or closes to, and ends when a command fails there. While one is recorded
  the status line says so.
- `3R` puts in again only what was typed in one place, `3.` before any change does nothing, and `:2,5>` leaves the
  cursor on the last line.
- With vim mode, `/` in the file tree did nothing, so that what was typed after it renamed files or moved them to the
  trash. It searches the repository.
- `escape` in the finder while it still searched ended the search only. It closes the finder.
- `ctrl-w`, `ctrl-u`, and `ctrl-h` in the boxes of vim's searches and commands closed the tab, or did nothing.
- `ctrl-o` and `ctrl-i` in a diff, the file tree, and the commit graph with vim mode go back and forward.
- An interactive rebase asked for in the commit graph starts from the commit chosen there.
- After a commit with vim mode the keys go back to the diff, not to a box with nothing to type.
- A window whose worktree was removed under it, as with `git worktree remove`, worked on the repository
  around that folder: it committed to that one's branch and stashed its changes. It says that the
  repository is gone.
- Discarding a file whose filter leaves lines out (`nbstripout`) lost those lines for good, and staging some
  of its lines staged others. Such a file is staged and discarded as a whole, and is put back whole.
- A folder replaced by a symbolic link: its files showed, and staged, what is behind the link. They are
  deleted, and Stage All takes them with the link.
- A file whose name is not UTF-8 was said to be discarded, and another file could be in its place. It is left
  out of what is staged and discarded, and named.
- A commit that puts a file where a folder was showed the folder's list as removed lines.
- Merge Branch and Rebase onto Branch took a tag that has the branch's name, and such a branch could not be pushed.
- The uncommitted changes went on from a `HEAD` that was gone after `git switch --orphan`, and could not be read. They
  are compared with nothing then, and with the first commit once there is one.
- Discarding some lines of a file in a folder that a symbolic link replaced since changed the file behind the link. It
  is refused.
- In a sparse checkout, the uncommitted changes could not be read, nor marked reviewed, with a new file outside the
  checked out folders, and a conflict settled there could not be marked resolved.
- Merge, Rebase, Cherry-Pick, and Revert were refused in the commit graph when it did not list the commit checked out,
  as in the results of a search.
- Discarding a submodule whose folder was deleted did nothing, said that it did, and kept what was discarded before it
  from being put back. It is checked out again.
- A submodule that is staged and has changes inside could not be unstaged.
- A submodule in the file tree opens in a window of its own. It said "a folder, not a file".
- A bare repository, a branch named as an option, and a lock git left behind are told in plain words.
- Saving a title, a description, or a comment wrote over what someone else had changed in it on GitHub meanwhile, and
  saving the title alone could put an old description back. Both changes are put in the box to look at and save,
  between marks where they are of the same words.
- What was written in a reply, or in an edit, was lost when the thread or the comment was deleted on GitHub. It goes in
  the box for a new comment, and is said.
- Edits of a title, a description, or a comment on GitHub were lost in a crash. They are back in their boxes
  once the pull request or issue is opened again, as other text not sent is.
- The Threads list and the notices name an old line as one. They gave its number as if it were a new line's.
- The notice of text kept from before a crash stayed after all of it was back. It names what is still kept.
- A new comment on lines came back after a crash without its box, and went to the lines commented next. Its box is open
  on its lines again, as it is after going to another file and back.
- A file name with a line break was drawn over the rows around it, and renaming the file changed the break to a blank.
  Characters in a name that are not drawn show as their numbers (`[U+202E]`), and can be typed so.
- Text that `.gitattributes` leaves out of diffs (`-diff`) was called binary. It has its counts and Show diff.
- A repository inside the work tree that is no submodule is in the file tree, and opens in its own window.
- The box of a submodule that only has changes inside did nothing. It says to commit in it first.
- The commit a shallow clone's history starts at says why all its files show as added.

## [0.16.0] - 2026-12-24

### Added

- Descriptions, comments, and Markdown files show GitHub's alerts (`> [!NOTE]`), and a `<details>`
  shows its summary until it is clicked. Descriptions and comments also show `:tada:` as its emoji,
  link commit hashes and `owner/name#12`, and show an address on GitHub by its name.
- For You has an Inbox: your unread GitHub notifications, to open at their latest comment or mark
  done. Created lists your own open pull requests in every repository.
- Clicking the box of a task in the description of a pull request or an issue you may edit ticks it on
  GitHub.
- Go > Pull Request of Line (`PullOfLine`, and the right-click menus of files and diffs) opens the
  pull request that the cursor's line came from. The commit graph's menu and the header of a commit's
  diff open the commit's.
- The commit graph has a search box (`ctrl-f`, `cmd-f` on macOS): words of the message,
  `author:NAME`, `path:src/`, or a hash. Escape goes back to the graph, at the commit selected.

### Changed

- Links in descriptions, comments, and Markdown files to pull requests, issues, Actions runs,
  commits, and files open in the app when a folder has their repository. Holding ctrl (cmd on macOS)
  opens them in the browser.
- `detente open` takes links as `detente` does.
- Tabs of files with one name in different repositories show which repository each is of.
- A run that failed before any job started says so.
- A link to a comment or a review of a pull request or an issue (`#issuecomment-N`,
  `#discussion_rN`, `#pullrequestreview-N`) opens in the app at that comment, marked: in text, with
  `detente open`, and as `detente://pr/OWNER/NAME/N#issuecomment-N`. These opened in the browser, or
  without the comment.
- The Runs tab lists the runs of one workflow, or of the checked out branch.
- A pull request's header shows its base branch whole, and a file's header its name, before the head
  branch and the directories. Rows of the lists show their whole title on hover.
- Directories and paths too long for a list are cut at their start, so files of one name are told
  apart. A changed file's row shows its whole path on hover, and what it was renamed from.
- The Threads panel gives a thread's line under its file's name in place of the path again.
- The command palette lists titles with words that start with what is typed before those that hold it
  within a word: `set` lists Show Settings before Reset Zoom.
- The path over a file is cut within a directory's name only at an ellipsis, not mid-letter.
- A pull request whose checks left are not required says that it can be merged now.
- The commit graph dims merges, and shows code in subjects without its backticks.

### Fixed

- Re-run Failed was offered on a run with no jobs.
- Open in GitHub on a removed line of a renamed file led to a page that does not exist.
- In a shallow clone, blame gave the commit its history starts at as the one that wrote every older
  line. It says "or earlier" now.
- A file's right-click menu offered code actions twice, once always dimmed. It has Find References
  instead.
- The diff of a repository's first commit was named by the empty tree's hash in place of the commit's
  hash and subject.
- A row of the pull request, issue, or run list stepped to with the keys could stay out of view until
  something else was drawn.
- The background of code in descriptions and comments covered only the lower half of the text in some
  fonts, such as DejaVu Sans Mono.

## [0.15.0] - 2026-12-23

### Added

- An install script: `curl --proto '=https' --tlsv1.2 -fsSL
  https://raw.githubusercontent.com/jaemk/detente/main/scripts/install.sh | sh` puts the latest
  release's binary in `~/.local/bin`.
- `[agent] links` (Settings > Agents) has agents give links to the phone site or to the app
  (`detente://`) in place of GitHub's. `detente link URL...` prints them, and the `detente` skill and
  `detente mcp` tell the agent.
- A tab of a GitHub Actions run, with its jobs, steps, and logs. It approves or rejects a deployment
  (e.g. a release), lets a new contributor's run start, cancels the run, and starts jobs again.
- Review > Action Runs (`ctrl-alt-u`, `cmd-alt-u` on macOS) lists a repository's runs, and a pull
  request's Checks list those that wait for an approval.
- Links to issues, Actions runs, and commits open in the app, GitHub's and `detente://` ones. Agents
  open them with `open_link`.
- A Details card on issues and in a pull request's conversation: the issues it closes or the pull
  requests that close it, its parent and sub-issues, its milestone, what you are notified of, and
  whether it is locked, to change where GitHub lets you.
- Actions reverts a merged pull request, restores its deleted branch, and adds an open one to its
  base's merge queue or takes it out.
- Comments can be hidden, with a reason, and shown again. One hidden on GitHub is folded.
- Stacks of pull requests on GitHub: a Stack card in the conversation lists them with their state,
  reviews, checks, and size, links them on GitHub or takes the stack apart, and the lists mark a
  pull request's place in one. Merging one merges those below it too, and Actions says what is in
  the way. `get_pull_request` gives agents the stack.
- Comments, reviewers, and issues show the pictures of their accounts on github.com. They are kept
  for a week, and `[github] avatars = false` (Settings > GitHub) shows letters in their place.
- A new pull request from a branch on top of another one's can be opened into it with a click, and
  Stack it on #N links them as a stack on GitHub.
- Descriptions and comments show their pictures: attachments, files on GitHub, and the badges of
  workflows and Dependabot. A click opens the original. Those on other hosts show their text.
- The welcome page lists the pull requests that wait for your review, of any repository on
  github.com, and opens them.
- Permissions the GitHub App was not given where it is installed are named in the settings tab, at a
  refused action, and by `detente auth status`, with where to accept them.
- Where the GitHub App cannot be installed, a refusal and the sign-in panel offer `gh`'s token or the
  docs on using another.

### Changed

- Each listed pull request says the lines it adds and deletes, its comments, and whether it conflicts
  with its base. The recently viewed ones are read again, so they say as much, and whether they were
  merged or closed. `detente review` and `list_pull_requests` give the same.
- A pull request's Actions start with how it stands (its approvals, checks, and conflicts), over a row
  of buttons to merge it, one to change it, and one to work on it locally.
- Findings count each severity over the list and show it as a chip beside the place, which leaves the
  title the whole width. A tour has a line with a part for each step, colored by what you made of it;
  click one to go to it.
- Comments, the timeline, and the commit graph say how long ago (`3d ago`), with the exact time in a
  tooltip, and the graph has its authors' badges.
- Labels show in their colors in the lists and on issues, and what is between backticks in a title
  shows as code.
- The conversation puts labels added one after the other in one row, and so the reviews requested.
- The timeline also says who was assigned, when the base changed, and what became of its stack,
  auto-merge, merge queue, milestone, and branch. It lists the issues and pull requests that
  mention it, which open with a click.
- An issue's tab has its buttons beside its title, and its state has an icon.
- The branch names in a pull request's header are cut short before what follows them is.
- A GitHub Actions check in a pull request's conversation opens its run in the app, not the browser.

### Fixed

- Merging a pull request that others are opened into no longer offers to delete its branch, which
  can close them.
- A file whose diff is not shown said `+0 -0`. It says the lines the change adds and deletes.
- An error in the Details card ran out of the card. It wraps, and offers to sign in.
- A review requested of a bot names it, not "someone".
- Help > Documentation and Key Bindings, and the links to the docs in the settings file, the skill,
  and an error, led to pages that are not there.

## [0.14.0] - 2026-12-22

### Added

- The settings tab edits what was only in the file: the leader key, what Start Agent Here runs and
  in which terminal, test commands (for all repositories and for one), where clones go and whether
  ssh is tried first, the phone site, the token's environment variable, GitHub Enterprise hosts,
  the display server, and the socket.
- The settings tab edits each language server's command and what it is configured with, and offers
  again to install one that was not to be offered.
- The settings tab has a picker for each color of the light and dark themes, and for the syntax
  colors by token kind.
- The settings tab has links to its sections, and the login over the list of pull requests opens it
  at GitHub's.
- The settings tab chooses the syntax color scheme of the theme that is not shown too.
- The settings tab lists the key bindings the file makes, finds the default ones and the actions
  without keys, and changes, adds, and removes them, with the keys pressed or typed.
- `t` in a diff goes to the box that filters its files (`FilterFiles`). In it the arrows step through
  the files, enter goes back to the diff, and escape takes the filter off.
- `enter` answers yes to whether to discard changes, and `alt-shift-backspace` puts back what was
  discarded last, then what was before it (`PutBackDiscarded`). Only the last discard could be put
  back, and both only with the mouse.

### Changed

- A list of changed files with none to show says why.
- A setting chosen in the app is written on its commented line in a file detente started, not
  after it.

### Fixed

- `enter` presses the button reached with `tab` in the commit graph, the rebase list, a test run, the
  conflict view, the file tree, and the pull request list. It opened the selected row instead, and
  did nothing on the buttons that open a pull request or an issue.
- `escape` goes back to the diff from a button in it reached with `tab`, and from the commit message.
  The diff's keys did nothing until it was clicked.
- A new file in a directory that took the place of a tracked file can be put back once discarded,
  and discarding a file that took the place of a tracked directory no longer brings that directory's
  files back too.
- Why a discard was refused is no longer shown over the next question.
- When the shown file of a work tree diff is not changed any more, the file listed after it is shown,
  not the first one.
- Key bindings work after the box being typed in goes away, e.g. with its row in the settings tab: the
  keys went nowhere until the next click.
- Focus File Tree and Reveal in File Tree over a diff show the repository's files. The changed files
  stayed, and the keys went to the tree behind them.
- Key bindings in a context that does not exist, e.g. a misspelled one, are reported.
- An agent's patch is edited in the code font.
- What was discarded can be put back whatever `diff.*` settings git has (`noprefix`, `external`,
  `context`), and code moved is found with `diff.interHunkContext` set.
- Push of a branch whose upstream is a local branch goes to a remote.
- A cherry-pick, revert, or rebase that fails says why.
- Patches of discarded changes under `.git/detente/discarded/` are removed after 30 days.
- A diff of part of the work tree says which staged files it does not list, as a commit takes them
  too, and counts them on Commit.
- Lines of a file written since its diff was read are not staged or discarded: they are chosen
  again.
- Marking many files viewed, and resolving many threads, takes one request for every 25, and one
  GitHub refuses does not keep the rest from being done.
- A sign in that ended is said when GitHub refuses its token.
- A list detente keeps (the outbox, unsent text) that cannot be read is set aside as
  `NAME.broken` in place of being written over.
- Quitting stops the tests that run. Stop, pressed again, ends one that does not stop when asked.
- Stopping tests on macOS ends a process they were starting just then too.
- `detente auth login` says it copied the code only when the clipboard has it.
- `Cargo.lock`, `flake.lock`, and other lock files, `.gemspec`, `.sbt`, and `.ipynb` files are
  highlighted.
- A branch, stash, or commit chosen, and a push with force confirmed, is of the repository it was
  chosen in when another is shown by then.
- Switching, merging, rebasing, and stashing show in the activity indicator while they run, and
  what failed after a while stays said until it is dismissed.
- Interactive Rebase keeps the commits being edited when it is asked for again.
- A work tree diff matches what is staged to its files once it is read, not in every frame.
- An entry of the activity list for a comment, reply, resolved thread, or viewed mark goes to its
  thread or file, not only to the pull request.
- A diff says when a file became executable or a symbolic link, or stopped being one, shows the
  commits a submodule was and is at, and says that an empty file is empty.
- A file in a directory that took the place of a file can be staged.
- Discarding a deleted file whose name is a directory now, or whose directory is a file now, is
  refused while that has files not discarded with it. It deleted them, and Put Back did not have
  them.
- A file moved into a directory of its own old name can be staged and discarded.
- Boxes clicked one right after the other to stage files all count, and show it at once.

## [0.13.0] - 2026-12-22

### Added

- A diff of the work tree from `HEAD` stages, discards, and commits: a box per file, `alt-i` for
  the selected lines or the change at the cursor, `alt-backspace` to discard them (with Put
  Back), and a commit message under the file list with Amend and Sign off.
- A Git menu, with Fetch, Pull, Push, and Push with Force. The counts of commits ahead and behind
  in the file tree's header push and pull.
- Branches: `secondary-alt-s`, or a click on the branch in the file tree's header, lists them to
  switch to one or make one. The Git menu makes, renames, and deletes them too.
- Stashes: Git > Stash Changes... and Git > Stashes..., and an offer to stash changes that stand in
  the way of a switch.
- A commit graph: `secondary-alt-g`, or Git > Commit Graph, with every branch's commits, or only
  those of the one checked out. A click shows what a commit changed, and its right-click menu
  switches to it, makes a branch there, merges, rebases, cherry-picks, or reverts.
- Interactive rebase: Git > Interactive Rebase..., or a commit's menu in the graph, lists the
  commits to reorder, reword, squash, fixup, or drop.
- Git > Merge Branch... and Git > Rebase onto Branch....
- Your highlights (`alt-h`) last between runs, for each repository, and take a note
  (`alt-shift-h`). The side panel lists them over the activity. `clear` removes them only by id or
  with owner `user`.
- Images in a diff can be compared by swiping between the two versions or blending them, beside
  side by side, and are drawn with every file in one scroll too.
- `secondary-shift-o` in a diff (Go > Changed Declarations...) lists the functions, types, and other
  declarations it changes, in all of its files, with the lines added and removed in each.
  `alt-shift-down` and `alt-shift-up` step through them.
- One key per step of a review, while no box has the focus: `space` and `shift-space` (next and
  previous change), `v` (viewed, and the next file), `c` (comment), `e` (resolve), `a`
  (approve, sent by `secondary-enter`), and `?` (what can be done, with its keys), beside `r`.
- Approve and merge, in the box submitting a review: approves the pull request, then merges it, or
  turns on auto-merge while it waits for its checks.
- `secondary-alt-n` (Review > Next Review) opens the next pull request that asks for your review.
  Once a review is submitted, the header offers it and says how many are left.
- A pull request stacked with others says its place in the header (`2 of 3`), which lists them.
  Review > Next in the Stack and Previous in the Stack step through them.
- A pull request opens at the file and line you left it at, also after a restart, and says how
  many files changed since, with the diff of only those changes.
- Review > Mark Generated Files Viewed, Mark Listed Files Viewed, and Resolve Outdated Threads.
- The agent tools `get_status`, `stage` (files, or the changes at given lines), and `commit`. A
  commit, the agent's or yours, is listed in the activity, where a click shows what it changed.
- `get_layout` says what the side panel shows (`side`: the section in front, whether it is
  hidden, and the pull request list's row at the keys).
- The list of pull requests shows the login GitHub is asked as, and the settings tab where its
  token comes from, with Sign Out... (also Review > Sign Out of GitHub...).
- An error for want of the GitHub App on a repository has a button to install it, and one to use
  `gh`'s token when there is one. A list, a check's log, or a pull request that cannot be read has
  one that opens it on GitHub.
- Help > Check for Updates..., and a check once a day (`[update] check = false` turns it off): a
  panel says which version you have, the latest one, and what changed, with Update and Ignore.
  Update installs the release and offers to restart; an install from Homebrew is upgraded by
  `brew`, and one from cargo shows its command.
- Text not sent is kept while you type it (review summaries, comments, replies, new pull requests
  and issues, and messages for the agent) and is back after a crash. The first window then says
  that detente quit unexpectedly, with Open Log for `crash.log`.
- A click on Description, Checks, Reviewers, Assignees, Labels, or Threads in a pull request's
  conversation folds it to its heading, in every pull request and after a restart.
- The welcome page offers to sign in to GitHub and has the line that connects Claude Code, with
  Copy, until a repository was opened.
- A preview of Markdown files: `secondary-shift-v` or Preview draws one in place of its text, with
  its links to other files and headings, and images. The README a repository opens on is drawn.
- Links: `detente://pr/OWNER/NAME/N` and `detente://open?repo=OWNER/NAME&path=PATH&line=N`, and
  GitHub's to pull requests, files, and repositories. Open Link... (`secondary-k secondary-l`),
  the command palette, `detente LINK`, and on macOS the system open them.
- For You also lists the pull requests assigned to you, and those that mention you.
- The file tree makes, renames, duplicates, and trashes files and folders, from its right-click menu,
  the File menu, and keys (`f2`, `delete`), and moves one dragged onto a directory.
- Review > Start Agent Here opens a terminal at the repository running `claude` (`[agent] command`
  and `terminal`), with the window as the agent's. `detente mcp` takes `DETENTE_SESSION`.
- Replace everywhere: `secondary-shift-h` (Edit > Replace Everywhere...) replaces text in the
  tracked files of the work tree, shown first as a diff with a checkbox per file. The patch
  accepted last can be taken back one file at a time.
- What blocks a merge is named: the required checks that failed or have not finished, the approvals
  needed, and threads to resolve. Required checks are marked in the conversation, and agents read
  the same as `missing` in `get_checks` and `get_pull_request`.
- Dismiss, on a review in the conversation, for those who can write to the repository.
- `detente install-desktop` lists detente among a Linux desktop's applications, with its icon, and
  opens `detente://` links with it.
- Clone, for a pull request in For You whose repository is not on disk, and `detente clone
  OWNER/NAME`: a blobless clone in `~/src/OWNER/NAME` (`[clone] dir`).
- An activity indicator: a spinner with what is being waited for ("Reading o/r#7 from
  GitHub...", "Fetching the commits of #7...", "Posting comment...") at the foot of the
  window while a call to GitHub or a fetch lasts over 150 ms, so a wait does not look like
  a freeze.
- A fetch or push says how far it is (`45%, 12 MiB`), and any wait for GitHub or git says for how
  long after 5 s, with a Cancel for a read, a fetch, or a push. After 30 s without progress it
  says the connection may be down.
- Grey rows where a list, an issue, a conversation, or the threads being read will be.
- Review > "Sign In to GitHub..." signs in through the GitHub App from the window: the code
  with a button to copy it and open GitHub, then the page to install the app. An error for
  want of a token has a button that opens it, and what failed is read again once signed in.
- "Copy Phone Link" in a pull request's tab menu: its page on the site for phones
  (`[web] url` in the settings, `https://detente.kominick.com` by default, `""` for none).
- `detente auth logout`, another name for `detente auth clear-token`. Removing a GitHub App's
  token says that the app stays authorized on GitHub until it is revoked there.
- `detente auth status` says whether the keychain's token is a personal access token or the
  GitHub App's, when the app's is next renewed, and whether the app is installed anywhere.
- `detente auth login` copies the code to the clipboard (`pbcopy`, `wl-copy`, `xclip`, or
  `xsel`), and says when it replaces a stored personal access token.
- Comments, replies, and viewed marks made without a connection are kept, marked `not sent yet`, and
  sent once GitHub is reached, also after a restart.
- Code a diff moves, between files or within one, says where it came from or went to, in a line that
  goes there (as `m` does). Its lines are gray, and only its edits red and green.
- `x` in a diff marks the change at the cursor read and goes to the file's next unread one; after
  the last, the file is viewed. Read changes are dimmed, count in the progress, and stay read
  while their lines do, also after a restart for a pull request.
- Desktop notifications when a pull request asks for your review, when someone replies in a thread
  of yours, and when a pull request of yours is approved or has changes asked for. Clicking one
  opens it, at the thread for a reply. `notify.reviews` turns them off.
- A language server on a pull request's code: Actions > Start language server checks the head out in
  a hidden `git worktree`, for definitions, references, hovers, and errors without touching the work
  tree. It asks first, since a server can run the code it reads.
- Review > Run Tests runs the tests of a pull request's code in a hidden copy, or of the work tree,
  in a tab. The places its output names are links, and it goes to the first failure. `[tests]` sets
  the command, for every repository or for one.
- `shift-enter` in the conflict view (Conflicts > Edit Whole Result) edits the file's whole result,
  open conflicts between their markers. `FileResolution::editable` and `FileResolution::edited`
  are the text and what an edit of it makes of the conflicts.
- In the conflict view, a click on an identifier chooses it: `f12` goes to its definition, `alt-f12`
  peeks at it, and `shift-f12` lists its references, in its column's revision. A right-click has
  them in a menu, with the conflict's choices. `secondary-f` finds text across the columns.

### Changed

- The outline, the path bar, a fold's name, and the search for a definition or symbol by name
  read declarations from the syntax tree, where they read lines: C, C++, Java, and C# functions
  and methods are listed, and comments and strings are not.
- The next file of a diff is computed while you read one, so `f8` shows it at once.
- Your own pull requests that you opened before are read ahead when they change, as those asking
  for your review are.
- A pull request opens in stages: its header and description, its diff, then its comments and
  timeline, each as soon as it is read. The diff no longer waits for GitHub to list what was
  said on the pull request, and still shows when that cannot be read.
- The command palette lists the action that is, or acts on, what is typed first: `blame` runs
  Toggle Blame, where it ran Blame Before.
- A pull request's Actions and its box submitting the review take each other's place, where
  both stayed open over the diff.
- A notice of something done, or of why an action did nothing, leaves after 12 seconds. One of
  a failure stays until it is dismissed.
- The buttons of findings, tours, and proposed patches have borders, and a comment's buttons
  come in one order (send, Suggest, Cancel).
- A binary file says so in the list of changed files, a language server's cut off status has a
  tooltip with all of it, and an empty section of the pull request list says why it is empty.
- The button that sends something to GitHub (a comment, a reply, a review, a merge) shows a
  spinner until it is done, where every button beside it said "Sending...".
- A check's state is said in the words the lists use (passed, failed, running), where the
  conversation said `success` and `failure`.
- A pull request's diff no longer waits for the commits its branch was at before (the one
  you reviewed, and the ends of force-pushes). They are fetched after it shows, in 8
  connections at most, where a branch pushed many times took one connection for each commit
  once one of them was gone.

### Fixed

- Errors and notices of a diff that is not a pull request's were never shown. They are over the
  diff, as a pull request's are.
- With the side panel hidden, listing pull requests or issues, or starting a new one, opened
  it inside the hidden panel, where it was neither seen nor took keys. It shows the panel.
- A sign in to a GitHub Enterprise host that expired named the command to sign in to
  github.com again.
- `detente auth login` ended when GitHub could not be reached while it waited. It keeps
  waiting until the code expires.
- A private repository the token may not read is reported as that, with where to install the
  GitHub App, not only as one GitHub cannot resolve.
- GitHub's "Resource not accessible by integration" is reported as the GitHub App not being
  installed on the repository, with where to install it.
- `detente review OWNER/NAME#N` run in another repository's work tree downloaded all of
  OWNER/NAME into that repository, again on every open. A pull request now opens from the
  work tree, or a folder opened lately, that has its repository (or shares history with it,
  as a fork does); when none does, nothing is fetched and the error says so.
- A GitHub App sign in (`detente auth login`) no longer ends when two programs renew it at
  once: renewal holds a lock file, and one refused uses the token the other stored. A renewed
  token the keychain refuses to store is used until the program ends.
- The first request after a sign in's token expired failed with a 401. Tokens are read again
  after 5 minutes, and a request GitHub answers 401 is sent once more with a newly read token.
- A sign in that could not be renewed is reported, where `gh`'s token (maybe another
  account's) was used in its place.
- The commits fetched for a pull request are kept under `refs/detente/pull/`, so a later open
  fetches only what is new, and `git gc` does not remove a pull request under review.
- Vim motions with the cursor between the two characters of a `\r\n` line break panicked in an
  operator (`d$`).
- The conflict view's toolbar wraps in a narrow tab, where its last buttons were out of reach.
- In a diff, a selection, the caret, and matches of the find bar were not always drawn over the
  words a change marks.

## [0.12.1] - 2026-12-20

### Added

- `detente auth login` signs in through detente's GitHub App in the browser (the device flow)
  and keeps its token in the keychain, renewed when it expires. When the app is installed
  nowhere, it opens the install page and waits for it. `--client-id` names another
  app, e.g. on a GitHub Enterprise host.

## [0.12.0] - 2026-12-20

### Changed

- A pull request of over 100 files, or with a long timeline, is read in about half the time: its
  files, checks, review threads, and timeline are read at the same time (`Client::with_more`),
  and later pages ask for their list alone. One pushed to meanwhile is read again once.
- `github::from_gh`, `keychain_token`, `store_token`, `delete_token`, `viewer_login`,
  `Connection::client`, `Connection::with_token`'s reader, `mcp::Server::with_github`'s maker,
  and `diff::GitHub`'s function take the host.
- `Repository` has a `host`, `github.com` for every repository read so far; build one with
  `Repository::new`.
- `detente_core::github::NewThread::line` and `detente_core::command::ReviewComment::lines` are `Option`, `None` for a comment on a whole file. An accepted finding without lines becomes such a comment, and `add_review_comments` takes a comment without `start_line`.
- `Client::set_issue_open` is `Client::close_issue` and `Client::reopen_issue`, and `Workspace::set_issue_open` is `Workspace::end_issue` and `Workspace::reopen_issue`. An issue's Comment button is disabled while the box is blank.
- `Client::merge` takes the commit message, and `DiffView::ask_merge` takes a window.
- An activity entry whose view was closed opens it again when selected or stepped to,
  instead of being dimmed as gone.
- `Repo::apply_patch` and `Repo::revert_patch` take the files to apply, `None` for all. `proposals::Proposing::files` is the files chosen, with the patch's in `paths`.
- Continue in the conflict view shows the commit's message to edit first; Continue again, or `secondary-enter`, commits with it. An agent's continue is unchanged. `ConflictView::continue_with_message` and `ConflictView::message` are the view's; `Repo::operation_message` and `Repo::set_operation_message` read and replace the message git prepared.
- Marking a file resolved goes to the next open conflict. Skip, Abort, overwriting an edited file, and saving a conflict marker ask with Confirm and Not yet buttons in the conflict view's toolbar. `ConflictView::not_yet` drops the question.
- Committing a suggestion reads the pull request again, and the conversation panel has Commit suggestion too. `DiffView::commit_suggestion` takes the window.
- A suggestion is drawn as the lines it replaces, removed, and its own, added, in place of a code block headed "Suggested change". `diff::shown_body` is gone; `DiffView::replaced_lines` gives the replaced lines.
- Failed checks are listed first, then unfinished ones. A comment's Quote is beside its Edit and Delete.
- Closing a tab or window with unsaved files offers Save, beside Discard and Cancel. `CodeView::save_all` and `Workspace::save_all` write them, `Workspace::loss` says what closing would lose (`guard::Loss`), and `guard::watch` takes it with a function that saves.
- File history works from a diff, for the file it shows. Closing the shown tab shows the pane's tab used last. Splitting a pane of one tab says why nothing happens, and a question's options show the keys that choose them.
- Conflict commands, showing a pull request's conflicts, and checking the places of `ask`, `tour`, and `add_findings` read git off the UI thread.
- Proposing, showing, editing, and accepting a patch run git off the UI thread; the buttons wait while it runs. `Workspace::decide` returns the pending outcome for `Accepted`, `Workspace::propose` takes what `proposals::Patched::read` read, and `Proposing::deciding` is new.
- Opening a file from the tree, showing a tour step, finding, or question option, and committing a suggestion read git off the UI thread. `Workspace::show_place` takes what to do once the place shows in place of returning its view.

### Added

- `alt-a`, or a button over the diff, shows every file of a diff in one scroll, each under a header that stays at the top while its file is there (`ToggleAllFiles`, `DiffView::toggle_all_files`).
- `[github.hosts."HOST"]` in the settings and `detente auth --host HOST` name a token for a
  GitHub Enterprise host, apart from github.com's. `find_token` takes the host, and
  `token_for`, `token_setting` are new.
- Repositories on those hosts: their remotes, `HOST/OWNER/NAME#N` and pull request URLs, and
  every read and write, each sent to its host with its token (`Client::with_host`,
  `Client::host`, `Repository::url`, `github::pull_host`, `repo_host`). Data residency hosts
  (`*.ghe.com`) are not supported.
- Re-run failed over a pull request's checks starts the failed jobs of their GitHub Actions runs
  again (`PullAction::RerunFailed`, `Client::rerun_failed_jobs`, `Check::run`). The token needs
  write access to Actions.
- A failed GitHub Actions check has Show Log in the conversation, opening its log at the first
  error (`ShowCheckLog`, `Client::check_log`, `first_log_error`, `Check::job`), and agents read
  it with the `get_check_log` tool. The token needs read access to Actions.
- `detente_core::github::Client` calls GitHub's REST API over the same connection and token, without sending the token after a redirect (`Client::rest`, `Client::with_rest`, `RestMethod`, `RestTransport`).
- A settings tab (detente > Settings) switches the settings and opens the theme and font lists, writing each change to the file (`ShowSettings`, `View::Settings`, `settings_view::SettingsView`, `settings::Flag`, `Choice::{Flag, TokenSource}`). The menu item that opens the file is Open Settings File.
- Go > History... lists the checked out branch's commits, 200 at a time; choosing one shows everything it changed (`ShowHistory`, `ShowCommitDiff`, `MoreHistory`, `Repo::history`, `history::LoggedCommit`). `Workspace::show_commit` takes the path as an `Option`.
- Opening a repository again shows the panes and tabs its window had; diffs and pull requests are read when first shown. `restore_tabs = false` turns it off (`Settings::restore_tabs`, `View::Waiting`, `restore::init`, `recent::{Reopen, SavedTabs, load_tabs, save_tabs}`).
- The lists of themes and syntax colors show the highlighted one, and escape brings the old one back.
- New windows open maximized, and with the file tree and side panel hidden, as the last one changed was (`recent::Layout::{tree_hidden, side_hidden, maximized}`, `layout::hidden`).
- Markdown boxes complete `@name` and `#number` as you type them.
- Every Markdown box for GitHub has a Write and a Preview side.
- Review > New Issue..., or the plus on the list's Issues tab, opens an issue with a title, description, labels, and the repository's Markdown templates (`Workspace::start_new_issue`, `new_issue::NewIssueForm`, `Client::issue_target`, `Client::create_issue`).
- Comment on file, in the diff's header, adds a review comment on a whole file, images among them. Threads GitHub has on a file show above its lines (`github::ReviewThread::file`, `DiffView::open_file_draft`).
- Desktop notifications, sent about a window that is not active: a question, tour, or patch from the agent, and the checks of the pull request in front passing or failing, asked about every 5 minutes in the background. Clicking one shows it. The settings `notify.agent` and `notify.checks` (`settings::Notify`) turn them off; the diff view emits `diff::ChecksFinished`.
- A dot marks listed pull requests that changed since you viewed them. `recent::Viewed::viewed_at` is new.
- Author, Label, and Draft buttons filter a search of pull requests or issues. `Workspace::filter_search`, `Workspace::filter_by_author`, `Workspace::toggle_label_filter`, `ItemSearch::picking`, and `ItemSearch::labels` are new.
- The pull request list has a For You tab: the pull requests of every repository that ask for your review, opened from a folder shown lately. `Client::review_requests`, `ListTab::ForYou`, `Listed::Request`, `pulls::ForYou`, `PullList::for_you`, and `Workspace::open_request` are new.
- `list_pull_requests` takes `query`, `state`, `limit`, and `after`, searching the repository's pull requests of any state.
- Open in Tab shows an issue in a tab. `View::Issue`, `issue::IssueTab`, `Workspace::issue_tabs`, `Workspace::open_issue_tab`, and `reopen::Reopen::Issue` are new.
- An issue you can edit has its title, description, and assignees changed in the panel. `Client::update_issue`, `Issue::can_edit`, `Issue::assignee_ids`, `ShownIssue::texts`, `Workspace::issue_texts`, `Workspace::edit_issue`, `Workspace::save_issue_texts`, `Workspace::cancel_issue_edit`, `Workspace::toggle_assignee_picker`, and `Workspace::assign_issue` are new.
- Close issue asks whether to close as completed or as not planned, and an issue's description takes reactions. The description and each comment have Quote. `Issue::reactions`, `github::CloseReason`, `Workspace::end_issue`, `Workspace::ask_issue_close`, and `Workspace::quote_in_issue` are new.
- The new pull request form adds reviewers, assignees, and labels, set once it is opened (`new_pull::Chosen`, `Workspace::pick_for_new_pull`). `Client::create_pull` returns the number and node id, and `PullTarget` has the `viewer`.
- The conversation of a pull request you can edit adds and removes its assignees and labels, and requests reviews. `Person`, `PullRequest::assignees`, `Label::id`, `Client::assignable_users`, `Client::set_assignees`, `Pick`, `PeopleChange`, and `DiffView::pick` and `change_people` are new.
- A pull request's title, description, and base can be changed, when GitHub lets you edit it. `PullRequest::can_edit`, `Client::update_pull`, `Repo::remote_branches`, `ChooseBase`, `SetPullBase`, and `DiffView::edit_pull`, `save_pull_edit`, `choose_base`, `ask_base`, `change_base` are new.
- A pull request's Actions turn auto-merge on (Merge when ready) and off, and convert it to a draft; its header shows when auto-merge is on. `AutoMerge`, `PullRequest::auto_merge`, `can_enable_auto_merge`, `can_disable_auto_merge`, `Client::enable_auto_merge`, `Client::disable_auto_merge`, `Client::convert_to_draft`, and `PullAction::AutoMerge`, `DisableAutoMerge`, `Draft` are new.
- Confirming a merge or squash shows the commit's title and message to edit, and a box to delete the branch on GitHub after merging. `MergeMessage`, `PullRequest::merge_message`, `squash_message`, `head_ref_id`, `PullRequest::message_for`, and `Client::delete_ref` are new.
- Update branch in a pull request's Actions merges its base into its branch on GitHub. `Client::update_branch`, `PullRequest::can_update_branch`, and `PullAction::UpdateBranch` are new.
- Format Document (`secondary-shift-i`) lays out a work tree file with its language server's formatter. `Client::format` and `formats`, `CodeView::format_document`, and `FormatDocument` are new.
- Vim mode opens files with `:e`, `:sp`, and `:vs`, and `:e` alone reads the file from disk again. `vim::Ex::Edit` and `Ex::Split` are new, and `OpenFromTree` has `down` and `at`.
- Vim mode folds with `zc`, `zo`, `za`, `zM`, and `zR`, and a motion, search, or jump into a closed fold opens it. `CodeView::vim_fold`, `vim::Fold`, and `CloseFold`, `OpenFold`, `ToggleFold`, `CloseAllFolds`, and `OpenAllFolds` are new.
- Vim mode fills the last search's matches until `:noh`, and `:s`'s pattern becomes the last search. `CodeView::vim_matches` is new.
- Go to Implementation (`ctrl-f12`), Go to Type Definition, and Show Callers list what the language server finds, and agents have `implementations`, `type_definition`, and `callers`. `Client::implementations`, `type_definitions`, and `callers`, `SymbolAsk::Implementations`, `TypeDefinition`, and `Callers`, `lsp::Ask`, `lsp::ask_server`, `CodeView::find`, `DiffView::find`, and the three actions are new; `OpenDefinition::references` is replaced by `ask`.
- `[lsp.settings.NAME]` configures a language's server, `lsp.dont_ask` and Don't Ask Again stop offering a server, and Cancel ends a running install. `Lsp::settings`, `Lsp::dont_ask`, `Choice::DontAsk`, `lsp::cancel_install`, and `fake::configured` are new; `lsp::Starter`, `Client::spawn`, and `Client::connect` take the settings.
- The code view's status bar names the language server and whether it is starting, busy (from `$/progress`), ready, or failed, and Restart Language Server ends it and starts another. `detente_core::lsp::State`, `Servers::state` and `remove`, `Client::busy`, `CodeView::server_state` and `restart_server`, and `RestartLanguageServer` are new.
- The code view's path bar names the declarations around the cursor, outermost first; clicking one goes to it. `CodeView::declarations_around` is new.
- Lines of a work tree file changed since `HEAD` are marked beside the line numbers; clicking a mark shows the lines removed, with Show Diff, and `f7` and `shift-f7` step through them in the code view. `detente_core::diff::marks` gives a `Diff`'s `LineMark`s, `CodeView::line_marks`, `step_change`, and `peek_change` are new, `ShowFileChanges` and `Workspace::show_file_diff` show one file's diff, and `Repo::head_log_path` is new.
- Go to definition on a library's symbol opens the library's file read-only, where the
  language server names it. `CodeView::outside` is that file, and
  `lsp::Client::definitions_and_outside` returns the places outside the work tree with absolute
  paths.
- Find in a diff can search all its files, stepping from file to file (`DiffView::set_find_all`, `DiffView::find_place`).
- Files of a work tree diff can be marked viewed, as a pull request's are; a file changed since shows as not viewed.
- The `draft_pull_request` tool fills the New Pull Request form for the user to edit and open (`Command::DraftPull`, `Outcome::Drafted`).
- The `get_pull_request` tool reads a pull request (description, state, reviewers, labels, checks, files, review threads, and conversation) without opening it.
- A proposed patch of several files has a checkbox for each, and Accept applies the ticked ones. Reject asks for a note first. The outcome carries them as `files` and `note`. `Workspace::choose_patch_file` and `Workspace::reject_proposal` are new.
- Findings sent to the agent to fix are marked sent and unticked (`FindingState.sent`). Findings can be removed, one or all dismissed, and agents have `remove_findings` (`Command::RemoveFindings`). `Workspace::remove_findings` is new.
- A tour's step number opens the list of its steps with what was made of each, and every step has End tour.
- Messages the agent has not read are listed in the side panel, with Edit and Remove, and `<` and `>` step between several open questions or pending patches. `Workspace::remove_message`, `Workspace::edit_message`, `Workspace::step_question`, `Workspace::shown_proposal`, `Workspace::step_proposal`, and `diff::DiffView::forget_agent_note` are new.
- `detente wait message [--window W]` ends once messages the user sent wait, leaving them for `get_messages`, and the MCP server's instructions and the skill tell agents to run it in the background. The app command `count_messages` (`Command::CountMessages`, `Outcome::MessageCount`) counts them.
- Actions, in the command palette and menus, for finishing a review (`secondary-shift-enter`), replying to and resolving the thread at the cursor (`r` and `shift-r`, while no box has the focus), suggesting a change, showing the conversation or threads, checking out, merging or closing, and dismissing a question: `FinishReview`, `ReplyToThread`, `ResolveThread`, `SuggestChange`, `ShowConversation`, `ShowThreads`, `CheckOutPull`, `MergePull`, and `DismissQuestion`. Keys bound in `DiffRows` apply in a diff only while no box in it has the focus. `DiffView::reply_at_cursor` and `DiffView::resolve_at_cursor` are new.
- `detente diff` takes `A..B` and `A...B`; `detente conflicts` without files lists the repository's unmerged text files; `detente resolve --keep ours|theirs` keeps a side of files that are not text merges; `detente auth status` says who GitHub knows the token as, and exits 1 when GitHub refuses it (`--offline` does not ask). `github::viewer_login` asks, returning `github::Unconfirmed` when it has no login.
- A code view draws image files (png, jpg, gif, webp, bmp, tiff, ico) with their size in pixels and bytes, and Show Image draws an SVG file. `open` takes them too. `Repo::read_bytes` reads a file as it is.
- Hovering a line in the blame column names its commit's hash and subject, and Go > Blame Before Line's Commit (`BlameBefore`) opens the file as it was before the commit of the cursor's line. `history::Blamed` gives that commit and path in `previous`.
- A diff shows a binary image's old and new versions side by side. `Repo::read_checked_out_bytes` reads a file as a checkout would write it.
- The reply box and the box editing a thread's comment have Suggest, which puts the thread's lines in a `suggestion` block at the cursor. `DiffView::suggest_in_reply` and `DiffView::suggest_in_edit` do it.
- The patch accepted last can be taken back with Undo in the side panel, which tells the agent. `Repo::revert_patch`, `Workspace::undo_patch`, `Workspace::taken`, and `proposals::Taken` are new.
- `#N` and `@name` in descriptions, comments, and issue bodies are links, which open in the browser. `github::link_references` adds them.
- The lines under a pull request's header saying what failed or was done can be dismissed.
- Reopen Closed Tab (`ReopenTab`, `secondary-shift-t`) shows the tab closed last again, where it was. `Workspace::reopen`, `Workspace::reopen_closed`, `Workspace::closed`, and the `reopen` module are new.
- The tab strip scrolls to the shown tab, and a pull request's tab menu has Copy Link, Copy Number, and Copy Branch.
- A tab dropped on the right or bottom quarter of a pane's view splits the pane there. `Workspace::split_off` does it.
- The conflict view undoes its last choice (`UndoChoice`, `secondary-z`), the magic wand's run as one, and steps through settled conflicts too (`NextAnyConflict`, `PreviousAnyConflict`, `shift-n` and `shift-p`). `Session::next_any` and `previous_any`, and `ConflictView::undo`, `next_any`, and `previous_any` are new.

### Fixed

- `detente agent get_pull_request` does not start the app.
- The conflict view marks what each side changed in the text now shown after a file is read again or leaves the list; it kept the marks of the text before.
- An ssh remote naming GitHub by a `Host` alias of ssh's configuration (`git@github-work:OWNER/NAME`) is found, in place of "no github.com remote".
- Language servers are told of files changed on disk (`workspace/didChangeWatchedFiles`), so definitions, references, and diagnostics follow a checkout or an agent's edits. `Client::files_changed` sends them as `FileChange`s, `DiskState` and `changes_since` find them, and `Repo::head_id`, `Repo::changed_files`, `Repo::files_between`, and `Servers::roots` are what they read.
- A second suggestion can be committed without opening the pull request again.
- Suggesting lines that hold a code fence no longer breaks the block: its fence is longer than theirs. `github::suggestion_block` writes one, and `github::body_parts` splits a comment at them.
- A pull request from a fork names its head branch `owner/branch`, so it is told from the base's.
- The review box submits as Comment on `secondary-enter`, and does not offer what GitHub refuses: an empty comment, or approving or requesting changes on your own pull request (`PullRequest::viewer_is_author`).
- Find Everywhere and Go to Symbol work with the file tree, the conflict view, or an empty pane in front, opening a file of the shown repository to search from.
- Closing the last tab leaves the keys with the window, so shortcuts keep working.
- The blame column names the commit of the first line in view, instead of staying blank when its run of lines starts above.
- A file that is not a text conflict counts as one left in the conflict view's tab, list, and status, and in `get_conflicts`, which said all were resolved. `Session::left` gives the count.
- The file tree's branch is no longer cut short by the heading's hidden buttons.
- The file tree lists files made or removed since it was listed, as an agent does, without Refresh.
- A file deleted while open is marked deleted, in its header and tab, instead of looking unchanged, and saving it creates its directory again. `CodeView::gone` says whether it is.
- A review summary is no longer cleared when its box is opened again, nor a reply when another thread is replied to, its thread is collapsed, or the review is discarded. Both count as unsent text when a tab or window closes. An agent's `submit_review` with a body leaves the summary box as it is.
- Discarding the pending review and closing a pull request ask to confirm first.
- Closing a window asks about a message not sent or not read by the agent, an edited proposal, and a typed answer. Cancel in a proposal's edit box asks before it drops an edit.
- Lines typed or pasted into a file with CRLF line endings are saved with CRLF, not a lone LF.
- Changes can be reviewed in a repository with no commits yet, and a root commit's diff no longer fails in a SHA-256 repository. The base with no files is shown as `nothing`. `Repo::empty_tree` and `history::is_empty_tree` replace `history::EMPTY_TREE`.
- A file that is binary, not UTF-8, or cannot be read no longer opens as an empty editable tab that fails to save. Its tab names it and says why, with its size and buttons for GitHub and the file tree. Opening one from the file tree that fails says why in the window.

## [0.11.0] - 2026-12-19

### Added

- In a diff, a `+` beside the line numbers of the row under the mouse, and of a selection's last row, opens the new comment box on the selection, or on that row. Clicking or dragging over line numbers selects whole rows, and the numbers of every row a selection touches are filled.
- The pull request header says when something stands in the way of merging: conflicts, behind, or blocked; Actions says why, and offers only the ways of merging the repository allows, the one the user merged by last first. `get_checks` returns `merge_state`. `PullRequest` carries `merge_state` and `merge_methods`.
- `f6` and `shift-f6` (`] t` and `[ t` in vim mode, Go > Next Comment), or the arrows by the pull request header's thread count, go to the next and previous unresolved comment, across files.
- The pull request header says who approved and who requested changes, beside the state, and the pull request lists (`detente review` and `list_pull_requests` too) say how many did. `PullSummary` and `Item` carry `reviews`. An approval stands when its reviewer only comments after it.
- The pull request lists say whether each one's checks pass, fail, or are running, in the app, `detente review`, and `list_pull_requests`. `PullSummary` and `Item` carry `checks_state`.
- Review > New Pull Request..., or the plus over the pull request list, opens a pull request from the branch checked out: choose its base, see its commits, write its title and description (suggested from the commits, or the repository's template), and the branch is pushed when it has to be. `Repo::head_branch`, `Repo::commits_over`, `Repo::push_head`, `Client::pull_target`, and `Client::create_pull` do it.
- A pull request that conflicts with its base has Resolve conflicts in its Actions: it checks the branch out, merges the base into it, and shows the conflicts. Push, there too, sends the commits the branch here has to the pull request, also to a fork's branch. `Repo::merge_pull_base`, `Repo::unpushed`, and `Repo::push_pull` do it.
- A diff's heading has arrows to the previous and next change, and says which one the cursor is in.
- Review threads are marked on the ruler beside a diff, yellow while unresolved; clicking a mark goes to its thread. Each file in the list shows how many unresolved threads it has, or how many resolved when none are.
- Right-clicking a diff's row offers Comment, Copy, Go to Definition and Find References (on an identifier), Open in Code View, and Open in GitHub, for the selection when the row is in it. `OpenLineInCode` opens the cursor's line in a code view.
- Issue comments show their reactions, and can be reacted to, edited, and deleted, as on pull requests. A comment edited and not saved is asked about before its window closes, on pull requests too.
- A Viewed button in a pull request diff's heading marks the file viewed and goes to the next one not viewed, as `alt-shift-v` (Review > Mark File Viewed and Go to Next) does. On a viewed file it takes the mark back.
- View > Theme..., Syntax Colors..., Code Font..., Code Font Size..., Window Font..., and Window Font Size... choose the theme, the syntax colors of the theme shown, and the fonts from a list and write them to the settings file. `detente_core::settings::write_choice` writes one and keeps the rest of the file as it is.
- The last 100 pull requests read are kept on disk (`pulls/` beside `recent.json`, readable only by the user), so one opened again shows at once as it was read last, also after a restart, until it is read again. `detente_core::saved` reads and writes them.
- The first 10 pull requests asking for the user's review are read, and their commits fetched, when the list is read, so they open at once. Setting `[github] read_ahead = false` turns it off.

### Changed

- A pull request picked in the list shows at once with what the list has of it, then its description and conversation when GitHub answers, then its diff once its commits are fetched. Others can be picked meanwhile, each read in its own tab, and a tab that finishes does not come forward. A failure shows in the tab, with Try again. `github::read_pull` returns an `Unfetched`, whose `fetch` gives the `Loaded`, in place of `load_reporting` and `Loading`.
- `open_pr` reads the changed files and the first diff off the UI thread.
- The button that adds a reaction to a comment shows a smiley in place of a `+`.
- Rows of the pull request and issue list say how long ago each was updated. With no pull request to list, the Yours tab says so once, with a button to All pull requests.
- The open list of the user's pull requests is read again every 3 minutes while detente is in front.
- Errors shown in the app leave out the file's path: GitHub refusing a viewed mark, settings that cannot be read, a diff that cannot be shown, and a file that cannot be saved or changed on disk. `Settings::load` no longer puts the path in its error.
- The whitespace button over a diff shows a pilcrow.
- An open conversation fills the side panel, with no blank strip on its left.
- A pull request's checks leave out those a later run of the same workflow has again, such as the cancelled ones of an earlier push.
- A shown pull request is read again when its checks' combined state changes, not only when it was updated. `Client::pull_status` takes the place of `Client::pull_updated_at`, and also gives the checks' state and whether the pull request can be merged.
- Started outside a repository (e.g. from its icon), detente opens a window on a welcome page, in place of a blank one with git's error. The page has Open Folder and Open File buttons, the recent repositories, Settings, and Documentation, and stays under the notice when something cannot be opened. The `start` command's `path` is optional, `detente_gui::run` takes an optional path, and `Start::Welcome` takes the place of `Start::Message` and `Home`.

### Fixed

- A click in the command palette, or in the pickers of fonts and colors, no longer also moves the cursor of the view under it.

## [0.10.0] - 2026-12-18

### Added

- New windows open with the size and place of the window last moved or resized (each further one down and right of it), and with the side panel and file tree widths last dragged to, kept in `layout.json` beside `recent.json`.
- The pull request header's Actions: merge (squash, merge commit, or rebase, confirmed, expecting the head shown), ready for review, close, reopen, and check out the head branch in the work tree (`Repo::check_out`). Checks in the conversation open their runs, and reviewers who reviewed can be asked again. `Client::merge`, `Client::set_open`, `Client::ready_for_review`, and `Client::request_review` send them; `Reviewer` carries `user_id`.
- Pull request comments show their reactions; clicking one adds or takes away the user's, and `+` picks another. Comments GitHub lets the user change have Edit and Delete. `Client::edit_comment`, `Client::delete_comment`, and `Client::react` send them; `ReviewComment` and `Event::Comment` carry `can_edit`, `can_delete`, and `reactions`.
- View > Blame shows the date and author of each line's commit beside the text; clicking one shows what that commit changed in the file. View > File History... lists the commits that changed the file, following renames. `Repo::blame` and `Repo::file_log` read them.
- Rename and code actions from the language server: `f2` (Edit > Rename Symbol...) renames the identifier at the cursor, and `secondary-.` (Edit > Code Actions...) lists the edits offered at the cursor, preferred fixes first. Both are in the editor's right-click menu.
- Go to symbol: `secondary-t` (Go > Go to Symbol...) lists the repository's declarations whose name has what is typed, from the language servers' workspace symbols in the work tree, else by name (`Repo::symbols`).
- Agent tools `definition`, `references`, `hover`, and `diagnostics` ask the language server the app runs for a file (starting it when needed), with the text the user sees, unsaved edits included. Commands `symbol` and `diagnostics` carry them.
- Agent tools `list_issues`, `get_issue`, and `get_checks` read the repository's issues and a pull request's checks from GitHub without starting the app.
- View > Zoom In, Zoom Out, and Actual Size (`secondary-=`, `secondary--`, `secondary-0`) change both font sizes in every window until the app quits.
- The conflict view shows the merge base as a column left of ours on request: `alt-shift-b`, the toolbar's Base, or Conflicts > Show Base.
- An open conflict has Ours, Theirs, and Both buttons over its result cell, so a side is taken from its own row.
- The conflict view fills what each side changed from the base, ours in green and theirs in blue: the words that differ in a replaced line, and added lines whole. `Diff::changed_from` finds them.
- Load more under pull request and issue search results reads the next 50, as does `down` from the last row.
- Keys in the pull request and issue list: `secondary-alt-p` and `secondary-alt-o` focus it, `up` and `down` (`j` and `k` in vim mode) move through the rows, `enter` opens one, and `escape` goes back to the view.
- Ignore whitespace in a diff: `alt-w`, the whitespace button over the diff, or View > Ignore Whitespace leaves out lines that differ only in whitespace.
- Diff folds name the declaration their rows end in, and a fold of more than 20 rows has arrows that show 20 rows at a time next to the change above or below it.
- Find in a diff: `secondary-f` finds text in the shown file, filling each match; `enter` and `f3` step forward, `shift-enter` and `shift-f3` back, and `/`, `n`, and `N` in vim mode.
- Syntax highlighting for C#, CMake, diffs, Elixir, GraphQL, Kotlin, Lua, Make, PHP, Protocol Buffers, Scala, SQL, Swift, and Zig; for files known by name (`Makefile`, `CMakeLists.txt`, `Gemfile`) and by more extensions (`.hh`, `.hxx`, `.zsh`, `.jsonc`, `.htm`, `.pyi`); and for scripts by their `#!` line.
- Setting `[diff] side_by_side`: diff views open side by side. Switching a view to or from side by side also sets how the diff views opened after it start.
- Review threads under a diff's lines show each comment's date, as the conversation does.
- Agent tools `get_threads`, `reply_to_thread`, and `resolve_thread` (MCP and `detente agent`): read a shown pull request's review threads with their comments, reply to one in the pending review, and resolve or unresolve one.
- Agent tools `get_conflicts` and `resolve_conflict`: read a repository's merge conflicts from its conflict tab, opening one when none is open, and settle one there with a side, both sides, the base, the magic wand, or text.
- Agent tools `mark_resolved` and `step_operation`: mark a file resolved in the conflict tab, and continue, skip, or abort the operation in progress.
- Mark Resolved asks before saving a result with a conflict marker left in it, naming its line; marking again saves it.
- The conflict view labels each settled region's result with what settled it: only one side changed it, both made the same change, the magic wand, or the side taken or edit made.
- The conflict view reads the unmerged files again when the index changes on disk: a file added with git leaves the list, one whose versions changed is read again, and an operation continued or aborted outside the view is shown as such.
- Conflicts that are not a text merge (deleted on one side, binary, a symbolic link, a submodule) have Ours and Theirs buttons in the conflict view's file list, which keep that side's version or deletion and stage it; agents do the same with `resolve_conflict`. The tooltip says which side deleted the file.
- A pull request closed and opened again from the list shows at once as it was left, then updates when it has been read again.
- `detente wait` and the agent tools that wait for the user (`ask`, `await_answer`, `tour`, `await_tour`, `propose_patch`, `await_patch`) send one `await` request the app answers once the user is done, in place of asking every 200ms. `step_operation` answers once its step ends.
- `detente diff [BASE [REV]] [-- PATH]` shows a diff in the app: the work tree's changes from `HEAD` by default, or from the last review snapshot with `reviewed`.
- Review > Show Changes and Review > Changes Since Reviewed (also in the command palette) diff the shown repository's work tree from `HEAD` and from the last review snapshot.
- Review > Compare With... picks a branch or one of the last 50 commits and diffs the work tree from its merge base with `HEAD`. `Repo::branches`, `Repo::log`, and `Repo::merge_base` read them.
- `alt-c` (or Comment) in a diff that is not a pull request's opens a comment box that sends the comment to the agent with its lines, read with `get_messages`; it shows under the lines until the agent reads it.
- The file tree's header names the branch checked out (or the commit, when detached), the commits it is ahead of and behind its upstream, and a merge, rebase, cherry-pick, revert, or `git am` in progress. `Repo::status_and_head` reads the branch with the status.

### Changed

- Merge conflicts open in a tab of the workspace window (`View::Conflicts`, `Workspace::open_conflicts`), beside the file tree, the side panel, and other tabs, one per repository, instead of a window of their own. Opening a repository with conflicts from a window, or an agent's `get_conflicts`, shows its conflicts in that window. Definitions opened from a conflict open in a code view tab, with back and forward going between them. `conflicts::open` opens a workspace window holding the tab.
- Only the shown tab of each pane checks its file or work tree on disk, asks the language server for diagnostics, and asks GitHub whether its pull request changed. A tab brought to the front checks its file or work tree at once.
- A code view no longer copies its whole text on each frame of a selection or a vim visual mode: the status bar's place and selection size, and the visual selection, are read from the editor's rope.
- A file opened from the work tree is not read from disk again by the first check for changes made to it while its size and time stay.
- `Client::items` and `github::search` take a `Page` (a limit and an `after` cursor) in place of a limit, and `Items::next` is where the next page starts.
- Code and diff views share one status bar: the cursor's place at the right as `Ln 12, Col 5` (a diff's adds `removed`, `added`, or the old line number), then the file's language and line ending.
- Highlights in a diff view, a tour step's included, fill their rows over the removed or added color, as in a code view, in place of coloring only the line number.
- A question's options are drawn with radios, or checkboxes for a multiple choice question, in place of `( )` and `[ ]` text.
- The `focus` highlight fills its lines lighter, so it is no longer a heavy grey block in the light theme.
- Quit is only in the detente menu; File no longer has it too.
- Pickers (definitions, references, find everywhere, the outline) open over the top of the editor, up to 60% of its height, so the code no longer moves down when one opens; their rows use the editor's text size.
- A pull request's description is the first card of its conversation, which opens with the pull request when it has one, in place of a block between the header and the diff. The header's description button is gone.
- The side panel shows one section at a time under tabs, in place of stacking them: a new question, patch, tour, or finding comes to the front, and a dot marks a waiting section behind another. It starts hidden to its strip while it holds only the activity.
- A pull request's conversation and threads panels show at the top of the window's side panel, in place of a column beside the diff. An open one keeps the side panel shown until it is closed.
- A diff's changed files are listed in the window's left column, in place of a second list beside the rows; Changes and Files over the column switch between them and the repository's tree. The rows get the width back.
- An action taken in the window that does nothing says why in a bar over the panes: stepping past the last activity entry, a tab that cannot move, a finding, tour step, question option, or patch that cannot be shown or changed, a message that cannot be sent. These were only logged.

### Fixed

- `open`, `open_diff`, and `mark_reviewed` read git off the UI thread, so a large repository no longer stalls the window while they run; `open` reads the file once. Review > Mark Work Tree Reviewed builds its snapshot off the UI thread too.
- A diff of the work tree follows it: when files change, the list and the shown file's diff are read again, keeping the cursor's line and opened folds. It was read only when opened again.
- A pull request shows all its checks, and a review thread all its comments; past 100 they were cut off.
- The conflict view's result editor numbers its lines, and takes Go to Line, `:N`, and `:N,Ms` line numbers, as the file's lines; it numbered them from 1.
- A conflicted file with a filter driver (`filter` in `.gitattributes`, e.g. keyword expansion) is no longer taken for edited by hand when marked resolved, and is written through its smudge filter as git writes it, not as the repository stores it.
- A conflicted file as git wrote it, where a side also changed lines that merged cleanly, is no longer taken for edited by hand by `detente resolve` and Mark Resolved.
- The conflict view's result editor refuses a `:s` range naming lines of the file outside its conflict, and its line numbers follow conflicts above it settled while it is open.
- Closing the conflict view's result editor no longer closes its file in the language server while a code view still shows it.
- Mark Reviewed works without a git identity configured, and with an empty repository inside an untracked directory; both failed.
- With `log.showSignature` set, signed commits are named by their hash and subject; the signature check's line took their place.
- Applying a suggestion to the last lines of a CRLF file without a last line break keeps its CRLF line endings, with no stray CR at the end.
- Text typed in a thread's reply box while the reply is sent stays in the box, still open; the box closed over it. The focus goes back to the diff only from inside the view.
- A new comment posted while another file is shown is no longer kept for Comment on Lines to open and post again.
- A comment posted on an issue, or a change to it, no longer lands on the issue of the same number of another repository listed since; and posted while the issue was left, it is not kept to be posted again.
- Refreshing the pull request list while one opens no longer lets another open at once, and an open that ends no longer clears another repository's list.
- Find References and Peek Definition answers no longer take the focus when it moved elsewhere while they ran: references are listed without it, and the peek is not shown.
- Vim's `u` and `ctrl-r` keep marks set or moved since the change, moving them with it; they put back the marks from before the change.

## [0.9.0] - 2026-12-16

### Added

- `secondary-enter` sends a new comment on lines, a reply, and a comment on the pull request's conversation: into the pending review when there is one, else at once. The boxes show the key.
- File > Open Recent lists the last ten repositories shown. The in-window menu bar (Linux, Windows) opens submenus.
- A file tree row's right-click menu: Open, Open to the Side, Copy Path, Copy Relative Path, and Reveal in File Manager.
- Vim: `ctrl-a` and `ctrl-x` add to and take from numbers, `gJ` joins lines as they are, and `gp` and `gP` put with the cursor after the text.
- Vim: the conflict view's result editor is modal; `:w` applies the result and `:q` closes the editor.
- Vim: `g;` and `g,` go through the places of changes, `gi` inserts where insert mode was left, `g*` and `g#` search inside words, and `&` and `g&` repeat the last `:s`.
- Vim: replace mode (`R`).
- An empty pane lists the last five repositories shown; click one to open it.
- Vim block visual mode: `$` takes each line to its own end, and `A` then appends at each end.
- A tab's right-click menu: Close, Close Others, Close to the Right, Close All, and for a file, Copy Path, Copy Relative Path, and Reveal in File Tree.
- Vim: a block copied or deleted in block visual mode puts down a column (`p`, `P`).
- The conflict view numbers the lines of ours, the result, and theirs.
- Tabs close on a middle click, show their full path on hover, and show their directories when two files share a name.
- The code view's status line shows the cursor's line and column, and how much is selected; clicking it goes to a line.
- The command palette lists the last five commands run first, marked `recent`, and its descriptions no longer show spec references.
- The file tree's header names the listed repository, and the revision when it lists one.
- Vim macros (`q`, `@`, `@@`), `gc` to comment lines out and in, `=` to reindent lines, and block visual mode (`ctrl-v`, with `I` and `A`).
- Vim text objects `ip ap it at`, ex commands (`:w`, `:q`, `:q!`, `:wq`, `:s`, `:%s`, `:'<,'>s`, `:noh`, line numbers), and `ctrl-o` in insert mode.
- Vim keys in the file tree (`j k h l o gg G`) and the conflict view (`] x [ x co ct cb cB ca u i`); `ctrl-n` and `ctrl-p` in every picker.
- Vim motions `W B E ge gE`, `f F t T` with `; ,`, `H M L`, `zt zz zb`, and `gv`; operators take searches, marks, and `H M L` as motions (`d/foo`, `y'a`).
- The `leader` setting, which `<leader>` stands for in `[keys]`; the settings docs show sequence and leader bindings, e.g. `"j k" = "vim::Normal"` in insert mode.
- A bar over the window says what in the settings file could not be applied, with a button to open it.
- A key reference in the docs, written from the default keymap and checked by a test; `detente config keys`; Help > Key Bindings.
- Typing the start of a key sequence (`g`, `ctrl-w`, `secondary-k`) lists what can follow it.
- Tab keys: `ctrl-tab` and `ctrl-shift-tab` (also `cmd-}` `cmd-{` on macOS, `ctrl-pagedown` `ctrl-pageup` elsewhere) for the next and previous tab, `secondary-1` to `secondary-8` and `secondary-9` (last), and `gt` `gT` in vim mode; Window > Next Tab and Previous Tab.
- `secondary-p` opens find everywhere, for quick open.
- An empty pane lists Open Folder..., Open File..., Settings, and Documentation with their current keys.
- A diff of one commit is titled by its short hash and subject, with the commit message on hover.
- Command palette (`secondary-shift-p`, View > Command Palette...): the focused view's actions with their keys, filtered as you type.
- Vim mode: `ctrl-f` and `ctrl-b` page, `ctrl-w` window commands (`h j k l w W v s c q`), and in insert mode `ctrl-[` (escape), `ctrl-w`, `ctrl-u`, and `ctrl-h`.
- Vim mode: `u` and `ctrl-r` undo and redo, `.` repeats the last change, and `x X s S r o O A I J` edit.

### Changed

- Closing a tab with unsaved edits or text not sent (its close button, a middle click, `secondary-w`, or the tab menu) asks whether to discard them; it used to do nothing.
- The command palette lists a tour's, a finding's, and a question's commands only while there is one.
- A diff's folded unchanged lines show an expand icon and a tooltip.
- The agent message box, a question's answer, and an issue comment show `ctrl-enter` (`cmd-enter` on macOS) beside their buttons, the key that sends.
- The references list fills the name in each line and in the preview, as find everywhere does.
- Find everywhere fills the matched text in each line and counts results as `2 files named, 100+ lines in 8 files`; the outline's box says `Filter declarations`.

### Fixed

- Work tree diffs compare files as git does: a symbolic link by its target, not the file it points to (a dangling one no longer shows as removed), and a file under a clean filter such as Git LFS by its content on both sides, not a pointer against the content.
- Links in pull request and issue text, comments, and agent notes open only on the web or as mail: `file:` and other links do nothing, and relative links go to the page their text is from instead of being opened as given.
- Two commands that start the app at the same time no longer fail with "`detente serve` exit status: 0" when the other's app took the socket first.
- A file given by an absolute path through a symlink to its repository (e.g. `/tmp` on macOS) opens at a revision when its directories are not in the work tree, instead of being refused as not in the repository.
- In a sparse checkout, the file tree and the file search list only the files in the work tree, not those outside its directories.
- `detente mcp` answers a JSON-RPC batch with the replies to its requests, and an empty batch or a message that is not an object with an invalid request error, instead of not answering.
- A spent GraphQL rate limit, which GitHub reports in a successful answer, says when to try again, as a spent REST limit does.
- Dates of comments, reviews, timeline events, and issues are the local day, not the UTC one.
- Checks that failed to start show as failed, and ones waiting for someone to act (e.g. to approve a run) show as needing attention, instead of both looking neutral.
- A pull request with a team review request opens with a token that may not read teams (no `read:org`): the team is left out of its reviewers instead of the pull request failing to open.
- A comment posted on an issue while the issue is read again no longer vanishes until the next read or shows twice, and its row in the search results counts the comments shown.
- With the agent's moves held, an agent layout of new panes or a close of the focused pane's last view no longer leaves the window focused on a pane that is gone, where opening a view, the tree, and pane keys failed or did nothing.
- A click on a pane's tab strip beside its tabs gives that pane's shown view the keys, instead of leaving them with the window while keys like close tab act on the clicked pane.
- Commit suggestion is no longer offered on merged or closed pull requests, whose branch's commits would not reach the base.
- A request the running app cannot read, e.g. a command an older app does not know, now fails with the app's `not a request: ...` error instead of "could not reach the detente app", and a request line that is not UTF-8 is answered instead of closing the connection.
- A diff of a repository's first commit, with no `base`, compares it with nothing instead of failing with `no revision <rev>^`.
- The file tree no longer shows one repository's change marks in another's tree when it moves to the other while the first one's marks are read.
- A diff's `path` scope is a path, not a git pathspec: a directory named like `:gen` or with glob characters such as `app/[id]` scopes the diff to itself.
- Each linked work tree of a repository has its own review snapshot (`refs/worktree/detente/reviewed`): `mark_reviewed` in one no longer replaces another's, and base `reviewed` no longer diffs against another work tree's files. A snapshot recorded before this is not used.
- Text typed in the conversation's comment box or a new comment box while a comment is sent is no longer lost when GitHub answers: the box is emptied (or closed) only while it holds what was posted.
- A tour of findings no longer reopens findings triaged in the findings list while it runs: a step gives its finding a verdict and comment only when they were changed in the tour.
- Opening an already open pull request again from the list, or by an agent while a write runs, no longer shows a read from before a comment, review, or viewed mark sent meanwhile: the tab reads the pull request again instead.
- Notes and comments with a space before a non-ASCII character (an arrow, an emoji, accented or CJK text) no longer crash the app when shown in the activity list or a conversation excerpt.
- Two views of one work tree file no longer show each other's diagnostics, at places of the other's text, and one leaving the file no longer closes it in the language server while the other still shows it.
- Vim marks move with the lines added or deleted above them, and go with their line when it is deleted; a lowercase mark is of its file, as in vim, and an uppercase one of any. `d'a` after an edit no longer deletes one line too many.
- A cursor move made right after a code view goes to another place (`'A` to a mark in another file, a macro's next key) is no longer undone a frame later.
- In a file with CRLF line breaks, vim's `x`, `dl`, `dw`, and `D` no longer delete a line's `\r` or leave the cursor on it; `}`, `{`, and `w` stop at empty lines; `o`, `O`, linewise puts, and `:s` keep the line breaks CRLF; `/foo$` finds a line ending in `foo`; and a cursor put past a line's end no longer lands between its `\r` and `\n`.
- A repository with more than 100 labels lists all of them to add to an issue, and an issue or pull request shows all its labels, assignees, requested reviewers, reviews, and up to 100 checks; past 20 (50 for checks) they were cut off.
- A suggestion in a thread from a removed line to an added one no longer offers Commit suggestion, which replaced only the last line.
- A pull request or issue search, or an issue read, for one repository's list no longer lands in another repository's list opened meanwhile.
- While a diff view reads a file's diff again after its list changed, what is done to the shown file (a comment, a viewed mark) goes to that file, not to the one now at its old place in the list.
- Review findings no longer adds findings on another pull request's lines, or another revision's, to the shown pull request's review.
- A definition or reference search from a diff that a later search replaced, or that answers once the user went to another view, no longer opens a code view and takes the focus; the diff's status bar says what it found.
- An agent's `layout` no longer takes the keyboard focus while the user is busy and the window does not follow the agent; its keys could go into a file.
- A review submitted by an agent no longer takes the focus into the diff once GitHub has it, when the user is typing elsewhere.
- A `git am` stopped for conflicts is no longer taken for a rebase: Continue, Skip, and Abort run `git am`.
- An Abort or Skip git refuses says why; it read as the operation stopping again.
- Vim `cc`, `S`, and a linewise `c` keep the first line's indentation, as the key reference said, and leave a CRLF line's `\r` in place.
- Vim `:s` takes `\r` in a replacement as a line break, as vim does; it put a literal `r`.
- Vim `:N` and Go to Line past the end go to the last line, not the empty one after the file's final line break.
- A language server's diagnostics are underlined wherever they are; one published after a later line's could go unshown with its hover.
- A code view's diagnostics stay after an edit the server publishes nothing new for (an edit undone at once, or one that leaves them as they were); the editor dropped them.
- A pull request read again while a comment, review, viewed mark, or resolve was sent no longer undoes it in the view (a pending review that vanished made every later comment fail until a refresh): a change GitHub reports waits for the write, and a read that ran during one is read again.
- A pull request that failed to read again after it changed on GitHub is tried again at the next check; it stayed on the old head.
- Marking a file resolved no longer calls it edited by hand when git wrote its conflicts with longer markers (`conflict-marker-size`) or grouped their lines differently than `git merge-file` does.
- A language server that stops is started again while its file shows in a code view or a work tree diff.
- A file a code view leaves, or a diff opened in a language server, is closed there, so the server reads it from disk again instead of keeping a stale copy.
- The picker's previews show the text going there shows (the editor's, or a file's unsaved edits), not the disk's.
- `detente mcp`'s watch of a subscribed selection no longer starts the app again after it was quit.
- A command that starts the app fails with `detente serve`'s errors when it exits while starting, instead of a generic error after 10 seconds; the app writes its errors to `serve.log` beside the socket.
- A pull request thread from a removed line to an added one starts on its removed line, and its heading names both lines; it took the added version's line of that number.
- Side by side, up and down move the cursor down and up its column instead of through the rows in unified order.
- A file opened from the file tree is of the repository and revision the tree lists, not of a view shown since whose list has not arrived.
- Vim: a count on `.` takes the place of the repeated change's count (`3dw` then `2.` deletes two words, not six).
- Vim: `.` after an operator to a search (`d/x<enter>`) repeats the search too.
- Vim: `di{` and `ci{` on a block whose braces are on their own lines take the lines between them, keeping the braces' lines; `ci{` leaves an empty line to type on.
- Vim: an exclusive motion that ends at a line's start (`d}`, `db`, searches) ends at the line before's end, and takes whole lines when it starts at or before its line's first character that is not blank (`:help exclusive`).
- Vim: `j` and `k` keep their column past shorter lines, and each line's end after `$`.
- Vim: `p` over a line selection with a characterwise register puts it as a line; over a characterwise selection with a linewise register, between the line's two parts.
- Definitions and peeks of names in files whose path has a space, brackets, `#`, `%`, or non-ASCII letters show; their links were dropped.
- A name the language server finds defined only outside the work tree (a library's) says so instead of going to another definition of that name the search finds in the work tree.
- A peek or references search that ends after the view moved to another file is dropped instead of showing a peek on a line of the new file.
- Secondary-clicking a name in a diff on a line with tabs asks for the name there; the column sent was the one with tabs shown as spaces.
- A pull request changed on GitHub between opening it and the first check is read again; the first check's answer used to become the baseline.
- Reading a pull request again (Refresh, or a change on GitHub) keeps the diff where it was scrolled to.
- A file whose only change is its line endings, or the line break at its end, says so in place of an empty diff.
- A conflicted file with a NUL byte is left to git as a binary file, as git treats it, instead of opening as a text merge.
- A resolved file whose versions mix CRLF and LF line breaks keeps each line's break; it was written all CRLF when most of its lines were.
- Vim `u` after showing another file in the same view, or after a reload from disk, no longer puts back the old file's text.
- `alt-h` and Open in GitHub on an unchanged line of a diff use the new version; they used to refuse, or link the base, as if only removed lines were selected.
- A diff's `file N of M` counts the files the list shows, as the arrows step through them.
- Open to the Side opens a new pane when the focused pane has one tab; it did nothing.
- A right-click or middle click in another pane gives that pane's view the keys too, so the keys and the window's commands act on the same pane.
- Find Everywhere and Problems are offered only with a code view or a diff shown; in an empty window they did nothing.
- `detente review --window ID` and `--new-window` without a pull request are refused; they were ignored.
- `detente wait` exits 2 when no app is running instead of starting one, which could not hold what it waited on.
- The MCP `highlight`, `annotate`, and `tour` tools take `"style": null` as no style; they rejected it.
- The most recently opened folder stays first in the recent folders file when two are opened at once.
- Window ids continue from the app's last run, so an agent session that held window 1 before a restart no longer takes over another window given that id.
- Commands for the focused window go to the window focused last when none is focused now, as documented, not to the newest one.
- An agent session without a window of its own no longer reads and clears another session's messages through the focused window.
- Vim on files with CRLF line breaks: `J` and `gJ` no longer keep a `\r` inside the joined line, and `$`, `A`, `d$`, and a block put past the lines' ends stop before the `\r`.
- Repositories opened for their conflicts are listed among the recent folders, and the list in the menu keeps the 10 its file does.
- A middle click closes a tab only when pressed and released on it.
- A `socket` setting in a private directory whose parent the user cannot write (e.g. `/run/user/UID`), or a sandbox that allows no writes there, no longer fails: the socket directory check wrote a probe file beside it.
- An MCP session whose window the user closed says so once and starts over: `open` makes a new window, and `get_selection` and `get_messages` read the window focused last.
- The MCP `initialize` answers with a protocol version it speaks when asked for one it does not.
- Text typed into an empty conflict (one side deleted the lines) ends its line; it ran into the next line of the result.
- Marking a file resolved stages that path only: a name like `[id].tsx` no longer stages files it matches as a pattern, and `:x` no longer stages `x`.
- Skip asks again before it drops the commit and its resolutions, as Abort does.
- Continue names a conflict git has to resolve (a modify/delete conflict, or a binary file) instead of failing with "the merge stopped again".
- Vim: an operator whose motion fails (`dfz` with no `z`, `d%` with no bracket, `dj` on the last line) does nothing; it deleted the character or line under the cursor.
- Vim: `dw` on the text's last word and `d}` in its last paragraph take the last character.
- Vim: `dd` on a last line with no line break keeps it as a line, so `p` puts it back without a blank line, and a CRLF file keeps no stray `\r`.
- Vim: a count on `$` (`2$`, `2D`) goes to the end of a later line.
- With `follow_agent = false`, an agent closing a view, or cancelling a question or a proposal, no longer moves the focus while the user is busy; closing the view the user is in still hands the focus on.
- Opening a pull request again keeps its reply box on the thread it was on; it could move to another thread when the threads changed order.
- A tour step or finding in pull request #N goes to #N of its own repository when two shown repositories have one.
- Opening a repository with the pull request list open lists its pull requests instead of closing the list, and a list read for the repository shown before no longer fills it.
- A file reloaded from disk in the background no longer takes the keyboard focus from the box or panel the user is in, and clicking through the picker's choices keeps the focus in the picker.
- Moving the pointer off a ctrl-hover while its definition lookup runs no longer leaves the view "searching", where escape went to cancelling it.
- Enter in the search everywhere before the search of what was typed ends opens that search's first result, not one of the search before.
- Vim motions and marks on a line with a character outside the BMP (an emoji) no longer skip a character after it.
- Vim `ctrl-a` and `ctrl-x` in block visual mode change the numbers in the block's columns, and in visual mode only numbers that start in the selection; a hexadecimal number wider than 16 digits keeps its upper digits.
- Vim backspace in replace mode takes back a line break typed with enter, and after the cursor moves only moves back.
- Quitting asks about each window with unsaved edits in turn; it quit after the first was discarded.
- A closed window's views are dropped when it closes, not at the next command.
- File > Open File, Open Folder, and the recent folders work from a conflict window: they open in a new window.
- Diff lines with a tab get their syntax colors, changed-word fills, and highlight fills; they had none.
- A diff listed again (refresh, or a change on disk) keeps the cursor's line, the unfolded rows, and the scroll, instead of going to the first change.
- Unchanged diff rows an agent highlights without a note are no longer folded away.
- Extending a pull request's commit range toward an earlier commit marks every commit in it on the timeline, not only the one clicked first.
- Vim `p` over a block visual selection replaces the block, not the text from one corner to the other; a block put past the last line keeps its columns, and `gp` of a block leaves the cursor after it.
- Fetching a pull request's commits over ssh fails rather than asking for a passphrase or host key on the terminal (which may be an agent's), unless `core.sshCommand` or `GIT_SSH_COMMAND` names a command.
- A suggestion written on GitHub's site is committed with the file's line endings, not CRLF.
- A repository created inside the work tree and not added no longer breaks the work tree's diff, Mark Work Tree Reviewed, or the file tree.
- A rename in the work tree of a file added with `git add -N` no longer adds a wrong path to the file tree's marks.
- git ignores `GIT_DIR` and the like inherited from the environment, so an app started from a git hook reads the repositories it opens.
- Tabs of files with the same name keep showing their directories when one has unsaved edits.
- The conflict result editor keeps its edits: editing again or continuing the operation while it is open says to finish it first, and escape or `:q` ask once when its text changed (`:q!` drops it). Applying unchanged text no longer drops a trailing blank line, and escape in vim mode reaches the editor's find box.
- A diff keeps its scroll position when a thread is resolved, expanded, or replied to, or a comment box opens or closes; it used to jump to the top.
- A new comment's text is kept when the diff shows another file or the box opens on other lines; Cancel drops it, and closing the tab asks about it.
- Hiding the file tree while it has the keys gives them to the focused pane; the window's keys used to stop working until a click.
- Keys work in an empty window (the command palette, Open File, and the rest).
- The conflict view's Continue button is the primary action only once no conflict is open, and the docs describe Continue, Skip, and Abort.
- The findings panel's "Tour the open findings" looks like a button.
- The empty window's hint no longer runs under the file tree.
- The disconnected bar quotes the agent session's name.
- Key binding errors are no longer forgotten when the settings file is read again unchanged.
- Vim mode on Linux: `ctrl-w` no longer closes the tab, `ctrl-[` in insert mode returns to normal mode instead of going back, and `ctrl-b` no longer hides the file tree.

## [0.8.0] - 2026-12-15

### Added

- Skill shortcuts: `/detente inbox` (or `answers`) picks up what you did in the window, and `fix`, `review`, `show`, and `end` run common steps.
- A language server that is not installed is offered to install: a bar says how, and Install runs the command (e.g. `rustup component add rust-analyzer`) and starts the server.
- View > Wrap Lines (`alt-z`) wraps the shown file's lines or stops wrapping them.
- The setting `relative_line_numbers` numbers code view lines from the cursor's, as vim's `relativenumber`.
- Open in GitHub (`cmd-ctrl-b` on macOS, `ctrl-shift-b` elsewhere, the code view's right-click menu, Go > Open in GitHub): opens a permalink to the selected lines at the shown commit.
- Findings have checkboxes to choose the ones to act on, with All and None, and "Ask the agent to fix N" sends the agent the chosen ones with your notes.
- The file tree's header shows the open file (View > Reveal in File Tree), and the path above a view reveals a directory or the file in the tree when clicked, or copies the path from a right-click.
- Edit > Replace in File.
- Go to line: `ctrl-g` (Go > Go to Line...), or `:` in vim mode, asks for `LINE` or `LINE:COLUMN` and goes there.
- Vim mode: `ctrl-e` and `ctrl-y` scroll the view a line without moving the cursor.
- The setting `socket` fixes the app's socket path, e.g. `"~/.detente/detente.sock"`, so an agent's sandbox can allow it, and `detente config socket` prints the path in effect. See "In a sandbox" in the agents docs.

### Changed

- In the findings panel, Accept is the checkbox, Dismiss is "Not an issue", and the comment box is a note for the agent; `list_findings` reports them as before (`accepted`, `dismissed`, `comment`).
- On macOS, find everywhere is `cmd-shift-f`, as in VS Code, also in the editor, where it was the editor's replace; replace in the file moves to `cmd-alt-f`.
- A command the socket refuses (as a sandbox does) fails with an error naming Claude Code's sandbox settings, and no longer starts another app.

### Fixed

- Files over 5,000 lines or 1 MiB open at once, without soft wrap; wrapping measured every line first, so a 100,000-line file took about 7 seconds to open.

## [0.7.1] - 2026-12-15

### Changed

- A pending `ask`, `tour`, `tour_findings`, or `propose_patch` result carries `next`, which tells the agent to run `wait` in the background rather than in the foreground, by polling, or with an `await_` tool, and to cancel when you answer in the chat. The `await_` tools' descriptions, the MCP server's instructions, and the `detente` skill say the same more plainly.

## [0.7.0] - 2026-12-15

### Added

- `detente agent TOOL [ARGS]` calls the agent API's tools from the shell, for agents that cannot add an MCP server: ARGS is a JSON object and the result prints as JSON. Calls with the same session name (`--session`, else `DETENTE_SESSION`, else the repository's name) share a window, which stays the session's between calls until `detente agent end`. `detente agent tools` lists the tools and their arguments.
- The `detente` skill (`skills/detente`) teaches agents `detente agent` and its workflows. `mind meld jaemk/detente` installs it.

### Fixed

- An agent session reading the selection or messages before opening a window of its own no longer takes the window you focused: it was titled with the session's label and marked disconnected when the session ended.

## [0.6.0] - 2026-12-14

### Added

- On Linux and Windows each window draws the app's menus along its top; macOS shows them in its menu bar. The menus are now detente, File, Edit, View, Go, Review, Conflicts, Window, and Help, holding Save, the editor's undo, clipboard, and find, Side by Side, the diff's change and file steps, the pull request actions, and the conflict window's actions as well. An item runs where the focus was when its menu opened, shows its key, and is disabled when nothing there handles it. Help opens the documentation or the issue tracker.
- The `[font]` settings set the window's and the code's font families and sizes (`family`, `size`, `code_family`, `code_size`); by default both are the system's monospace font at 13px, as before.
- `syntax_scheme` in `[colors.light]` and `[colors.dark]` picks a built-in syntax color scheme: catppuccin-latte, catppuccin-mocha, dracula, github-light, gruvbox-dark, gruvbox-light, monokai, nord, one-dark, one-light, solarized-dark, solarized-light, or tokyo-night. `.syntax` colors apply over it.
- detente > Settings... (`secondary-,`) opens the settings file in the system's editor, starting it with every option commented out when there is none, as `detente config edit` does.
- `detente completions SHELL` prints a completion script for bash, zsh, fish, elvish, or powershell, and `detente man [--dir DIR]` prints the man page or writes a page per command. The Homebrew formula and cask install both.
- File > Open File... (`secondary-o`) and Open Folder... (`secondary-k secondary-o`) open a path chosen in the system's dialog in the current window, as `detente PATH` does. What stops it shows in a bar over the panes. An empty window names them.

### Changed

- The conflict window highlights the code in its three columns by the file's language.
- The conflict window's ours and theirs columns name their branch, or the commit (e.g. the one a rebase is replaying).
- The pull request conversation shows check states as icons, states as chips, and avatars for reviewers, thread authors, comments, and reviews; other timeline events get an icon for their kind, and dates move to the right.
- An issue shows its state as a chip, its description and comments under each author's avatar, name, and date, and its labels as pills to remove or add.
- The diff's status bar colors the cursor's line by its change, gives Comment an icon and a tooltip with its key, and puts previous and next file buttons around the file count.
- Review threads in a pull request's diff show each commenter with an avatar and a bold name, a rule between comments, chips for outdated, resolved, and pending, an icon button to show or hide the thread, and icons on Reply and Resolve.
- Problems and Outline moved to the View menu, Toggle File Tree to View > File Tree, and Pull Requests, Issues, and Mark Reviewed to the Review menu.
- The conflict window matches the rest: its toolbar groups icon buttons whose tooltips show their keys, with a Take control marking the current conflict's choice and Mark resolved highlighted once the file has nothing open; the file list shows icons, directories, and counts; the current conflict has a bar on its left; and an unresolved result fills its row.

### Fixed

- The pull request list's chosen tab is filled and bold, the others muted; it had looked the least prominent of the three.
- `detente PATH` while the app is running opens its window in that app and returns, instead of starting a second app that the socket, `detente open`, and agents do not reach and holding the terminal until its window closes.

## [0.5.1] - 2026-12-14

### Changed

- Tabs show an icon of what they hold (the file's kind, a pull request, or a diff), cut long titles short, mark the shown tab with a line along its top (blue in the focused pane), and show their close button only on the shown tab or under the mouse. Code and diff views head with their path as a breadcrumb and their revision as a chip; the diff's Side by side is an icon button, and a code view with unsaved edits shows a dot instead of `(modified)`.
- The diff's file list shows each file with an icon of its kind colored by its change, its directory after its name, and a viewed circle (a check once viewed, shown under the mouse until then) instead of a checkbox; a dot marks files changed since viewed. Its header shows `N / M viewed` over a bar of the lines viewed, with icon toggles for Unviewed and the directory tree, and the filter has a search icon.
- A pull request's header shows its state as a chip with an icon, its branches as chips, and icon buttons with counts for the description, threads, and conversation (selected while open, in place of Hide labels); Review is a filled button.
- The pull request list shows each pull request or issue as its state icon and title over its number and author (and a search result's comment count and labels), each group headed by its count, its tabs as one segmented control, and a search icon in its box; the Activity heading shows its count without parentheses.
- The window uses one monospace font, the code's, at 13px (was a 16px proportional font), and the panels' own actions are icon buttons with tooltips instead of words: the file tree's show, hide, open all, close all, and refresh; the side panel's show and hide; the activity's previous, next, and clear; refresh and close in the pull request list; refresh and GitHub in a pull request's or issue's header; and closing a tab. The file tree lists each directory with a folder icon, open or closed, and each file with an icon of its kind (code, shell script, text, JSON, configuration, lock file, image), with a guide line down each level of nesting, rounded hover and selection fills, and its header's buttons shown while the mouse is over it; directories have no trailing `/`.

### Fixed

- Choosing a pull request in the list shows it is opening (its row selected, and a line saying whether it is being read from GitHub or its commits fetched, and for how long), and a second click on it (a double click) no longer fails; a pull request's commits are fetched in one or two `git fetch` runs instead of one per commit. Before, nothing showed while it opened.
- The file tree, or the strip it folds to, stays on the window's left when the focused pane shows no view or every tab is closed, listing the repository shown last; before, it disappeared with no way to show it.

## [0.5.0] - 2026-12-14

### Added

- Back from a code view opened from the conflicts window, past its first location, returns to the conflict it was opened from; forward there shows the code view again.
- Code views draw each note below its lines, as diff views do, with the lines after it moved down to make room; the strip listing notes below the editor is gone.
- Peek definition: `alt-f12` (Go > Peek Definition) shows the definition at the cursor in a panel below its line; up and down step through several, enter goes there, escape closes it.
- Vim mode: `/` and `?` take regular expressions; new operators `y` (over a motion), `>` and `<`, and `gu`, `gU`, and `g~`, with `~`; text objects `iw`, `aw`, quotes, and brackets after an operator or in a visual mode.
- The activity panel lists your own actions, marked "you": highlights made with `alt-h`, and pull request comments, replies, resolved threads, viewed files, and submitted or discarded reviews once GitHub has them.
- The code view has an outline: `secondary-shift-o` (Go > Outline) lists the shown file's declarations nested by indentation, filtered as you type, starting at the one the cursor is in.
- The file tree is walked with keys: `secondary-shift-e` (Window > Focus File Tree) gives it the keys at the shown file; up, down, left, right, enter, and escape move, open, close, show, and go back. Deleted files are listed with their `D` mark, and show as their diff from `HEAD`.
- Find everywhere matches paths holding each word's characters in order but apart (`lxr` finds `lexer.rs`), after those holding the words as typed, and starts with the selected text, else the last search, else the word at the cursor.
- The file tree marks and colors the work tree's changed files (`M`, `A`, `?`, `R`, `D`, `U`) and colors the directories holding them.
- `detente [PATH]` opens a repository without conflicts as a workspace showing its uncommitted changes (else its README or first file), with its pull requests listed when it has a `github.com` remote; before, it only showed a message.
- The pull request list panel has All pull requests and Issues tabs that search the repository's pull requests or issues on GitHub as you type, with Open, Closed, and All filters and GitHub's search syntax (`label:bug`); a pull request opens in the window.
- An issue chosen in the list panel opens there with its labels, assignees, description, and comments as Markdown, and a box to post a comment (`secondary-enter`). A comment not posted is kept for the issue when another is shown or the list closed, and the window asks before closing with one.
- `secondary-alt-o` (Go > Issues) opens the list panel on Issues, and the list opens on the tab shown last.
- `detente issues [--closed | --all] [QUERY...]` prints the repository's issues.
- An issue in the list panel can be closed, reopened, and labeled there: each label is a button that removes it, and `+ Label` lists the repository's labels to add.
- Work tree diffs underline the language server's diagnostics on the new version's lines and show the cursor row's in the status bar.
- `secondary-shift-m` (Go > Problems) lists the errors and warnings the work tree's language servers reported, from a code or diff view. Saving a file tells its server, so rust-analyzer runs `cargo check`.
- Code views of work tree files show the language server's diagnostics: errors and warnings underlined as you edit, the one under the mouse or at the cursor named above the status bar, and their counts in it.
- In diffs of the work tree, go to definition and references on the work tree's rows ask its language server first.
- `secondary-k secondary-i` (Go > Show Hover), and `K` in vim's normal mode, show the hover at the cursor.
- Language servers: showing a work tree file starts its language's server for the work tree when one is installed (rust-analyzer, gopls, pyright, typescript-language-server, clangd). Go to definition, references, and peek ask it first and search by name when it gives nothing within 5 seconds; hovering an identifier shows its type and docs. The `[lsp]` settings table turns servers off or names other commands. Other revisions are searched by name as before.

### Changed

- Building needs Rust 1.100 (was 1.92), for gpui-kit 0.13.
- `detente-gui`: `code::open`, `code::open_choices`, `conflicts::open`, and `start::open_window` return a `Task` that gives the window once it opens, and `instance::new_window` is async; `instance::run` runs a command, opening the window it needs first.
- A pull request's file list finds each file's viewed state by path in constant time; the progress over the list and the Unviewed filter searched all the files for each one on every frame.
- A file's diff is parsed for highlighting and its changed words found off the UI thread with the diff itself, where showing a large file paused the window.
- The activity panel builds only the entries in view, keeps the latest 1,000, and redraws every 30 seconds so their ages move.
- Large files in a diff (over 5,000 changed lines, or over 1 MiB on a side) are folded like generated files until Show diff, and a folded file's diff is not computed until then; an agent going to one of its lines shows it.
- A diff read again after a refresh or a proposal edit is computed off the UI thread, and an agent going to the shown file of a commit's diff does not diff it again.
- A work tree file shown in the code view is read again only when its size or modification time changed (or changed in the last 2 seconds), instead of every second.
- The code view draws without copying the file's text: the unsaved check, the tab title's `*`, and vim's block cursor read the editor's text in place, where each frame copied the whole file before.
- Vim motions step through the text from the cursor instead of listing every character of the file for each key.
- A pull request's title has its own line in the header, with the summary and buttons under it; a diff limited to some commits shows what is shown and All changes on a line of their own.
- The diff keeps at least 360px when the conversation or threads panel is open: the file list and the panel narrow first. The flat file list cuts a path's directory short before its name.
- The activity panel and the conversation's threads show a note's or comment's first line as plain text, without its Markdown marks.
- A highlight of whole lines in a code view is a band across the editor's width, line numbers included, instead of a fill that ended with each line's text; a highlight of some columns still fills only those characters.
- The side panel's hide button is a `>` in a strip down the panel's left edge, where `<` shows it again, instead of `Hide >` on a line of its own.
- The references picker shows each line number in the code font, right-aligned, with the column added when one line holds more than one reference; previews are in the code font.

### Fixed

- The conflict view's ours, result, and theirs columns line up with their headings, and an unresolved result reads `(unresolved)` in muted italics.
- Long entries in the activity panel end with `...` instead of running past the panel, and the buttons in a thread's reply box or a new comment box wrap when the diff is narrow.
- A long revision range in a diff's file heading is cut short instead of pushing Side by side out of view.
- A long note out of view in a code view is measured at the editor's width before it is scrolled to, so the lines below it no longer move once it comes into view.
- Highlights and notes in a code view follow edits to the text: adding another highlight after an edit moved the rest back to the lines they were made on, and `list_highlights` gave those lines.
- On macOS, an agent's first tool call after the app restarted could fail with an unexpected end of file instead of reconnecting.
- A binary file in a diff shows "Binary file, diff not shown" instead of an empty diff, and a file that is not UTF-8 text shows an error instead of being diffed as all added or all removed.
- A change on GitHub held while a reply or comment box was open, a comment was sent, or the diff was limited to some commits is read once that ends; before, it waited for Refresh.
- A pull request tab with text written and not sent (a reply, new comment, review summary, or conversation comment) is marked `*`, is not closed by `close`, and the window asks before closing or quitting; before, the text was lost.
- A review submitted from an agent's command is listed in the activity list once GitHub has it, not before: a refused one is not listed.
- git runs with `GIT_OPTIONAL_LOCKS=0`, `GIT_TERMINAL_PROMPT=0`, and no standard input: reading the status for the file tree no longer takes `index.lock` from the user's own git commands, a fetch that needs credentials fails instead of waiting on the terminal, and git never reads the MCP server's input.
- A revision starting with `-` (from an agent, a command, or the CLI) is refused before it reaches git, which would have read it as an option, e.g. `--output=FILE` writing a file or `git grep`'s `--open-files-in-pager=CMD` running a command.
- A relative path given to `open`, a finding, a tour step, or a question's option resolves `.` and `..` and is refused when it climbs out of the repository; before, `../x` opened (and could save) a file outside it.
- A settings file that can't be read is reported when a GitHub token is needed, instead of the token being read from the default sources, which may not be the one it names.
- Repository names from GitHub are compared ignoring case: a pull request named `Owner/Name#5` for the work tree's own repository is fetched from its remote, and recently viewed pull requests list whatever case the remote URL uses.
- A jump in the code view to a file that can't be read leaves the back and forward history as it was; before, it added an entry, and a failed go back dropped one.
- An app a command starts runs in its own process group: ctrl-c on `detente open` while the app starts, or a signal to an agent's process group, no longer ends the app and its windows.
- The activity panel reads the window's highlights once per draw, not once per entry, which slowed every frame of a long agent session.
- A vim search repeated with a large count (`9999n`) reads the text once instead of once per repeat.
- A pull request that changed on GitHub is not read again while a new comment box is open, which closed the box and lost its text on reopening; the header says it changed instead. Nor while a comment is being sent, which could show the comment twice.
- The conflicts window asks before closing, or before the app quits, while resolutions are not yet written and staged; before, they were lost without a word.
- Abort in the conflicts window asks again when anything else was done since it first asked; before, a press long after the first aborted at once.
- `detente resolve` leaves a file it resolved nothing in as git wrote it, keeping git's marker labels and conflict style, instead of rewriting its markers.
- Closing the pull request list while typing in its search box focuses the shown view, so keys work without a click.
- `detente PATH` with a file shows that file; with a repository that has no files it keeps the window open and says why, instead of quitting; and a merge whose state can't be read is reported instead of opening the workspace.
- The list panel's Refresh searches the shown tab again, a search drops qualifiers that would leave the repository (`repo:`, `org:`), and an issue's row follows it after closing, reopening, labeling, or commenting.
- A label on an issue is removed by its own id, so labels past the repository's first 100 can be removed; a slower earlier read of an issue no longer replaces a newer one.
- The file tree lists files and reads git status off the UI thread, so switching tabs in a large repository no longer stalls the window, and its marks follow saves and staging within a few seconds. Its Refresh keeps the open directories open.
- The app reads the GitHub token once and reuses its connections, instead of running `gh auth token` (or reading the keychain) and opening a new TLS connection for every request; a refused token is read again on the next request.
- A rate-limited GitHub request says how long to wait.
- Recently viewed pull requests list without GitHub (offline or without a token).
- When a tour ends, the next waiting tour shows its first step; before, its place and highlights waited until it was stepped through.
- A box being typed in that closes (a question cancelled by the agent, a tour ended, a proposed patch's edit saved, cancelled, or decided) moves the focus to the shown view, so keys work without a click.
- Going back from an issue focuses the list's search box, so keys keep working after typing a comment; a comment posted slowly no longer empties text typed into the box since, and the issue's row counts it.
- Searches of pull requests and issues say how many matched in all, e.g. `50 of 1234 results`, and `detente issues` says when there are more than it printed.

## [0.4.0] - 2026-12-12

### Added

- Find everywhere (`ctrl-shift-f`, or `cmd-alt-f` on macOS) opens the definition picker with a box that lists, as you type, the files whose path matches and the lines that contain the text, grouped by file with a preview; case is ignored unless you type a capital, and from a diff it opens the line in a code view first.
- A file tree on the left of a window lists the shown repository's files (the work tree's, or a code view's revision) as directories that open and close, opens a file on click, and folds to a strip with `<` or `secondary-b`; it can be resized, and Expand, Collapse, and Refresh buttons open or close every directory or list the files again.
- `secondary-enter` in the Message the agent note box sends the message.
- A pull request in a window you are using is checked on GitHub every minute and read again when it changed, so new comments and pushes show without Refresh; with a diff limited to some commits or a reply box open, the header says it changed instead.
- Pull request authors, commenters, reviewers, and timeline actors show their display name in parentheses after their handle, e.g. `ann (Ann Lee)`, when they have one.
- A Threads button in a pull request's header opens a panel of only its review threads, in the conversation's place, grouped by file, with the same states, Unresolved only filter, Reply, Resolve, and Go to code.
- Vim `p` and `P` put the unnamed register's text (or the clipboard's, when something else copied there), with a count, whole lines below or above the cursor's line, and `p` in a visual mode replaces the selection. `"` and a letter choose a register: `a` to `z` (a capital appends), `0` for the last yank, `+` and `*` for the clipboard, `_` for none.
- The side panel (activity, questions, findings, and the others) can be resized by dragging its left edge and hidden to a strip with Hide or `secondary-alt-b`; it shows again by itself when the agent waits on something in it.
- A search for definitions or references says `searching for NAME...` in the status bar of the code view and the diff while it runs, and a definition search that finds nothing says so.
- Escape cancels a running search for references or definitions; a search that another one replaced no longer shows its result.

### Changed

- Clicking a row of the definition picker goes there and leaves the picker open, so the candidates can be tried in turn; it has a Close button, and escape still closes it.
- The definition and reference picker lists its results grouped by file, each file under its path with a count, and shows the lines around the highlighted result beside the list.
- In vim mode the cursor is a block in normal and visual modes.
- The conversation panel's sections are cards under bold headings on a tinted background, the pull request description is a tinted block, and the pull request title and the activity heading are bold.

### Fixed

- The MCP server no longer stops on a line that is not UTF-8: it answers with a parse error and goes on.
- While an MCP call waits for the user, the server keeps the messages it receives and answers them after; a `notifications/cancelled` for the waiting request ends the wait.
- Closing a window or quitting while a file has unsaved edits asks whether to discard them; before, the edits were dropped silently.
- A work tree file open in a code view reloads when it changes on disk, within a second, keeping the cursor; with unsaved edits it keeps them and says the file changed.
- `detente resolve` and marking a file resolved in the GUI write the file with CRLF line endings when its work tree copy has them (e.g. `core.autocrlf=true`), instead of rewriting the whole file with LF.
- Vim `n`, `N`, `*`, and `#` find matches that overlap (`aa` at both ends of `aaa`) instead of skipping them.
- Vim `2dw` on an empty line deletes the line break and the next word, as vim does, instead of only the line.

## [0.3.2] - 2026-12-11

### Added

- The pull request header has GitHub, which opens the pull request's page, and Refresh (`f5`, `secondary-r`), which reads it from GitHub again.
- The conversation panel's thread list shows each thread's state and comment count; clicking a thread shows its comments there with Reply, Resolve, and Go to code. Unresolved only filters the list.

## [0.3.1] - 2026-12-11

### Changed

- `detente config edit` starts a new settings file with every option commented out.

### Fixed

- Opening a pull request through a proxy that re-signs TLS no longer fails with `UnknownIssuer`: certificates are checked against the system's trust store.
- Saving in the code view no longer silently overwrites a file changed on disk since it was opened; saving again does.
- A tab with unsaved edits in a file navigated away from is no longer closed.

## [0.3.0] - 2026-12-10

### Added

- `detente config`: print the settings file, open it in `$VISUAL` or `$EDITOR`, or print its path.
- `detente auth set-token`, `clear-token`, and `status`: store a GitHub personal access token in the system keychain, and see where the token comes from.
- `[github] token` setting: read the token from `gh auth token`, an environment variable (`token_env`), or the keychain.
- Review snapshots: `mark_reviewed` (and Mark Reviewed in the window, secondary-alt-r) records the work tree as reviewed, and `open_diff` with base `reviewed` shows what changed since.
- `add_review_comments` and `get_review`: an agent adds comments to the pending review of a pull request and reads it back.
- `submit_review`: an agent submits the pending review as a comment, approval, or request for changes.
- Tour steps, question anchors, and findings can name files of a pull request.
- `highlight`, `annotate`, and `clear` on diff views, with each annotation drawn below its lines.
- `list_highlights`: an agent reads the highlights and annotations in its window.
- alt-h highlights the selected lines as the user's; highlights have an `owner`, and `clear` takes one.
- `highlight` takes `start_column` and `end_column` to mark a range of characters in a code or diff view.
- `follow_agent = false`: while the window is in use, the agent's opens, focus changes, and scrolls wait behind a bar (alt-g goes there).
- Tabs the agent opened have a dot before their label, and `agent: true` in `get_layout`.
- The gutter labels each of the agent's highlights with its id, and the user's with a dot, in code and diff views.
- With `follow_agent` off, `ask`, `tour`, `tour_findings`, and `propose_patch` do not move the window while the user is using it.
- The results of `open`, `open_diff`, `open_pr`, `focus`, and `scroll` have `held: true` when the window did not follow the agent's move.
- `vim = true`: code views have a normal mode (`h j k l`, `w b e`, `0 ^ $`, `gg`, `G`, `{ }`, `%`, `ctrl-d ctrl-u`, counts; `/ ? n N * #`; `gd`, `ctrl-o`, `ctrl-i`; marks with ``m ' ` ``; `]a`, `[a`), visual modes (`v`, `V`, `o`), copying with `y`, `yy`, and `Y`, vim keys in diff views (`j k h l J K`, `gg G`, `]c [c`, `]f [f`, `gd`, `y`), and an insert mode (`i`, `a`, escape).
- Vim's `d` and `c` operators in code views on work tree files: with a motion, `dd`, `cc`, `D`, `C`, and on a visual mode's selection.
- `detente wait (question | tour | patch) ID --window W`: waits for the user in the window and prints the result.
- F12 in a diff shows the cursor's line in a code view at the row's revision.
- Diffs show side by side with alt-s or the Side by side checkbox.
- Dragging over a diff's text selects text within lines.
- `get_selection` gives the columns a selection starts and ends at.
- A diff has a caret (a click, left, right): F12 on an identifier finds its definitions and shift-F12 its references.
- Diffs fold unchanged lines away from changes.
- Choosing a file in a diff computes its diff off the UI thread.
- Diffs show a renamed file as one entry against its old path.
- Diffs mark the words that differ in replaced lines.
- `scroll` takes a `path` to choose the shown file of a diff.
- App menus and a new window action (secondary-shift-n).

### Changed

- `ask`, `tour`, `tour_findings`, and `propose_patch` return at once with status `pending` and `wait`, the command `detente wait ...` for the agent to run in the background, so the chat is not blocked while the window waits for the user. `timeout_seconds` waits in the call as before.

### Fixed

- `detente resolve` and the conflict view leave conflicted symbolic links and submodules alone and report them. Resolving a conflicted link wrote through it, into the file it pointed to.
- `detente resolve` no longer overwrites a conflicted file you have edited. It reports the file and leaves it; `--force` overwrites it.
- The conflict view no longer overwrites a conflicted file you have edited unless you mark it resolved a second time. A file you edited and added with git is left as it is.
- Merging and showing large files with many changed lines is faster: a 20,000-line file rewritten on both sides took over a minute to merge.
- "Show" on a proposed patch opens its diff again after the tab is closed.
- Go to definition and references work with `color.ui`, `color.grep`, or `grep.column` set in the git config.
- Go to definition finds `let mut` and `static mut` bindings, and `impl` with nested generics.
- Pull requests opened at the same time are all kept in the recently viewed list.
- `open_diff` of a repository's root directory (e.g. path `.`) shows the repository's changes instead of failing to find the repository.
- A `tour` step with `highlights: null` is accepted.
- A proposed patch that renames or copies a file is previewed against the work tree's copy of that file, not the last commit's.
- Proposed patches checked at the same time no longer fail over a shared temporary index.
- The app goes on taking connections after one fails to be accepted for a passing reason, such as running out of file descriptors.
- Two apps started at once, over a socket left by one that exited, no longer leave one running where nothing can reach it.
- The magic wand (`detente resolve` and the conflict view) no longer panics on some conflicts: the word-level diff could report overlapping changes for one side.
- On GNOME, the agent's window comes to the front: the app connects to the X server (Xwayland) there while `raise` is on, since GNOME does not let a Wayland window raise itself. The `display` setting (`auto`, `wayland`, `x11`) overrides this.
- `detente mcp`: the first tool call after the app restarts no longer fails with "could not reach the detente app: Broken pipe"; a request the old connection could not send is sent on a new one.

## [0.2.0] - 2026-12-07

### Added

- Workspace windows with panes, tabs, and splits; `detente open` shows a file in the running app, starting it if needed.
- `detente mcp`: a stdio MCP server through which an agent drives its own window: `open`, `open_diff`, `open_pr`, `highlight`, `annotate`, `clear`, `layout`, `focus`, `scroll`, `close`, `raise`, `get_layout`, `get_selection`, `get_visible`, and `set_label`.
- Questions (`ask`), tours (`tour`), findings (`add_findings`, `tour_findings`, `review_findings`), and proposed patches (`propose_patch`) shown in a side panel, each with a tool that waits for the user's answer.
- Messages from the user to the agent (`get_messages`) and the selection as the MCP resource `detente://selection`, with subscriptions.
- Diff view: the files changed between two revisions or a revision and the work tree, as a tree, with old and new line numbers, next and previous change and file keys, path and extension filters, collapsed generated files, selections, and go to definition.
- `detente review` and `open_pr`: a GitHub pull request from its merge base, with its description, checks, reviewers, labels, and conversation; files marked viewed; review threads beside their lines; replies, resolving, new comments, suggested changes, and pending reviews; diffs limited to commits or the changes since the last review.
- `detente review` without a pull request, and `list_pull_requests`, list the pull requests asking for review, the user's own, and those viewed lately.
- The pull request list in the window (secondary-alt-p).
- A settings file: themes, color overrides, and key bindings.
- The activity panel, session window titles, and disconnected windows.
- Syntax highlighting through tree-sitter grammars.
- Releases carry binaries for macOS and Linux (arm64 and x86_64) and a Homebrew formula: `brew tap jaemk/detente https://github.com/jaemk/detente`, then `brew install jaemk/detente/detente`.
- Releases carry a universal `Detente.app` for macOS and a Homebrew cask for it: `brew install --cask detente` from the tap.

## [0.1.1] - 2026-12-06

### Changed

- Publish releases to crates.io through trusted publishing.

## [0.1.0] - 2026-12-06

### Added

- `detente conflicts` lists the conflict hunks in files with git conflict markers.
- `detente resolve` applies the word-level magic wand to every unmerged file.
- Conflict view: the unmerged files beside aligned ours, result, and theirs rows, with the magic wand, accept actions and key bindings, result editing, and mark resolved.
- Continue, skip, and abort the merge, rebase, cherry-pick, or revert in progress from the conflict view.
- Code view: go to definition (secondary-click or F12) in any revision, a picker for several definitions, references (shift-F12), and back/forward history.
- Go to definition from conflict rows, in each side's revision.
- Edit and save work tree files in the code view.
