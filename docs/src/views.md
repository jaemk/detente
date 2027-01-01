# Code and diffs

A window shows files and diffs in tabs. A file is shown at a revision or as it is in the work tree, and a diff goes from one revision to another or to the work tree. Revisions are read from git, so nothing is checked out.

In keys, `secondary` is cmd on macOS and ctrl elsewhere. The [command palette](#command-palette) (`secondary-shift-p`) finds every command and shows its key.

## Open something

| To open | Do |
|---------|----|
| A repository | `detente PATH`, File > Open Folder... (`secondary-k secondary-o`), or File > Open Recent |
| A file | `secondary-p` and a part of its name, a click in the [file tree](#file-tree), File > Open File... (`secondary-o`), or `detente open PATH:LINE` |
| The uncommitted changes | `ctrl-shift-g` (Review > Show Changes), or `detente diff` |
| What a branch changed | Review > Compare With..., or `detente diff main...` |
| What changed [since you last looked](#review-snapshots) | Review > Changes Since Reviewed, or `detente diff reviewed` |
| What one commit changed | the [commit graph](git.md#commit-graph) (`secondary-alt-g`), or Go > History... |
| A pull request, an issue, or a run | `secondary-alt-p` for the [lists](review.md#the-github-panel), or File > Open Link... (`secondary-k secondary-l`) |
| What the window showed lately | `secondary-e`, again for the next |

A repository opened for the first time shows its merge conflicts, else its uncommitted changes, else its README or first file. Opened again it shows the tabs it had (see [Panes and tabs](#panes-and-tabs)).

Outside a repository, or with every tab closed, the window shows a welcome page: the pull requests on github.com that wait for your review, the repositories shown lately, and what to do in the one shown. Open Pull Request, Issue, or Link... on it takes a link or `OWNER/NAME#N`. Until a repository was opened it also signs you in to GitHub and has the line that connects an agent.

Compare With..., or a click on the revisions over a work tree diff, lists the last commit, the last review, the branches, the default one first, and the last 50 commits. The diff goes from where the chosen one and `HEAD` meet (their merge base) to the work tree, so a branch shows what you changed since you left it. `detente diff main...` shows the commits alone, without what is not committed.

## Diff view

The changed files are listed on the left, beside the diff of the selected one. Changes and Files over the list switch between it and the file tree. Removed lines are red and added lines green, with the changed words filled more. A diff of the work tree follows the files as they change and keeps your place, and one between branches their commits. `f5` reads it again at once.

![A diff with removed lines in red, added lines in green, and the changed words filled more](images/diff.png)

### Move through a diff

| Keys | Go to |
|------|-------|
| `space`, `shift-space` (or `f7`, `shift-f7`) | the next or previous change, across files |
| `f8`, `shift-f8` | the next or previous file |
| `alt-shift-down`, `alt-shift-up` | the next or previous function, type, or other declaration that changed |
| `secondary-shift-o` | a list of the changed declarations, to filter by name |
| `m` | where moved code came from, or went to |
| `f6`, `shift-f6` | the next or previous unresolved thread of a pull request |
| `f4`, `shift-f4` | the next or previous commit, from the diff of one, in a pull request, or in a branch's diff |
| `alt-f8`, `alt-shift-f8` | the next or previous problem a language server reports in the file |
| `secondary-f`, then `f3` and `shift-f3` | text in the file, or with All files in the bar in every file of the diff |

Finding ignores case unless you type a capital. The bar's buttons, or `alt-c`, `alt-w`, and `alt-r` in its box (`cmd-alt-c`, `cmd-alt-w`, `cmd-alt-r` on macOS), have it match the same case, whole words, or a regular expression. [Definitions, references, and the rest](#find-your-way) work in a diff as in a file, in the revision of the row.

### Choose how it shows

| Keys | Button over the diff | Setting | Shows |
|------|--------|---------|-------|
| `alt-s` | side by side | `diff.side_by_side` | the old version beside the new, the cursor's line where it was |
| `alt-a` | all files | `diff.all_files` | every file in one scroll, each under a header that stays in view |
| `alt-w` | whitespace | | no lines that differ only in whitespace, as `git diff -w` |

- **Folds**: unchanged rows more than 3 rows from a change are folded. A fold names the declaration the next change is in. Click it to open it, or use its arrows for 20 rows at a time.
- **Moved code**, of three lines or more, to another file or within one, is gray in both places, with only the lines edited on the way in red and green. A line over it says where it came from or went to, and a click on it goes there.
- **Left out until you choose Show diff**: generated and vendored files (`linguist-generated` and `linguist-vendored` in `.gitattributes`, lock files, `.min.js`, and files under `vendor`, `node_modules`, `third_party`, or `dist`), text files that `.gitattributes` leaves out of diffs (`-diff`), and those over 5,000 changed lines or 1 MiB on a side. Binary files have no diff.
- **Images** show the old version beside the new one. Swipe lays one over the other with a line to drag between them, and Onion skin blends them.
- **A submodule** shows the commit it was at and the one it is at. A file that became executable, a symbolic link, or a submodule says so beside its path.

### Select and comment

Click or drag over line numbers to select rows, or use `shift-down`, `shift-up`, and `shift-click`. Drag over text to select within a line. `secondary-c` copies the selection.

The `+` beside a line number, or `c`, comments on the selection or on that row: [on GitHub](review.md#comment) in a pull request, [to the agent](agents.md#sending-context-to-the-agent) in another diff. The right-click menu has these too, with Open in GitHub, peeking, and references.

### Mark what you have read

In a diff of the work tree and in a pull request:

| Keys | Mark |
|------|------|
| `v` (or `alt-shift-v`) | the file viewed, and go to the next one not viewed |
| `alt-v` | the file viewed or not, and stay |
| `x` (or `alt-x`) | the change at the cursor read, and go to the next unread one, or take that mark off. After a file's last, the file is viewed |

A file changed since shows as not viewed, with a dot, and a change whose lines were edited is unread again. The marks are kept when the app quits. Those of a pull request's files are [synced with GitHub](review.md#read-the-changes).

### Filter the files

`t` goes to the box over the file list. `up` and `down` step through the files listed, `enter` goes to the diff, and `escape` takes the filter off.

| Type | Lists |
|------|-------|
| `api` | files with that in their path |
| `*.rs` | files by extension |
| `!test` | files without that in their path |
| `@name` | the files of a code owner, as `CODEOWNERS` at the base says; a file's tooltip names its owners |
| `!@` | files without an owner |

## Find your way

| Keys | Do |
|------|----|
| `secondary-click`, or `f12` | go to the definition of an identifier |
| `alt-f12` | peek at the definition, below the line |
| `shift-f12` | list the references |
| `ctrl-f12` | list the implementations; Go > Go to Type Definition and Go > Show Callers have no key |
| the mouse resting on a name, or `secondary-k secondary-i` | show its type and docs |
| `f4`, `shift-f4` | go to the next or previous of the places last listed, with the list closed (in a diff, from the Go menu) |
| `secondary-p` (or `secondary-shift-f`) | find files and text [everywhere](#find-and-replace-everywhere) |
| `secondary-t` | go to a function, type, or other declaration of the repository by name |
| `secondary-shift-o` | list the declarations of the file |
| `ctrl-g` | go to a line, or `LINE:COLUMN` |
| `secondary-[`, `secondary-]` (or mouse buttons 4 and 5) | go back and forward |

In the work tree a [language server](#language-servers) answers when one is installed, and in a pull request when you [start one on its code](review.md#a-language-server-on-the-code). Otherwise definitions and references are searched for by name, at any revision. The status bar and the list then say `by name`, and why. Implementations, types, and callers need a server.

Several places are listed in a picker over the code, by file, with the lines around the chosen one beside them. A click goes to one and keeps the picker open, `enter` goes there and closes it. A definition in a library opens its file read-only.

The other places of the name at the cursor are filled in the file. The path over a file names the declarations the cursor is in; click one to go to it.

### Find and replace everywhere

`secondary-p` starts with the selected text, else your last search, else the word at the cursor. As you type it lists:

1. the files whose path has every word, then those with each word's letters in order (`lxr` finds `lexer.rs`)
2. the lines that contain the text, by file, from the shown file and those nearest to it first

Each list stops at 500. Lines are listed for the first 8 files, and Show all lists the rest. Case is ignored unless you type a capital. From a diff, `escape` goes back to it.

| Keys | Match |
|------|-------|
| `alt-c` (`cmd-alt-c` on macOS) | the same case |
| `alt-w` (`cmd-alt-w`) | whole words |
| `alt-r` (`cmd-alt-r`) | a regular expression |

The box after `in` limits it, with commas between: `src` is any folder of that name, `/src` the one at the root, `*.rs` files by name, and `!*.snap` leaves files out. Find in Folder... in the file tree's right-click menu fills it.

Edit > Replace Everywhere... (`secondary-shift-h`) adds a box for the new text, in which `$1` and `${name}` are the groups of a regular expression. `enter`, or Preview, shows the changes as a diff with a checkbox per file, and Replace writes them. Undo takes back all of it or one file. Save files with unsaved edits first.

### Links in code

A web address in a file, a diff, or a job's log opens with `secondary-click` or `f12`: in the app when the app shows such a page, else in the browser. `#12`, `owner/name#12`, and commit hashes in a commit's message are links too, as are tickets of another tracker (`PROJ-12`) once `[tickets]` in the [settings](settings.md) has their page.

Go > Open in GitHub (`ctrl-shift-b`, `cmd-ctrl-b` on macOS) opens the selected lines on GitHub at the shown revision's commit, or `HEAD`'s for the work tree. Copy GitHub Link copies that link. The repository is the remote `upstream`, else `origin`. A bar says so when no branch there has the commit.

## Read a file

- **Changed lines** since the last commit are marked beside the line numbers and the scrollbar: added green, changed blue, and a red wedge where lines were removed. Click a mark for the lines that were there. `f7` and `shift-f7` go through them. A file over 1 MiB, or not yet committed, has no marks.
- **Blame and history**: see [Who changed a line](git.md#who-changed-a-line).
- **Markdown** files show drawn with `secondary-shift-v` (View > Preview Markdown), or as text again. Links to files of the repository open in the tab. The README a repository opens on is drawn.
- **Images** up to 20 MB are drawn. An SVG file opens as text, and Show Image draws it.
- **Long lines** are wrapped, except in a file over 5,000 lines or 1 MiB. `alt-z` (`cmd-alt-z` on macOS) turns that on or off for the file, and `wrap_lines` in the settings for all. A file with a line of more than 256 KB, as minified JSON is, is shown once you choose Show Anyway: each key takes seconds there.
- **Hidden characters**, which are not drawn or reorder the code around them ("Trojan Source"), show as a filled box in diffs and conflicts. A file that has some says so in a bar over it, with a button that goes to the next one. In a file's name each shows as its number, `[U+202E]`, and so does a line break. It can be typed so when the file is renamed.
- **A file that is not text** says so, with buttons to open it on GitHub or show it in the file tree.
- **The status bar** has the cursor's position (click it to go to a line), the language, its server, and the line ending.

## Edit a file

Files of the work tree can be edited. Other revisions are read-only.

| Keys | Do |
|------|----|
| `secondary-s`, `secondary-k s` | save the file, save all |
| `secondary-f`, `ctrl-h` (`cmd-alt-f` on macOS) | [find, replace in the file](#find-and-replace-in-a-file) |
| `f2` | rename the identifier everywhere |
| `secondary-.` | list the fixes and refactorings at the cursor (Code Actions) |
| `secondary-shift-i` | format the file |
| `secondary-k e` | open it in [your own editor](settings.md#your-editor) |
| `secondary-k t` | open a terminal at the repository |
| `secondary-/` | comment the cursor's line or the selected ones out, or back in when all are |
| `alt-up`, `alt-down` | move them |
| `ctrl-alt-shift-up`, `ctrl-alt-shift-down` (`alt-shift-up`, `alt-shift-down` on macOS) | copy them above or below |
| `secondary-shift-k` | delete them |
| `shift-alt-up`, `shift-alt-down` (`cmd-alt-up`, `cmd-alt-down` on macOS), or alt-click | add a cursor on the line above or below, or where you click; `escape` leaves one |

Rename, code actions, and formatting come from the [language server](#language-servers). Rename changes the shown file and writes the others. Undoing it in the shown file takes it back in all of them. It is refused while one of them has unsaved edits in another tab or window. Code actions that run a command in the server are not listed. Formatting is one edit, and is not saved.

Tab and `enter` indent as the file does, with tabs or by its number of spaces. Typing `(`, `[`, `{`, or a quote adds the closing one, unless `close_brackets` is `false` in the [settings](settings.md); a closing bracket typed on a line of its own moves to the indentation of the line that opens it.

With nothing selected, cut and copy take the cursor's whole line, and pasting puts it above the cursor's line. Dragging with alt and shift held selects a block of columns, with a cursor on each line. Typing, pasting, and the keys for lines work at every cursor; with as many lines copied as there are cursors, each gets one.

A file without unsaved edits follows changes made on disk, and undo brings the text before them back. One with unsaved edits keeps them, also while you go to other files, is not opened in a second tab, and is saved over a change made on disk only when you save twice.

When a file with unsaved edits changes on disk, a bar over it stays until one of the two gives way:

| Button | Does |
|--------|------|
| Merge | puts what changed on disk into your text, still to be saved. When both changed the same lines it does nothing and says so |
| Compare | shows a diff from the file on disk to your text |
| Reload | drops your edits, after asking |
| Keep Mine | saves over the file on disk |

A file deleted while open keeps its text, and saving writes it again. After a crash the unsaved edits of files up to 1 MiB are back once the file is opened, and the status bar says so. Closing a tab or window with unsaved edits offers Save, Discard, and Cancel.

[Vim mode](vim.md) (`vim = true` in the settings) makes files and diffs take vim's keys.

### Find and replace in a file

`secondary-f` opens a bar over the text, starting with what is selected. As you type, the cursor goes to the next match, every match is filled, and the bar says which of how many it is at. `escape` closes it with the match selected.

| Keys | Do |
|------|----|
| `enter`, `shift-enter` | go to the next or previous match; `f3` and `shift-f3` do with the bar closed too |
| `alt-c`, `alt-w`, `alt-r` (`cmd-alt-c`, `cmd-alt-w`, `cmd-alt-r` on macOS) | match the same case, whole words, or a regular expression |
| `ctrl-h` (`cmd-alt-f` on macOS) | add the box for what replaces the match; `tab` goes from one box to the other |
| `enter` in that box | replace the match and go to the next |
| `secondary-enter` in it, or Replace All | replace them all, in one step to undo |

## Language servers

Showing a file of the work tree starts its language's server, if it is installed and on `PATH`:

| Language | Server | Installed with |
| --- | --- | --- |
| Rust | `rust-analyzer` | `rustup component add rust-analyzer` |
| Go | `gopls` | `go install golang.org/x/tools/gopls@latest` |
| Python | `pyright-langserver --stdio` | `npm install -g pyright` |
| TypeScript, JavaScript | `typescript-language-server --stdio` | `npm install -g typescript-language-server typescript` |
| C, C++ | `clangd` | the system's package manager |

When it is not installed, a bar offers to install it, to copy the command, or not to ask again for that server. `[lsp]` in the [settings](settings.md#language-servers) names other commands and turns servers off.

Problems (errors and warnings) are underlined as you edit, in files and in work tree diffs. The mouse on one shows its text in a box, and the line over the status bar shows the one at the cursor. The file tree and the list of changed files count each file's.

| Keys | Do |
|------|----|
| `f8`, `shift-f8` | go to the next or previous problem, across files (in a diff `alt-f8`, `alt-shift-f8`) |
| `secondary-shift-m` | list the problems of the work tree, by file |

The status bar names the server and says whether it is starting, busy (e.g. indexing), running, in trouble (e.g. rust-analyzer could not load the project), failed, or stopped. Click it, or View > Restart Language Server, to start another. While a server starts or indexes, or when it has found nothing within 5 seconds, definitions and references are searched for by name. One that stops is started again, at most 3 times in 5 minutes. Servers run until the app quits and see unsaved edits.

## Highlights and annotations

A highlight marks lines or characters, with a style (focus, info, warning, error, added, removed). An annotation is a highlight with a Markdown note, drawn below its lines. They show in files and in diffs.

![A file with lines 9 to 12 highlighted and the highlight's number beside them](images/code.png)

- **Yours**: `alt-h` highlights the selected lines, or takes that off, and `alt-shift-h` adds a note (`cmd-ctrl-h` and `cmd-ctrl-shift-h` on macOS). They have a dot beside the line number and last between runs. They follow your edits, and are found again by their first line after another program changes the file. Go > Go to Highlight... lists the repository's.
- **An agent's**: its number is beside the line number. See [Working with an agent](agents.md).

Activity in the side panel lists your highlights, to go to, note, or remove, and under them what you and the agent did: highlights, comments, viewed files, reviews, and what became of its questions, tours, patches, and findings, with "not read yet" on a result the agent has not read. `alt-]` and `alt-[` (`cmd-alt-]` and `cmd-alt-[` on macOS) step through it. An entry whose tab you closed opens it again.

## Review snapshots

Review > Mark Work Tree Reviewed (`secondary-alt-r`) records the work tree as you read it. Review > Changes Since Reviewed, or `detente diff reviewed`, then shows only what changed after that, e.g. what an agent did since you last looked. Marking again starts that diff over.

## Panes and tabs

A window is split into panes, and each pane holds tabs.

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
| Hide or show the file tree, the side panel | `secondary-b`, `secondary-alt-b` |

Splitting moves the shown tab to the new pane. A file that is the pane's only tab shows in both, to read two places of it. Closing a pane goes to the one used before it.

The [command palette](#command-palette) also has Split File Right and Split File Down, which show the file in both, Focus Pane Left, Right, Above, and Below, and Show Previous, for what was shown before. [Vim mode](vim.md#tabs-panes-and-commands) has keys for them, and the [settings](settings.md) can give them others.

Drag a tab onto another to put it before that one, onto a pane to put it last, or onto the right or bottom quarter of a pane to split it. `escape` dismisses what the bar at the window's foot says. The right-click menu of a tab closes others, and copies its path, or the link, number, or branch of a pull request.

A repository opened again shows the panes and tabs its window had, when it was opened as a folder (not on a file, and not by an agent). Files open on the line you were at. Unsaved edits and conflict views are not kept. With `restore_tabs = false` in the [settings](settings.md) it opens on the changes instead.

## File tree

The left column lists the repository's files, without those git ignores, or the files of the revision shown. Its header has the branch, the commits to [push and pull](git.md#fetch-pull-and-push), and a merge or rebase in progress.

- **Marks**: `M` modified, `A` added, `?` untracked, `R` renamed, `D` deleted, `U` unmerged. A deleted file shows its diff on a click.
- **Header buttons**: show the open file, open or close every directory, and list the files again.
- **Right-click a file or directory** to open it to the side, find text in a folder, list the commits that changed it, open it on GitHub, in your editor, or in the system's file manager, or copy its path.
- **Change files** from the same menu, or the File menu: New File, New Folder, Rename (`f2`), Duplicate, and Move to Trash (`delete`), which asks first. Drag a row onto a directory to move it there. Nothing is staged or written over, open tabs follow, and a file with unsaved edits is not moved.
- **Keys**: `secondary-shift-e` gives the tree the keys. `up` and `down` move, `right` and `left` open and close directories, `enter` shows a file, and `escape` goes back.

## Links

File > Open Link... (`secondary-k secondary-l`) and the command palette open links to a pull request, an issue, an [Actions run](review.md#github-actions-runs), a commit, a comparison (`/compare/v1...v2`), a file, or a repository on GitHub, and `OWNER/NAME#N`, or `#N` for the repository shown. A link to a comment or a review opens at it.

`detente://` links open in the app from a browser or another program. On Linux that needs [`detente install-desktop`](install.md#linux-applications-menu), and on macOS `Detente.app`.

| Link | Opens |
|------|-------|
| `detente://pr/OWNER/NAME/N` | a pull request |
| `detente://issue/OWNER/NAME/N` | an issue |
| `detente://run/OWNER/NAME/ID` | an Actions run |
| `detente://commit/OWNER/NAME/SHA` | a commit |
| `detente://open?repo=OWNER/NAME&compare=A...B` | a comparison |
| `detente://open?repo=OWNER/NAME&path=PATH&line=N` | a file, with `line=N-M` for lines and `rev=REV` for a revision; without `path`, the repository |

The first two take a comment's place after them, as GitHub's do (`#issuecomment-N`, `#pullrequestreview-N`, `#discussion_rN`).

A link opens from a folder that has its repository: one opened lately, or a clone in `~/src`. With none, an issue and a run open all the same, and for anything else the window offers to clone it. A file at a revision that is not fetched shows as it is in the work tree, and says so.

## Command palette

`secondary-shift-p` (View > Command Palette...) lists every command that can be run in the view, with its menu and its key, and says below the list what the chosen one does. The last five run come first. Type to filter by name (`clos tab`), by menu (`git`), or by a word of what it does (`dark`). The settings are found from here too. In a diff, `?` opens it.

After the start of a key sequence (`secondary-k`, or in vim mode `g`, `ctrl-w`, `]`), a box at the bottom right shows what can follow. [Key bindings](keys.md) (Help > Key Bindings) lists every default, and the [settings](settings.md#key-bindings) change them.
