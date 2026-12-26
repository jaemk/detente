# Vim mode

Set `vim = true` in the [settings](settings.md). Code views are then modal: in normal mode keys move the cursor, drawn as a block, and type nothing, and the status line names the mode. Diff views take vim's keys too.

![A visual line selection in a code view, with VISUAL LINE in the status line](images/vim.png)

## Normal mode

| Keys | Does |
|------|------|
| `h j k l` | left, down, up, right |
| `w b e ge` | next word, previous word, word end, previous word's end |
| `W B E gE` | the same over runs of non-blank characters (`a.b` is one) |
| `f F t T` + character | the next or previous one in the line, or up to it (or the count's) |
| `; ,` | repeat the last `f F t T`, the same way or the other |
| `H M L` | the first, middle, or last line in view (`3H`: the third) |
| `0 ^ $` | line start, first non-blank, line end |
| `gg G` | first line, last line (or the count's) |
| `:` | an [ex command](#ex-commands), e.g. `:42` goes to line 42 |
| `{ }` | previous and next empty line |
| `%` | matching bracket |
| `ctrl-d ctrl-u` | scroll half the lines in view down or up (or the count's), the cursor with them |
| `ctrl-e ctrl-y` | scroll the view a line down or up (or the count's), keeping the cursor unless it would leave the view |
| `ctrl-f ctrl-b` | scroll a page down or up (or the count's), leaving the cursor on the first line in view, or going up on the last |
| `zt zz zb` | scroll the cursor's line to the top, middle, or bottom of the view |
| `zc zo za` | close, open, or open and close the fold around the cursor |
| `zM zR` | close or open every fold |
| `ctrl-w` + `h l`, `W w` | the previous or next pane (also `k j`, `ctrl-w ctrl-w`) |
| `ctrl-w` + `v s`, `c q` | split right, split down, close the tab |
| `gt gT` | the next and previous tab |
| `/ ? n N` | search forward, backward, repeat, repeat the other way (or the count's match) |
| `* #` | search for the word at the cursor, forward and backward |
| `g* g#` | the same, also matching inside other words |
| `g; g,` | the place of an older and newer change (or the count's) |
| `m` + letter | set a mark (a lowercase one in its file, an uppercase one in any; marks move with the lines around them) |
| `` ` `` + letter, `'` + letter | go to a mark, go to its line; with `'` or `` ` `` in place of the letter, to where the last jump was made from |
| `ctrl-o ctrl-i` | back and forward through jumps |
| `gd`, `ctrl-]` | go to definition |
| `K` | show the hover at the cursor |
| `] d`, `[ d` | next and previous error or warning of the language servers |
| `] a`, `[ a` | next and previous agent activity |
| `i`, `a` | insert before or after the cursor |
| `gi` | insert where insert mode was last left |
| `v`, `V`, `ctrl-v` | visual, visual line, and block visual mode |
| `gv` | select the last visual selection again |
| `y y`, `Y` | copy the cursor's line |
| `~` | swap the case of the cursor's character and move past it |
| `x X` | delete the character at or before the cursor (or the count's) |
| `s S` | change the character at the cursor, change the line |
| `r` + character | replace the character at the cursor (or the count's) |
| `R` | replace mode: each character typed replaces the one at the cursor, or is added past the line's end, and enter adds a line break; backspace puts back what was replaced, or takes the line break back |
| `o O` | open a line below or above, indented as the cursor's; escape with nothing typed leaves it empty |
| `A I` | insert at the line's end, before its first non-blank character |
| `J` | join the line with the next (or the count's lines) |
| `gJ` | join as `J` does, adding and taking away no blanks |
| `ctrl-a` `ctrl-x` | add the count (or 1) to the number at or after the cursor in its line, or take it away; decimal, negative, or `0x` hexadecimal. In a visual mode, the first number starting in each line's selected part (a block's columns in block visual mode) |
| `u ctrl-r` | undo, redo (or the count's changes); each file keeps its own, and a change read from disk is one |
| `.` | repeat the last change, a count taking the place of its own |

A change for `u` and `.` runs from one normal mode command to the next, so `cw` and the text typed after it are one change. Counts work (`3w`, `12G`, `d2aw`), also for an insert (`3ix`, `2o`): on escape its text goes in that many times. With `relative_line_numbers = true` in the [settings](settings.md#line-numbers) the gutter shows each line's count from the cursor. `/` and `?` take a regular expression ([`regex` syntax](https://docs.rs/regex/latest/regex/#syntax), with `^` and `$` at each line's start and end), e.g. `/fn \w+\(`; case counts. While one is typed, its matches are filled and the view shows the one it would go to, with its number of how many; escape goes back to where the view was. `*` and `#` search for the word as written. A search fills its matches in the file, which follow edits, until `:noh`. `gg`, `G`, `{ }`, `%`, searches, and marks are jumps, which `ctrl-o` goes back to. Unlike vim, a motion (`j` too), search, or jump that lands inside a closed fold opens it. Jumps, the places `g;` and `gi` go to, and the last visual selection move with the lines around them, as marks do.

## Visual modes

Motions and searches move one end of the selection, and a text object (`iw`, `a(`, ...) selects it, or with some selected already more of them (`viwiw`, `vapap`). `o` moves the cursor to the other end, `y` copies and returns to normal mode, `d` and `c` delete and change the selection, `>` and `<` indent it, and `u`, `U`, and `~` lowercase, uppercase, and swap its case. `r` and a character replaces each character of it, `J` and `gJ` join its lines, and on its whole lines `D` and `X` work as `d`, `Y` as `y`, and `C`, `S`, and `R` as `c`. Escape, or the mode's own key, leaves the mode.

Block visual mode (`ctrl-v`) selects the same columns on each line between the cursor and where the mode started. `d`, `x`, `X`, `c`, `y`, `Y`, `r`, and the case operators work on each line's part, `D` and `C` on it and what is right of it; `>`, `<`, `gc`, `=`, `J`, `S`, and `R` on the whole lines. `I` and `A` insert before or after the block in its first line, and on escape the text typed goes in the other lines too (`A` fills a short line with spaces to reach the block). `$` takes each line to its own end, through `j` and `k`, until another motion; `A` then appends at each line's end. A copied or deleted block puts down a column: `p` after the cursor's column and `P` at it, each of its lines on the cursor's line and those below, a short line filled with spaces and lines added past the end; with a count, side by side; `gp` leaves the cursor after the block on its last line. In visual mode it puts as plain text. `p` over a block puts one line of text in place of each line's part, and anything else in place of the block, as a block.

## Operators

| Keys | Does |
|------|------|
| `d` | delete |
| `c` | change: delete, then insert |
| `y` | copy |
| `>`, `<` | indent, outdent the lines by one level |
| `gu`, `gU`, `g~` | lowercase, uppercase, swap case |
| `gc` | comment the lines out, or back in when all are (`gcc` the cursor's line) |
| `=` | indent the lines from the line above and their brackets (`==` the cursor's line) |

An operator works on what the motion, search, mark, or text object typed after it covers (`dt)`, `d/end` then enter, `` y`a ``, `d'a`, `dL`), and doubled (`dd`, `yy`, `>>`, `guu` or `gugu`) on the cursor's line. Indenting uses the file's level: a tab, or its least indentation, else 4 spaces.

Text objects:

| Keys | Covers |
|------|--------|
| `iw`, `aw` | the word (or punctuation, or blanks); `aw` with the blanks after it, or on a blank the word after those |
| `i" a"`, `i' a'`, `` i` a` `` | the string around the cursor in its line, else the next; `a` with its quotes |
| `i( a(` (`ib ab`), `i{ a{` (`iB aB`), `i[ a[`, `i< a<` | inside the brackets around the cursor, or with them; a count goes further out |
| `ip`, `ap` | the paragraph's whole lines (or the blank lines'); `ap` with the blank lines after it |
| `it`, `at` | inside the XML or HTML element around the cursor, or with its tags; a count goes further out |

## Delete and change

On a work tree file, `d` deletes and `c` changes (deletes, then enters insert mode) what the motion typed after it covers:

- `j k gg G` cover whole lines.
- `e $ %` cover the character they end on. The other motions stop before it.
- `w` stops at the end of its line, and `cw` on a word is `ce`.
- `dd` and `cc` cover the cursor's line (`cc` keeps its line break). `D` and `C` cover the rest of the line.
- A count before the operator and one after multiply: `2d3w` deletes six words.

What they remove is copied to the clipboard and kept in the unnamed register. On a revision's file they (and every operator but `y`) do nothing and say it is read-only.

## Macros

`q` and a letter or digit records the keys typed next, including searches and ex commands, until `q` again. `@` and the register types them (`3@a` three times), and `@@` the last one played. A macro may play others, and ends at a command that fails: a motion that goes nowhere, a search with no match. Macros are kept apart from the text registers, for the view's life.

`gc` knows comments by file extension (`//`, `#`, `--`, `;`, `%`, `"`, and `/* */` or `<!-- -->` around the line for CSS, HTML, XML, and Markdown); other files say so in the status line. `=` does not know a language's rules: each line gets the indentation of the line above it, a level more after an opening bracket and a level less before a closing one.

## Put and registers

`p` puts the unnamed register's text after the cursor and `P` at it (`gp` and `gP` the same, leaving the cursor just after the text); whole lines (from `yy`, `Y`, `dd`, or a line-wise selection) go below or above the cursor's line. A count repeats the text. In a visual mode `p` replaces the selection, which the register then holds, and `P` replaces it and keeps the register. If something else copied to the clipboard since, `p` puts that instead.

`"` and a letter choose the register for the next command: `"ayy` yanks into `a`, `"ap` puts it, and a capital letter appends (`"Ayy`). `"0` is the last yank, `"+` and `"*` the clipboard, and `"_` keeps nothing.

## Insert mode

Insert mode edits work tree files. Other revisions stay read-only. Escape returns to normal mode with the cursor on the last character typed. `ctrl-w` deletes the word before the cursor, `ctrl-u` the line before it, and `ctrl-h` a character. `ctrl-r` and a register types what it holds (`ctrl-r a`, `ctrl-r "`). `ctrl-o` runs one normal mode command (`ctrl-o 0`, `ctrl-o dw`), then returns to insert mode; the status line shows `(INSERT)` until it does.

Vim's keys come before the window's: in vim mode `ctrl-w` starts a window command rather than closing the tab, `ctrl-b` pages up rather than hiding the file tree, and `ctrl-[` is escape in every mode, not Back. The window's actions stay on their menus and their `secondary` keys.

## Diff views

While the view itself has the focus (not its filter or a comment box): `j k` move a row, `h l` the caret, `J K` extend the selection, `ctrl-d ctrl-u` and `ctrl-f ctrl-b` page, `ctrl-w` the window commands, `gg G` first and last row, `] c [ c` next and previous change, `] m [ m` next and previous changed declaration, `] f [ f` next and previous file, `] d [ d` next and previous error or warning, `] a [ a` through the activity, `gd` go to definition, and `y` copies the selected rows.

## Ex commands

`:` opens a box at the bottom of the view; enter runs what is typed, escape closes it.

| Command | Does |
|---------|------|
| `42`, `42:5` | go to line 42 (column 5) |
| `$`, `+3`, `'a` | go to the last line, 3 lines down, or mark `a`'s |
| `w`, `w!` | save; over a change made on disk only with `w!` |
| `q`, `q!` | close the tab; with unsaved edits only `q!`, which drops them. A file left in the tab with unsaved edits is shown instead |
| `wq`, `x` | save and close the tab |
| `wa` | save every file of the window with unsaved edits |
| `qa`, `qa!` | close the window, asking about unsaved edits; `qa!` drops them |
| `wqa`, `xa` | save every file and close the window |
| `s/pattern/replacement/flags` | replace in the cursor's line |
| `%s/...`, `3,$s/...`, `'<,'>s/...` | replace in every line, in lines 3 to the last, in the last visual selection's lines |
| `noh` | hide the search matches until the next search or `n` |
| `d` | delete the line |
| `m 5`, `t 5` | move the line, or put a copy of it, below line 5 (`0`: above the first, `$`: below the last, `+1`, `-2`: from the cursor's) |
| `sort`, `sort!` | sort all lines, or from the last to the first; with `n` by the first number in each, `i` whatever their case, `u` leaving out lines that are alike |
| `g/pattern/d`, `v/pattern/d` | delete every line that matches, or that does not |
| `e`, `e!` | read the file from disk again; with unsaved edits only `e!`, which drops them |
| `e PATH` | open a file |
| `sp`, `sp PATH` | the file, or `PATH`, in a new pane below |
| `vs`, `vs PATH` | the file, or `PATH`, in a new pane to the right |

`PATH` is from the repository's root, or from the shown file's directory when only that has it.

`d`, `m`, `t`, `sort`, `g`, and `v` take the lines before them as `s` does (`2,5sort`). A line is a number, `.` (the cursor's), `$` (the last), or a mark (`'a`), and `+` and `-` count from it, or from the cursor's when it is left out: `.,+3d`, `'a,'b-1d`, `$-1,$d`. `:` in a visual mode starts with `'<,'>`. Patterns use [`regex` syntax](https://docs.rs/regex/latest/regex/#syntax), as searches do; an empty pattern is the last search's (after `*`, the whole word). In the replacement `&` is the match, `\1` to `\9` its groups, and `\n` a line break. Flags: `g` replaces every match in a line, `i` ignores case, and `c` asks at each match. Any punctuation works in place of `/` (`s#a/b#c#`). In normal mode `&` repeats the last `:s` on the cursor's line without its flags, and `g&` on every line with them.

With `c` each match is selected in turn, and a key says what to do with it: `y` replaces it, `n` leaves it, `a` replaces it and all the rest, `l` replaces it and stops, and `q` or escape stops. `u` takes back all of them at once.

## Rebinding

Every motion and command is an action in the `vim` namespace (`vim::NextWord`), bound in the `VimNormal` context, so [settings](settings.md) can rebind them:

```toml
[keys.VimNormal]
h = "vim::Right"
l = ""
```

## File tree

With the tree focused (`secondary-shift-e`): `j k` move, `l` opens a directory then goes into it, `h` goes out then closes it, `o` is enter, and `gg G` go to the first and last row. `a` makes a file, `A` a directory, `r` renames the row, and `d` moves it to the trash.

## Conflict view

Outside the result editor: `] x [ x` (or `] c [ c`) go to the next and previous open conflict, `co` takes ours, `ct` theirs, `cb` both (ours first), `cB` both (theirs first), `ca` the base, `u` reopens the conflict, and `i` edits the result. `j k`, `ctrl-d ctrl-u`, and `gg G` scroll. `/` finds text, `n` goes to the next match, and `N` to the previous one once there is a search (before, it goes to the next conflict, settled ones too, as without vim).

The result editor is modal like a code view: escape goes to normal mode and keeps the editor open, `:w` (or `:x`, `:wq`, `secondary-s`) applies the result, and `:q` closes the editor without a change; when its text was edited, `:q!` does.

## Pickers

In every picker (the command palette, find everywhere, the outline), `ctrl-n` and `ctrl-p` choose the next and previous entry, with or without vim mode.
