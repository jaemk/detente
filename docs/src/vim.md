# Vim mode

Set `vim = true` in the [settings](settings.md). Code views are then modal: in normal mode keys move the cursor, drawn as a block, and type nothing, and the status line names the mode. Diff views take vim's keys too.

![A visual line selection in a code view, with VISUAL LINE in the status line](images/vim.png)

## Normal mode

| Keys | Does |
|------|------|
| `h j k l` | left, down, up, right |
| `w b e` | next word, previous word, word end |
| `0 ^ $` | line start, first non-blank, line end |
| `gg G` | first line, last line (or the count's) |
| `{ }` | previous and next empty line |
| `%` | matching bracket |
| `ctrl-d ctrl-u` | half the lines in view (or the count) |
| `/ ? n N` | search forward, backward, repeat, repeat the other way |
| `* #` | search for the word at the cursor, forward and backward |
| `m` + letter | set a mark |
| `` ` `` + letter, `'` + letter | go to a mark, go to its line |
| `ctrl-o ctrl-i` | back and forward through jumps |
| `gd` | go to definition |
| `] a`, `[ a` | next and previous agent activity |
| `i`, `a` | insert before or after the cursor |
| `v`, `V` | visual and visual line mode |
| `y y`, `Y` | copy the cursor's line |

Counts work (`3w`, `12G`). Searches match the text as typed, not a pattern, and case counts. `gg`, `G`, `{ }`, `%`, searches, and marks are jumps, which `ctrl-o` goes back to.

## Visual modes

Motions and searches move one end of the selection. `o` moves the cursor to the other end, `y` copies and returns to normal mode, and `d` and `c` delete and change the selection. Escape, or the mode's own key, leaves the mode.

## Delete and change

On a work tree file, `d` deletes and `c` changes (deletes, then enters insert mode) what the motion typed after it covers:

- `j k gg G` cover whole lines.
- `e $ %` cover the character they end on. The other motions stop before it.
- `w` stops at the end of its line, and `cw` on a word is `ce`.
- `dd` and `cc` cover the cursor's line (`cc` keeps its line break). `D` and `C` cover the rest of the line.
- A count before the operator and one after multiply: `2d3w` deletes six words.

What they remove is copied to the clipboard and kept in the unnamed register. On a revision's file they do nothing and say it is read-only.

## Put and registers

`p` puts the unnamed register's text after the cursor and `P` at it; whole lines (from `yy`, `Y`, `dd`, or a line-wise selection) go below or above the cursor's line. A count repeats the text. In a visual mode `p` replaces the selection, which the register then holds. If something else copied to the clipboard since, `p` puts that instead.

`"` and a letter choose the register for the next command: `"ayy` yanks into `a`, `"ap` puts it, and a capital letter appends (`"Ayy`). `"0` is the last yank, `"+` and `"*` the clipboard, and `"_` keeps nothing.

## Insert mode

Insert mode edits work tree files. Other revisions stay read-only. Escape returns to normal mode with the cursor on the last character typed.

## Diff views

While the view itself has the focus (not its filter or a comment box): `j k` move a row, `h l` the caret, `J K` extend the selection, `ctrl-d ctrl-u` page, `gg G` first and last row, `] c [ c` next and previous change, `] f [ f` next and previous file, `] a [ a` through the activity, `gd` go to definition, and `y` copies the selected rows.

## Rebinding

Every motion and command is an action in the `vim` namespace (`vim::NextWord`), bound in the `VimNormal` context, so [settings](settings.md) can rebind them:

```toml
[keys.VimNormal]
h = "vim::Right"
l = ""
```

## Not built yet

Patterns in searches, searches and marks as an operator's motion, operators other than `y`, `d`, and `c`, and vim keys in the conflict view.
