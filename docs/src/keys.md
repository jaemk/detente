# Key bindings

<!-- Written by `DETENTE_BLESS=1 cargo test -p detente-gui --test keys`; edit `key_bindings_for` in crates/detente-gui/src/lib.rs and vim's in vim.rs instead. -->

Every default binding, by the key context it applies in. `secondary` is Cmd on macOS and Ctrl elsewhere; `A / B` is A on macOS and B elsewhere. The [command palette](views.md#command-palette) shows the keys in effect, and [settings](settings.md#key-bindings) change them. The actions [without keys](#without-keys) are last.

## `global`

| Keys | Action | Does |
|------|--------|------|
| `secondary-q` | `Quit` | Quit the application. |
| `secondary-shift-n` | `NewWindow` | Open an empty workspace window. |
| `secondary-,` | `ShowSettings` | Show the settings in a tab, as switches and lists over the settings file. |
| `secondary-=` | `ZoomIn` | Make the text larger in every window, until the app quits. |
| `secondary--` | `ZoomOut` | Make the text smaller in every window, until the app quits. |
| `secondary-0` | `ResetZoom` | Show the text at the sizes the settings give. |

## `Conflicts`

| Keys | Action | Does |
|------|--------|------|
| `secondary-shift-m` | `MagicWand` | Settle every conflict that merges cleanly word by word. |
| `f7` | `NextConflict` | Go to the next open conflict, across files. |
| `alt-down` | `NextConflict` | Go to the next open conflict, across files. |
| `shift-f7` | `PreviousConflict` | Go to the previous open conflict, across files. |
| `alt-up` | `PreviousConflict` | Go to the previous open conflict, across files. |
| `shift-n` | `NextAnyConflict` | Go to the next conflict, settled ones too. |
| `shift-p` | `PreviousAnyConflict` | Go to the previous conflict, settled ones too. |
| `secondary-z` | `UndoChoice` | Undo the last choice made in the conflict view. |
| `alt-left` | `AcceptOurs` | Resolve the current conflict with our side. |
| `alt-right` | `AcceptTheirs` | Resolve the current conflict with their side. |
| `alt-shift-left` | `AcceptOursThenTheirs` | Resolve the current conflict with our side, then theirs. |
| `alt-shift-right` | `AcceptTheirsThenOurs` | Resolve the current conflict with their side, then ours. |
| `alt-b` | `AcceptBase` | Resolve the current conflict with the merge base. |
| `alt-shift-b` | `ToggleBase` | Show or hide the merge base as a column of the conflict view. |
| `alt-backspace` | `Reopen` | Reopen the current conflict. |
| `secondary-s` | `MarkResolved` | Write and stage the shown file when it has no open conflicts. |
| `secondary-]` | `GoForward` | Go forward to the location gone back from. |
| `alt-cmd-right / ctrl-alt-right` | `GoForward` | Go forward to the location gone back from. |
| `enter` | `EditResult` | Edit the current conflict's result. |
| `shift-enter` | `EditWholeResult` | Edit the shown file's whole result, open conflicts with their markers. |
| `down` | `LineDown` | Move a diff's cursor down a line, or scroll the conflicts. |
| `up` | `LineUp` | Move a diff's cursor up a line, or scroll the conflicts. |
| `pagedown` | `PageDown` | Move a diff's cursor down a page, or scroll the conflicts. |
| `pageup` | `PageUp` | Move a diff's cursor up a page, or scroll the conflicts. |
| `home` | `vim::FileStart` | Move to the first line, or the count's (`gg`). |
| `end` | `vim::FileEnd` | Move to the last line, or the count's (`G`). |
| `f12` | `input::GoToDefinition` | Go to the definition of the name at the cursor. |
| `shift-f12` | `FindReferences` | List the references to the identifier at the cursor. |
| `alt-f12` | `PeekDefinition` | Show the definition of the identifier at the cursor below its line, without leaving the view. |
| `secondary-f` | `FindInConflicts` | Find text in the shown file across the conflict view's columns. |
| `f3` | `FindNext` | Go to the next match of what was found last in the shown file or diff, wrapping. |
| `shift-f3` | `FindPrevious` | Go to the previous match of what was found last in the shown file or diff, wrapping. |

## `ConflictsEnded`

| Keys | Action | Does |
|------|--------|------|
| `enter` | `Confirm` | Take the highlighted item of a picker or list, or answer yes to a question. |

## `ResultEditor`

| Keys | Action | Does |
|------|--------|------|
| `alt-enter` | `ApplyEdit` | Resolve the current conflict with the edited result. |

## `Code`

| Keys | Action | Does |
|------|--------|------|
| `f12` | `input::GoToDefinition` | Go to the definition of the name at the cursor. |
| `alt-cmd-left / ctrl-alt-left` | `GoBack` | Go back to the previous location. |
| `alt-cmd-right / ctrl-alt-right` | `GoForward` | Go forward to the location gone back from. |
| `secondary-[` | `GoBack` | Go back to the previous location. |
| `secondary-]` | `GoForward` | Go forward to the location gone back from. |
| `shift-f12` | `FindReferences` | List the references to the identifier at the cursor. |
| `ctrl-f12` | `GoToImplementation` | List where the identifier at the cursor is implemented. |
| `alt-f12` | `PeekDefinition` | Show the definition of the identifier at the cursor below its line, without leaving the view. |
| `secondary-/` | `ToggleComment` | Comment the lines the cursors or selections are in, or take the comments out when all of them are commented. |
| `alt-up` | `MoveLinesUp` | Move the lines the cursors or selections are in up by one. |
| `alt-down` | `MoveLinesDown` | Move the lines the cursors or selections are in down by one. |
| `alt-shift-up / ctrl-alt-shift-up` | `DuplicateLinesUp` | Put a copy of the lines the cursors or selections are in above them, and go to it. |
| `alt-shift-down / ctrl-alt-shift-down` | `DuplicateLinesDown` | Put a copy of the lines the cursors or selections are in below them, and go to it. |
| `secondary-shift-k` | `DeleteLines` | Delete the lines the cursors or selections are in. |
| `f7` | `NextChange` | Go to the next change: of a diff, across files, or in a work tree file, of its changes from HEAD. |
| `shift-f7` | `PreviousChange` | Go to the previous change. |
| `f8` | `NextProblem` | Go to the next error or warning the language servers reported, across the work tree's files, or in a diff, on the shown file's rows. |
| `shift-f8` | `PreviousProblem` | Go to the previous error or warning. |
| `secondary-shift-m` | `Problems` | List the errors and warnings the work tree's language servers reported, by file. |
| `secondary-k secondary-i` | `input::ShowHover` | Show the type and the documentation of the name at the cursor. |
| `secondary-shift-f` | `FindEverywhere` | Search the files and lines of the repository as one types, listing the results in a picker. |
| `secondary-shift-o` | `Outline` | List the shown file's declarations, or a Markdown file's headings, in a picker, filtered as one types. |
| `secondary-t` | `GoToSymbol` | List the repository's declarations whose name holds what is typed, in a picker: the language servers' workspace symbols, else those found by name. |
| `f2` | `Rename` | Ask for a new name for the identifier at the cursor and rename it everywhere the file's language server finds it. |
| `secondary-.` | `CodeActions` | List the edits the file's language server offers at the cursor or for the selection, such as quick fixes, in a picker; picking one makes it. |
| `secondary-shift-i` | `FormatDocument` | Lay out the shown work tree file as its language server's formatter does. |
| `secondary-s` | `Save` | Write the shown file to the work tree. |
| `alt-cmd-z / alt-z` | `ToggleWrap` | Soft wrap the shown file's lines, or stop wrapping them. |
| `secondary-shift-v` | `TogglePreview` | Draw the shown Markdown file, or show its text again. |
| `ctrl-g` | `GoToLine` | Ask for a line number, or LINE:COLUMN, and go there in the shown file. |
| `f3` | `FindNext` | Go to the next match of what was found last in the shown file or diff, wrapping. |
| `shift-f3` | `FindPrevious` | Go to the previous match of what was found last in the shown file or diff, wrapping. |

## `Code > Input`

| Keys | Action | Does |
|------|--------|------|
| `secondary-[` | `GoBack` | Go back to the previous location. |
| `secondary-]` | `GoForward` | Go forward to the location gone back from. |
| `secondary-shift-f` | `FindEverywhere` | Search the files and lines of the repository as one types, listing the results in a picker. |
| `alt-cmd-f / ctrl-h` | `input::Replace` | Find and replace in the shown file. |
| `secondary-.` | `CodeActions` | List the edits the file's language server offers at the cursor or for the selection, such as quick fixes, in a picker; picking one makes it. |

## `CodeFind`

| Keys | Action | Does |
|------|--------|------|
| `escape` | `Cancel` | Close a picker, or leave a list. |
| `alt-cmd-c / alt-c` | `MatchCase` | Finding in a file or everywhere matches only the same case, or any again. |
| `alt-cmd-w / alt-w` | `MatchWholeWord` | Finding in a file or everywhere matches only whole words, or any text again. |
| `alt-cmd-r / alt-r` | `MatchExpression` | Finding in a file or everywhere reads the text as a regular expression, or as it is again. |

## `Picker`

| Keys | Action | Does |
|------|--------|------|
| `up` | `SelectPrevious` | Highlight the previous item of a picker or list. |
| `down` | `SelectNext` | Highlight the next item of a picker or list. |
| `enter` | `Confirm` | Take the highlighted item of a picker or list, or answer yes to a question. |
| `escape` | `Cancel` | Close a picker, or leave a list. |
| `alt-cmd-c / alt-c` | `MatchCase` | Finding in a file or everywhere matches only the same case, or any again. |
| `alt-cmd-w / alt-w` | `MatchWholeWord` | Finding in a file or everywhere matches only whole words, or any text again. |
| `alt-cmd-r / alt-r` | `MatchExpression` | Finding in a file or everywhere reads the text as a regular expression, or as it is again. |

## `Question`

| Keys | Action | Does |
|------|--------|------|
| `left` | `SelectPrevious` | Highlight the previous item of a picker or list. |
| `right` | `SelectNext` | Highlight the next item of a picker or list. |
| `shift-tab` | `SelectPrevious` | Highlight the previous item of a picker or list. |
| `tab` | `SelectNext` | Highlight the next item of a picker or list. |

## `Picker > Input`

| Keys | Action | Does |
|------|--------|------|
| `ctrl-n` | `SelectNext` | Highlight the next item of a picker or list. |
| `ctrl-p` | `SelectPrevious` | Highlight the previous item of a picker or list. |

## `CommitGraph`

| Keys | Action | Does |
|------|--------|------|
| `up` | `SelectPrevious` | Highlight the previous item of a picker or list. |
| `down` | `SelectNext` | Highlight the next item of a picker or list. |
| `enter` | `Confirm` | Take the highlighted item of a picker or list, or answer yes to a question. |
| `escape` | `Cancel` | Close a picker, or leave a list. |
| `shift-f10` | `OpenCommitMenu` | Open the menu of the commit chosen in the commit graph. |
| `menu` | `OpenCommitMenu` | Open the menu of the commit chosen in the commit graph. |
| `secondary-f` | `SearchCommits` | Search the commit graph's commits. |

## `Settings`

| Keys | Action | Does |
|------|--------|------|
| `secondary-f` | `FindSetting` | Type what to find a setting by, in the settings tab. |
| `escape` | `Cancel` | Close a picker, or leave a list. |

## `Update`

| Keys | Action | Does |
|------|--------|------|
| `escape` | `Cancel` | Close a picker, or leave a list. |

## `TestRun`

| Keys | Action | Does |
|------|--------|------|
| `up` | `SelectPrevious` | Highlight the previous item of a picker or list. |
| `down` | `SelectNext` | Highlight the next item of a picker or list. |
| `enter` | `Confirm` | Take the highlighted item of a picker or list, or answer yes to a question. |

## `Rebase`

| Keys | Action | Does |
|------|--------|------|
| `up` | `SelectPrevious` | Highlight the previous item of a picker or list. |
| `down` | `SelectNext` | Highlight the next item of a picker or list. |
| `enter` | `Confirm` | Take the highlighted item of a picker or list, or answer yes to a question. |
| `escape` | `Cancel` | Close a picker, or leave a list. |
| `p` | `PickCommit` | Take the selected commit of a rebase as it is. |
| `r` | `RewordCommit` | Write another message for the selected commit of a rebase. |
| `s` | `SquashCommit` | Add the selected commit of a rebase to the one before, with both messages. |
| `f` | `FixupCommit` | Add the selected commit of a rebase to the one before, dropping its message. |
| `d` | `DropCommit` | Leave the selected commit out of a rebase. |
| `b` | `MoveBranches` | Move the other branches at the commits of a rebase along, or leave them where they are. |
| `alt-up` | `MoveCommitUp` | Move the selected commit of a rebase before the one over it. |
| `alt-down` | `MoveCommitDown` | Move the selected commit of a rebase after the one under it. |
| `secondary-enter` | `StartRebase` | Rebase the commits as they are listed. |

## `Diff`

| Keys | Action | Does |
|------|--------|------|
| `f7` | `NextChange` | Go to the next change: of a diff, across files, or in a work tree file, of its changes from HEAD. |
| `alt-down` | `NextChange` | Go to the next change: of a diff, across files, or in a work tree file, of its changes from HEAD. |
| `shift-f7` | `PreviousChange` | Go to the previous change. |
| `alt-up` | `PreviousChange` | Go to the previous change. |
| `alt-shift-down` | `NextDeclaration` | Go to the next declaration a diff changes, across files. |
| `alt-shift-up` | `PreviousDeclaration` | Go to the previous declaration a diff changes, across files. |
| `secondary-shift-o` | `ChangedDeclarations` | List the functions, types, and other declarations a diff changes, in all of its files, in a picker. |
| `f6` | `NextComment` | Go to a pull request's next unresolved thread, across files, or only to those that wait for you while those are listed. |
| `shift-f6` | `PreviousComment` | Go to a pull request's previous unresolved thread, across files. |
| `f4` | `NextCommit` | Go to the next commit from a commit's diff, or a pull request's to its next one. |
| `shift-f4` | `PreviousCommit` | Go to the previous commit from a commit's diff, or a pull request's to its last one. |
| `down` | `LineDown` | Move a diff's cursor down a line, or scroll the conflicts. |
| `up` | `LineUp` | Move a diff's cursor up a line, or scroll the conflicts. |
| `pagedown` | `PageDown` | Move a diff's cursor down a page, or scroll the conflicts. |
| `pageup` | `PageUp` | Move a diff's cursor up a page, or scroll the conflicts. |
| `f8` | `NextFile` | Show the next file of a diff. |
| `shift-f8` | `PreviousFile` | Show the previous file of a diff. |
| `alt-f8` | `NextProblem` | Go to the next error or warning the language servers reported, across the work tree's files, or in a diff, on the shown file's rows. |
| `alt-shift-f8` | `PreviousProblem` | Go to the previous error or warning. |
| `f5` | `RefreshPull` | Read the shown pull request from GitHub again, or what another diff is of. |
| `secondary-r` | `RefreshPull` | Read the shown pull request from GitHub again, or what another diff is of. |
| `f12` | `OpenInCode` | Show the definitions of the identifier at a diff's caret, or without one the line its cursor is on in a code view, at its revision. |
| `shift-f12` | `FindReferences` | List the references to the identifier at the cursor. |
| `alt-f12` | `PeekDefinition` | Show the definition of the identifier at the cursor below its line, without leaving the view. |
| `secondary-k secondary-i` | `input::ShowHover` | Show the type and the documentation of the name at the cursor. |
| `ctrl-f12` | `GoToImplementation` | List where the identifier at the cursor is implemented. |
| `left` | `CaretLeft` | Move a diff's caret a character left in the cursor's line. |
| `right` | `CaretRight` | Move a diff's caret a character right in the cursor's line. |
| `shift-down` | `ExtendDown` | Move a diff's cursor down a line, selecting the lines it passes. |
| `shift-up` | `ExtendUp` | Move a diff's cursor up a line, selecting the lines it passes. |
| `secondary-shift-enter` | `FinishReview` | Open the box submitting or discarding the pull request review. |
| `escape` | `ClearSelection` | Clear a diff's selection. |
| `secondary-c` | `CopyRows` | Copy a diff's selected rows, or the cursor's row, to the clipboard. |
| `secondary-f` | `FindInDiff` | Find text in the shown file of a diff, filling each match. |
| `f3` | `FindNext` | Go to the next match of what was found last in the shown file or diff, wrapping. |
| `shift-f3` | `FindPrevious` | Go to the previous match of what was found last in the shown file or diff, wrapping. |

## `DiffRows`

| Keys | Action | Does |
|------|--------|------|
| `alt-v` | `ToggleViewed` | Mark the shown file of a pull request or work tree diff viewed, or unviewed when it is. |
| `alt-shift-v` | `MarkViewedAndNext` | Mark the shown file of a pull request or work tree diff viewed and show the next one not viewed. |
| `alt-x` | `MarkChangeRead` | Mark the change at a diff's cursor, or those selected, read, and go to the file's next one that is not; after its last, mark the file viewed and show the next one not viewed. |
| `alt-i` | `ToggleStaged` | Stage the selected changed lines of a work tree diff, or the change its cursor is in; unstage them when they are. |
| `alt-shift-i` | `ToggleFileStaged` | Stage the shown file of a work tree diff, or unstage it when it is. |
| `alt-backspace` | `DiscardLines` | Ask to put the selected changed lines of a work tree diff, or the change its cursor is in, back as `HEAD` has them. |
| `alt-shift-backspace` | `PutBackDiscarded` | Put back what was discarded last in a work tree diff, then what was before it. |
| `enter` | `Confirm` | Take the highlighted item of a picker or list, or answer yes to a question. |
| `alt-m` | `WriteCommit` | Go to the box the message of a commit is written in, in the changes since `HEAD`. |
| `alt-s` | `ToggleSplit` | Show a diff's old and new versions side by side, or unified again. |
| `alt-a` | `ToggleAllFiles` | Show every file of a diff in one scroll, or one file at a time again. |
| `alt-w` | `ToggleWhitespace` | Leave lines that differ only in whitespace out of a diff, or show them again. |
| `alt-c` | `NewComment` | Open the box for a new comment on a diff's selected lines: a pull request's, else one for the agent. |
| `space` | `NextChange` | Go to the next change: of a diff, across files, or in a work tree file, of its changes from HEAD. |
| `shift-space` | `PreviousChange` | Go to the previous change. |
| `t` | `FilterFiles` | Type in the box that filters a diff's changed files. |
| `v` | `MarkViewedAndNext` | Mark the shown file of a pull request or work tree diff viewed and show the next one not viewed. |
| `x` | `MarkChangeRead` | Mark the change at a diff's cursor, or those selected, read, and go to the file's next one that is not; after its last, mark the file viewed and show the next one not viewed. |
| `m` | `FollowMove` | Go from code that a diff moves to where it was, or from there to where it is. |
| `c` | `NewComment` | Open the box for a new comment on a diff's selected lines: a pull request's, else one for the agent. |
| `r` | `ReplyToThread` | Reply to the pull request thread at a diff's cursor. |
| `shift-r` | `ResolveThread` | Resolve the pull request thread at a diff's cursor, or unresolve it. |
| `e` | `ResolveThread` | Resolve the pull request thread at a diff's cursor, or unresolve it. |
| `a` | `ApprovePull` | Open the box submitting the pull request review with Approve leading, so that `secondary-enter` approves. |
| `?` | `CommandPalette` | List the actions the focused view can take, with their keys, to run one by typing its name. |

## `DiffFind`

| Keys | Action | Does |
|------|--------|------|
| `escape` | `Cancel` | Close a picker, or leave a list. |
| `f3` | `FindNext` | Go to the next match of what was found last in the shown file or diff, wrapping. |
| `shift-f3` | `FindPrevious` | Go to the previous match of what was found last in the shown file or diff, wrapping. |
| `alt-cmd-c / alt-c` | `MatchCase` | Finding in a file or everywhere matches only the same case, or any again. |
| `alt-cmd-w / alt-w` | `MatchWholeWord` | Finding in a file or everywhere matches only whole words, or any text again. |
| `alt-cmd-r / alt-r` | `MatchExpression` | Finding in a file or everywhere reads the text as a regular expression, or as it is again. |

## `DiffFind > Input`

| Keys | Action | Does |
|------|--------|------|
| `shift-enter` | `FindPrevious` | Go to the previous match of what was found last in the shown file or diff, wrapping. |

## `Workspace`

| Keys | Action | Does |
|------|--------|------|
| `f4` | `NextResult` | Go to the next of the places last listed, once the list is closed: definitions, references, implementations, or callers, or the lines Find Everywhere found. |
| `shift-f4` | `PreviousResult` | Go to the previous of the places last listed. |
| `f9` | `NextStep` | Go to the next step of the tour under way, or end it at the last. |
| `shift-f9` | `PreviousStep` | Go to the previous step of the tour under way. |
| `f10` | `NextFinding` | Select the next finding, in the list's order. |
| `shift-f10` | `PreviousFinding` | Select the previous finding. |
| `alt-cmd-a / ctrl-alt-a` | `AcceptFinding` | Accept the selected finding, or reopen it when accepted; in a tour, agree with its step. |
| `alt-cmd-d / ctrl-alt-d` | `DismissFinding` | Dismiss the selected finding, or reopen it when dismissed; in a tour, dismiss its step. |
| `alt-cmd-b / ctrl-alt-b` | `ToggleSidePanel` | Hide the side panel, or show it again. |
| `secondary-b` | `ToggleFileTree` | Collapse the file tree to a strip, or show it again. |
| `ctrl-cmd-b / ctrl-shift-b` | `OpenInGitHub` | Open the selected lines (the cursor's when nothing is selected) of the focused view's file on GitHub, at the shown revision's commit, or `HEAD`'s for the work tree. |
| `secondary-shift-e` | `FocusFileTree` | Give the file tree the keys, at the shown file. |
| `secondary-shift-p` | `CommandPalette` | List the actions the focused view can take, with their keys, to run one by typing its name. |
| `secondary-shift-f` | `FindEverywhere` | Search the files and lines of the repository as one types, listing the results in a picker. |
| `secondary-p` | `FindEverywhere` | Search the files and lines of the repository as one types, listing the results in a picker. |
| `secondary-shift-h` | `ReplaceEverywhere` | Replace text in the files of the work tree: type both, then choose the files in a diff of the changes. |
| `secondary-t` | `GoToSymbol` | List the repository's declarations whose name holds what is typed, in a picker: the language servers' workspace symbols, else those found by name. |
| `secondary-o` | `OpenFile` | Choose a file in the system's dialog and show it, in this window. |
| `secondary-k secondary-o` | `OpenFolder` | Choose a folder in the system's dialog and open its repository as `detente PATH` does, in this window. |
| `secondary-k secondary-l` | `OpenLink` | Open a link to a pull request, a file, or a repository, typed or pasted: GitHub's, or detente's own. |
| `secondary-shift-m` | `Problems` | List the errors and warnings the work tree's language servers reported, by file. |
| `alt-cmd-] / alt-]` | `NextActivity` | Go to the next entry of the activity list. |
| `alt-cmd-[ / alt-[` | `PreviousActivity` | Go to the previous entry of the activity list. |
| `alt-cmd-m / ctrl-alt-m` | `MessageAgent` | Write a message to the agent with the selection. |
| `alt-cmd-p / ctrl-alt-p` | `ListPulls` | List the shown repository's pull requests, bring the list to the front, or close the one in front. |
| `alt-cmd-n / ctrl-alt-n` | `NextReview` | Open the next pull request that asks for your review, then those pushed to since you reviewed them. |
| `alt-cmd-o / ctrl-alt-o` | `ListIssues` | List the shown repository's issues, or close the list. |
| `alt-cmd-u / ctrl-alt-u` | `ListRuns` | List the shown repository's GitHub Actions runs, or close the list. |
| `secondary-shift-r` | `RunTestHere` | Run the test at the cursor, else those of its file, in a tab; in the tab, that one again. |
| `alt-cmd-r / ctrl-alt-r` | `MarkReviewed` | Record the shown repository's work tree as reviewed. |
| `alt-cmd-s / ctrl-alt-s` | `SwitchBranch` | List the shown repository's branches to switch to one, or make one of the name typed. |
| `alt-cmd-g / ctrl-alt-g` | `ShowGraph` | Show the shown repository's commit graph. |
| `ctrl-shift-g` | `ShowChanges` | Show what changed in the shown repository's work tree since `HEAD`. |
| `ctrl-cmd-h / alt-h` | `ToggleHighlight` | Highlight the selected lines as the user's, or remove that highlight. |
| `ctrl-cmd-shift-h / alt-shift-h` | `NoteLines` | Highlight the selected lines as the user's with a note, or change its note. |
| `ctrl-cmd-g / alt-g` | `GoToAgent` | Go where the agent moved while its moves were held. |
| `secondary-[` | `GoBack` | Go back to the previous location. |
| `secondary-]` | `GoForward` | Go forward to the location gone back from. |
| `alt-cmd-left / ctrl-alt-left` | `GoBack` | Go back to the previous location. |
| `alt-cmd-right / ctrl-alt-right` | `GoForward` | Go forward to the location gone back from. |
| `secondary-w` | `CloseTab` | Close the focused pane's shown tab. |
| `secondary-shift-t` | `ReopenTab` | Open the tab closed last again, where it was. |
| `secondary-e` | `GoToRecent` | List what this window showed, last first, to go to one; again, choose the next. |
| `secondary-k s` | `SaveAll` | Write every file with unsaved edits to the work tree. |
| `secondary-k e` | `OpenInEditor` | Open the shown work tree file in the editor of the settings (`$VISUAL` or `$EDITOR`), at the cursor's line. |
| `secondary-k t` | `OpenTerminal` | Open a terminal at the shown repository. |
| `ctrl-tab` | `NextTab` | Show the focused pane's next tab, wrapping. |
| `ctrl-shift-tab` | `PreviousTab` | Show the focused pane's previous tab, wrapping. |
| `cmd-} / ctrl-pagedown` | `NextTab` | Show the focused pane's next tab, wrapping. |
| `cmd-{ / ctrl-pageup` | `PreviousTab` | Show the focused pane's previous tab, wrapping. |
| `secondary-1` | `ShowTab1` | Show the focused pane's first tab. |
| `secondary-2` | `ShowTab2` | Show the focused pane's second tab. |
| `secondary-3` | `ShowTab3` | Show the focused pane's third tab. |
| `secondary-4` | `ShowTab4` | Show the focused pane's fourth tab. |
| `secondary-5` | `ShowTab5` | Show the focused pane's fifth tab. |
| `secondary-6` | `ShowTab6` | Show the focused pane's sixth tab. |
| `secondary-7` | `ShowTab7` | Show the focused pane's seventh tab. |
| `secondary-8` | `ShowTab8` | Show the focused pane's eighth tab. |
| `secondary-9` | `ShowLastTab` | Show the focused pane's last tab. |
| `secondary-\` | `SplitRight` | Move the focused pane's shown tab into a new pane to the right, or show its only file in both. |
| `alt-cmd-\ / ctrl-alt-\` | `SplitDown` | Move the focused pane's shown tab into a new pane below, or show its only file in both. |
| `secondary-k secondary-right` | `NextPane` | Focus the next pane. |
| `secondary-k secondary-left` | `PreviousPane` | Focus the previous pane. |
| `secondary-k shift-right` | `MoveTabToNextPane` | Move the focused pane's shown tab to the next pane. |
| `secondary-k shift-left` | `MoveTabToPreviousPane` | Move the focused pane's shown tab to the previous pane. |
| `alt-cmd-1 / alt-1` | `ChooseOption1` | Choose the open question's first option. |
| `alt-cmd-2 / alt-2` | `ChooseOption2` | Choose the open question's second option. |
| `alt-cmd-3 / alt-3` | `ChooseOption3` | Choose the open question's third option. |
| `alt-cmd-4 / alt-4` | `ChooseOption4` | Choose the open question's fourth option. |
| `alt-cmd-5 / alt-5` | `ChooseOption5` | Choose the open question's fifth option. |
| `alt-cmd-6 / alt-6` | `ChooseOption6` | Choose the open question's sixth option. |
| `alt-cmd-7 / alt-7` | `ChooseOption7` | Choose the open question's seventh option. |
| `alt-cmd-8 / alt-8` | `ChooseOption8` | Choose the open question's eighth option. |
| `alt-cmd-9 / alt-9` | `ChooseOption9` | Choose the open question's ninth option. |
| `secondary-enter` | `AnswerQuestion` | Answer the open question with the options chosen and the text written. |

## `FileTree`

| Keys | Action | Does |
|------|--------|------|
| `up` | `SelectPrevious` | Highlight the previous item of a picker or list. |
| `down` | `SelectNext` | Highlight the next item of a picker or list. |
| `right` | `OpenDirectory` | Open the file tree's directory at the cursor, or go into it when open. |
| `left` | `CloseDirectory` | Close the file tree's directory at the cursor, or go to the one holding the row. |
| `enter` | `Confirm` | Take the highlighted item of a picker or list, or answer yes to a question. |
| `escape` | `Cancel` | Close a picker, or leave a list. |
| `f2` | `RenameFile` | Ask for the new path of the file or directory at the file tree's cursor, or of the shown file. |
| `delete` | `TrashFile` | Move the file or directory at the file tree's cursor, or the shown file, to the trash, once confirmed. |
| `secondary-backspace` | `TrashFile` | Move the file or directory at the file tree's cursor, or the shown file, to the trash, once confirmed. |

## `PullList`

| Keys | Action | Does |
|------|--------|------|
| `up` | `SelectPrevious` | Highlight the previous item of a picker or list. |
| `down` | `SelectNext` | Highlight the next item of a picker or list. |
| `enter` | `Confirm` | Take the highlighted item of a picker or list, or answer yes to a question. |
| `escape` | `Cancel` | Close a picker, or leave a list. |

## `Inbox`

| Keys | Action | Does |
|------|--------|------|
| `e` | `FinishNotice` | Take the notification at the inbox's cursor out of it. |

## `PullSearch > Input`

| Keys | Action | Does |
|------|--------|------|
| `down` | `SelectNext` | Highlight the next item of a picker or list. |

## `Workspace && !VimFile`

| Keys | Action | Does |
|------|--------|------|
| `escape` | `DismissNotice` | Dismiss what the bar at the window's foot says. |

## `VimNormal`

| Keys | Action | Does |
|------|--------|------|
| `h` | `vim::Left` | Move left in the line (`h`). |
| `j` | `vim::Down` | Move down a line (`j`). |
| `k` | `vim::Up` | Move up a line (`k`). |
| `l` | `vim::Right` | Move right in the line (`l`). |
| `w` | `vim::NextWord` | Move to the next word's start (`w`). |
| `b` | `vim::PreviousWord` | Move to the previous word's start (`b`). |
| `e` | `vim::WordEnd` | Move to the word's end (`e`). |
| `shift-w` | `vim::NextBigWord` | The next run of characters that are not blank (`W`). |
| `shift-b` | `vim::PreviousBigWord` | The start of the previous run of characters that are not blank (`B`). |
| `shift-e` | `vim::BigWordEnd` | The end of a run of characters that are not blank (`E`). |
| `g e` | `vim::WordEndBack` | The end of the previous word (`ge`). |
| `g shift-e` | `vim::BigWordEndBack` | The end of the previous run of characters that are not blank (`gE`). |
| `f` | `vim::FindForward` | The next of the character typed next in the line (`f`). |
| `shift-f` | `vim::FindBackward` | The previous of the character typed next in the line (`F`). |
| `t` | `vim::TillForward` | Before the next of the character typed next in the line (`t`). |
| `shift-t` | `vim::TillBackward` | After the previous of the character typed next in the line (`T`). |
| `;` | `vim::RepeatFind` | Repeat the last `f F t T` (`;`). |
| `,` | `vim::RepeatFindBack` | Repeat the last `f F t T` the other way (`,`). |
| `shift-h` | `vim::ScreenTop` | The first line in view, or the count's from it (`H`). |
| `shift-m` | `vim::ScreenMiddle` | The middle line in view (`M`). |
| `shift-l` | `vim::ScreenBottom` | The last line in view, or the count's before it (`L`). |
| `z z` | `vim::ScrollCursorCenter` | Scroll the cursor's line to the middle of the view (`zz`). |
| `z t` | `vim::ScrollCursorTop` | Scroll the cursor's line to the top of the view (`zt`). |
| `z b` | `vim::ScrollCursorBottom` | Scroll the cursor's line to the bottom of the view (`zb`). |
| `z c` | `vim::CloseFold` | Close the fold around the cursor (`zc`). |
| `z o` | `vim::OpenFold` | Open the fold at the cursor (`zo`). |
| `z a` | `vim::ToggleFold` | Open or close the fold around the cursor (`za`). |
| `z shift-m` | `vim::CloseAllFolds` | Close every fold (`zM`). |
| `z shift-r` | `vim::OpenAllFolds` | Open every fold (`zR`). |
| `0` | `vim::LineStart` | Move to the line's start, or add a 0 to the count (`0`). |
| `^` | `vim::FirstNonBlank` | Move to the line's first character that is not blank (`^`). |
| `$` | `vim::LineEnd` | Move to the line's end (`$`). |
| `g g` | `vim::FileStart` | Move to the first line, or the count's (`gg`). |
| `shift-g` | `vim::FileEnd` | Move to the last line, or the count's (`G`). |
| `}` | `vim::ParagraphForward` | Move to the next empty line (`}`). |
| `{` | `vim::ParagraphBack` | Move to the previous empty line (`{`). |
| `%` | `vim::MatchingBracket` | Move to the matching bracket (`%`). |
| `)` | `vim::SentenceForward` | Move to the next sentence's start (`)`). |
| `(` | `vim::SentenceBack` | Move to the sentence's start, or the one before's (`(`). |
| `+` | `vim::LineBelow` | Move to the first character that is not blank of the line below (`+`). |
| `-` | `vim::LineAbove` | Move to the first character that is not blank of the line above (`-`). |
| `_` | `vim::LineOn` | Move to the line's first character that is not blank, the count less one lines down (`_`). |
| `\|` | `vim::Column` | Move to the line's first character, or the count's (`\|`). |
| `ctrl-d` | `vim::HalfPageDown` | Scroll down half the lines in view, or the count, the cursor with them (`ctrl-d`). |
| `ctrl-u` | `vim::HalfPageUp` | Scroll up half the lines in view, or the count, the cursor with them (`ctrl-u`). |
| `g d` | `input::GoToDefinition` | Go to the definition of the name at the cursor. |
| `g f` | `vim::GoToFile` | Open the file named at the cursor, at the line after its name (`gf`). |
| `shift-k` | `input::ShowHover` | Show the type and the documentation of the name at the cursor. |
| `/` | `vim::SearchForward` | Type a search for the text after the cursor (`/`). |
| `?` | `vim::SearchBackward` | Type a search for the text before the cursor (`?`). |
| `:` | `vim::ExCommand` | Open the box to type an ex command in (`:`): a line number, `w`, `q`, `wq`, `s`. |
| `n` | `vim::SearchNext` | Repeat the search (`n`). |
| `shift-n` | `vim::SearchPrevious` | Repeat the search the other way (`N`). |
| `*` | `vim::SearchWord` | Search for the word at the cursor (`*`). |
| `#` | `vim::SearchWordBackward` | Search backward for the word at the cursor (`#`). |
| `g *` | `vim::SearchText` | Search for the word at the cursor, also inside other words (`g*`). |
| `g #` | `vim::SearchTextBackward` | Search backward for the word at the cursor, also inside other words (`g#`). |
| `g n` | `vim::SelectMatch` | Select the last search's match at or after the cursor, for the operator waiting if one is; in a visual mode, select to the end of the next one (`gn`). |
| `g shift-n` | `vim::SelectMatchBack` | Select the last search's match at or before the cursor, as `gn` does (`gN`). |
| `g ;` | `vim::OlderChange` | Go to the place of an older change, or the count's older (`g;`). |
| `g ,` | `vim::NewerChange` | Go to the place of a newer change, after `g;` (`g,`). |
| `m` | `vim::SetMark` | Set the mark of the letter typed next at the cursor (`m`). |
| `'` | `vim::GoToMarkLine` | Go to the line of the mark of the letter typed next (`'`). |
| `` ` `` | `vim::GoToMark` | Go to the mark of the letter typed next (`` ` ``). |
| `] d` | `NextProblem` | Go to the next error or warning the language servers reported, across the work tree's files, or in a diff, on the shown file's rows. |
| `[ d` | `PreviousProblem` | Go to the previous error or warning. |
| `] q` | `NextResult` | Go to the next of the places last listed, once the list is closed: definitions, references, implementations, or callers, or the lines Find Everywhere found. |
| `[ q` | `PreviousResult` | Go to the previous of the places last listed. |
| `] a` | `NextActivity` | Go to the next entry of the activity list. |
| `[ a` | `PreviousActivity` | Go to the previous entry of the activity list. |
| `v` | `vim::Visual` | Select from the cursor as it moves, or stop selecting (`v`). |
| `shift-v` | `vim::VisualLine` | Select whole lines from the cursor's as it moves, or stop selecting (`V`). |
| `shift-y` | `vim::YankLines` | Copy the cursor's line, or in a visual mode the lines selected, to the clipboard (`Y`). |
| `>` | `vim::Indent` | Indent the lines the motion typed next covers, or the selection's, by one level (`>`; `>>` the cursor's line). |
| `<` | `vim::Outdent` | Take one level of indentation from the lines, as `>` covers them (`<`). |
| `g c` | `vim::Comment` | Comment out the lines over the motion typed next, or the selection's, or comment them back in (`gc`). |
| `=` | `vim::Reindent` | Indent the lines over the motion typed next, or the selection's, from the line above and their brackets (`=`). |
| `p` | `vim::PutAfter` | Put the register's text after the cursor, or below its line for whole lines, as many times as the count; in a visual mode it replaces the selection (`p`). |
| `shift-p` | `vim::PutBefore` | Put the register's text at the cursor, or above its line for whole lines (`P`). |
| `g p` | `vim::PutAfterMoving` | Put like `p`, with the cursor just after the text put (`gp`). |
| `g shift-p` | `vim::PutBeforeMoving` | Put like `P`, with the cursor just after the text put (`gP`). |
| `"` | `vim::UseRegister` | Use the register of the letter typed next for the next yank, delete, change, or put (`"`). |
| `d` | `vim::Delete` | Delete over the motion typed next, the selection in a visual mode, or with a second `d` the cursor's line and the count's lines after it (`d`). |
| `c` | `vim::Change` | Delete like `d`, then enter insert mode (`c`). |
| `shift-d` | `vim::DeleteToEnd` | Delete to the line's end, or in a visual mode the lines selected (`D`). |
| `shift-c` | `vim::ChangeToEnd` | Change to the line's end, or in a visual mode the lines selected (`C`). |
| `x` | `vim::DeleteChar` | Delete the character at the cursor and the count's after it (`x`). |
| `s` | `vim::ChangeChar` | Change the character at the cursor and the count's after it (`s`). |
| `1` | `vim::Count1` | Start or extend the count of the next motion (`1` to `9`). |
| `2` | `vim::Count2` | 2, in a count. |
| `3` | `vim::Count3` | 3, in a count. |
| `4` | `vim::Count4` | 4, in a count. |
| `5` | `vim::Count5` | 5, in a count. |
| `6` | `vim::Count6` | 6, in a count. |
| `7` | `vim::Count7` | 7, in a count. |
| `8` | `vim::Count8` | 8, in a count. |
| `9` | `vim::Count9` | 9, in a count. |

## `VimNormal && !VimVisual && !VimOperator`

| Keys | Action | Does |
|------|--------|------|
| `g v` | `vim::ReselectVisual` | Select the last visual selection again (`gv`). |
| `shift-z shift-z` | `vim::SaveAndClose` | Save the file and close its tab (`ZZ`). |
| `shift-z shift-q` | `vim::CloseUnsaved` | Close the tab without saving (`ZQ`). |
| `g i` | `vim::InsertAgain` | Enter insert mode where it was last left (`gi`). |
| `&` | `vim::RepeatSubstitute` | Repeat the last `:s` on the cursor's line, without its flags (`&`). |
| `g &` | `vim::RepeatSubstituteEverywhere` | Repeat the last `:s` on every line, with its flags (`g&`). |
| `~` | `vim::ToggleCaseHere` | Swap the case of the cursor's character, and the count's after it, moving past them (`~`). |
| `q` | `vim::RecordMacro` | Record the keys typed next in the register typed next, until `q` again (`q`). |
| `@` | `vim::PlayMacro` | Type the keys recorded in the register typed next, or the count's times (`@`; `@@` for the last one played). |
| `u` | `vim::Undo` | Undo the last change, or the count's (`u`). |
| `.` | `vim::Repeat` | Do the last change again, the count's times (`.`). |
| `o` | `vim::OpenBelow` | Open a line below the cursor's, indented as it is, in insert mode (`o`). |
| `shift-o` | `vim::OpenAbove` | Open a line above the cursor's in insert mode (`O`). |
| `shift-a` | `vim::AppendAtEnd` | Enter insert mode at the line's end (`A`). |
| `shift-i` | `vim::InsertAtStart` | Enter insert mode before the line's first character that is not blank (`I`). |
| `i` | `vim::Insert` | Enter insert mode at the cursor (`i`). |
| `a` | `vim::Append` | Enter insert mode after the cursor (`a`). |

## `VimNormal > Input`

| Keys | Action | Does |
|------|--------|------|
| `ctrl-e` | `vim::ScrollDown` | Scroll the view down a line, or the count's, keeping the cursor unless it would leave the view (`ctrl-e`). |
| `ctrl-y` | `vim::ScrollUp` | Scroll the view up a line, or the count's, the same way (`ctrl-y`). |
| `ctrl-f` | `vim::PageForward` | Scroll down a page, or the count's (`ctrl-f`). |
| `ctrl-b` | `vim::PageBack` | Scroll up a page, or the count's (`ctrl-b`). |
| `ctrl-[` | `vim::Normal` | Return to normal mode (`escape`). |
| `ctrl-]` | `input::GoToDefinition` | Go to the definition of the name at the cursor. |
| `ctrl-v` | `vim::VisualBlock` | Enter block visual mode, or leave it (`ctrl-v`). |
| `ctrl-a` | `vim::Increment` | Add the count, or 1, to the number at or after the cursor in its line, or to the first number of each line selected (`ctrl-a`). |
| `ctrl-x` | `vim::Decrement` | Take the count, or 1, from the number, as `ctrl-a` finds it (`ctrl-x`). |
| `ctrl-r` | `vim::Redo` | Redo the last change undone, or the count's (`ctrl-r`). |

## `VimDiff`

| Keys | Action | Does |
|------|--------|------|
| `ctrl-f` | `PageDown` | Move a diff's cursor down a page, or scroll the conflicts. |
| `ctrl-b` | `PageUp` | Move a diff's cursor up a page, or scroll the conflicts. |
| `j` | `LineDown` | Move a diff's cursor down a line, or scroll the conflicts. |
| `k` | `LineUp` | Move a diff's cursor up a line, or scroll the conflicts. |
| `h` | `CaretLeft` | Move a diff's caret a character left in the cursor's line. |
| `l` | `CaretRight` | Move a diff's caret a character right in the cursor's line. |
| `shift-j` | `ExtendDown` | Move a diff's cursor down a line, selecting the lines it passes. |
| `shift-k` | `ExtendUp` | Move a diff's cursor up a line, selecting the lines it passes. |
| `ctrl-d` | `PageDown` | Move a diff's cursor down a page, or scroll the conflicts. |
| `ctrl-u` | `PageUp` | Move a diff's cursor up a page, or scroll the conflicts. |
| `g g` | `vim::FileStart` | Move to the first line, or the count's (`gg`). |
| `shift-g` | `vim::FileEnd` | Move to the last line, or the count's (`G`). |
| `] c` | `NextChange` | Go to the next change: of a diff, across files, or in a work tree file, of its changes from HEAD. |
| `[ c` | `PreviousChange` | Go to the previous change. |
| `] m` | `NextDeclaration` | Go to the next declaration a diff changes, across files. |
| `[ m` | `PreviousDeclaration` | Go to the previous declaration a diff changes, across files. |
| `] f` | `NextFile` | Show the next file of a diff. |
| `[ f` | `PreviousFile` | Show the previous file of a diff. |
| `] t` | `NextComment` | Go to a pull request's next unresolved thread, across files, or only to those that wait for you while those are listed. |
| `[ t` | `PreviousComment` | Go to a pull request's previous unresolved thread, across files. |
| `] d` | `NextProblem` | Go to the next error or warning the language servers reported, across the work tree's files, or in a diff, on the shown file's rows. |
| `[ d` | `PreviousProblem` | Go to the previous error or warning. |
| `] q` | `NextResult` | Go to the next of the places last listed, once the list is closed: definitions, references, implementations, or callers, or the lines Find Everywhere found. |
| `[ q` | `PreviousResult` | Go to the previous of the places last listed. |
| `] a` | `NextActivity` | Go to the next entry of the activity list. |
| `[ a` | `PreviousActivity` | Go to the previous entry of the activity list. |
| `g d` | `OpenInCode` | Show the definitions of the identifier at a diff's caret, or without one the line its cursor is on in a code view, at its revision. |
| `y` | `vim::Yank` | Copy the selection, or the cursor's line, to the clipboard (`y` in a visual mode, `yy` otherwise). |
| `shift-v` | `vim::VisualLine` | Select whole lines from the cursor's as it moves, or stop selecting (`V`). |
| `w` | `vim::NextWord` | Move to the next word's start (`w`). |
| `b` | `vim::PreviousWord` | Move to the previous word's start (`b`). |
| `0` | `vim::LineStart` | Move to the line's start, or add a 0 to the count (`0`). |
| `^` | `vim::FirstNonBlank` | Move to the line's first character that is not blank (`^`). |
| `$` | `vim::LineEnd` | Move to the line's end (`$`). |
| `}` | `vim::ParagraphForward` | Move to the next empty line (`}`). |
| `{` | `vim::ParagraphBack` | Move to the previous empty line (`{`). |
| `*` | `vim::SearchWord` | Search for the word at the cursor (`*`). |
| `#` | `vim::SearchWordBackward` | Search backward for the word at the cursor (`#`). |
| `ctrl-e` | `vim::ScrollDown` | Scroll the view down a line, or the count's, keeping the cursor unless it would leave the view (`ctrl-e`). |
| `ctrl-y` | `vim::ScrollUp` | Scroll the view up a line, or the count's, the same way (`ctrl-y`). |
| `z z` | `vim::ScrollCursorCenter` | Scroll the cursor's line to the middle of the view (`zz`). |
| `z t` | `vim::ScrollCursorTop` | Scroll the cursor's line to the top of the view (`zt`). |
| `z b` | `vim::ScrollCursorBottom` | Scroll the cursor's line to the bottom of the view (`zb`). |
| `shift-h` | `vim::ScreenTop` | The first line in view, or the count's from it (`H`). |
| `shift-m` | `vim::ScreenMiddle` | The middle line in view (`M`). |
| `shift-l` | `vim::ScreenBottom` | The last line in view, or the count's before it (`L`). |
| `1` | `vim::Count1` | Start or extend the count of the next motion (`1` to `9`). |
| `2` | `vim::Count2` | 2, in a count. |
| `3` | `vim::Count3` | 3, in a count. |
| `4` | `vim::Count4` | 4, in a count. |
| `5` | `vim::Count5` | 5, in a count. |
| `6` | `vim::Count6` | 6, in a count. |
| `7` | `vim::Count7` | 7, in a count. |
| `8` | `vim::Count8` | 8, in a count. |
| `9` | `vim::Count9` | 9, in a count. |
| `/` | `FindInDiff` | Find text in the shown file of a diff, filling each match. |
| `n` | `FindNext` | Go to the next match of what was found last in the shown file or diff, wrapping. |
| `shift-n` | `FindPrevious` | Go to the previous match of what was found last in the shown file or diff, wrapping. |

## `VimNormal || VimDiff || (Vim && !Input)`

| Keys | Action | Does |
|------|--------|------|
| `ctrl-w` | `vim::WindowCommand` | Wait for a window command: `h j k l w W v s c q` or an arrow after `ctrl-w`. |
| `ctrl-w h` | `FocusPaneLeft` | Focus the pane to the left, or from the leftmost the file tree. |
| `ctrl-w j` | `FocusPaneBelow` | Focus the pane below. |
| `ctrl-w k` | `FocusPaneAbove` | Focus the pane above. |
| `ctrl-w l` | `FocusPaneRight` | Focus the pane to the right, or from the file tree the pane focused last. |
| `ctrl-w left` | `FocusPaneLeft` | Focus the pane to the left, or from the leftmost the file tree. |
| `ctrl-w down` | `FocusPaneBelow` | Focus the pane below. |
| `ctrl-w up` | `FocusPaneAbove` | Focus the pane above. |
| `ctrl-w right` | `FocusPaneRight` | Focus the pane to the right, or from the file tree the pane focused last. |
| `ctrl-w shift-w` | `PreviousPane` | Focus the previous pane. |
| `ctrl-w w` | `NextPane` | Focus the next pane. |
| `ctrl-w ctrl-w` | `NextPane` | Focus the next pane. |
| `g t` | `NextTab` | Show the focused pane's next tab, wrapping. |
| `g shift-t` | `PreviousTab` | Show the focused pane's previous tab, wrapping. |
| `ctrl-w v` | `SplitFileRight` | Show the focused pane's file in a new pane to the right as well. |
| `ctrl-w s` | `SplitFileDown` | Show the focused pane's file in a new pane below as well. |
| `ctrl-^` | `ShowPrevious` | Show what was shown before what is shown now, and with the same key again go back. |
| `ctrl-6` | `ShowPrevious` | Show what was shown before what is shown now, and with the same key again go back. |
| `ctrl-w c` | `CloseTab` | Close the focused pane's shown tab. |
| `ctrl-w q` | `CloseTab` | Close the focused pane's shown tab. |
| `ctrl-o` | `GoBack` | Go back to the previous location. |
| `ctrl-i` | `GoForward` | Go forward to the location gone back from. |

## `VimPending > Input`

| Keys | Action | Does |
|------|--------|------|
| `ctrl-[` | `vim::Normal` | Return to normal mode (`escape`). |

## `VimSearch > Input`

| Keys | Action | Does |
|------|--------|------|
| `ctrl-[` | `vim::Normal` | Return to normal mode (`escape`). |
| `up` | `vim::TypedBefore` | In the box of a search or a command, go back through those typed before that start as this one does. |
| `down` | `vim::TypedAfter` | In the box of a search or a command, go on to those typed after. |
| `ctrl-p` | `vim::TypedBefore` | In the box of a search or a command, go back through those typed before that start as this one does. |
| `ctrl-n` | `vim::TypedAfter` | In the box of a search or a command, go on to those typed after. |
| `tab` | `vim::CompletePath` | In the box of a command, complete the file it is given, or go on to the next one. |
| `shift-tab` | `vim::CompletePathBack` | In the box of a command, complete the file it is given to the one before. |
| `ctrl-r` | `vim::InsertRegister` | Type the text of the register named next (`ctrl-r` in insert mode). |
| `ctrl-r ctrl-w` | `vim::InsertCursorWord` | In the box of a search or a command, put the word at the text's cursor (`ctrl-r ctrl-w`). |

## `Vim > Input && !VimNormal`

| Keys | Action | Does |
|------|--------|------|
| `ctrl-w` | `input::DeleteToPreviousWordStart` | Delete the word before the cursor. |
| `ctrl-u` | `input::DeleteToBeginningOfLine` | Delete the line before the cursor. |
| `ctrl-h` | `input::Backspace` | Delete the character before the cursor. |

## `VimInsert > Input`

| Keys | Action | Does |
|------|--------|------|
| `ctrl-[` | `vim::Normal` | Return to normal mode (`escape`). |
| `ctrl-o` | `vim::NormalOnce` | Run one normal mode command, then return to insert mode (`ctrl-o` in insert mode). |
| `ctrl-r` | `vim::InsertRegister` | Type the text of the register named next (`ctrl-r` in insert mode). |
| `ctrl-w` | `input::DeleteToPreviousWordStart` | Delete the word before the cursor. |
| `ctrl-u` | `input::DeleteToBeginningOfLine` | Delete the line before the cursor. |
| `ctrl-h` | `input::Backspace` | Delete the character before the cursor. |
| `ctrl-t` | `vim::IndentLine` | Indent the cursor's line by one level (`ctrl-t` in insert mode). |
| `ctrl-d` | `vim::OutdentLine` | Take one level of indentation from the cursor's line (`ctrl-d` in insert mode). |

## `VimReplace > Input`

| Keys | Action | Does |
|------|--------|------|
| `backspace` | `vim::ReplaceBackspace` | In replace mode, move back, putting back the character replaced there (`backspace`). |
| `ctrl-h` | `vim::ReplaceBackspace` | In replace mode, move back, putting back the character replaced there (`backspace`). |

## `VimNormal && !VimOperator`

| Keys | Action | Does |
|------|--------|------|
| `shift-r` | `vim::ReplaceMode` | Enter replace mode, where each character typed replaces the one at the cursor, or in a visual mode change the lines selected (`R`). |
| `shift-x` | `vim::DeleteCharBefore` | Delete the character before the cursor and the count's before it, or in a visual mode the lines selected (`X`). |
| `shift-s` | `vim::ChangeLine` | Change the cursor's line, keeping its indentation, or in a visual mode the lines selected (`S`). |
| `r` | `vim::ReplaceChar` | Replace the character at the cursor, and the count's after it, or in a visual mode those selected, with the one typed next (`r`). |
| `shift-j` | `vim::JoinLines` | Join the cursor's line with the next, or the count's lines, or in a visual mode those selected (`J`). |
| `g shift-j` | `vim::JoinLinesAsIs` | Join lines as `J` does, adding and taking away no blanks (`gJ`). |

## `VimTree`

| Keys | Action | Does |
|------|--------|------|
| `j` | `SelectNext` | Highlight the next item of a picker or list. |
| `k` | `SelectPrevious` | Highlight the previous item of a picker or list. |
| `l` | `OpenDirectory` | Open the file tree's directory at the cursor, or go into it when open. |
| `h` | `CloseDirectory` | Close the file tree's directory at the cursor, or go to the one holding the row. |
| `o` | `Confirm` | Take the highlighted item of a picker or list, or answer yes to a question. |
| `a` | `NewFile` | Ask for the path of a file to make, in the directory at the file tree's cursor or of the shown file. |
| `shift-a` | `NewFolder` | Ask for the path of a directory to make, as for a file. |
| `r` | `RenameFile` | Ask for the new path of the file or directory at the file tree's cursor, or of the shown file. |
| `d` | `TrashFile` | Move the file or directory at the file tree's cursor, or the shown file, to the trash, once confirmed. |
| `ctrl-d` | `PageDown` | Move a diff's cursor down a page, or scroll the conflicts. |
| `ctrl-u` | `PageUp` | Move a diff's cursor up a page, or scroll the conflicts. |
| `/` | `FindEverywhere` | Search the files and lines of the repository as one types, listing the results in a picker. |
| `g g` | `vim::FileStart` | Move to the first line, or the count's (`gg`). |
| `shift-g` | `vim::FileEnd` | Move to the last line, or the count's (`G`). |

## `VimPicker`

| Keys | Action | Does |
|------|--------|------|
| `j` | `SelectNext` | Highlight the next item of a picker or list. |
| `k` | `SelectPrevious` | Highlight the previous item of a picker or list. |

## `VimList`

| Keys | Action | Does |
|------|--------|------|
| `j` | `SelectNext` | Highlight the next item of a picker or list. |
| `k` | `SelectPrevious` | Highlight the previous item of a picker or list. |
| `o` | `Confirm` | Take the highlighted item of a picker or list, or answer yes to a question. |
| `ctrl-d` | `PageDown` | Move a diff's cursor down a page, or scroll the conflicts. |
| `ctrl-u` | `PageUp` | Move a diff's cursor up a page, or scroll the conflicts. |
| `g g` | `vim::FileStart` | Move to the first line, or the count's (`gg`). |
| `shift-g` | `vim::FileEnd` | Move to the last line, or the count's (`G`). |

## `CommitGraph && VimList`

| Keys | Action | Does |
|------|--------|------|
| `/` | `SearchCommits` | Search the commit graph's commits. |

## `Rebase && VimList`

| Keys | Action | Does |
|------|--------|------|
| `shift-j` | `MoveCommitDown` | Move the selected commit of a rebase after the one under it. |
| `shift-k` | `MoveCommitUp` | Move the selected commit of a rebase before the one over it. |

## `VimConflicts`

| Keys | Action | Does |
|------|--------|------|
| `] x` | `NextConflict` | Go to the next open conflict, across files. |
| `[ x` | `PreviousConflict` | Go to the previous open conflict, across files. |
| `] c` | `NextConflict` | Go to the next open conflict, across files. |
| `[ c` | `PreviousConflict` | Go to the previous open conflict, across files. |
| `c o` | `AcceptOurs` | Resolve the current conflict with our side. |
| `c t` | `AcceptTheirs` | Resolve the current conflict with their side. |
| `c b` | `AcceptOursThenTheirs` | Resolve the current conflict with our side, then theirs. |
| `c shift-b` | `AcceptTheirsThenOurs` | Resolve the current conflict with their side, then ours. |
| `c a` | `AcceptBase` | Resolve the current conflict with the merge base. |
| `u` | `UndoChoice` | Undo the last choice made in the conflict view. |
| `i` | `EditResult` | Edit the current conflict's result. |
| `shift-i` | `EditWholeResult` | Edit the shown file's whole result, open conflicts with their markers. |
| `j` | `LineDown` | Move a diff's cursor down a line, or scroll the conflicts. |
| `k` | `LineUp` | Move a diff's cursor up a line, or scroll the conflicts. |
| `ctrl-d` | `PageDown` | Move a diff's cursor down a page, or scroll the conflicts. |
| `ctrl-u` | `PageUp` | Move a diff's cursor up a page, or scroll the conflicts. |
| `g g` | `vim::FileStart` | Move to the first line, or the count's (`gg`). |
| `shift-g` | `vim::FileEnd` | Move to the last line, or the count's (`G`). |
| `g d` | `input::GoToDefinition` | Go to the definition of the name at the cursor. |
| `/` | `FindInConflicts` | Find text in the shown file across the conflict view's columns. |
| `n` | `FindNext` | Go to the next match of what was found last in the shown file or diff, wrapping. |

## `VimConflicts && Searching`

| Keys | Action | Does |
|------|--------|------|
| `shift-n` | `FindPrevious` | Go to the previous match of what was found last in the shown file or diff, wrapping. |

## `VimVisual`

| Keys | Action | Does |
|------|--------|------|
| `o` | `vim::SwapEnds` | Swap the selection's ends, moving the cursor to the other one (`o` in a visual mode). |
| `shift-i` | `vim::BlockInsertStart` | Insert before the block on each of its lines (`I` in block visual mode). |
| `shift-a` | `vim::BlockAppend` | Append after the block on each of its lines (`A` in block visual mode). |
| `y` | `vim::Yank` | Copy the selection, or the cursor's line, to the clipboard (`y` in a visual mode, `yy` otherwise). |
| `u` | `vim::Lowercase` | Lowercase over the motion typed next, or the selection (`gu`, `u` in a visual mode). |
| `shift-u` | `vim::Uppercase` | Uppercase over the motion typed next, or the selection (`gU`, `U` in a visual mode). |
| `~` | `vim::ToggleCase` | Swap the case over the motion typed next, or the selection (`g~`, `~` in a visual mode). |

## `VimNormal && !VimVisual`

| Keys | Action | Does |
|------|--------|------|
| `y` | `vim::YankOperator` | Copy over the motion typed next, or with a second `y` the cursor's line and the count's lines after it (`y`). |
| `g u` | `vim::Lowercase` | Lowercase over the motion typed next, or the selection (`gu`, `u` in a visual mode). |
| `g shift-u` | `vim::Uppercase` | Uppercase over the motion typed next, or the selection (`gU`, `U` in a visual mode). |
| `g ~` | `vim::ToggleCase` | Swap the case over the motion typed next, or the selection (`g~`, `~` in a visual mode). |

## `VimOperator`

| Keys | Action | Does |
|------|--------|------|
| `u` | `vim::Lowercase` | Lowercase over the motion typed next, or the selection (`gu`, `u` in a visual mode). |
| `shift-u` | `vim::Uppercase` | Uppercase over the motion typed next, or the selection (`gU`, `U` in a visual mode). |
| `~` | `vim::ToggleCase` | Swap the case over the motion typed next, or the selection (`g~`, `~` in a visual mode). |

## `VimOperator || VimVisual`

| Keys | Action | Does |
|------|--------|------|
| `i p` | `vim::InnerParagraph` | The paragraph's lines (`ip`). |
| `a p` | `vim::AroundParagraph` | The paragraph's lines and the blank lines after it (`ap`). |
| `i t` | `vim::InnerTag` | The inside of the element around the cursor (`it`). |
| `a t` | `vim::AroundTag` | The element around the cursor with its tags (`at`). |
| `i w` | `vim::InnerWord` | The word, run of punctuation, or blanks at the cursor, for the operator waiting or the visual mode (`iw`). |
| `a w` | `vim::AroundWord` | The word with the blanks after it, else before it (`aw`). |
| `i shift-w` | `vim::InnerBigWord` | The run of characters that are not blank, or blanks, at the cursor (`iW`). |
| `a shift-w` | `vim::AroundBigWord` | The run of characters that are not blank with the blanks after it, else before it (`aW`). |
| `i "` | `vim::InnerDoubleQuote` | Inside the double-quoted string around the cursor, or the next in its line (`i"`). |
| `a "` | `vim::AroundDoubleQuote` | The double-quoted string with its quotes (`a"`). |
| `i '` | `vim::InnerSingleQuote` | Inside the single-quoted string (`i'`). |
| `a '` | `vim::AroundSingleQuote` | The single-quoted string with its quotes (`a'`). |
| `` i ` `` | `vim::InnerBacktick` | Inside the backtick-quoted string (`` i` ``). |
| `` a ` `` | `vim::AroundBacktick` | The backtick-quoted string with its backticks (`` a` ``). |
| `i (` | `vim::InnerParen` | Inside the parentheses around the cursor (`i(`, `i)`, `ib`). |
| `i )` | `vim::InnerParen` | Inside the parentheses around the cursor (`i(`, `i)`, `ib`). |
| `i b` | `vim::InnerParen` | Inside the parentheses around the cursor (`i(`, `i)`, `ib`). |
| `a (` | `vim::AroundParen` | The parentheses and what they hold (`a(`, `a)`, `ab`). |
| `a )` | `vim::AroundParen` | The parentheses and what they hold (`a(`, `a)`, `ab`). |
| `a b` | `vim::AroundParen` | The parentheses and what they hold (`a(`, `a)`, `ab`). |
| `i {` | `vim::InnerBrace` | Inside the braces around the cursor (`i{`, `i}`, `iB`). |
| `i }` | `vim::InnerBrace` | Inside the braces around the cursor (`i{`, `i}`, `iB`). |
| `i shift-b` | `vim::InnerBrace` | Inside the braces around the cursor (`i{`, `i}`, `iB`). |
| `a {` | `vim::AroundBrace` | The braces and what they hold (`a{`, `a}`, `aB`). |
| `a }` | `vim::AroundBrace` | The braces and what they hold (`a{`, `a}`, `aB`). |
| `a shift-b` | `vim::AroundBrace` | The braces and what they hold (`a{`, `a}`, `aB`). |
| `i [` | `vim::InnerBracket` | Inside the square brackets around the cursor (`i[`, `i]`). |
| `i ]` | `vim::InnerBracket` | Inside the square brackets around the cursor (`i[`, `i]`). |
| `a [` | `vim::AroundBracket` | The square brackets and what they hold (`a[`, `a]`). |
| `a ]` | `vim::AroundBracket` | The square brackets and what they hold (`a[`, `a]`). |
| `i <` | `vim::InnerAngle` | Inside the angle brackets around the cursor (`i<`, `i>`). |
| `i >` | `vim::InnerAngle` | Inside the angle brackets around the cursor (`i<`, `i>`). |
| `a <` | `vim::AroundAngle` | The angle brackets and what they hold (`a<`, `a>`). |
| `a >` | `vim::AroundAngle` | The angle brackets and what they hold (`a<`, `a>`). |

## `VimComment`

| Keys | Action | Does |
|------|--------|------|
| `c` | `vim::Comment` | Comment out the lines over the motion typed next, or the selection's, or comment them back in (`gc`). |

## Without keys

These are in the menus or the command palette, and can be given keys.

| Action | Does |
|--------|------|
| `AbortOperation` | Abort the operation in progress; the first press asks. |
| `ApproveAndMerge` | Ask to approve the pull request and merge it, now or once its checks pass. |
| `BlameBefore` | Show the shown file as it was before the commit that last changed the cursor's line, with blame on. |
| `CancelEdit` | Close the result editor without changing the conflict; asks first when it was edited. |
| `ChangesSinceReviewed` | Show what changed in the shown repository's work tree since it was last marked reviewed. |
| `CheckForUpdates` | Look for a newer release of detente, and install it. |
| `CheckOutPull` | Check out the shown pull request's branch. |
| `CheckOutPullBeside` | Check out the shown pull request's branch in a folder of its own, and show that. |
| `ChooseCodeFont` | Choose the code's font from those installed, and keep it in the settings file. |
| `ChooseCodeFontSize` | Choose the code's text size, and keep it in the settings file. |
| `ChooseSyntaxColors` | Choose the syntax colors of the theme shown, and keep them in the settings file. |
| `ChooseTheme` | Choose the light or dark theme, or the system's, and keep it in the settings file. |
| `ChooseWindowFont` | Choose the window's font from those installed, and keep it in the settings file. |
| `ChooseWindowFontSize` | Choose the window's text size, and keep it in the settings file. |
| `CompareWith` | Choose a branch or recent commit and show what changed in the work tree since its merge base with `HEAD`. |
| `ContinueOperation` | Stage every resolved file and continue the operation in progress. |
| `CopyCommentLink` | Copy the web address of the comment at a diff's cursor, or of the one a link led to. |
| `CopyGitHubLink` | Copy the link that `OpenInGitHub` opens. |
| `DeleteBranch` | List the shown repository's branches to delete one. |
| `DiscardEdit` | Close the result editor and drop its edits. |
| `DiscardFile` | Ask to put the shown file of a work tree diff back as `HEAD` has it. |
| `DismissQuestion` | Dismiss the agent's open question without answering. |
| `DuplicateFile` | Ask where to copy the file at the file tree's cursor, or the shown one. |
| `FetchBranch` | Fetch from the remote of the shown repository's branch. |
| `FileHistory` | List the commits that changed the shown file, following renames; choosing one shows what it changed in the file. |
| `ForcePush` | Ask to push the shown repository's branch in place of what its upstream has. |
| `GoToHighlight` | List the shown repository's lines highlighted by the user, to go to one. |
| `GoToTypeDefinition` | List where the type of the identifier at the cursor is defined. |
| `InteractiveRebase` | List the commits the branch's upstream does not have, to reorder, reword, join, or drop. |
| `KeepSearch` | Keep the search typed in For You beside its choices, or stop keeping it. |
| `ListStashes` | List what was stashed, to look at, apply, or drop. |
| `MarkGeneratedViewed` | Mark every generated, vendored, and lock file of the diff viewed. |
| `MarkListedViewed` | Mark every file the file list shows, those its filter matches, viewed. |
| `MergeBranch` | List branches to merge one into the one checked out. |
| `MergePull` | Show the buttons that merge or close the shown pull request. |
| `NewBranch` | Ask for the name of a branch to make from what is checked out. |
| `NewIssue` | Open an issue of the repository the side panel lists, with a form there. |
| `NewIssueFromComment` | Open an issue that quotes the comment at a diff's cursor, or the one a link led to. |
| `NewPull` | Open a pull request from the branch checked out in the repository the side panel lists, with a form there. |
| `NextImageMode` | Compare the two versions of an image the next way: side by side, by swiping between them, or one blended over the other. |
| `OpenDocs` | Open the documentation in the browser. |
| `OpenKeyBindings` | Open the documentation's list of every default key binding in the browser. |
| `OpenLineInCode` | Show the line a diff's cursor is on in a code view, at its revision. |
| `OpenSettings` | Open the settings file in the system's editor, first writing one with every option commented out when there is none. |
| `PullAbove` | Open the pull request opened into this one's branch. |
| `PullBelow` | Open the pull request whose branch this one is opened into. |
| `PullBranch` | Bring the shown repository's branch up to its upstream, merging or rebasing as git is configured. |
| `PullCommits` | List a pull request's commits, to show what one of them changes. |
| `PullOfLine` | Open the pull request that the commit which last changed the cursor's line came from. |
| `PushBranch` | Push the shown repository's branch to its upstream, or to a new branch of its name. |
| `PushStack` | Ask to push the shown repository's branch with those at the commits below it, as the branches of a stack are. |
| `RebaseBranch` | List branches to rebase the one checked out onto one. |
| `RenameBranch` | List the shown repository's branches to rename one. |
| `ReportIssue` | Open the issue tracker in the browser. |
| `ResolveOutdatedThreads` | Resolve every unresolved thread on lines a pull request has changed since. |
| `RestartLanguageServer` | End the shown file's language server and start another. |
| `RevealInTree` | Show the focused view's file in the file tree, opening the directories above it. |
| `RunFailedTests` | Run again only the tests that failed in the run shown. |
| `RunTests` | Run the tests of the pull request in front, else of the shown repository's work tree, in a tab. |
| `ShowCallers` | List the callers of the function at the cursor. |
| `ShowConflicts` | Show the conflicts of the repository shown. |
| `ShowConversation` | Show a pull request's conversation in the side panel. |
| `ShowGitHubSettings` | Show the GitHub account, where the token is from, and the hosts in the settings tab. |
| `ShowHistory` | List the commits of the checked out branch, newest first; choosing one shows what it changed. |
| `ShowThreads` | Show a pull request's threads in the side panel. |
| `SignIn` | Sign in to GitHub with a code typed on its site, and install the GitHub App. |
| `SignOut` | Remove GitHub's token from the keychain, after asking. |
| `SkipOperation` | Skip the commit the operation in progress stopped on. |
| `StartAgent` | Start the agent of the settings (`claude`) in a terminal at the shown repository, with this window as its own. |
| `StashChanges` | Ask for a message and set the work tree's changes aside. |
| `SuggestChange` | Suggest other text for the lines the new comment box is on. |
| `TakeStashOut` | Take the stash whose changes conflict out of the files again; the first press asks. |
| `ToggleBlame` | Show beside the shown file's lines the date and author of the commit each last changed in, or stop showing them; clicking one shows that commit. |
| `TogglePullServer` | Start a language server on the shown pull request's code, checked out beside the work tree, or stop it. |
| `ToggleWaitingThreads` | List only the threads of a pull request that wait for your answer, or all of them again. |
| `UndoCommit` | Take the last commit back, keeping its changes staged and its message to commit them with; asks when it is pushed. |
| `vim::CommentLines` | Comment out the cursor's line and the count's after it, or back in (`gcc`). |
