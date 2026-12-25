# Code and diff views

Every tab in a window is a view with a repository and a revision (any tree-ish, or the work tree). A window is a tree of splits, and each pane holds tabs.

File > Open File... (`secondary-o`) and Open Folder... (`secondary-k secondary-o`) open a path chosen in the system's dialog in the current window, as `detente PATH` does. Started without a path outside a repository (e.g. from its icon), or with every tab closed, the window shows a welcome page with buttons for both, the pull requests on github.com that wait for your review, whichever repository they are of (click one to open it; one of a repository you have no folder of offers to clone it), what to do in the repository shown (find files and text, its uncommitted changes, pull requests, and commit graph), and the last five other repositories shown (kept in `folders.json` beside the file `DETENTE_RECENT` names; see [the CLI](cli.md)). Open Pull Request, Issue, or Link... (`secondary-k secondary-l`) there takes a link or `OWNER/NAME#N`. File > Open Recent lists the last ten.

## Code view

One file at a revision, scrolled to a line range, with syntax highlighting. Files at other revisions are read from git objects, so nothing is checked out.

![A code view with two highlights labeled in the gutter and a note below the editor](images/code.png)

- **Go to definition**: `secondary-click` an identifier, or `f12`. In the work tree, the language's server answers when one is installed (see below), else the revision is searched for declarations of the name. With several candidates a picker over the top of the code (which does not move) lists them grouped by file, with the lines around the highlighted one beside the list, in syntax colors; click a row to go there and keep the picker open for the others, or use up and down and enter (which also closes it); escape or Close closes. The status bar says `searching for NAME...` while it looks; escape cancels the search. A library's definition, which the language server names outside the work tree, opens its file read-only.
- **References**: `shift-f12` lists the references the language server finds, else every whole-word occurrence of the name in the revision, with the name filled in each line and in the preview.
- **Implementations, types, and callers**: Go to Implementation (`ctrl-f12`), Go to Type Definition, and Show Callers (Go menu) list what the language server finds for the identifier at the cursor, in the same picker as references. They need a server, in the work tree; there is no search by name for them.
- **Links**: `secondary-click` a web address, or `f12` on it, in a file, a job's log, or a diff, to open it: in the app when it is a page the app shows, else in the browser. In a commit's message (click its subject over the diff), addresses, `#12`, `owner/name#12`, and whole hashes are links. So are the tickets of another tracker (`PROJ-12`) once `[tickets]` in [the settings](settings.md) has their page, in all of these and in what is written on GitHub, and the title and branch of a pull request list theirs.
- **Hover**: in the work tree, resting the mouse on an identifier, or `secondary-k secondary-i` (Go > Show Hover) at the cursor, shows its type and docs from the language server. Escape closes it.
- **Diagnostics**: in the work tree, the language server's errors and warnings are underlined as you edit. The line above the status bar shows the one under the mouse or at the cursor, and the status bar counts them (a click lists them all). Marks beside the scrollbar show where they are, and the file tree and a diff's changed files count each file's. Saving a file lets servers that check on save (rust-analyzer runs `cargo check`) report on the whole work tree.
- **Diagnostics in diffs**: work tree diffs underline the same diagnostics on the new version's lines, and the status bar shows the one on the cursor's row.
- **Rename**: in the work tree, `f2` (Edit > Rename Symbol..., or the right-click menu) asks for a new name for the identifier at the cursor, starting with the old one; enter renames it everywhere the language server finds it. The shown file's edits can be undone at once; other files with unsaved edits in the view get them there, and the rest are written. With unsaved edits to one of the files in another tab or window, nothing is renamed: save it first.
- **Code actions**: in the work tree, `secondary-.` (Edit > Code Actions..., or the right-click menu) lists the fixes and refactorings the language server offers at the cursor or for the selection, its preferred fixes first; enter makes one. Actions that run a command in the server are not listed.
- **Format Document**: in a work tree file, `secondary-shift-i` (Edit > Format Document, or the right-click menu) lays the file out as the language server's formatter does, told the file's own indentation. It is one edit to undo, and is not saved.
- **Blame**: View > Blame (or the right-click menu) shows the commit each line last changed in, left of the text: its date and author, its subject on the line below, and a bar that is brighter the more recent it is. Lines you changed say `not committed`. Hover one for the whole subject, the hash, and the date, with every line of that commit filled, and click it to see what that commit changed in the file. Go > Blame Before Line's Commit opens the file as it was before the commit of the cursor's line, blamed.
- **Pull request of a line**: Go > Pull Request of Line (or the right-click menu, in files and diffs) opens the pull request that the cursor's line came from; of a removed line, the one that wrote it. The commit graph's right-click menu and the header of a commit's diff open the commit's.
- **A commit**: over a commit's diff are its hash (click it to copy the full one), subject, author, and age. Hover the subject for the whole message, or click it to keep the message above the diff. The arrows, or `shift-f4` and `f4`, go to the commit before and the one after it on the branch, and from the changes of one file to the commits that changed that file. Whole commit shows everything such a commit changed, and the last button opens its pull request.
- **Changed lines**: in a work tree file, the lines added (green) and changed (blue) since the last commit are marked beside the line numbers and the scrollbar, and a red wedge shows where lines were removed. Click a mark for the lines that were there, with Show Diff. `f7` and `shift-f7` (Go > Next Change, Previous Change) step through them. A file not yet committed, or over 1 MiB, has no marks.
- **File history**: View > File History... lists the commits that changed the file of a code view or diff, newest first, following renames, each with its date, author, and how many lines of the file it added and removed, 200 at a time. Choose one to see what it changed in the file. The file tree's right-click menu has it for any file, and Folder History for a folder, whose commits show in the graph.
- **History**: Go > History... lists the checked out branch's commits, newest first, with each one's date and author, 200 at a time ("More..." lists the older ones). Choose one to see everything it changed; a merge commit shows what it brought in.
- **Server state**: the status bar of a work tree file names its language server and where it is: starting, busy with what it reports (indexing), running, or failed, with why in a tooltip. Click it, or View > Restart Language Server, to start another.
- **Problems**: `secondary-shift-m` (View > Problems) lists every error and warning the work tree's language servers reported, by file; enter goes to one. `f8` and `shift-f8` go from one to the next, across files. In a diff `alt-f8` and `alt-shift-f8` go through those of the shown file.
- **In a pull request**: with [a language server on its code](review.md#a-language-server-on-the-code), definitions, references, implementations, types, callers, hover, diagnostics, problems, and symbols come from the server there too.
- **Peek definition**: `alt-f12` shows the definition, with the lines after it, below the cursor's line without leaving the file. Up and down show the other definitions, enter goes there, escape closes it.
- **Outline**: `secondary-shift-o` (View > Outline) lists the file's declarations (`fn`, `struct`, `impl`, `class`, `def`, `func`, ...) nested by indentation, starting at the one the cursor is in. Type to filter by name; enter goes there.
- **Other places of a name**: once the cursor rests on a name, the file's other places of it are filled, in a file and in a diff. Keywords are left out.
- **Path bar**: after the file's path, the declarations the cursor is in, outermost first, as the outline reads them; click one to go to it. When there is no room the outermost are cut first. Markdown and plain text files show none.
- **Go to symbol**: `secondary-t` (Go > Go to Symbol...) lists the repository's declarations whose name has what you type, starting with the selected text or the word at the cursor. In the work tree it asks the running language servers for workspace symbols; with none running or none found, it searches declarations by name (exact names first, then those starting with it). Each is listed with its file and line; enter goes there. It and Find Everywhere (`secondary-p`) work from anywhere in a window showing a repository: with no file or diff in front, they open its `README.md` (else the file tree's cursor file, else its first text file) first.
- **Find everywhere**: `secondary-shift-f` or `secondary-p` (Edit > Find Everywhere) opens the picker with a box, starting with the selected text, else your last search, else the word at the cursor. As you type it lists the files whose path has every word, then those with each word's letters in order, near each other or at the starts of the path's parts (`lxr` finds `lexer.rs`), then the lines that contain the text, grouped by file with a preview and the text filled, from the shown file and those nearest to it first. The heading counts both (`2 files named, 500+ lines in 80 files`; each list stops at 500). Over lines, the first 8 files are listed, and Show all lists the rest. Case is ignored unless you type a capital. The buttons after the box match the same case (`alt-c`, `cmd-alt-c` on macOS), whole words (`alt-w`), or a regular expression (`alt-r`), of paths too. Up and down choose, enter goes there, escape closes. The box after `in` limits it to the folders, files, or patterns named there, with commas between them: `src` is any folder of that name, `/src` the one at the root, `*.rs` files by their names, and `!*.snap` leaves files out. Find in Folder... in the right-click menu of a folder in the file tree fills it. From a diff it opens the line in a code view first.
- **Replace everywhere**: `secondary-shift-h` (Edit > Replace Everywhere...) is the same picker with a box for what replaces the text, in the files named after `in`, and matches the same case at first. For a regular expression, `$1` and `${name}` in what replaces it are what its groups matched. Enter there, or Preview, shows every change to the work tree's files, those not in git yet too, as a diff, with a checkbox per file in the side panel. Replace writes them, and Undo takes back all of it or one file. Files with unsaved edits have to be saved first.
- **Status bar**: at the right, the cursor's position (`Ln 12, Col 5`, with how much is selected), then the file's language and line ending (`LF` or `CRLF`). A diff's says the same of the cursor's row, adding `removed`, `added`, or the line's old number when it moved.
- **Go to line**: `ctrl-g` (Go > Go to Line...), or clicking the cursor's position at the status line's right, asks for a line number, or `LINE:COLUMN`; enter goes there, as a jump that back returns from, and escape closes it. In vim mode `:` asks too.
- **Open in GitHub**: `cmd-ctrl-b` on macOS, `ctrl-shift-b` elsewhere, the right-click menu, or Go > Open in GitHub opens the selected lines (the cursor's when nothing is selected) on GitHub, at the shown revision's commit, or `HEAD`'s for the work tree, so edits since then can move the lines. In a diff it opens the new version's lines, or the old version's when only removed lines are selected. The repository is the first GitHub remote, `upstream` then `origin`; a bar says so when no branch there has the commit, since GitHub then may not have it. Copy GitHub Link, below it in both menus, copies that link instead. The file tree's right-click menu opens the page of a file or folder.
- **Back and forward**: `secondary-[` and `secondary-]`, `secondary-alt-left` and `secondary-alt-right`, or mouse buttons 4 and 5, show the text as it was scrolled when you left it.
- **Wrapping**: lines are soft wrapped, except in a file over 5,000 lines or 1 MiB, which opens unwrapped so it shows at once. `alt-z` (`cmd-alt-z` on macOS, View > Wrap Lines) wraps the shown file or stops wrapping it. With `wrap_lines = false` in the settings, files open unwrapped.
- **Indentation**: tab, enter, and Format Document indent as the file does, with tabs or by its number of spaces. `tab_width` in the settings says how wide tabs show.
- **Editing**: work tree files are editable, with undo, find (`secondary-f`), and replace (`ctrl-h`, `cmd-alt-f` on macOS). `secondary-s` saves, and `secondary-k s` (File > Save All) saves every file with unsaved edits. Other revisions are read-only. Unsaved edits are kept while you navigate to other files, and are undone in one step after coming back. The text of a file deleted on disk is kept the same way, until it is saved or its tab is closed, which asks. A change made on disk shows at once in a file without unsaved edits, and undo brings the text before it back. Closing a tab or window with unsaved files offers Save, Discard, or Cancel; Save writes each of them, except one changed on disk since it was read. A file deleted while open keeps its text, is marked deleted with its tab struck through, and is written again by saving.
- **Markdown**: `secondary-shift-v` (View > Preview Markdown, or Preview at the top right) draws a `.md` file in place of its text, and shows the text again. Links to files of the repository open in the tab, those to headings scroll there, and images are read from the work tree. The README a repository opens on is drawn.
- **Images**: png, jpg, gif, webp, bmp, tiff, and ico files up to 20 MB are drawn in their tab, fitted to the view, with their size in pixels and bytes. An SVG file opens as text; Show Image draws it.
- **Files not shown**: another file that is binary, not UTF-8, or cannot be read says so in its tab, with its size and buttons to open it on GitHub or show it in the file tree. It is not written, and it is shown once it reads as text.

`secondary` is cmd on macOS and ctrl elsewhere.

### Language servers

Showing a work tree file starts its language's server for the work tree, if it is installed and on `PATH`:

| Language | Server | Installed with |
| --- | --- | --- |
| Rust | `rust-analyzer` | `rustup component add rust-analyzer` |
| Go | `gopls` | `go install golang.org/x/tools/gopls@latest` |
| Python | `pyright-langserver --stdio` | `npm install -g pyright` |
| TypeScript, JavaScript | `typescript-language-server --stdio` | `npm install -g typescript-language-server typescript` |
| C, C++ | `clangd` | the system's package manager |

When a server is not installed, a bar over the window says how to install it. Install runs the command and starts the server when it finishes, and Cancel ends the command while it runs; Copy Command copies it to run yourself; Don't Ask Again adds the program to `lsp.dont_ask` in the settings; the close button stops asking until detente restarts. To run no server for a language, set its command to `[]` in `[lsp.servers]`.

The server runs until the app quits and sees unsaved edits. It is told of files that change on disk (a commit, a checkout, an agent's edit) before it is asked, when the app's window is focused, and every few seconds while it is. While it starts or indexes, or when it finds nothing within 5 seconds, definitions and references are searched for by name. In a diff of the work tree, identifiers in rows of the work tree's file ask the server too. Other revisions are always searched by name. `[lsp]` in the settings turns servers off or names other commands (see [Settings](settings.md)).

## Diff view

The files changed between two revisions, or a revision and the work tree, listed in the window's left column beside the selected file's diff. Changes and Files over the column switch between the changed files and the repository's file tree. A diff of the work tree follows it: when a file changes, the list and the shown diff are read again, keeping your place.

![A diff with removed lines in red, added lines in green, and the changed words filled more](images/diff.png)

- Removed lines are red and added lines green, with word-level changes filled more.
- `alt-s` (or the side-by-side button over the diff) puts the old version beside the new. Diffs opened after open the same way; `[diff] side_by_side = true` in the settings opens them side by side from the start.
- `alt-a` (or the all-files button over the diff) shows every file in one scroll, each under a header that stays at the top while its file is there. The file list follows the scroll, and choosing a file goes to it. A selection stays within one file. `[diff] all_files = true` in the settings opens diffs this way.
- `alt-w` (or the whitespace button over the diff) leaves out lines that differ only in whitespace, as `git diff -w` does.
- Unchanged rows more than 3 rows from a change are folded. A fold names the declaration the change after it is in; click it to open it, or use its arrows to show 20 rows at a time next to a change.
- Select rows by clicking or dragging over their line numbers, with `shift-down` and `shift-up`, or with `shift-click`, and copy them with `secondary-c`. Drag over text to select within a line. The line numbers of every selected row are filled.
- Right-click a row to comment on it, copy it, or open it in a code view or on GitHub, and an identifier to go to or peek at its definition or find its references. In the selection, the menu is for all of it.
- The `+` beside a row's line number comments on the selection, or on that row: for the agent in a local diff, on GitHub in a pull request.
- `f7` and `shift-f7` step through changes, `f8` and `shift-f8` through files, and in a pull request `f6` and `shift-f6` through unresolved comments. The arrows over the diff step through changes too, around which one the cursor is in.
- `secondary-shift-o` (Go > Changed Declarations...) lists the functions, types, and other declarations the diff changes, in all of its files, with the lines added to and removed from each. Type to filter by name; enter goes to its first changed line. `alt-shift-down` and `alt-shift-up` step from one to the next, across files. Files that show no diff until asked are left out.
- `secondary-f` finds text in the shown file, filling each match. `enter` or `f3` goes to the next, `shift-enter` or `shift-f3` to the previous; in vim mode, `/`, `n`, and `N`. The search ignores case unless it has an uppercase letter. All files in the bar searches every file of the diff, and stepping goes on from file to file.
- Code that moved, to another file or within one, is gray in both places, with only the lines edited on the way in red and green. A line over it says where it came from, or went to, and a click on it (or `m` in the block) goes there. Indentation does not count as an edit. A block is at least three lines.
- `alt-h` (`cmd-ctrl-h` on macOS) highlights the selected lines as yours, and `alt-shift-h` (`cmd-ctrl-shift-h`) asks for a note on them. Your highlights are marked with a dot in the gutter, and an agent's with its number. Yours last between runs: Go > Go to Highlight... lists the repository's by file, with their notes or code, and so does the side panel's Activity.
- `f12` goes to the definition of the identifier at the caret (moved with left and right) in the row's revision; with the caret on none, it shows the cursor's line in a code view at that revision. `shift-f12` lists the references to the identifier at the caret, and `alt-f12` peeks at its definition below the row, as in a code view.
- Resting the mouse on an identifier, or `secondary-k secondary-i` with the caret on it, shows its type and docs, and the problems there, where a language server reads the row's file: in a diff of the work tree, and in a pull request with [a server on its code](review.md#a-language-server-on-the-code). Escape closes it.
- A box over the file list (`t`) filters it. In it `up` and `down` step through the files listed, `enter` goes to the diff, and `escape` takes the filter off: `*.ext` by extension, `@name` by code owner, `!word` to exclude, anything else matches part of the path. The owners are those `CODEOWNERS` names at the diff's base, and a file's tooltip lists them; `!@` leaves the files without one.
- In a diff of the work tree, `alt-v` or a file's check marks it viewed, and `alt-shift-v` marks it and goes to the next one not viewed. A file changed since shows as not viewed, with a dot. `x` marks the change at the cursor read, as in a [pull request](review.md). The marks are kept when the app quits.

Generated and vendored files (`linguist-generated` and `linguist-vendored` in `.gitattributes`, lock files, `.min.js`, and files under `vendor`, `node_modules`, `third_party`, or `dist`) are collapsed until you choose Show diff. So are large files: over 5,000 changed lines, or over 1 MiB on a side. Binary files are never diffed. A binary image (png, jpg, gif, webp, bmp, tiff, ico) is shown as its old version beside its new one, or the one it has when added or deleted. Swipe, over them, lays the new one over the old one with a line to drag between them; Onion skin blends them as you drag across. A file that is not UTF-8 text shows an error in place of its diff. A submodule shows the commit it was at and the one it is at, and a file that became executable, a symbolic link, or a submodule (or stopped being one) says so beside its path.

### Staging and committing

A diff of the work tree from `HEAD` (Review > Show Changes, or `detente diff`) stages, discards, and commits what it shows.

- The box beside a file stages it, or takes it out of the index; the one over the list does all of them. A dashed box is a file staged in part. `alt-shift-i` is the shown file's.
- `alt-i` stages the selected lines, or the change the cursor is in, and unstages them when they are. A staged line has a tick beside its number.
- `alt-backspace` puts the selected lines, or the change the cursor is in, back as the last commit has them, and Git > Discard File... the whole file, once you confirm (`enter`, or `escape` for no). `alt-shift-backspace` puts back the last discard, then the one before it; each is also kept as a patch in `.git/detente/discarded/` for 30 days.
- `alt-m` goes to the commit message under the list, `secondary-enter` in it commits, and `escape` goes back to the diff. Amend replaces the last commit, starting from its message. Hooks and signing run as git is configured, and what a hook says when it refuses shows over the message. During a merge, cherry-pick, or revert the message starts as the one git prepared.

What is staged elsewhere (a terminal, an agent) shows within 2 seconds.

### Fetch, pull, and push

The Git menu fetches, pulls, and pushes the shown repository's branch. The file tree's header counts the commits it is ahead of and behind its upstream: click the up arrow to push and the down arrow to pull. An up arrow without a count is a branch with no upstream, and pushing makes one of its name, or one whose upstream was deleted, and pushing makes it again.

A pull merges or rebases as git is configured (`pull.rebase`), and opens the [conflicts](conflicts.md) when it stops for some. Git > Push with Force... asks first, and is refused when the remote has commits you have not fetched. git uses its own credentials (`gh auth setup-git` sets up GitHub's).

### Branches and stashes

`secondary-alt-s`, or a click on the branch in the file tree's header, lists the branches to switch to, by last commit. Typing a name no branch has offers to make it. Changes in the work tree come along; when some would be overwritten, detente asks to stash them first. The Git menu also makes, renames, and deletes branches. Deleting one with commits no other branch has asks first. A branch that is checked out in another folder (a `git worktree`, as a pull request's In a new folder makes) is listed with that folder: switching to it opens a window there, and deleting it removes the folder too, once asked.

Git > Stash Changes... sets the work tree's changes aside, untracked files too. Git > Stashes... lists what was stashed: choose one to see what it changes, apply it, or drop it.

### Commit graph

`secondary-alt-g` (Git > Commit Graph) opens a tab with the repository's commits, newest first, joined to their parents by lines, with the branches and tags at each. A branch with a cloud beside its name is at the same commit on its remote, and `+N` stands for N more labels, named on hover. Untick All branches for only the commits of what is checked out. Up and down select a commit, and enter or a click shows what it changed. Uncommitted changes over the commits says how many files are changed in the work tree, and a click shows them.

`secondary-f` searches the whole history: words of the message, `author:NAME`, `path:src/` for commits that changed a file there, or the start of a hash. Escape goes back to the graph, at the commit selected.

Right-click a commit to copy its hash, compare it with the work tree, switch to a branch there, check it out, make a branch or a tag at it, delete a tag there, merge it, rebase onto it, cherry-pick it, or revert it. Reset to Here... moves the branch checked out to the commit. It says how many commits the branch leaves behind, and how many of those are on no other branch: Keep Changes leaves what they changed staged in the work tree, and Drop Changes does not. Neither touches changes that are not committed: a reset that would lose some is refused. Git > Merge Branch... and Git > Rebase onto Branch... choose from a list of branches instead. What stops for conflicts opens the [conflicts](conflicts.md), with Continue and Abort.

### Interactive rebase

Git > Interactive Rebase... lists the commits your branch has over its upstream, oldest first. Interactive Rebase from Here... in a commit's menu in the graph starts from that commit instead.

- Drag a commit, or press `alt-up` and `alt-down`, to move it.
- Click the word before a commit, or press its letter, to pick (`p`), reword (`r`), squash (`s`, joined to the one before with both messages), fixup (`f`, without its own message), or drop (`d`) it. In the message box, `secondary-enter` takes the new message.
- Rebase, or `secondary-enter`, starts it. A cloud marks the commits that are pushed: once those change, the branch has to be pushed with force.

When it stops for conflicts, they open as for a merge. When it cannot be done, the branch is left as it was. The notice at the end names the commit the branch was at, to go back to with `git reset --hard`.

## Highlights and annotations

A highlight marks lines or a range of characters, with a style (focus, info, warning, error, added, removed). An annotation is a highlight with a Markdown note, drawn below its lines in code and diff views. An agent makes them with the `highlight` and `annotate` tools; you make yours with `alt-h`, or `alt-shift-h` (`cmd-ctrl-h` and `cmd-ctrl-shift-h` on macOS) to write a note with it. Yours last between runs, on the work tree's files and on those of a commit: they follow your edits, and after another program changes a file they are found again by their first line. The side panel lists them over the activity, to go to, write a note on, or remove. An agent's `clear` takes them away only when it names one or asks for yours. The panel also lists the agent's activity and yours (highlights, and pull request comments, replies, resolved threads, viewed files, and reviews), and `alt-]` and `alt-[` (with `cmd` on macOS) step through it. An entry whose view you closed opens it again; an entry for a highlight that is gone is dimmed.

## Review snapshots

Review > Mark Work Tree Reviewed (`secondary-alt-r`) records the work tree as reviewed. Review > Changes Since Reviewed (or `detente diff reviewed`) then shows what changed since you last looked, so reviewing an agent's work is incremental; marking it again starts that diff over. Review > Show Changes (or `detente diff`) shows the work tree's changes from `HEAD`. Review > Compare With..., or a click on the revisions in the diff's header, lists the last commit, the last review, the branches, most recently committed to first, and the last 50 commits; choosing one shows the work tree's changes from where it and `HEAD` meet (their merge base), so a branch shows what you changed since you left it.

## Command palette

`secondary-shift-p` (View > Command Palette...) lists every action that can be taken now, named as in the menus, with the menu it is in and the key bound to it. What the chosen one does is said below the list. The last five run are listed first, marked `recent`. Type to filter by name (`clos tab`, or letters in order), by menu (`git`), or by a word of what it does (`dark`), listed last, with an entry that finds in the settings what no command is named; up and down (or `ctrl-n` and `ctrl-p`) choose, enter runs it, escape closes. Vim mode's actions are listed when vim mode is on. Help > Key Bindings opens the list of every [default binding](keys.md).

Typing the start of a key sequence (`secondary-k`, or in vim mode `g`, `ctrl-w`, `]`) shows what can follow it in a box at the window's bottom right, until the sequence ends.

## Panes and tabs

| Action | Keys |
|--------|------|
| Close tab | `secondary-w` |
| Reopen closed tab | `secondary-shift-t` |
| Go to a tab or file shown lately | `secondary-e`, again for the next |
| Next or previous tab | `ctrl-tab`, `ctrl-shift-tab`; also `cmd-}` `cmd-{` on macOS, `ctrl-pagedown` `ctrl-pageup` elsewhere; `gt` `gT` in vim mode |
| First to eighth tab, last tab | `secondary-1` to `secondary-8`, `secondary-9` |
| Split right | `secondary-\` |
| Split down | `secondary-alt-\` |
| Next or previous pane | `secondary-k secondary-right`, `secondary-k secondary-left` |
| Move tab to next or previous pane | `secondary-k shift-right`, `secondary-k shift-left` |
| New window | `secondary-shift-n` |

Splitting a pane moves its shown tab to the new one. A file that is the pane's only tab shows in both, to read two places of it.

Drag a tab onto another tab to put it before that one, or onto a pane to put it last. Drop it on the right or bottom quarter of a pane's view to split that pane, the tab taking the half tinted. Closing the shown tab shows the pane's tab used last. Reopen Closed Tab brings back the last 20, the latest first, each where it was; conflict views and diffs of patches are not kept. Go > Go to Recent... (`secondary-e`) lists the files, diffs, pull requests, issues, and runs the window showed, the latest first, whether their tabs are open or not: type to narrow them, or press the key again for the next, and enter goes there. A middle click closes a tab, and a right-click offers Close, Close Others, Close to the Right, Close All, and for a file, Copy Path, Copy Relative Path, and Reveal in File Tree, or for a pull request, Copy Link, Copy Number, and Copy Branch. Closing a tab with unsaved edits offers to save or discard them, and one with text written for GitHub and not sent asks whether to discard it. A window also asks about what was written for the agent and has not reached it. Hovering one shows its full path and revision, and tabs of files with the same name show their directories.

Opening a repository again shows the panes and tabs its window had, as wide as they were, and the directories open in its file tree, when it was opened as a folder (not on a file, and not by an agent). Files open on the line the cursor was on; diffs and pull requests are read when their tab is first shown. A file that is gone leaves no tab. Unsaved edits and conflict views are not kept. Set `restore_tabs = false` in the [settings](settings.md) to open on the changes instead.

## File tree

The left of a window is a tree of the files of the shown view's repository: its tracked and untracked files (not ignored ones), or the files of the revision when a code view shows one. Its header names the repository's directory (hover for the full path), and the revision (`@ HEAD`) when it lists one, else the branch checked out (or the commit, when detached), the commits it is ahead of and behind its upstream, and a merge or rebase in progress; the tooltip spells these out. Click a directory to open or close it, and a file to show it in the focused pane. Right-click a file to open it, or open it in a new pane to the right of the focused one (Open to the Side, which leaves a tab of it elsewhere); a directory to find text in it; either to list the commits that changed it, open its page on GitHub, copy its path, absolute or from the repository root, or show it in the system's file manager. The shown file is filled, and its directories open when it changes. The icon buttons in its header show the open file (View > Reveal in File Tree), open or close every directory, and list the files again. In the path above a code or diff view, click a directory to open it in the tree, or the file name to show it there; right-click the path to copy it, absolute or from the repository root. Changed files are colored and marked `M` (modified), `A` (added), `?` (untracked), `R` (renamed), `D` (deleted), or `U` (unmerged), and directories holding one are colored. The marks follow saves and staging within a few seconds, and files made or removed since the tree listed them are listed again with them. Deleted files are listed too; clicking one shows its diff from `HEAD`. `secondary-shift-e` (View > Focus File Tree) gives the tree the keys at the shown file: up and down move, right opens a directory then goes into it, left goes out then closes it, enter shows a file or opens a directory, and escape goes back to the pane; in [vim mode](vim.md#file-tree), `j k h l` too.

The tree also changes the work tree's files, from a row's right-click menu, the File menu, and the command palette: New File, New Folder, Rename, Duplicate, and Move to Trash. Each but the last asks for a path from the repository's root, with the row's typed already, and makes the directories it needs. `f2` renames the row at the cursor and `delete` moves it to the system's trash, which asks first; without the tree's keys, both are of the shown file. Drag a row onto a directory to move it there, or below the rows for the root. Open tabs follow a file that moves. Nothing is written over or staged, and a file with unsaved edits is not moved.

Drag the tree's right edge to resize it. Its hide button (or `secondary-b`, or View > File Tree) folds it to a strip, whose button shows it again.

## Links

File > Open Link... (`secondary-k secondary-l`) opens a link to a pull request, an issue, a [GitHub Actions run](review.md#github-actions-runs), a commit, a comparison (`/compare/v1...v2`), a file, or a repository: GitHub's, `OWNER/NAME#N`, or `#N` for the repository shown. A link to a comment or a review (`#issuecomment-N`, `#pullrequestreview-N`, `#discussion_rN`) opens at it. One on the clipboard is typed already. The command palette takes them too.

`detente://` links open in the app from a browser or another program, on Linux after `detente install-desktop` ([install](install.md#linux-applications-menu)): `detente://pr/OWNER/NAME/N`, `detente://issue/OWNER/NAME/N`, `detente://run/OWNER/NAME/ID`, `detente://commit/OWNER/NAME/SHA`, `detente://open?repo=OWNER/NAME&compare=A...B`, and `detente://open?repo=OWNER/NAME&path=PATH&line=N`. The first two take a comment's place after them, as GitHub's do.

A link opens from the folder that has its repository: of those opened lately, the clones in `~/src`, and for `detente LINK` the one it is run in. With none, an issue and a run open all the same, and for anything else the window offers to clone it. A file at a revision that is not fetched shows as it is in the work tree, and says so. The commits, tags, and branches of a comparison are fetched when they are not here.
