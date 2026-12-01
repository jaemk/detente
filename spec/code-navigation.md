# Code Navigation *(planned)*

Reading and exploring code anywhere a file is shown: the conflict panes, PR diffs, and the
plain file view. Uses the code intelligence of ARCH-4.

## NAVIGA-1 Go to definition

Secondary-click (Cmd on macOS, Ctrl elsewhere) on an identifier, or F12, opens its definition.
With several candidates, a list to pick from.

## NAVIGA-2 References

Shift-F12 lists the references to the symbol under the cursor, grouped by file, with a preview.

## NAVIGA-3 History

Back and forward (Alt-Left/Right, mouse buttons 4/5) move through visited locations across
files and views, including in and out of conflict and PR views.

## NAVIGA-4 Peek

Alt-F12 shows a definition inline below the current line without leaving the view.

## NAVIGA-5 Find

Fuzzy file finder (secondary-p), symbol search (secondary-t), and text search across the tree
(secondary-shift-f) respecting `.gitignore`.

## NAVIGA-6 File tree and outline

A collapsible file tree of the current tree and an outline of the current file's symbols.

## NAVIGA-7 Hover

Hovering an identifier shows its type and docs from the language server.

## NAVIGA-8 Revisions

Navigation works within any revision (the work tree, HEAD, the merge base, ours, theirs, a PR's
base or head) by reading files from git objects. The current revision is shown in the view.
Language servers run against the work tree; other revisions use the symbol index.

## NAVIGA-9 Basic editing

Typing, selection, cut/copy/paste, undo/redo, find/replace in the file, and save. No
refactorings, completion, or formatting.
